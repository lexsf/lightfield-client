mod common;

use common::{assert_headers, Action, Server};
use lightfield_client::config::*;
use serde_json::{json, Value};

fn renewal_schema() -> DefinitionChanges {
    let mut changes = DefinitionChanges::default();
    changes.field_definitions.insert(
        "term".into(),
        FieldDefinitionPatch {
            label: Some("Term".into()),
            value_type: Some(DefinitionValueType::Text),
            ..Default::default()
        },
    );
    changes.relationship_group_definitions.insert(
        "team".into(),
        RelationshipGroupPatch {
            label: Some("Team".into()),
            object_type: Some("contact".into()),
            ..Default::default()
        },
    );
    changes.relationship_definitions.insert(
        "champion".into(),
        RelationshipDefinitionPatch {
            label: Some("Champion".into()),
            object_type: Some("contact".into()),
            group_key: Patch::Set("team".into()),
            cardinality: Some(Cardinality::HasOne),
            inverse: Some(InverseRelationshipPatch {
                cardinality: Some(Cardinality::HasMany),
                label: Some("Championed renewals".into()),
            }),
            ..Default::default()
        },
    );
    changes
}

#[tokio::test]
async fn provision_renewals_and_preview_without_applying() {
    let written: Value =
        serde_json::from_str(include_str!("fixtures/config/definitions.json")).unwrap();
    let mut full = written.clone();
    let pipeline_schema: Value =
        serde_json::from_str(include_str!("fixtures/config/pipeline_definitions.json")).unwrap();
    for key in ["$pipeline", "$stage"] {
        full["fieldDefinitions"][key] = pipeline_schema["fieldDefinitions"][key].clone();
    }
    let server = Server::new([
        Action::raw(200, include_str!("fixtures/config/custom_type.json")),
        Action::json(written),
        Action::raw(200, include_str!("fixtures/config/pipeline.json")),
        Action::json(full),
        Action::json(json!({"affectedRecordCount":3})),
        Action::raw(200, include_str!("fixtures/config/manual_automation.json")),
    ]);
    let client = server.client();
    let config = client.config();
    let settings = config
        .create_custom_type(&CreateCustomType::new("renewals", "Renewal"))
        .await
        .unwrap()
        .data;
    let target = ConfigTarget::Custom {
        slug: settings.slug,
    };
    let written = config
        .update_definitions(&target, &renewal_schema())
        .await
        .unwrap()
        .data;
    let champion = &written.relationship_definitions["champion"];
    assert_eq!(champion.group_key.as_deref(), Some("team"));
    assert_eq!(champion.object_type, "contact");

    let pending = NewStage {
        id: Some("opt_pending".into()),
        label: "Pending".into(),
        icon: StageIcon::Backlog,
        category: StageCategory::Active,
        color: OptionColor::Blue,
        description: Patch::Omit,
        forecast_percentage: Patch::Set("12.5".parse().unwrap()),
    };
    let signed = NewStage {
        id: Some("opt_signed".into()),
        label: "Signed".into(),
        icon: StageIcon::ClosedWon,
        category: StageCategory::Completed,
        color: OptionColor::Green,
        description: Patch::Omit,
        forecast_percentage: Patch::Set(100.into()),
    };
    let pipeline = config
        .create_pipeline(
            &target,
            &CreatePipeline {
                slug: Some("renewal-flow".into()),
                forecast_enabled: Some(true),
                stages: Some(vec![pending, signed]),
                ..CreatePipeline::new("Renewals")
            },
        )
        .await
        .unwrap()
        .data;

    let definitions = config.definitions(&target, false).await.unwrap().data;
    assert_eq!(definitions.field_definitions["term"].label, "Term");
    let discovered = definitions
        .pipelines()
        .unwrap()
        .into_iter()
        .find(|p| p.option.id == pipeline.id)
        .unwrap();
    assert_eq!(discovered.stages.len(), 2);
    let keep = discovered
        .stages
        .into_iter()
        .filter(|s| s.id != "opt_pending")
        .map(|s| StagePatch::retain(&s.id))
        .collect();
    let preview = config
        .update_pipeline(
            &target,
            &pipeline.slug,
            &PipelinePatch {
                stages: Some(keep),
                ..Default::default()
            },
            UpdatePipelineOptions {
                mode: ApplyMode::Preview,
                force: true,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        preview.data,
        PipelineUpdateResult::Preview(PipelineImpact {
            affected_record_count: 3
        })
    ));
    assert_eq!(server.requests().len(), 5);

    let automation = CreateAutomation::new(
        "Renewals",
        vec![AutomationStep::Sleep {
            name: "Wait".into(),
            duration: SleepDuration::Number(1.into()),
            unit: SleepUnit::Second,
        }],
        vec![AutomationTrigger::Manual],
    );
    let published = config.create_automation(&automation).await.unwrap().data;
    assert_eq!(published.id, "aut_renewals");
    assert_eq!(published.status, "ACTIVE");
    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|r| (r.method.as_str(), r.path.as_str()))
            .collect::<Vec<_>>(),
        [
            ("POST", "/v1/objects"),
            ("POST", "/v1/objects/renewals/definitions"),
            ("POST", "/v1/objects/renewals/pipelines"),
            ("GET", "/v1/objects/renewals/definitions"),
            (
                "POST",
                "/v1/objects/renewals/pipelines/renewal-flow?dryRun=true&force=true"
            ),
            ("POST", "/v1/automations"),
        ]
    );
    for r in &requests {
        assert_headers(r);
    }
    let schema = requests[1].json();
    let champion = &schema["relationshipDefinitions"]["champion"];
    assert_eq!(champion["groupKey"], "team");
    assert_eq!(champion["objectType"], "contact");
    assert_eq!(
        schema["relationshipGroupDefinitions"]["team"]["objectType"],
        "contact"
    );
    assert_eq!(requests[4].json(), json!({"stages":[{"id":"opt_signed"}]}));
    assert_eq!(requests[5].json()["triggers"], json!([{"type":"MANUAL"}]));
}

