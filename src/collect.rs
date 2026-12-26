//! Asks for many things at the same time, and stops if Google Play doesn't answer anymore.

use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::Result;
use tokio::task::JoinSet;
use tokio::time::sleep;

use crate::answers::{Answer, Line};

/// How many apps Google Play tells about in one request.
pub const BATCH: usize = 50;

/// Pauses before a request without any answer is repeated. After them, the run ends.
const WAITS: [Duration; 3] = [
    Duration::from_secs(30),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

/// Tells about apps.
pub trait Store: Clone + Send + Sync + 'static {
    /// Returns an answer about each app, in the same order, or `None` for one without an answer.
    fn details(&self, packages: Vec<String>) -> impl Future<Output = Vec<Option<Answer>>> + Send;
}

/// How a run ended.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Outcome {
    /// Apps with an answer.
    pub answered: usize,
    /// Whether the run ended early, because the store stopped answering.
    pub stopped: bool,
}

/// Does something with each item, with at most `workers` at the same time. `done` gets the results in any
/// order. If it breaks, no further items are started, but it still gets the results of those that were.
///
/// # Errors
///
/// What `done` returns, or if a task panics.
pub async fn for_each<I, T, F>(
    items: impl IntoIterator<Item = I>,
    workers: usize,
    work: impl Fn(I) -> F,
    mut done: impl FnMut(T) -> Result<ControlFlow<()>>,
) -> Result<()>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let mut items = items.into_iter().fuse();
    let mut tasks = JoinSet::new();
    let mut is_stopped = false;
    loop {
        while !is_stopped && tasks.len() < workers.max(1) {
            let Some(item) = items.next() else { break };
            tasks.spawn(work(item));
        }
        let Some(result) = tasks.join_next().await else {
            return Ok(());
        };
        is_stopped |= done(result?)?.is_break();
    }
}

/// Asks a store about all apps. `write` gets the answers in batches.
///
/// # Errors
///
/// What `write` returns.
pub async fn fetch<S: Store>(
    store: &S,
    packages: &[String],
    workers: usize,
    mut write: impl FnMut(&[Line]) -> Result<()>,
) -> Result<Outcome> {
    let mut outcome = Outcome::default();
    let work = |batch: &[String]| ask(store.clone(), batch.to_vec());
    for_each(packages.chunks(BATCH), workers, work, |lines: Vec<Line>| {
        write(&lines)?;
        outcome.answered += lines.len();
        if lines.is_empty() {
            outcome.stopped = true;
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    })
    .await?;
    Ok(outcome)
}

/// Asks about one batch, and again after a pause if there is no answer at all. A few apps without an answer
/// are left to the next run.
async fn ask<S: Store>(store: S, packages: Vec<String>) -> Vec<Line> {
    let mut waits = WAITS.into_iter();
    loop {
        let answers = store.details(packages.clone()).await;
        let lines: Vec<_> = packages
            .iter()
            .zip(answers)
            .filter_map(|(package, answer)| {
                let package = package.clone();
                answer.map(|answer| Line { package, answer })
            })
            .collect();
        if !lines.is_empty() {
            return lines;
        }
        let Some(wait) = waits.next() else {
            return lines;
        };
        eprintln!("no answer, next try in {} s", wait.as_secs());
        sleep(wait).await;
    }
}
