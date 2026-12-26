use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::*;

fn store(proxies: &[&str]) -> Result<GooglePlay> {
    let limits = Limits {
        requests_per_second: NonZeroU32::MAX,
        workers: 2,
    };
    let proxies: Vec<_> = proxies.iter().map(|&proxy| proxy.to_owned()).collect();
    GooglePlay::new(&["us".to_owned()], limits, &proxies)
}

/// Sends a request that gets these results one after another. Returns its result and how many it took.
async fn ask(store: &GooglePlay, results: &[Result<(), Error>]) -> (Result<(), Error>, usize) {
    let tries = AtomicUsize::new(0);
    let result = store.ask(|_| {
        let result = results[tries.fetch_add(1, Ordering::Relaxed)].clone();
        async move { result }
    });
    (result.await, tries.into_inner())
}

fn resting(store: &GooglePlay) -> Vec<bool> {
    store.routes.iter().map(Route::is_resting).collect()
}

const LIMITED: Result<(), Error> = Err(Error::RateLimited { retry_after: None });
const PROXIES: [&str; 4] = [
    "http://127.0.0.1:1",
    "http://127.0.0.1:2",
    "http://127.0.0.1:3",
    "http://127.0.0.1:4",
];

#[tokio::test(start_paused = true)]
async fn proxies_take_turns_and_rest_after_a_failure() {
    let store = store(&PROXIES[..3]).unwrap();
    assert_eq!(store.workers(), 6);
    let turns = |count| (0..count).map(|_| store.route().0).collect::<Vec<_>>();
    assert_eq!(turns(4), [0, 1, 2, 0]);
    store.routes[1].rest();
    assert!(!turns(6).contains(&1));
    tokio::time::advance(REST).await;
    assert!(turns(3).contains(&1));
    // It is better to try one that rests than none.
    store.routes.iter().for_each(Route::rest);
    assert_eq!(turns(3).len(), 3);
}

#[tokio::test(start_paused = true)]
async fn another_proxy_gets_a_request_without_an_answer() {
    let store = store(&PROXIES).unwrap();
    let (result, tries) = ask(&store, &[LIMITED, LIMITED, Ok(())]).await;
    assert!(result.is_ok());
    assert_eq!(tries, 3);
    assert_eq!(resting(&store), [true, true, false, false]);
}

#[tokio::test(start_paused = true)]
async fn the_number_of_tries_is_limited() {
    for (proxies, expected) in [
        (&PROXIES[..1], 1),
        (&PROXIES[..2], 2),
        (&PROXIES[..], MAX_ROUTES),
    ] {
        let store = store(proxies).unwrap();
        let (result, tries) = ask(&store, &[LIMITED, LIMITED, LIMITED, Ok(())]).await;
        assert!(result.is_err());
        assert_eq!(tries, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_no_proxy_changes_is_final() {
    let app_id = "com.example.app".to_owned();
    for error in [
        Error::AppNotFound { app_id },
        Error::HttpStatus { status: 404 },
    ] {
        let store = store(&PROXIES).unwrap();
        let (result, tries) = ask(&store, &[Err(error), Ok(())]).await;
        assert!(result.is_err());
        assert_eq!(tries, 1);
        assert_eq!(resting(&store), [false; 4]);
    }
}

#[test]
fn a_result_without_any_answer_is_a_failure() {
    let limited = || Err(Error::RateLimited { retry_after: None });
    let app_id = "com.example.app".to_owned();
    let missing = Err(Error::AppNotFound { app_id });
    assert!(refuse_if_empty(vec![limited(), limited()]).is_err());
    assert_eq!(refuse_if_empty(vec![limited(), missing]).unwrap().len(), 2);
    assert_eq!(refuse_if_empty(Vec::new()).unwrap().len(), 0);
}

fn failure(error: Error) -> Option<Answer> {
    read(Err(error))
}

#[test]
fn errors_say_whether_there_was_an_answer() {
    let app_id = "com.example.app".to_owned();
    assert_eq!(
        failure(Error::AppNotFound { app_id }),
        Some(Answer::Missing)
    );
    assert_eq!(failure(Error::RateLimited { retry_after: None }), None);
    assert_eq!(failure(Error::HttpStatus { status: 500 }), None);
    let message = "invalid application record".to_owned();
    let operation = "app";
    let error = Error::UnexpectedResponse { operation, message };
    assert_eq!(failure(error), Some(Answer::Unreadable));
}

#[test]
fn an_app_needs_certificates_that_are_all_readable() {
    let good = "ab".repeat(32);
    let signers: Signers = [Fingerprint([0xab; 32])].into();
    let installs = 0;
    let expected = Answer::Found { installs, signers };
    assert_eq!(answer(None, [&*good].into_iter()), expected);
    assert_eq!(answer(Some(5), [].into_iter()), Answer::Unreadable);
    assert_eq!(
        answer(Some(5), [&*good, "ab"].into_iter()),
        Answer::Unreadable
    );
}

#[tokio::test]
async fn requests_go_through_the_proxy_and_never_around_it() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let proxy = tokio::spawn(async move {
        let (mut connection, _) = listener.accept().await.unwrap();
        // Nobody listens for the next tries.
        drop(listener);
        let mut request = vec![0; 4096];
        let len = connection.read(&mut request).await.unwrap();
        let refusal = b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n";
        connection.write_all(refusal).await.unwrap();
        String::from_utf8_lossy(&request[..len]).into_owned()
    });
    let store = store(&[&format!("http://user:secret@{address}")]).unwrap();
    let answers = store.details(vec!["com.example.app".to_owned()]).await;
    assert_eq!(answers, [None]);
    let request = proxy.await.unwrap();
    assert!(
        request.starts_with("CONNECT play.google.com:443 "),
        "{request}"
    );
    assert!(
        request
            .to_lowercase()
            .contains("proxy-authorization: basic "),
        "{request}"
    );
}

#[test]
fn a_malformed_proxy_is_an_error_without_its_address() {
    for proxy in [
        "user:secret@example.org:80",
        "ftp://user:secret@example.org",
        "secret",
    ] {
        let error = format!("{:?}", store(&[PROXIES[0], proxy]).unwrap_err());
        assert!(
            error.contains("proxy 2") && !error.contains("secret"),
            "{error}"
        );
    }
}
