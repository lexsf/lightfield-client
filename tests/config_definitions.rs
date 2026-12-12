mod common;

use common::{assert_headers, Action, Server, TEST_SECRET};
use lightfield_client::{config::*, ClientError, Target};
use serde_json::{json, Value};

fn definitions_fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/config/definitions.json")).unwrap()
}

fn rename_field() -> DefinitionChanges {
    let mut changes = DefinitionChanges::default();
    changes.field_definitions.insert(
        "term".into(),
        FieldDefinitionPatch {
            label: Some("Term".into()),
            ..Default::default()
        },
    );
    changes
}

#[test]
fn ungrouped_relationship_can_send_null_or_omit_its_group() {
    let mut relationship = RelationshipDefinitionPatch::default();
    assert_eq!(serde_json::to_value(&relationship).unwrap(), json!({}));
    relationship.group_key = Patch::Clear;
    assert_eq!(
        serde_json::to_value(&relationship).unwrap(),
        json!({"groupKey":null})
    );
}

#[tokio::test]
async fn config_definition_reads_and_writes_use_each_resource_base() {
    let targets = [
        (ConfigTarget::Account, "/v1/accounts", "account", "$account"),
        (ConfigTarget::Contact, "/v1/contacts", "contact", "$contact"),
        (
            ConfigTarget::Opportunity,
            "/v1/opportunities",
            "opportunity",
            "$opportunity",
        ),
        (
            ConfigTarget::Custom {
                slug: "test/renewals".into(),
            },
            "/v1/objects/test%2Frenewals",
            "test/renewals",
            "test/renewals",
        ),
    ];
    for (target, prefix, read_type, write_type) in targets {
        let mut fixture = definitions_fixture();
        fixture["objectType"] = json!(read_type);
        let subset = json!({
            "objectType": write_type,
            "fieldDefinitions": fixture["fieldDefinitions"],
            "relationshipDefinitions": {},
            "relationshipGroupDefinitions": {}
        });
        let server = Server::new([
            Action::json(fixture),
            Action::json(subset).header("X-Request-Id", "write-term"),
        ]);
        let client = server.client();
        let config = client.config();
        let read = config.definitions(&target, true).await.unwrap();
        assert_eq!(read.data.field_definitions["term"].archived, Some(false));
        assert_eq!(read.data.object_type, read_type);
        let write = config
            .update_definitions(&target, &rename_field())
            .await
            .unwrap();
        assert_eq!(write.metadata.request_id.as_deref(), Some("write-term"));
        assert_eq!(write.data.object_type, write_type);
        assert_eq!(write.data.field_definitions["term"].label, "Term");
        assert!(write.data.relationship_definitions.is_empty());
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        let (read, write) = (&requests[0], &requests[1]);
        assert_eq!(read.method, "GET");
        assert_eq!(
            read.path,
            format!("{prefix}/definitions?includeArchived=true")
        );
        assert!(read.body.is_empty());
        assert_eq!(write.method, "POST");
        assert_eq!(write.path, format!("{prefix}/definitions"));
        assert_eq!(
            write.json(),
            json!({"fieldDefinitions":{"term":{"label":"Term"}}})
        );
        assert!(write.headers["content-type"].starts_with("application/json"));
        for request in &requests {
            assert_headers(request);
            assert!(!request.headers.contains_key("idempotency-key"));
        }
    }
}

#[tokio::test]
async fn definition_reads_accept_partial_relationship_directions() {
    let mut fixture = definitions_fixture();
    fixture["objectType"] = json!("account");
    fixture["relationshipDefinitions"]["hierarchy"] = json!({
        "label": "Hierarchy",
        "cardinality": "HAS_MANY",
        "objectType": "account",
        "directions": {"asSource": {"cardinality": "HAS_ONE"}}
    });
    let server = Server::new([Action::json(fixture)]);
    let definitions = server
        .client()
        .config()
        .definitions(&ConfigTarget::Account, false)
        .await
        .unwrap()
        .data;

    assert_eq!(definitions.field_definitions["term"].label, "Term");
    let directions = definitions.relationship_definitions["hierarchy"]
        .directions
        .as_ref()
        .unwrap();
    let source = directions.as_source.as_ref().unwrap();
    assert_eq!(source.cardinality, "HAS_ONE");
    assert_eq!(source.label, None);
    assert!(directions.as_destination.is_none());
}

