mod common;

use common::{assert_headers, Action, Server};
use lightfield_client::config::*;
use serde_json::{json, Value};

const AUTOMATION: &str = include_str!("fixtures/config/automation.json");

#[tokio::test]
async fn lists_one_summary_page_with_requested_offset() {
    let server = Server::new([Action::json(json!({
        "data": [{"id":"aut_renewals","objectType":"automation","name":"Renewals",
        "createdAt":"now","updatedAt":"now","description":null,"lastRunAt":null,"lastFailureAt":null,
        "status":"PAUSED","stepCount":1,"triggerTypes":["MANUAL","FUTURE_TRIGGER"]}],"object":"list","totalCount":75
    }))]);
    let response = server
        .client()
        .config()
        .list_automations(&AutomationListQuery::new(25, 25).unwrap())
        .await
        .unwrap();
    assert_eq!(response.data.total_count, 75);
    assert_eq!(response.data.data[0].step_count, 1);
    assert_eq!(
        response.data.data[0].trigger_types,
        ["MANUAL", "FUTURE_TRIGGER"]
    );
    let request = server.only_request();
    assert_headers(&request);
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/v1/automations?limit=25&offset=25");
    assert!(request.body.is_empty());
}

#[tokio::test]
async fn reads_empty_default_page_and_checks_page_bounds() {
    assert!(AutomationListQuery::new(26, 0).is_err());
    assert!(AutomationListQuery::new(0, 0).is_err());
    let server = Server::new([Action::json(
        json!({"object":"list","data":[],"totalCount":0}),
    )]);
    let response = server
        .client()
        .config()
        .list_automations(&AutomationListQuery::default())
        .await
        .unwrap();
    assert!(response.data.data.is_empty());
    assert_eq!(
        server.only_request().path,
        "/v1/automations?limit=25&offset=0"
    );
}

#[tokio::test]
async fn retrieves_typed_detail_and_redacts_webhooks_headers_and_future_tags() {
    let server = Server::new([Action::raw(200, AUTOMATION).header("X-Request-ID", "retrieve")]);
    let response = server
        .client()
        .config()
        .retrieve_automation("aut_renewals")
        .await
        .unwrap();
    assert!(matches!(
        response.data.run_as,
        Published::Known(PublishedRunAs::FromInput)
    ));
    assert!(response.data.last_failure_at.is_none());
    assert!(
        matches!(&response.data.steps[0], Published::Known(PublishedStep::Sleep { id, .. }) if id == "step_1")
    );
    assert!(
        matches!(&response.data.steps[2], Published::Unknown(fields) if fields["internal"] == "private-extension")
    );
    assert!(
        matches!(&response.data.triggers[0], Published::Known(PublishedTrigger::Webhook {url: Some(url),..}) if url.expose_url().ends_with("private-hook"))
    );
    let rendered = format!("{response:?}");
    for secret in [
        "private-hook",
        "private-header",
        "private-permission",
        "private-extension",
        "private-trigger",
    ] {
        assert!(!rendered.contains(secret));
    }
    assert_eq!(response.metadata.request_id.as_deref(), Some("retrieve"));
    let request = server.only_request();
    assert_headers(&request);
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/v1/automations/aut_renewals");
    assert!(request.body.is_empty());
}

#[tokio::test]
async fn a_malformed_known_step_is_not_treated_as_a_new_variant() {
    let mut value: Value = serde_json::from_str(AUTOMATION).unwrap();
    value["steps"] = json!([{"type":"SLEEP","name":"Wait"}]);
    let server = Server::new([Action::json(value)]);
    let error = server
        .client()
        .config()
        .retrieve_automation("aut_renewals")
        .await
        .unwrap_err();
    assert_eq!(error.metadata().unwrap().status, 200);
    server.only_request();
}

#[tokio::test]
async fn missing_published_automation_retains_status_and_request_id() {
    let server = Server::new([Action::raw(
        404,
        r#"{"error":{"type":"not_found","message":"No published automation"}}"#,
    )
    .header("X-Request-ID", "missing")]);
    let error = server
        .client()
        .config()
        .retrieve_automation("a/b")
        .await
        .unwrap_err();
    let metadata = error.metadata().unwrap();
    assert_eq!(metadata.status, 404);
    assert_eq!(metadata.request_id.as_deref(), Some("missing"));
    assert_eq!(server.only_request().path, "/v1/automations/a%2Fb");
}

#[tokio::test]
async fn published_webhook_can_have_no_invocation_url() {
    let mut value: Value = serde_json::from_str(AUTOMATION).unwrap();
    value["triggers"] = json!([{"type":"WEBHOOK","url":null}]);
    let server = Server::new([Action::json(value)]);
    let response = server
        .client()
        .config()
        .retrieve_automation("aut_renewals")
        .await
        .unwrap();
    assert!(matches!(
        &response.data.triggers[0],
        Published::Known(PublishedTrigger::Webhook { url: None, .. })
    ));
    server.only_request();
}
