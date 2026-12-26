//! Google Play, by its public store pages. It needs no account.

use std::num::NonZeroU32;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use playhound::{
    AppDetails, AppsRequest, Category, Client, Collection, Error, ErrorKind, ListQuery, Locale,
    Proxy, RetryPolicy, SitemapFile,
};
use tokio::time::Instant;

use crate::answers::Answer;
use crate::base::{Fingerprint, Signers, is_package};
use crate::collect::{Store, for_each};

const COLLECTIONS: [Collection; 4] = [
    Collection::TopFree,
    Collection::TopGrossing,
    Collection::TopNewFree,
    Collection::Trending,
];
const CHART_LEN: usize = 200;

/// More failed requests than this share, in percent, make a list of apps too incomplete to use.
const MAX_FAILED_PERCENT: usize = 10;

/// How long a proxy isn't used after a failure, if there are others.
const REST: Duration = Duration::from_secs(60);
/// So many proxies are tried for one request.
const MAX_ROUTES: usize = 3;

/// How to reach Google Play.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Limit for all requests through one proxy.
    pub requests_per_second: NonZeroU32,
    /// Requests through one proxy at the same time.
    pub workers: usize,
}

/// A proxy, or the way without one.
#[derive(Debug)]
struct Route {
    client: Client,
    rests_until: Mutex<Option<Instant>>,
}

impl Route {
    fn new(limits: Limits, proxy: Option<&str>) -> Result<Self> {
        let mut client = Client::builder()
            .requests_per_second(limits.requests_per_second)
            .retry_policy(RetryPolicy::exponential(2).base_delay(Duration::from_secs(1)));
        if let Some(proxy) = proxy {
            client = client.proxy(Proxy::all(proxy)?);
        }
        Ok(Self {
            client: client.build()?,
            rests_until: Mutex::default(),
        })
    }

    fn rest(&self) {
        let mut until = self
            .rests_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *until = Some(Instant::now() + REST);
    }

    fn is_resting(&self) -> bool {
        let until = self
            .rests_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        until.is_some_and(|until| Instant::now() < until)
    }
}

/// Google Play in some countries.
#[derive(Clone, Debug)]
pub struct GooglePlay {
    routes: Arc<[Route]>,
    next: Arc<AtomicUsize>,
    countries: Vec<Locale>,
    workers: usize,
}

/// Whether another proxy could get an answer.
fn is_about_route(error: &Error) -> bool {
    match error {
        // The file or the page doesn't exist, whoever asks.
        Error::HttpStatus { status } => *status != 404,
        error => matches!(error.kind(), ErrorKind::RateLimited | ErrorKind::Transport),
    }
}

/// Country codes as locales with English texts.
fn locales(countries: &[String]) -> Result<Vec<Locale>> {
    let locale = |country: &String| {
        Locale::new("en", country).with_context(|| format!("the country {country:?}"))
    };
    countries.iter().map(locale).collect()
}

impl GooglePlay {
    /// Asks in the first country, and in the next one only about apps that the ones before don't have.
    ///
    /// The requests are spread over `proxies`, addresses with `http`, `https`, `socks5`, or `socks5h`.
    /// After a failure, the next proxy is tried, but never the direct way. Without proxies, the variables
    /// `HTTPS_PROXY`, `ALL_PROXY`, and `NO_PROXY` decide.
    ///
    /// # Errors
    ///
    /// If there is no country, if a country or a proxy is malformed, or if there can't be a client. The
    /// error doesn't repeat the address of the proxy, because it can have a password.
    pub fn new(countries: &[String], limits: Limits, proxies: &[String]) -> Result<Self> {
        ensure!(!countries.is_empty(), "no country is named");
        let countries = locales(countries)?;
        let routes: Vec<_> = if proxies.is_empty() {
            vec![Route::new(limits, None)?]
        } else {
            let route = |(index, proxy): (usize, &String)| {
                Route::new(limits, Some(proxy)).with_context(|| format!("proxy {}", index + 1))
            };
            proxies
                .iter()
                .enumerate()
                .map(route)
                .collect::<Result<_>>()?
        };
        Ok(Self {
            workers: limits.workers.max(1) * routes.len(),
            routes: routes.into(),
            next: Arc::default(),
            countries,
        })
    }

    /// Requests at the same time through all proxies together.
    #[must_use]
    pub fn workers(&self) -> usize {
        self.workers
    }

    /// The next proxy that isn't resting, or just the next one if all are.
    fn route(&self) -> (usize, &Route) {
        let start = self.next.fetch_add(1, Ordering::Relaxed);
        let order = (0..self.routes.len()).map(|step| start.wrapping_add(step) % self.routes.len());
        let index = order
            .clone()
            .find(|index| !self.routes[*index].is_resting());
        let index = index.unwrap_or(start % self.routes.len());
        (index, &self.routes[index])
    }

