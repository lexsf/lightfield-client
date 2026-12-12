mod common;

use std::time::Duration;

use common::{auth, record, Action, Server, TEST_SECRET};
use lightfield_client::{
    CancellationToken, ClientConfig, ClientError, CreateRequest, FieldWrite, LightfieldClient,
    MutationRequest, SecretString, Target, TransportErrorKind,
};
use serde_json::json;

fn create_request() -> MutationRequest {
    let mut body = CreateRequest::default();
    body.fields.insert(
        "$name".into(),
        FieldWrite::Value(json!("Synthetic account")),
    );
    MutationRequest::Create {
        target: Target::Account,
        body,
        idempotency_key: Some("stable-intent".into()),
    }
}

#[test]
fn rejected_configuration_debug_does_not_expose_url_credentials() {
    let mut config = ClientConfig::default();
    config.base_url = format!("https://user:{TEST_SECRET}@example.test");
    config.user_agent = TEST_SECRET.into();
    assert!(!format!("{config:?}").contains(TEST_SECRET));
    let error = LightfieldClient::new(config, SecretString::from(TEST_SECRET)).unwrap_err();
    assert!(!format!("{error} {error:?}").contains(TEST_SECRET));
}

fn api_error(status: u16, code: &str) -> Action {
    Action::raw(status,json!({"error": {
        "type":"invalid_request_error", "code":code, "param":"fields.$name", "message":"Synthetic error"
    }}).to_string())
}

macro_rules! status_contract {
    ($name:ident,$status:literal,$code:literal) => {
        #[tokio::test]
        async fn $name() {
            let server = Server::new([api_error($status, $code)]);
            let error = server.client().submit(&create_request()).await.unwrap_err();
            match error {
                ClientError::Api { error, metadata } => {
                    assert_eq!(metadata.status, $status);
                    assert_eq!(error.kind, "invalid_request_error");
                    assert_eq!(error.code.as_deref(), Some($code));
                    assert_eq!(error.param.as_deref(), Some("fields.$name"));
                    assert_eq!(error.message, "Synthetic error");
                }
                other => panic!("expected structured API error, got {other:?}"),
            }
            assert_eq!(server.requests().len(), 1);
        }
    };
}

status_contract!(bad_request_preserves_parameter, 400, "invalid_value");
status_contract!(unauthorized_is_not_retried, 401, "invalid_api_key");
status_contract!(forbidden_retains_scope_failure, 403, "insufficient_scope");
status_contract!(missing_record_is_not_recreated, 404, "not_found");
status_contract!(business_conflict_is_not_retried, 409, "conflict");
status_contract!(validation_error_is_structured, 422, "invalid_field");