#[tokio::test]
async fn reconcile_a_partial_write_with_an_explicit_read() {
    let mut observed: Value =
        serde_json::from_str(include_str!("fixtures/config/definitions.json")).unwrap();
    observed["fieldDefinitions"] = json!({});
    observed["relationshipDefinitions"] = json!({});
    let server = Server::new([
        Action::raw(409, json!({"error":{"type":"conflict","message":"partial write",
            "issues":[{"code":"invalid_value","path":"fieldDefinitions.term","message":"Invalid setting"}],
            "applied":["relationshipGroupDefinitions.team"]}}).to_string()).header("X-Request-ID","schema-conflict"),
        Action::json(observed),
    ]);
    let client = server.client();
    let config = client.config();
    let target = ConfigTarget::Custom {
        slug: "renewals".into(),
    };
    let err = config
        .update_definitions(&target, &renewal_schema())
        .await
        .unwrap_err();
    assert_eq!(
        err.metadata().unwrap().request_id.as_deref(),
        Some("schema-conflict")
    );
    assert_eq!(
        err.applied.as_deref().unwrap(),
        ["relationshipGroupDefinitions.team"]
    );
    assert_eq!(err.issues.unwrap()[0].path, "fieldDefinitions.term");
    assert_eq!(server.only_request().method, "POST");
    let current = config.definitions(&target, false).await.unwrap().data;
    assert!(!current.field_definitions.contains_key("term"));
    assert!(!current.relationship_definitions.contains_key("champion"));
    assert_eq!(
        current.relationship_group_definitions.unwrap()["team"].object_type,
        "contact"
    );
    let captured = server.requests();
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[1].method, "GET");
    assert_eq!(captured[1].path, captured[0].path);
}