#[tokio::test]
async fn mismatched_definition_object_types_preserve_response_metadata_without_retry() {
    let response = json!({
        "objectType": "$account",
        "fieldDefinitions": {"term": {"label": "Term", "valueType": "TEXT"}},
        "relationshipDefinitions": {}
    });
    let server = Server::new([
        Action::json(response.clone()).header("X-Request-Id", "wrong-read"),
        Action::raw(201, response.to_string()).header("X-Request-Id", "wrong-write"),
    ]);
    let client = server.client();
    let config = client.config();
    let read_error = config
        .definitions(&ConfigTarget::Contact, false)
        .await
        .unwrap_err();
    assert_eq!(server.only_request().method, "GET");
    let target = ConfigTarget::Custom {
        slug: "account".into(),
    };
    let write_error = config
        .update_definitions(&target, &rename_field())
        .await
        .unwrap_err();
    for (error, status, request_id) in [
        (read_error, 200, "wrong-read"),
        (write_error, 201, "wrong-write"),
    ] {
        let ClientError::Decode { metadata, .. } = *error.source else {
            panic!("expected decode error for {request_id}")
        };
        assert_eq!(metadata.status, status);
        assert_eq!(metadata.request_id.as_deref(), Some(request_id));
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].method, "POST");
}

#[tokio::test]
async fn definition_reads_distinguish_omitted_unset_and_zero_decimal_places() {
    let server = Server::new([Action::json(json!({
        "objectType": "account",
        "fieldDefinitions": {
            "name": {"label": "Name", "valueType": "TEXT", "typeConfiguration": {}},
            "rate": {"label": "Rate", "valueType": "NUMBER", "typeConfiguration": {"decimalPlaces": null}},
            "count": {"label": "Count", "valueType": "NUMBER", "typeConfiguration": {"decimalPlaces": 0}}
        },
        "relationshipDefinitions": {}
    }))]);
    let response = server
        .client()
        .config()
        .definitions(&ConfigTarget::Account, false)
        .await
        .unwrap();
    for (key, expected) in [
        ("name", None),
        ("rate", Some(None)),
        ("count", Some(Some(0))),
    ] {
        let settings = response.data.field_definitions[key]
            .type_configuration
            .as_ref()
            .unwrap();
        assert_eq!(settings.decimal_places, expected, "field {key}");
    }
}

#[tokio::test]
async fn definition_reads_distinguish_omitted_null_and_configured_settings() {
    let server = Server::new([Action::json(json!({
        "objectType": "opportunity",
        "fieldDefinitions": {
            "name": {"label": "Name", "valueType": "TEXT", "typeConfiguration": {}},
            "other": {"label": "Other", "valueType": "SOCIAL_HANDLE",
                "typeConfiguration": {"handleService": null, "unique": null}},
            "linkedin": {"label": "LinkedIn", "valueType": "SOCIAL_HANDLE",
                "typeConfiguration": {"handleService": "LINKEDIN", "unique": false}},
            "$stage": {"label": "Stage", "valueType": "SINGLE_SELECT", "typeConfiguration": {
                "options": [
                    {"id": "new", "label": "New"},
                    {"id": "pending", "label": "Pending", "forecastPercentage": null},
                    {"id": "lost", "label": "Lost", "forecastPercentage": 0}
                ]
            }}
        },
        "relationshipDefinitions": {}
    }))]);
    let fields = server
        .client()
        .config()
        .definitions(&ConfigTarget::Opportunity, false)
        .await
        .unwrap()
        .data
        .field_definitions;
    for (key, handle_service, unique) in [
        ("name", None, None),
        ("other", Some(None), Some(None)),
        (
            "linkedin",
            Some(Some("LINKEDIN".to_owned())),
            Some(Some(false)),
        ),
    ] {
        let settings = fields[key].type_configuration.as_ref().unwrap();
        assert_eq!(settings.handle_service, handle_service, "field {key}");
        assert_eq!(settings.unique, unique, "field {key}");
    }
    let settings = fields["$stage"].type_configuration.as_ref().unwrap();
    let stages = settings.options.as_ref().unwrap();
    assert_eq!(stages[0].forecast_percentage, None);
    assert_eq!(stages[1].forecast_percentage, Some(None));
    assert_eq!(stages[2].forecast_percentage, Some(Some(0.into())));
}

