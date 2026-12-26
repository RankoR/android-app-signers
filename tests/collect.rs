use std::sync::{Arc, Mutex};
use std::time::Duration;

use android_app_signers::answers::Answer;
use android_app_signers::collect::{BATCH, Outcome, Store, fetch};
use tokio::time::Instant;

type Script = dyn Fn(usize, &str) -> Option<Answer> + Send + Sync;

/// Answers with a function that gets the number of the request and the name of the app.
#[derive(Clone)]
struct Fake {
    requests: Arc<Mutex<Vec<usize>>>,
    script: Arc<Script>,
}

impl Fake {
    fn new(script: impl Fn(usize, &str) -> Option<Answer> + Send + Sync + 'static) -> Self {
        Self {
            requests: Arc::default(),
            script: Arc::new(script),
        }
    }

    fn requests(&self) -> Vec<usize> {
        self.requests.lock().unwrap().clone()
    }
}

impl Store for Fake {
    async fn details(&self, packages: Vec<String>) -> Vec<Option<Answer>> {
        let number = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(packages.len());
            requests.len()
        };
        packages
            .iter()
            .map(|package| (self.script)(number, package))
            .collect()
    }
}

fn packages(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("com.example.app{n}")).collect()
}

async fn run(store: &Fake, count: usize, workers: usize) -> (Outcome, Vec<String>) {
    let mut names = Vec::new();
    let outcome = fetch(store, &packages(count), workers, |lines| {
        names.extend(lines.iter().map(|line| line.package.clone()));
        Ok(())
    })
    .await
    .unwrap();
    names.sort_unstable();
    (outcome, names)
}

#[tokio::test(start_paused = true)]
async fn all_apps_are_asked_for_in_batches() {
    let store = Fake::new(|_, _| Some(Answer::Missing));
    let (outcome, names) = run(&store, 2 * BATCH + 1, 2).await;
    let mut expected = packages(2 * BATCH + 1);
    expected.sort_unstable();
    assert_eq!(names, expected);
    assert_eq!(
        outcome,
        Outcome {
            answered: 2 * BATCH + 1,
            stopped: false
        }
    );
    let mut requests = store.requests();
    requests.sort_unstable();
    assert_eq!(requests, [1, BATCH, BATCH]);
}

#[tokio::test(start_paused = true)]
async fn a_batch_without_answers_is_repeated_after_a_pause() {
    let store = Fake::new(|number, _| (number > 2).then_some(Answer::Missing));
    let start = Instant::now();
    let (outcome, names) = run(&store, 3, 1).await;
    assert_eq!(names.len(), 3);
    assert!(!outcome.stopped);
    assert_eq!(start.elapsed(), Duration::from_secs(30 + 120));
}

#[tokio::test(start_paused = true)]
async fn single_apps_without_an_answer_hold_nothing_up() {
    let store = Fake::new(|_, name| (name != "com.example.app1").then_some(Answer::Missing));
    let start = Instant::now();
    let (outcome, names) = run(&store, 3, 1).await;
    assert_eq!(names, ["com.example.app0", "com.example.app2"]);
    assert_eq!(
        outcome,
        Outcome {
            answered: 2,
            stopped: false
        }
    );
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn a_store_that_stays_silent_ends_the_run_and_keeps_what_there_is() {
    let store = Fake::new(|number, _| (number == 1).then_some(Answer::Missing));
    let (outcome, names) = run(&store, 5 * BATCH, 1).await;
    assert_eq!(names.len(), BATCH);
    assert_eq!(
        outcome,
        Outcome {
            answered: BATCH,
            stopped: true
        }
    );
    // One answer, and four tries for the second batch.
    assert_eq!(store.requests().len(), 5);
}

#[tokio::test]
async fn an_error_of_the_writer_ends_the_run() {
    let store = Fake::new(|_, _| Some(Answer::Missing));
    let result = fetch(&store, &packages(3), 1, |_| {
        anyhow::bail!("the disk is full")
    })
    .await;
    assert_eq!(result.unwrap_err().to_string(), "the disk is full");
}
