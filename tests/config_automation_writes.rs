mod common;

use common::{assert_headers, Action, Server, TEST_SECRET};
use lightfield_client::config::*;
use lightfield_client::ClientError;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const PUBLISHED: &str = include_str!("fixtures/config/automation.json");
const ID: &str = "aut_renewals";

fn automation(status: &str) -> Action {
    let mut detail: Value = serde_json::from_str(PUBLISHED).unwrap();
    detail["status"] = json!(status);
    Action::json(detail)
}

fn sleep() -> AutomationStep {
    AutomationStep::Sleep {
        name: "Wait".into(),
        duration: SleepDuration::Number(1.into()),
        unit: SleepUnit::Second,
    }
}

fn manual() -> CreateAutomation {
    CreateAutomation::new("Renewals", vec![sleep()], vec![AutomationTrigger::Manual])
}

#[tokio::test]
async fn creates_live_manual_automation_with_only_requested_permissions() {
    let server = Server::new([automation("ACTIVE")]);
    let response = server
        .client()
        .config()
        .create_automation(&manual())
        .await
        .unwrap();
    assert_eq!(response.data.id, ID);
    assert_eq!(response.data.status, "ACTIVE");
    let req = server.only_request();
    assert_headers(&req);
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/v1/automations");
    assert_eq!(
        req.json(),
        json!({"name":"Renewals","steps":[{"type":"SLEEP","name":"Wait","duration":1,"unit":"SECOND"}],"triggers":[{"type":"MANUAL"}]})
    );
}

#[tokio::test]
async fn rename_keeps_arrays_and_pause_state() {
    let server = Server::new([automation("PAUSED")]);
    let patch = AutomationPatch {
        name: Some("Annual review".into()),
        ..Default::default()
    };
    let response = server
        .client()
        .config()
        .update_automation(ID, &patch)
        .await
        .unwrap();
    assert_eq!(response.data.status, "PAUSED");
    let req = server.only_request();
    assert_headers(&req);
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/v1/automations/aut_renewals");
    assert_eq!(req.json(), json!({"name":"Annual review"}));
}

#[tokio::test]
async fn replacement_writes_all_typed_variants_in_order_without_read_only_data() {
    let server = Server::new([automation("ACTIVE")]);
    let api = ApiPermission {
        scopes: vec!["accounts:read".into()],
        reason: Some("Review renewals".into()),
    };
    let network = NetworkPermission {
        domain: "example.test".into(),
        method: Some(NetworkMethod::Get),
        headers: Some(PermissionHeaders(BTreeMap::from([(
            "Authorization".into(),
            "private-header".into(),
        )]))),
        reason: None,
    };
    let agent = AutomationStep::Agent {
        name: "Review".into(),
        prompt: "Review renewals".into(),
        permissions: Some(vec![
            AgentPermission::Tool(ToolPermission {
                name: "web_search".into(),
                reason: None,
            }),
            AgentPermission::Mcp(McpPermission {
                connector: "crm".into(),
                tools: vec!["read".into()],
                reason: None,
            }),
            AgentPermission::Api(api.clone()),
            AgentPermission::Network(network.clone()),
        ]),
    };
    let code = AutomationStep::Code {
        name: "Check".into(),
        command: "echo test".into(),
        description: None,
        permissions: Some(vec![
            CodePermission::Api(api),
            CodePermission::Network(network),
        ]),
    };
    let patch = AutomationPatch {
        steps: Some(vec![agent, code, sleep()]),
        triggers: Some(vec![
            AutomationTrigger::Manual,
            AutomationTrigger::Webhook {
                example_result: Some(WebhookExample {
                    json: WebhookJson::Array(vec![json!({"record":"example"})]),
                    parsed: vec![WebhookExampleField {
                        path: vec!["0".into(), "record".into()],
                        label: None,
                        value: Some(json!("example")),
                    }],
                }),
            },
            AutomationTrigger::Scheduled {
                schedule: AutomationSchedule {
                    cron: "0 9 * * 1".into(),
                    timezone: "UTC".into(),
                },
            },
            AutomationTrigger::RecordCreated {
                object_type: "$opportunity".into(),
            },
            AutomationTrigger::RecordUpdated {
                object_type: "renewals".into(),
                watched_fields: Some(vec!["$name".into()]),
                watched_relationships: Some(vec![WatchedRelationship {
                    key: "team".into(),
                    direction: Some(WatchDirection::Source),
                }]),
            },
            AutomationTrigger::SequenceReply,
        ]),
        run_as: Some(AutomationRunAs::Member {
            member_id: "mem_1".into(),
        }),
        model: Some(AutomationModel::AutoHigh),
        ..Default::default()
    };
    assert!(!format!("{patch:?}").contains("private-header"));
    server
        .client()
        .config()
        .update_automation(ID, &patch)
        .await
        .unwrap();
    let sent = server.only_request().json();
    assert_eq!(
        sent["steps"][0],
        json!({"name":"Review","type":"AGENT","prompt":"Review renewals","permissions":[
            {"name":"web_search","type":"TOOL"},{"connector":"crm","tools":["read"],"type":"MCP"},{"type":"API","scopes":["accounts:read"],"reason":"Review renewals"},
            {"type":"NETWORK","domain":"example.test","method":"GET","headers":{"Authorization":"private-header"}}
        ]})
    );
    assert_eq!(sent["steps"][1]["type"], "CODE");
    assert_eq!(
        sent["steps"][1]["permissions"],
        json!([
            sent["steps"][0]["permissions"][2],
            sent["steps"][0]["permissions"][3]
        ])
    );
    assert_eq!(sent["steps"][2]["type"], "SLEEP");
    assert!(sent["steps"]
        .as_array()
        .unwrap()
        .iter()
        .all(|step| step.get("id").is_none()));
    assert_eq!(
        sent["triggers"],
        json!([
            {"type":"MANUAL"},{"type":"WEBHOOK","exampleResult":{"json":[{"record":"example"}],"parsed":[{"path":["0","record"],"value":"example"}]}},
            {"type":"SCHEDULED","schedule":{"cron":"0 9 * * 1","timezone":"UTC"}},
            {"type":"RECORD_CREATED","objectType":"$opportunity"},
            {"type":"RECORD_UPDATED","objectType":"renewals","watchedFields":["$name"],"watchedRelationships":[{"key":"team","direction":"SOURCE"}]},
            {"type":"SEQUENCE_REPLY"}
        ])
    );
    assert_eq!(sent["runAs"], json!({"type":"MEMBER","memberId":"mem_1"}));
    assert_eq!(sent["model"], "auto_high");
    assert_eq!(
        serde_json::to_value(AutomationRunAs::Workspace).unwrap(),
        json!({"type":"WORKSPACE"})
    );
}