#[tokio::test]
async fn definition_reads_preserve_formula_and_ai_fillable_prompt_states() {
    let server = Server::new([Action::json(json!({
        "objectType": "account",
        "fieldDefinitions": {
            "$name": {"label": "Name", "valueType": "TEXT"},
            "summary": {"id": "field_summary", "label": "Summary", "valueType": "TEXT",
                "formula": null, "aiFillablePrompt": "Summarize the account"},
            "total": {"id": "field_total", "label": "Total", "valueType": "NUMBER",
                "formula": "2 + 3", "aiFillablePrompt": null}
        },
        "relationshipDefinitions": {}
    }))]);
    let fields = server
        .client()
        .config()
        .definitions(&ConfigTarget::Account, false)
        .await
        .unwrap()
        .data
        .field_definitions;
    for (key, formula, prompt) in [
        ("$name", None, None),
        (
            "summary",
            Some(None),
            Some(Some("Summarize the account".into())),
        ),
        ("total", Some(Some("2 + 3".into())), Some(None)),
    ] {
        assert_eq!(fields[key].formula, formula, "field {key}");
        assert_eq!(fields[key].ai_fillable_prompt, prompt, "field {key}");
    }
}

#[tokio::test]
async fn mixed_definitions_share_one_request_and_readback_is_explicit() {
    let subset = definitions_fixture();
    let mut full = subset.clone();
    full["fieldDefinitions"]["legacy-field"] = json!({"label":"Legacy","valueType":"FUTURE_FIELD","archived":true,"archivedAt":"2026-01-02T10:00:00Z"});
    full["validationRules"]["qualified"] = json!({
        "name":"Qualified","when":"term != null","require":[{"id":"req_1","expression":"amount > 0"}]
    });
    let server = Server::new([Action::json(subset), Action::json(full)]);
    let target = ConfigTarget::Custom {
        slug: "renewals".into(),
    };
    let mut changes = rename_field();
    changes
        .field_definitions
        .get_mut("term")
        .unwrap()
        .value_type = Some(DefinitionValueType::Text);
    changes.relationship_definitions.insert(
        "champion".into(),
        RelationshipDefinitionPatch {
            label: Some("Champion".into()),
            object_type: Some("contact".into()),
            cardinality: Some(Cardinality::HasOne),
            inverse: Some(InverseRelationshipPatch {
                cardinality: Some(Cardinality::HasMany),
                label: Some("Championed renewals".into()),
            }),
            group_key: Patch::Set("team".into()),
            ..Default::default()
        },
    );
    changes.relationship_group_definitions.insert(
        "team".into(),
        RelationshipGroupPatch {
            label: Some("Team".into()),
            object_type: Some("contact".into()),
            inverse: Some(InverseGroupPatch {
                label: Some("Renewals".into()),
            }),
            ..Default::default()
        },
    );
    changes.validation_rules.insert("retired".into(), None);
    let client = server.client();
    let config = client.config();
    let reply = config.update_definitions(&target, &changes).await.unwrap();
    assert_eq!(
        reply.data.relationship_group_definitions.unwrap()["team"]
            .inverse
            .label,
        "Renewals"
    );
    assert_eq!(
        reply.data.relationship_definitions["champion"]
            .group_key
            .as_deref(),
        Some("team")
    );
    assert_eq!(reply.data.validation_rules.unwrap().len(), 0);
    assert!(!reply.data.field_definitions.contains_key("legacy-field"));
    assert_eq!(
        server.only_request().json(),
        json!({
            "fieldDefinitions":{"term":{"label":"Term","valueType":"TEXT"}},
            "relationshipDefinitions":{"champion":{"label":"Champion","objectType":"contact","cardinality":"HAS_ONE",
                "inverse":{"label":"Championed renewals","cardinality":"HAS_MANY"},"groupKey":"team"}},
            "relationshipGroupDefinitions":{"team":{"label":"Team","objectType":"contact","inverse":{"label":"Renewals"}}},
            "validationRules":{"retired":null}
        })
    );
    let full = config.definitions(&target, true).await.unwrap().data;
    assert_eq!(
        full.field_definitions["legacy-field"].value_type,
        "FUTURE_FIELD"
    );
    assert_eq!(
        full.field_definitions["legacy-field"]
            .archived_at
            .as_deref(),
        Some("2026-01-02T10:00:00Z")
    );
    assert_eq!(
        full.validation_rules.unwrap()["qualified"].require[0].id,
        "req_1"
    );
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn ordered_select_options_nullable_values_and_complete_rules_roundtrip_on_wire() {
    let changes = DefinitionChanges {
        field_definitions: [(
            "priority".into(),
            FieldDefinitionPatch {
                required: Some(false),
                ai_fillable: Some(AiFillable::Suggest),
                description: Patch::Clear,
                ai_fillable_prompt: Patch::Set("Suggest a priority".into()),
                type_configuration: Some(FieldTypeConfigurationPatch {
                    options: Some(vec![
                        SelectOptionWrite {
                            id: "opt_z".into(),
                            label: "Last year".into(),
                            color: None,
                            description: Patch::Clear,
                        },
                        SelectOptionWrite {
                            id: "opt_a".into(),
                            label: "This year".into(),
                            color: Some(OptionColor::Green),
                            description: Patch::Omit,
                        },
                    ]),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )]
        .into(),
        validation_rules: [(
            "priority-rule".into(),
            Some(ValidationRuleWrite {
                name: "Priority".into(),
                when: "priority != null".into(),
                require: vec![RuleRequirementWrite {
                    expression: "term != null".into(),
                    id: None,
                }],
            }),
        )]
        .into(),
        ..Default::default()
    };
    let server = Server::new([Action::json(json!({
        "objectType": "account",
        "fieldDefinitions": {
            "priority": {"label": "Priority", "valueType": "SINGLE_SELECT", "required": false,
                "description": null, "aiFillable": "SUGGEST", "aiFillablePrompt": "Suggest a priority",
                "typeConfiguration": {"options": [
                    {"id": "opt_z", "label": "Last year", "description": null},
                    {"id": "opt_a", "label": "This year", "color": "GREEN"}
                ]}}
        },
        "relationshipDefinitions": {},
        "validationRules": {"priority-rule": {"name": "Priority", "when": "priority != null",
            "require": [{"id": "req_priority", "expression": "term != null"}]}}
    }))]);
    server
        .client()
        .config()
        .update_definitions(&ConfigTarget::Account, &changes)
        .await
        .unwrap();
    let sent = server.only_request().json();
    assert_eq!(
        sent,
        json!({
            "fieldDefinitions":{"priority":{"required":false,"description":null,"aiFillable":"SUGGEST",
                "aiFillablePrompt":"Suggest a priority","typeConfiguration":{"options":[
                    {"id":"opt_z","label":"Last year","description":null},{"id":"opt_a","label":"This year","color":"GREEN"}]}}},
            "validationRules":{"priority-rule":{"name":"Priority","when":"priority != null","require":[{"expression":"term != null"}]}}
        })
    );
}

#[tokio::test]
async fn legacy_reads_and_config_reads_decode_the_older_schema() {
    let legacy: Value = serde_json::from_str(include_str!("fixtures/definitions.json")).unwrap();
    let server = Server::new([Action::json(legacy.clone()), Action::json(legacy)]);
    let client = server.client();
    let old = client.definitions(&Target::Contact).await.unwrap().data;
    let config = client
        .config()
        .definitions(&ConfigTarget::Contact, false)
        .await
        .unwrap()
        .data;
    assert_eq!(old.object_type, config.object_type);
    assert_eq!(
        old.field_definitions["future_field"].value_type,
        config.field_definitions["future_field"].value_type
    );
    assert!(config.field_definitions["$name"].archived.is_none());
    assert!(config.validation_rules.is_none());
    assert!(config.relationship_group_definitions.is_none());
    assert_eq!(config.extra["futureMetadata"], json!({"enabled":true}));
    assert_eq!(
        config.field_definitions["future_field"]
            .type_configuration
            .as_ref()
            .unwrap()
            .extra["vendorExtension"],
        true
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests
        .iter()
        .all(|r| r.path == "/v1/contacts/definitions"));
}

#[tokio::test]
async fn definition_reads_ignore_write_only_error_details() {
    let response = json!({"error": {
        "type": "forbidden", "code": "insufficient_scope",
        "issues": [{"code": "denied", "path": "fieldDefinitions.term", "message": "Denied"}],
        "applied": ["fieldDefinitions.term"]
    }});
    let server = Server::new([Action::raw(403, response.to_string())]);
    let error = server
        .client()
        .config()
        .definitions(&ConfigTarget::Account, false)
        .await
        .unwrap_err();
    assert!(error.issues.is_none());
    assert!(error.applied.is_none());
    assert_eq!(error.metadata().unwrap().status, 403);
    assert_eq!(server.only_request().method, "GET");
}

#[tokio::test]
async fn partial_definition_conflict_preserves_applied_paths_without_replay() {
    let detail = json!({"error":{
        "type":"conflict","code":"definitions_conflict","message":"partial write",
        "issues":[{"code":"invalid_value","path":"fieldDefinitions.term","message":"Invalid value"}],
        "applied":["relationshipGroupDefinitions.team"]
    }});
    let server =
        Server::new([Action::raw(409, detail.to_string()).header("X-Request-ID", "partial-1")]);
    let err = server
        .client()
        .config()
        .update_definitions(&ConfigTarget::Opportunity, &rename_field())
        .await
        .unwrap_err();
    assert_eq!(
        err.metadata().unwrap().request_id.as_deref(),
        Some("partial-1")
    );
    assert_eq!(
        err.applied.as_deref().unwrap(),
        ["relationshipGroupDefinitions.team"]
    );
    let issue = &err.issues.as_ref().unwrap()[0];
    assert_eq!(
        (&*issue.code, &*issue.path, &*issue.message),
        ("invalid_value", "fieldDefinitions.term", "Invalid value")
    );
    let ClientError::Api { error, metadata } = &*err.source else {
        panic!("expected API conflict")
    };
    assert_eq!(metadata.status, 409);
    assert_eq!(error.code.as_deref(), Some("definitions_conflict"));
    assert_eq!(server.only_request().method, "POST");
}

#[tokio::test]
async fn rejected_definitions_distinguish_missing_empty_and_invalid_evidence() {
    for (applied, expected) in [
        (None, None),
        (Some(json!([])), Some(vec![])),
        (Some(json!(false)), None),
    ] {
        let mut error = json!({"type":"conflict","message":"collision"});
        if let Some(applied) = applied {
            error["applied"] = applied;
        }
        let server = Server::new([Action::raw(409, json!({"error":error}).to_string())]);
        let err = server
            .client()
            .config()
            .update_definitions(&ConfigTarget::Contact, &rename_field())
            .await
            .unwrap_err();
        assert_eq!(err.applied, expected);
        assert_eq!(err.metadata().unwrap().status, 409);
        assert_eq!(server.only_request().method, "POST");
    }
}

#[tokio::test]
async fn validation_issues_and_rate_limit_hints_remain_available() {
    let rejected = json!({"error":{"type":"unprocessable_content","message":"Cannot save",
        "issues":[{"code":"invalid_key","path":"fieldDefinitions.one","message":TEST_SECRET},
            {"code":"invalid_value","path":"fieldDefinitions.two","message":"Invalid value"}],"applied":[]}});
    let server = Server::new([Action::raw(422, rejected.to_string())]);
    let err = server
        .client()
        .config()
        .update_definitions(&ConfigTarget::Account, &rename_field())
        .await
        .unwrap_err();
    assert_eq!(err.metadata().unwrap().status, 422);
    let issues = err.issues.as_ref().unwrap();
    assert_eq!(issues.len(), 2);
    assert!(!issues[0].message.contains(TEST_SECRET));
    assert!(!format!("{err:?}").contains(TEST_SECRET));
    assert_eq!(issues[1].path, "fieldDefinitions.two");
    assert_eq!(err.applied.as_deref(), Some([].as_slice()));
    server.only_request();

    let rate_limited = json!({"error":{"type":"rate_limit","message":"Definitions in use"}});
    let server =
        Server::new([Action::raw(429, rate_limited.to_string()).header("Retry-After", "7")]);
    let err = server
        .client()
        .config()
        .update_definitions(&ConfigTarget::Account, &rename_field())
        .await
        .unwrap_err();
    assert_eq!(err.metadata().unwrap().status, 429);
    assert_eq!(err.metadata().unwrap().retry_after.as_deref(), Some("7"));
    assert!(err.applied.is_none());
    server.only_request();
}