    /// Sends a request, and again through other proxies if one doesn't get an answer.
    async fn ask<T, F>(&self, request: impl Fn(Client) -> F) -> Result<T, Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        let mut tries = self.routes.len().min(MAX_ROUTES);
        loop {
            let (index, route) = self.route();
            let error = match request(route.client.clone()).await {
                Err(error) if is_about_route(&error) => error,
                result => return result,
            };
            route.rest();
            tries -= 1;
            if tries == 0 {
                return Err(error);
            }
            eprintln!("proxy {} rests: {error}", index + 1);
        }
    }

    /// The apps in the charts of all categories.
    ///
    /// # Errors
    ///
    /// If too many charts fail.
    pub async fn charts(&self, countries: &[String]) -> Result<Vec<String>> {
        let categories = self.ask(|client| async move { client.categories().await });
        let categories = categories.await?;
        let categories = categories.into_iter().map(|info| info.category);
        let mut categories: Vec<_> = categories.collect();
        for whole in [Category::Application, Category::Game] {
            if !categories.contains(&whole) {
                categories.push(whole);
            }
        }
        let mut queries = Vec::new();
        for locale in locales(countries)? {
            for category in &categories {
                queries.extend(COLLECTIONS.into_iter().map(|collection| {
                    ListQuery::new(collection, category.clone())
                        .limit(CHART_LEN)
                        .locale(locale.clone())
                }));
            }
        }
        let work = |query: ListQuery| {
            let store = self.clone();
            async move {
                let apps = store.ask(|client| {
                    let query = query.clone();
                    async move { client.list(query).await }
                });
                Ok(apps.await?.into_iter().map(|app| app.app_id).collect())
            }
        };
        self.gather("charts", queries, work).await
    }

    /// The apps in `count` random files of the sitemap, or in all of them. The sitemap has about 90,000
    /// files with about 50 apps each.
    ///
    /// # Errors
    ///
    /// If too many files fail.
    pub async fn sitemap(&self, count: Option<usize>) -> Result<Vec<String>> {
        let files = self.ask(|client| async move { client.sitemap_index().await });
        let mut files = files.await?;
        fastrand::shuffle(&mut files);
        files.truncate(count.unwrap_or(usize::MAX));
        let work = |file: SitemapFile| {
            let store = self.clone();
            async move {
                let entries = store.ask(|client| {
                    let file = file.clone();
                    async move { client.sitemap(&file).await }
                });
                Ok(entries
                    .await?
                    .into_iter()
                    .filter_map(|it| it.app_id)
                    .collect())
            }
        };
        self.gather("sitemap files", files, work).await
    }

    async fn gather<I, F>(
        &self,
        what: &str,
        items: Vec<I>,
        work: impl Fn(I) -> F,
    ) -> Result<Vec<String>>
    where
        F: Future<Output = Result<Vec<playhound::AppId>, Error>> + Send + 'static,
    {
        let total = items.len();
        let (mut packages, mut done, mut failed) = (Vec::new(), 0_usize, 0_usize);
        for_each(items, self.workers, work, |result| {
            done += 1;
            match result {
                Ok(apps) => packages.extend(apps.into_iter().map(|app| app.to_string())),
                Err(error) => {
                    failed += 1;
                    if failed <= 5 {
                        eprintln!("one of the {what} failed: {error}");
                    }
                }
            }
            if done.is_multiple_of(1000) {
                eprintln!("{done} of {total} {what}, {failed} failed");
            }
            // Don't go on asking if nearly nothing works.
            let is_hopeless = failed >= 50 && failed * 2 > done;
            Ok(if is_hopeless {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            })
        })
        .await?;
        ensure!(
            failed * 100 <= done * MAX_FAILED_PERCENT,
            "{failed} of {done} {what} failed"
        );
        packages.retain(|package| is_package(package));
        packages.sort_unstable();
        packages.dedup();
        eprintln!("{total} {what}: {} apps, {failed} failed", packages.len());
        Ok(packages)
    }
}

impl Store for GooglePlay {
    async fn details(&self, packages: Vec<String>) -> Vec<Option<Answer>> {
        let mut answers = vec![Some(Answer::Missing); packages.len()];
        for country in &self.countries {
            let missing: Vec<_> = (0..packages.len())
                .filter(|index| answers[*index] == Some(Answer::Missing))
                .collect();
            if missing.is_empty() {
                break;
            }
            let ids = missing.iter().map(|index| packages[*index].clone());
            let request = AppsRequest::new(ids).locale(country.clone());
            let results = self.ask(|client| {
                let request = request.clone();
                async move { refuse_if_empty(client.apps(request).await?) }
            });
            match results.await {
                Ok(results) => {
                    for (index, result) in missing.into_iter().zip(results) {
                        answers[index] = read(result);
                    }
                }
                Err(error) => {
                    eprintln!("{error}");
                    missing.into_iter().for_each(|index| answers[index] = None);
                }
            }
        }
        answers
    }
}

/// Makes an error of a result without any answer, so that another proxy gets the request.
fn refuse_if_empty(
    results: Vec<Result<AppDetails, Error>>,
) -> Result<Vec<Result<AppDetails, Error>>, Error> {
    let mut reason = None;
    for result in &results {
        match result {
            Err(error) if is_about_route(error) => reason = Some(error.clone()),
            // Google refused the request, and the page of the app has no certificates.
            Ok(details) if details.from_web_page => {
                reason = Some(Error::RateLimited { retry_after: None });
            }
            _ => return Ok(results),
        }
    }
    reason.map_or(Ok(results), Err)
}

/// Reads an answer. `None` means that Google didn't give one.
fn read(result: Result<AppDetails, Error>) -> Option<Answer> {
    match result {
        // The page of the app replaces an answer that Google refused, but it has no certificates.
        Ok(details) if details.from_web_page => None,
        Ok(details) => Some(answer(
            details.min_installs,
            details
                .signing_certificates
                .iter()
                .flatten()
                .map(|it| &*it.sha256),
        )),
        Err(error) => match error.kind() {
            ErrorKind::NotFound => Some(Answer::Missing),
            ErrorKind::UnexpectedResponse | ErrorKind::Parse => Some(Answer::Unreadable),
            _ => None,
        },
    }
}

fn answer<'a>(installs: Option<u64>, certificates: impl Iterator<Item = &'a str>) -> Answer {
    let signers: Result<Signers> = certificates.map(str::parse::<Fingerprint>).collect();
    match signers {
        Ok(signers) if !signers.is_empty() => Answer::Found {
            installs: installs.unwrap_or(0),
            signers,
        },
        _ => Answer::Unreadable,
    }
}

#[cfg(test)]
mod tests;