#[tokio::test]
async fn rejects_incomplete_create_before_dispatch() {
    let server = Server::new([]);
    for request in [
        CreateAutomation::new("", vec![sleep()], vec![AutomationTrigger::Manual]),
        CreateAutomation::new("Renewals", vec![], vec![AutomationTrigger::Manual]),
        CreateAutomation::new("Renewals", vec![sleep()], vec![]),
    ] {
        assert!(matches!(
            *server
                .client()
                .config()
                .create_automation(&request)
                .await
                .unwrap_err()
                .source,
            ClientError::InvalidRequest { .. }
        ));
    }
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn pauses_and_resumes_return_current_state() {
    let server = Server::new([
        automation("PAUSED"),
        automation("PAUSED"),
        automation("ACTIVE"),
        automation("ACTIVE"),
    ]);
    let client = server.client();
    let config = client.config();
    for _ in 0..2 {
        assert_eq!(
            config.pause_automation(ID).await.unwrap().data.status,
            "PAUSED"
        );
    }
    for _ in 0..2 {
        assert_eq!(
            config.resume_automation(ID).await.unwrap().data.status,
            "ACTIVE"
        );
    }
    let seen = server.requests();
    assert_eq!(seen.len(), 4);
    for (req, suffix) in seen.iter().zip(["pause", "pause", "resume", "resume"]) {
        assert_headers(req);
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, format!("/v1/automations/{ID}/{suffix}"));
        assert_eq!(req.json(), json!({}));
    }
}

#[tokio::test]
async fn pause_and_resume_reject_unexpected_status_with_response_metadata() {
    for (action, returned_status) in [("pause", "ACTIVE"), ("resume", "PAUSED")] {
        let server = Server::new([automation(returned_status).header("X-Request-Id", action)]);
        let client = server.client();
        let config = client.config();
        let result = match action {
            "pause" => config.pause_automation(ID).await,
            "resume" => config.resume_automation(ID).await,
            _ => unreachable!(),
        };
        let err = result.unwrap_err();
        let ClientError::Decode { metadata, .. } = &*err.source else {
            panic!("expected a decode error for {action}");
        };
        assert_eq!(metadata.status, 200);
        assert_eq!(metadata.request_id.as_deref(), Some(action));
        let request = server.only_request();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, format!("/v1/automations/{ID}/{action}"));
    }
}

