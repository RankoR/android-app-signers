//! Google Play, by its public store pages. It needs no account.

use std::num::NonZeroU32;
use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use playhound::{
    AppDetails, AppsRequest, Category, Client, Collection, Error, ErrorKind, ListQuery, Locale,
    Proxy, RetryPolicy,
};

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

/// Google Play in some countries.
#[derive(Clone, Debug)]
pub struct GooglePlay {
    client: Client,
    countries: Vec<Locale>,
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
    /// All requests together keep to the limit of `requests_per_second`.
    ///
    /// They go through `proxy`, an address with `http`, `https`, `socks5`, or `socks5h`. If it doesn't
    /// work, they fail instead of going out directly. Without it, the variables `HTTPS_PROXY`,
    /// `ALL_PROXY`, and `NO_PROXY` decide.
    ///
    /// # Errors
    ///
    /// If there is no country, if a country or the proxy is malformed, or if there can't be a client. The
    /// error doesn't repeat the address of the proxy, because it can have a password.
    pub fn new(
        countries: &[String],
        requests_per_second: NonZeroU32,
        proxy: Option<&str>,
    ) -> Result<Self> {
        ensure!(!countries.is_empty(), "no country is named");
        let mut client = Client::builder()
            .requests_per_second(requests_per_second)
            .retry_policy(RetryPolicy::exponential(2).base_delay(Duration::from_secs(1)));
        if let Some(proxy) = proxy {
            client = client.proxy(Proxy::all(proxy)?);
        }
        let client = client.build()?;
        let countries = locales(countries)?;
        Ok(Self { client, countries })
    }

    /// The apps in the charts of all categories.
    ///
    /// # Errors
    ///
    /// If too many charts fail.
    pub async fn charts(&self, countries: &[String], workers: usize) -> Result<Vec<String>> {
        let categories = self.client.categories().await?;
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
        let work = |query| {
            let client = self.client.clone();
            async move {
                let apps = client.list(query).await?;
                Ok(apps.into_iter().map(|app| app.app_id).collect())
            }
        };
        self.gather("charts", queries, workers, work).await
    }

    /// The apps in `count` random files of the sitemap, or in all of them. The sitemap has about 90,000
    /// files with about 50 apps each.
    ///
    /// # Errors
    ///
    /// If too many files fail.
    pub async fn sitemap(&self, count: Option<usize>, workers: usize) -> Result<Vec<String>> {
        let mut files = self.client.sitemap_index().await?;
        fastrand::shuffle(&mut files);
        files.truncate(count.unwrap_or(usize::MAX));
        let work = |file| {
            let client = self.client.clone();
            async move {
                let entries = client.sitemap(&file).await?;
                Ok(entries.into_iter().filter_map(|it| it.app_id).collect())
            }
        };
        self.gather("sitemap files", files, workers, work).await
    }

    async fn gather<I, F>(
        &self,
        what: &str,
        items: Vec<I>,
        workers: usize,
        work: impl Fn(I) -> F,
    ) -> Result<Vec<String>>
    where
        F: Future<Output = Result<Vec<playhound::AppId>, Error>> + Send + 'static,
    {
        let total = items.len();
        let (mut packages, mut done, mut failed) = (Vec::new(), 0_usize, 0_usize);
        for_each(items, workers, work, |result| {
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
            match self.client.apps(request).await {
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

/// Reads an answer. `None` means that Google didn't give one.
fn read(result: Result<AppDetails, Error>) -> Option<Answer> {
    match result {
        // The page of the app replaces an answer that Google refused, but it has no certificates.
        Ok(details) if details.from_web_page => None,
        Ok(details) => Some(answer(
            details.min_installs,
            details.signing_certificates.iter().map(|it| &*it.sha256),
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