#[tokio::test]
async fn rate_limit_returns_retry_after_without_retry_or_sleep() {
    let server = Server::new([api_error(429, "rate_limit_exceeded")
        .header("Retry-After", "3600")
        .header("X-Request-ID", "fixture-rate-limit")
        .header("X-RateLimit-Remaining", "0")]);
    let error = tokio::time::timeout(
        Duration::from_secs(2),
        server.client().submit(&create_request()),
    )
    .await
    .expect("transport must not sleep for Retry-After")
    .unwrap_err();
    let metadata = error.metadata().unwrap();
    assert_eq!(metadata.status, 429);
    assert_eq!(metadata.retry_after.as_deref(), Some("3600"));
    assert_eq!(metadata.request_id.as_deref(), Some("fixture-rate-limit"));
    assert_eq!(
        metadata
            .rate_limits
            .get("x-ratelimit-remaining")
            .map(String::as_str),
        Some("0")
    );
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn capacity_error_retains_http_date_retry_after() {
    let date = "Wed, 18 Nov 2026 12:00:00 GMT";
    let server = Server::new([api_error(503, "capacity_exceeded").header("Retry-After", date)]);
    let error = server.client().submit(&create_request()).await.unwrap_err();
    assert_eq!(error.metadata().unwrap().retry_after.as_deref(), Some(date));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn truncated_response_retains_status_and_retry_metadata() {
    let server = Server::new([api_error(429, "rate_limit_exceeded")
        .header("Retry-After", "60")
        .header("X-Request-ID", "truncated-response")
        .truncated()]);
    let error = server.client().submit(&create_request()).await.unwrap_err();
    let metadata = error
        .metadata()
        .expect("received HTTP headers must survive a body transport failure");
    assert_eq!(metadata.status, 429);
    assert_eq!(metadata.retry_after.as_deref(), Some("60"));
    assert_eq!(metadata.request_id.as_deref(), Some("truncated-response"));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn non_json_server_error_does_not_expose_response_body() {
    let marker = "private-server-detail";
    let server = Server::new([Action::raw(
        500,
        format!("<html>{marker} {TEST_SECRET}</html>"),
    )]);
    let error = server.client().submit(&create_request()).await.unwrap_err();
    assert_eq!(error.metadata().unwrap().status, 500);
    assert!(!format!("{error} {error:?}").contains(marker));
    assert!(!format!("{error} {error:?}").contains(TEST_SECRET));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn malformed_success_is_a_protocol_error() {
    let server = Server::new([Action::raw(200, "{this is not JSON")]);
    let error = server.client().submit(&create_request()).await.unwrap_err();
    assert!(matches!(error, ClientError::Decode { .. }));
    assert_eq!(error.metadata().unwrap().status, 200);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn missing_success_id_is_not_an_acknowledgment() {
    let mut value = record("record_1");
    value.as_object_mut().unwrap().remove("id");
    let server = Server::new([Action::json(value)]);
    let error = server.client().submit(&create_request()).await.unwrap_err();
    assert!(matches!(error, ClientError::Decode { .. }));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn wrong_existing_target_id_is_not_an_acknowledgment() {
    let server = Server::new([Action::json(record("different_id"))]);
    let error = server
        .client()
        .submit(&MutationRequest::Trash {
            target: Target::Account,
            id: "intended_id".into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(error, ClientError::Decode { .. }));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn missing_read_value_cannot_be_confused_with_explicit_null() {
    let mut value = record("record_1");
    value["fields"]["$name"]
        .as_object_mut()
        .unwrap()
        .remove("value");
    let server = Server::new([Action::json(value)]);
    assert!(matches!(
        server
            .client()
            .retrieve(&Target::Account, "record_1")
            .await
            .unwrap_err(),
        ClientError::Decode { .. }
    ));
}

#[tokio::test]
async fn explicit_null_read_value_is_valid() {
    let mut value = record("record_1");
    value["fields"]["$name"]["value"] = json!(null);
    let server = Server::new([Action::json(value)]);
    let result = server
        .client()
        .retrieve(&Target::Account, "record_1")
        .await
        .unwrap();
    match result.data {
        lightfield_client::Record::Readable(record) => {
            assert!(record.fields["$name"].value.is_null())
        }
        _ => panic!("expected readable record"),
    }
}

#[tokio::test]
async fn empty_success_id_is_not_an_acknowledgment() {
    let server = Server::new([Action::json(record(""))]);
    assert!(matches!(
        server.client().submit(&create_request()).await.unwrap_err(),
        ClientError::Decode { .. }
    ));
}

#[tokio::test]
async fn id_only_response_is_not_an_empty_readable_record() {
    let server = Server::new([Action::json(json!({"id":"record_1"}))]);
    assert!(matches!(
        server
            .client()
            .retrieve(&Target::Account, "record_1")
            .await
            .unwrap_err(),
        ClientError::Decode { .. }
    ));
}

#[tokio::test]
async fn non_json_success_does_not_leak_body_or_secret() {
    let server = Server::new([Action::raw(200, format!("not JSON: {TEST_SECRET}"))]);
    let error = server
        .client()
        .retrieve(&Target::Account, "record_1")
        .await
        .unwrap_err();
    assert!(matches!(error, ClientError::Decode { .. }));
    assert!(!format!("{error} {error:?}").contains(TEST_SECRET));
}

#[tokio::test]
async fn unknown_success_property_does_not_break_protocol() {
    let mut value = record("record_1");
    value["futureProperty"] = json!({"nested":42});
    let server = Server::new([Action::json(value)]);
    let result = server
        .client()
        .retrieve(&Target::Account, "record_1")
        .await
        .unwrap();
    assert_eq!(result.data.id(), "record_1");
}

#[tokio::test]
async fn inactive_auth_is_explicit_data() {
    let server = Server::new([Action::json(auth(false))]);
    let response = server.client().validate_auth().await.unwrap();
    assert!(!response.data.active);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn redirects_never_forward_credentials() {
    let destination = Server::new([Action::json(record("record_1"))]);
    let origin = Server::new([Action::raw(302, "{}").header(
        "Location",
        &format!("{}/v1/accounts/record_1", destination.url),
    )]);
    let error = origin
        .client()
        .retrieve(&Target::Account, "record_1")
        .await
        .unwrap_err();
    assert_eq!(error.metadata().unwrap().status, 302);
    assert_eq!(origin.requests().len(), 1);
    assert!(destination.requests().is_empty());
}

#[tokio::test]
async fn total_timeout_exposes_uncertain_transport_failure() {
    let server = Server::new([Action::Delay(
        Duration::from_secs(2),
        Box::new(Action::json(record("record_1"))),
    )]);
    let mut config = server.config();
    config.connect_timeout = Duration::from_millis(100);
    config.request_timeout = Duration::from_millis(200);
    let client = LightfieldClient::new(config, SecretString::from(TEST_SECRET)).unwrap();
    let error = client.submit(&create_request()).await.unwrap_err();
    assert!(matches!(
        error,
        ClientError::Transport {
            kind: TransportErrorKind::Timeout
        }
    ));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn response_body_limit_stops_unbounded_reads() {
    let server = Server::new([Action::raw(200, "x".repeat(4096))]);
    let mut config = server.config();
    config.max_response_bytes = 128;
    let client = LightfieldClient::new(config, SecretString::from(TEST_SECRET)).unwrap();
    assert!(matches!(
        client
            .retrieve(&Target::Account, "record_1")
            .await
            .unwrap_err(),
        ClientError::ResponseTooLarge { .. }
    ));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn cancellation_before_dispatch_sends_nothing() {
    let server = Server::new([Action::json(record("record_1"))]);
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let error = server
        .client()
        .submit_cancellable(&create_request(), &cancellation)
        .await
        .unwrap_err();
    assert!(matches!(error, ClientError::Cancelled { metadata: None }));
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn cancellation_after_receipt_does_not_repeat_the_mutation() {
    let server = Server::new([Action::Delay(
        Duration::from_secs(2),
        Box::new(Action::json(record("record_1"))),
    )]);
    let cancellation = CancellationToken::new();
    let task_cancel = cancellation.clone();
    let client = server.client();
    let task = tokio::spawn(async move {
        client
            .submit_cancellable(&create_request(), &task_cancel)
            .await
    });
    server.wait_for_requests(1).await;
    cancellation.cancel();
    assert!(matches!(
        task.await.unwrap().unwrap_err(),
        ClientError::Cancelled { .. }
    ));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn secret_is_redacted_from_client_and_error_metadata() {
    let response = json!({"error": {
        "type":format!("invalid-{TEST_SECRET}"), "code":TEST_SECRET, "param":TEST_SECRET,
        "message":format!("Do not print {TEST_SECRET}")
    }});
    let server = Server::new([Action::raw(400, response.to_string())
        .header("X-Request-ID", TEST_SECRET)
        .header("Retry-After", TEST_SECRET)
        .header("X-RateLimit-Remaining", TEST_SECRET)]);
    let client = server.client();
    assert!(!format!("{client:?}").contains(TEST_SECRET));
    let error = client.submit(&create_request()).await.unwrap_err();
    assert!(!format!("{error} {error:?}").contains(TEST_SECRET));
}

#[test]
fn invalid_authorization_header_is_rejected_before_network() {
    let result = LightfieldClient::new(
        ClientConfig::default(),
        SecretString::from("invalid\r\nX-Injected: true"),
    );
    assert!(matches!(result, Err(ClientError::Configuration { .. })));
}

#[test]
fn test_http_origin_requires_literal_loopback_host() {
    for url in [
        "http://example.com",
        "http://127.0.0.1.example.com",
        "http://127.0.0.1@evil.test",
        "http://user:password@127.0.0.1",
    ] {
        assert!(
            ClientConfig::for_test_server(url).is_err(),
            "must reject {url}"
        );
    }
}

#[tokio::test]
async fn empty_record_id_is_rejected_before_network() {
    let server = Server::new([Action::json(record("record_1"))]);
    assert!(server
        .client()
        .retrieve(&Target::Account, "")
        .await
        .is_err());
    assert!(server.requests().is_empty());
}