#[tokio::test]
async fn delete_retains_confirmed_receipt_and_repeat_can_return_404() {
    let server = Server::new([
        Action::json(json!({"id":ID,"objectType":"automation","deleted":true})),
        Action::raw(404, r#"{"error":{"type":"not_found","message":"deleted"}}"#),
    ]);
    let client = server.client();
    let config = client.config();
    let receipt = config.delete_automation(ID).await.unwrap();
    assert!(receipt.data.deleted);
    assert_eq!(receipt.data.id, ID);
    assert_eq!(
        config
            .delete_automation(ID)
            .await
            .unwrap_err()
            .metadata()
            .unwrap()
            .status,
        404
    );
    let seen = server.requests();
    assert_eq!(seen.len(), 2);
    for req in seen {
        assert_headers(&req);
        assert_eq!(req.method, "DELETE");
        assert_eq!(req.path, "/v1/automations/aut_renewals");
        assert!(req.body.is_empty());
    }
}

#[tokio::test]
async fn failed_edit_never_replays_or_discloses_echoed_secrets() {
    for (status, code) in [
        (400, "invalid_configuration"),
        (403, "forbidden"),
        (409, "crm.pipeline.stage_removal_unconfirmed"),
        (422, "unprocessable_content"),
    ] {
        let webhook = "https://hooks.example.test/private-hook";
        let response = json!({"error":{
            "type":"service_error", "code":code, "param":webhook,
            "message":format!(r#"Rejected {TEST_SECRET}, permission header private-header, webhook {webhook}, "Sensitive" (opt_private)"#),
            "issues":[{
                "code":"invalid_value",
                "path":"steps[0].permissions[0].headers.Authorization",
                "message":"Rejected permission header private-header"
            }],
            "applied":[webhook]
        }});
        let server = Server::new([
            Action::raw(status, response.to_string()).header("X-Request-ID", "refused")
        ]);
        let error = server
            .client()
            .config()
            .update_automation(ID, &AutomationPatch::default())
            .await
            .unwrap_err();
        let report: &dyn std::error::Error = &error;
        let source = report
            .source()
            .and_then(|cause| cause.downcast_ref::<ClientError>())
            .expect("the error chain should expose the underlying client error");
        assert!(std::ptr::eq(source, error.source.as_ref()));
        let rendered = format!("{error:?} {error} {source:?} {source}");
        for secret in [TEST_SECRET, "private-header", "private-hook"] {
            assert!(!rendered.contains(secret));
        }
        assert!(error.issues.is_none());
        assert!(error.applied.is_none());
        assert!(error.stage_removal_id_hints.is_empty());
        assert_eq!(error.metadata().unwrap().status, status);
        assert_eq!(
            error.metadata().unwrap().request_id.as_deref(),
            Some("refused")
        );
        let ClientError::Api { error: api, .. } = source else {
            panic!("expected a structured service error");
        };
        assert_eq!(api.kind, "service_error");
        assert_eq!(api.code.as_deref(), Some(code));
        assert_eq!(api.param, None);
        assert_eq!(api.message, "The service returned a configuration error.");
        server.only_request();
    }
}

#[tokio::test]
async fn delete_rejects_malformed_success_receipts_with_metadata() {
    for receipt in [
        json!({"id":"other","objectType":"automation","deleted":true}),
        json!({"id":ID,"objectType":"automation","deleted":false}),
    ] {
        let server = Server::new([Action::json(receipt)]);
        let error = server
            .client()
            .config()
            .delete_automation(ID)
            .await
            .unwrap_err();
        assert!(matches!(*error.source, ClientError::Decode { .. }));
        assert_eq!(error.metadata().unwrap().status, 200);
        server.only_request();
    }
}

#[tokio::test]
async fn patch_distinguishes_omitted_arrays_empty_steps_and_null_description() {
    let server = Server::new([automation("PAUSED")]);
    let config = server.client();
    let patch = AutomationPatch {
        description: Patch::Clear,
        steps: Some(vec![]),
        ..Default::default()
    };
    config.config().update_automation(ID, &patch).await.unwrap();
    assert_eq!(
        server.only_request().json(),
        json!({"description":null,"steps":[]})
    );
    let empty_triggers = AutomationPatch {
        triggers: Some(vec![]),
        ..Default::default()
    };
    let error = config
        .config()
        .update_automation(ID, &empty_triggers)
        .await
        .unwrap_err();
    assert!(matches!(*error.source, ClientError::InvalidRequest { .. }));
    server.only_request();
}
