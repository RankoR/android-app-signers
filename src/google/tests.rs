use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::*;

fn store(proxy: &str) -> Result<GooglePlay> {
    GooglePlay::new(&["us".to_owned()], NonZeroU32::MAX, Some(proxy))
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
    let store = store(&format!("http://user:secret@{address}")).unwrap();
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
        let error = format!("{:?}", store(proxy).unwrap_err());
        assert!(
            error.contains("proxy") && !error.contains("secret"),
            "{error}"
        );
    }
}
