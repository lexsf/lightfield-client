mod common;

use common::{assert_headers, Action, Server, TEST_SECRET};
use lightfield_client::config::{ConfigError, CreateCustomType};
use lightfield_client::{CancellationToken, ClientError, LightfieldClient, SecretString};

fn assert_single_archive(server: &Server) {
    let request = server.only_request();
    assert_headers(&request);
    assert_eq!(request.method, "DELETE");
    assert_eq!(request.path, "/v1/objects/renewals");
}

fn assert_metadata(error: &ConfigError, id: &str) {
    let metadata = error.metadata().unwrap();
    assert_eq!(metadata.status, 200);
    assert_eq!(metadata.request_id.as_deref(), Some(id));
}

#[tokio::test]
async fn cancelled_config_call_never_reaches_the_server() {
    let server = Server::new([]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let error = server
        .client()
        .config()
        .with_cancellation(cancel)
        .archive_custom_type("renewals")
        .await
        .unwrap_err();
    assert!(matches!(
        *error.source,
        ClientError::Cancelled { metadata: None }
    ));
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn oversized_request_body_is_rejected_before_dispatch() {
    let server = Server::new([]);
    let mut settings = server.config();
    settings.max_request_bytes = 32;
    let client = LightfieldClient::new(settings, SecretString::from(TEST_SECRET)).unwrap();
    let error = client
        .config()
        .create_custom_type(&CreateCustomType::new("renewals", "Renewal"))
        .await
        .unwrap_err();
    assert!(matches!(*error.source, ClientError::InvalidRequest { .. }));
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn response_limit_applies_to_declared_and_streamed_bodies() {
    let cases = [
        ("declared", Action::raw(200, "abcde").header("X-Request-Id", "declared")),
        ("streamed", Action::Wire(b"HTTP/1.1 200 OK\r\nX-Request-Id: streamed\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n".to_vec())),
    ];
    for (id, reply) in cases {
        let server = Server::new([reply]);
        let mut settings = server.config();
        settings.max_response_bytes = 4;
        let client = LightfieldClient::new(settings, SecretString::from(TEST_SECRET)).unwrap();
        let error = client
            .config()
            .archive_custom_type("renewals")
            .await
            .unwrap_err();
        assert!(matches!(
            *error.source,
            ClientError::ResponseTooLarge { .. }
        ));
        assert_metadata(&error, id);
        assert_single_archive(&server);
    }
}

#[tokio::test]
async fn incomplete_body_preserves_received_headers_without_retry() {
    let server = Server::new([Action::raw(200, "{")
        .header("X-Request-Id", "cut-short")
        .header("Retry-After", "7")
        .truncated()]);
    let error = server
        .client()
        .config()
        .archive_custom_type("renewals")
        .await
        .unwrap_err();
    assert!(matches!(*error.source, ClientError::ResponseBody { .. }));
    assert_metadata(&error, "cut-short");
    assert_eq!(error.metadata().unwrap().retry_after.as_deref(), Some("7"));
    assert_single_archive(&server);
}

#[tokio::test]
async fn malformed_success_preserves_headers_and_does_not_replay() {
    for raw in [TEST_SECRET, r#"{"deleted":true}"#] {
        let server = Server::new([Action::raw(200, raw).header("X-Request-Id", "bad-body")]);
        let error = server
            .client()
            .config()
            .archive_custom_type("renewals")
            .await
            .unwrap_err();
        assert!(matches!(*error.source, ClientError::Decode { .. }));
        assert_metadata(&error, "bad-body");
        assert!(!format!("{error:?} {error}").contains(raw));
        assert_single_archive(&server);
    }
}

#[tokio::test]
async fn connection_loss_after_dispatch_does_not_retry() {
    let server = Server::new([Action::Disconnect]);
    let error = server
        .client()
        .config()
        .archive_custom_type("renewals")
        .await
        .unwrap_err();
    assert!(matches!(*error.source, ClientError::Transport { .. }));
    assert!(error.metadata().is_none());
    assert_single_archive(&server);
}
