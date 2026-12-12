mod common;

use common::{assert_headers, Action, Server};
use lightfield_client::config::*;
use lightfield_client::ClientError;
use serde_json::{json, Value};

const PIPELINE: &str = include_str!("fixtures/config/pipeline.json");
const DEFINITIONS: &str = include_str!("fixtures/config/pipeline_definitions.json");

#[tokio::test]
async fn all_four_targets_use_their_create_update_and_delete_routes() {
    let mut updated_pipeline: Value = serde_json::from_str(PIPELINE).unwrap();
    updated_pipeline["id"] = json!("pd_default");
    updated_pipeline["slug"] = json!("$default-pipeline");
    updated_pipeline["name"] = json!("New name");
    for (target, base) in [
        (ConfigTarget::Account, "/v1/accounts"),
        (ConfigTarget::Contact, "/v1/contacts"),
        (ConfigTarget::Opportunity, "/v1/opportunities"),
        (
            ConfigTarget::Custom {
                slug: "renewal/orders".into(),
            },
            "/v1/objects/renewal%2Forders",
        ),
    ] {
        let server = Server::new([
            Action::raw(200, PIPELINE),
            Action::json(updated_pipeline.clone()),
            Action::json(json!({"affectedRecordCount": 5})),
        ]);
        let client = server.client();
        let config = client.config();
        let created = config
            .create_pipeline(&target, &CreatePipeline::new("Renewals"))
            .await
            .unwrap();
        assert_eq!(created.data.id, "pd_renewals");
        assert_eq!(created.data.slug, "renewal-flow");
        let patch = PipelinePatch {
            name: Some("New name".into()),
            ..Default::default()
        };
        let options = UpdatePipelineOptions {
            mode: ApplyMode::Apply,
            force: false,
        };
        let result = config
            .update_pipeline(&target, "$default-pipeline", &patch, options)
            .await
            .unwrap();
        let PipelineUpdateResult::Applied(pipeline) = result.data else {
            panic!("expected applied pipeline")
        };
        assert_eq!(pipeline.slug, "$default-pipeline");
        assert_eq!(pipeline.stages[0].id, "opt_pending");
        let deleted = config
            .delete_pipeline(&target, "some/id", ApplyMode::Apply)
            .await
            .unwrap();
        assert_eq!(deleted.data.affected_record_count, 5);

        let requests = server.requests();
        assert_eq!(requests.len(), 3);
        for request in &requests {
            assert_headers(request);
            assert!(!request.headers.contains_key("idempotency-key"));
        }
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, format!("{base}/pipelines"));
        assert_eq!(requests[0].json(), json!({"name":"Renewals"}));
        assert_eq!(requests[1].method, "POST");
        assert_eq!(
            requests[1].path,
            format!("{base}/pipelines/$default-pipeline")
        );
        assert_eq!(requests[1].json(), json!({"name":"New name"}));
        assert_eq!(requests[2].method, "DELETE");
        assert_eq!(requests[2].path, format!("{base}/pipelines/some%2Fid"));
        assert!(requests[2].body.is_empty());
    }
}

#[tokio::test]
async fn create_serializes_ordered_stages_with_stable_and_generated_ids() {
    let server = Server::new([Action::raw(200, PIPELINE)]);
    let stages = vec![
        NewStage {
            id: Some("opt_pending".into()),
            label: "Pending".into(),
            color: OptionColor::Blue,
            icon: StageIcon::Backlog,
            category: StageCategory::Active,
            description: Patch::Set("In discussion".into()),
            forecast_percentage: Patch::Set("12.5".parse().unwrap()),
        },
        NewStage {
            id: None,
            label: "Signed".into(),
            color: OptionColor::Green,
            icon: StageIcon::ClosedWon,
            category: StageCategory::Completed,
            description: Patch::Omit,
            forecast_percentage: Patch::Set(100.into()),
        },
    ];
    let payload = CreatePipeline {
        stages: Some(stages),
        slug: Some("renewal-flow".into()),
        forecast_enabled: Some(true),
        description: Patch::Clear,
        ..CreatePipeline::new("Renewals")
    };
    let response = server
        .client()
        .config()
        .create_pipeline(&ConfigTarget::Account, &payload)
        .await
        .unwrap();
    assert_eq!(response.data.stages[1].id, "opt_signed");
    assert_eq!(
        server.only_request().json(),
        json!({
            "name":"Renewals", "slug":"renewal-flow", "description":null, "forecastEnabled":true,
            "stages":[{"id":"opt_pending","label":"Pending","color":"BLUE","icon":"BACKLOG","category":"ACTIVE","description":"In discussion","forecastPercentage":12.5},
                      {"label":"Signed","color":"GREEN","icon":"CLOSED_WON","category":"COMPLETED","forecastPercentage":100}]
        })
    );
}

#[tokio::test]
async fn create_rejects_a_receipt_with_a_different_explicit_slug() {
    let server =
        Server::new([Action::raw(201, PIPELINE).header("X-Request-Id", "wrong-pipeline-slug")]);
    let payload = CreatePipeline {
        slug: Some("expected-slug".into()),
        ..CreatePipeline::new("Renewals")
    };
    let err = server
        .client()
        .config()
        .create_pipeline(&ConfigTarget::Account, &payload)
        .await
        .unwrap_err();
    let ClientError::Decode { metadata, .. } = &*err.source else {
        panic!("expected a decode error for the mismatched pipeline slug");
    };
    assert_eq!(metadata.status, 201);
    assert_eq!(metadata.request_id.as_deref(), Some("wrong-pipeline-slug"));
    let request = server.only_request();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/v1/accounts/pipelines");
    assert_eq!(request.json()["slug"], "expected-slug");
}

#[tokio::test]
async fn stage_removal_preview_sends_one_request_and_leaves_apply_to_the_caller() {
    let updated_pipeline = json!({
        "id":"pd_renewals", "name":"Renewals", "slug":"renewal-flow", "description":null,
        "forecastEnabled":true, "stages":[
            {"id":"opt_signed","label":"Signed"},
            {"id":"opt_pending","label":"Pending","description":null,"forecastPercentage":null}
        ]
    });
    let server = Server::new([
        Action::json(json!({"affectedRecordCount":3})).header("X-Request-ID", "preview"),
        Action::json(updated_pipeline),
    ]);
    let client = server.client();
    let config = client.config();
    let patch = PipelinePatch {
        stages: Some(vec![
            StagePatch::retain("opt_signed"),
            StagePatch {
                description: Patch::Clear,
                forecast_percentage: Patch::Clear,
                ..StagePatch::retain("opt_pending")
            },
        ]),
        description: Patch::Clear,
        ..Default::default()
    };
    let options = UpdatePipelineOptions {
        mode: ApplyMode::Preview,
        force: true,
    };
    let result = config
        .update_pipeline(&ConfigTarget::Opportunity, "pd_renewals", &patch, options)
        .await
        .unwrap();
    let PipelineUpdateResult::Preview(impact) = result.data else {
        panic!("expected impact preview")
    };
    assert_eq!(impact.affected_record_count, 3);
    assert_eq!(result.metadata.request_id.as_deref(), Some("preview"));
    let request = server.only_request();
    assert_eq!(request.method, "POST");
    assert_eq!(
        request.path,
        "/v1/opportunities/pipelines/pd_renewals?dryRun=true&force=true"
    );
    assert_eq!(
        request.json(),
        json!({"description":null,"stages":[{"id":"opt_signed"},{"id":"opt_pending","description":null,"forecastPercentage":null}]})
    );

    let options = UpdatePipelineOptions {
        mode: ApplyMode::Apply,
        force: true,
    };
    let response = config
        .update_pipeline(&ConfigTarget::Opportunity, "pd_renewals", &patch, options)
        .await
        .unwrap();
    let PipelineUpdateResult::Applied(pipeline) = response.data else {
        panic!("expected applied pipeline")
    };
    assert_eq!(pipeline.id, "pd_renewals");
    assert_eq!(pipeline.stages[0].id, "opt_signed");
    assert_eq!(pipeline.stages[0].forecast_percentage, None);
    assert_eq!(pipeline.stages[1].forecast_percentage, Some(None));
    assert_eq!(server.requests().len(), 2);
    assert_eq!(
        server.requests()[1].path,
        "/v1/opportunities/pipelines/pd_renewals?force=true"
    );
    assert_eq!(server.requests()[1].body, request.body);
}

#[tokio::test]
async fn unforced_preview_forwards_just_dry_run_for_update_and_delete() {
    let server = Server::new([
        Action::json(json!({"affectedRecordCount":0})),
        Action::json(json!({"affectedRecordCount":2})),
    ]);
    let client = server.client();
    let config = client.config();
    let options = UpdatePipelineOptions {
        mode: ApplyMode::Preview,
        force: false,
    };
    let patch = PipelinePatch {
        stages: Some(vec![]),
        ..Default::default()
    };
    let response = config
        .update_pipeline(&ConfigTarget::Contact, "renewals", &patch, options)
        .await
        .unwrap();
    assert!(matches!(
        response.data,
        PipelineUpdateResult::Preview(PipelineImpact {
            affected_record_count: 0
        })
    ));
    assert_eq!(server.only_request().json(), json!({"stages":[]}));
    let response = config
        .delete_pipeline(&ConfigTarget::Contact, "renewals", ApplyMode::Preview)
        .await
        .unwrap();
    assert_eq!(response.data.affected_record_count, 2);
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].path,
        "/v1/contacts/pipelines/renewals?dryRun=true"
    );
    assert_eq!(requests[1].path, requests[0].path);
    assert_eq!(requests[1].method, "DELETE");
    assert!(requests[1].body.is_empty());
}

#[tokio::test]
async fn unforced_stage_removal_preview_returns_conflict_after_one_request() {
    let code = "crm.pipeline.stage_removal_unconfirmed";
    let first_id = "opt_3b2a1c0d-9e8f-4a7b-8c6d-5e4f3a2b1c0d";
    let message = format!(
        r#"This update would delete the following pipeline stages and clear them from any records that use them: "Churned" ({first_id}), "Stalled (opt_label_only)" (opt_stalled). To confirm, send the same request with force=true."#
    );
    let conflict = json!({"error": {"type": "conflict", "code": code, "message": message}});
    let server = Server::new([
        Action::raw(409, conflict.to_string()).header("X-Request-ID", "preview-conflict")
    ]);
    let patch = PipelinePatch {
        stages: Some(vec![]),
        ..Default::default()
    };
    let options = UpdatePipelineOptions {
        mode: ApplyMode::Preview,
        force: false,
    };
    let err = server
        .client()
        .config()
        .update_pipeline(&ConfigTarget::Opportunity, "renewals", &patch, options)
        .await
        .unwrap_err();

    let ClientError::Api { error, metadata } = &*err.source else {
        panic!("expected a stage-removal API error");
    };
    assert_eq!(metadata.status, 409);
    assert_eq!(metadata.request_id.as_deref(), Some("preview-conflict"));
    assert_eq!(error.code.as_deref(), Some(code));
    assert_eq!(err.stage_removal_id_hints, [first_id, "opt_stalled"]);
    assert!(!error.message.contains("Churned"));
    let request = server.only_request();
    assert_eq!(request.method, "POST");
    assert_eq!(
        request.path,
        "/v1/opportunities/pipelines/renewals?dryRun=true"
    );
    assert_eq!(request.json(), json!({"stages": []}));
}

#[tokio::test]
async fn applied_update_rejects_a_receipt_for_a_different_pipeline() {
    let server = Server::new([Action::raw(200, PIPELINE).header("X-Request-Id", "wrong-pipeline")]);
    let options = UpdatePipelineOptions {
        mode: ApplyMode::Apply,
        force: false,
    };
    let patch = PipelinePatch {
        name: Some("Renewals".into()),
        ..Default::default()
    };
    let err = server
        .client()
        .config()
        .update_pipeline(&ConfigTarget::Account, "pd_other", &patch, options)
        .await
        .unwrap_err();
    assert!(matches!(&*err.source, ClientError::Decode { .. }));
    let metadata = err.metadata().unwrap();
    assert_eq!(metadata.status, 200);
    assert_eq!(metadata.request_id.as_deref(), Some("wrong-pipeline"));
    assert_eq!(
        server.only_request().path,
        "/v1/accounts/pipelines/pd_other"
    );
}

#[tokio::test]
async fn response_shape_must_match_requested_mode() {
    for (mode, response) in [
        (ApplyMode::Preview, PIPELINE),
        (ApplyMode::Apply, r#"{"affectedRecordCount":0}"#),
    ] {
        let server =
            Server::new([Action::raw(200, response).header("X-Request-Id", "wrong-shape")]);
        let options = UpdatePipelineOptions { mode, force: false };
        let err = server
            .client()
            .config()
            .update_pipeline(
                &ConfigTarget::Contact,
                "renewals",
                &Default::default(),
                options,
            )
            .await
            .unwrap_err();
        assert!(matches!(&*err.source, ClientError::Decode { .. }));
        assert_eq!(
            err.metadata().unwrap().request_id.as_deref(),
            Some("wrong-shape")
        );
        server.only_request();
    }
}

#[tokio::test]
async fn refused_removal_and_entitlement_failure_preserve_status_and_code() {
    let removal = "crm.pipeline.stage_removal_unconfirmed";
    let message = r#""Pending" (opt_pending)."#;
    // One stage with this label renders exactly like a list of two removed stages.
    let single_stage_label = r#"Alpha" (opt_a), "Beta"#;
    let ambiguous = format!(r#""{single_stage_label}" (opt_b)."#);
    for (status, code, diagnostic, expected_hints) in [
        (409, removal, message, &["opt_pending"][..]),
        (409, removal, ambiguous.as_str(), &["opt_a", "opt_b"]),
        (
            409,
            removal,
            r#""Old phase \"past\" (opt_other)" (opt_real)."#,
            &["opt_real"],
        ),
        (
            409,
            removal,
            r#""Pending" (opt_pending), "Old phase "past" (opt_other)" (opt_real)."#,
            &[],
        ),
        (409, removal, "refused", &[]),
        (409, "crm.pipeline.slug_taken", message, &[]),
        (403, removal, message, &[]),
        (403, "crm.pipeline.configuration_disabled", message, &[]),
    ] {
        let server = Server::new([Action::raw(
            status,
            json!({"error":{"type":"refused","code":code,"message":diagnostic}}).to_string(),
        )]);
        let options = UpdatePipelineOptions {
            mode: ApplyMode::Apply,
            force: false,
        };
        let patch = PipelinePatch {
            stages: Some(vec![]),
            ..Default::default()
        };
        let err = server
            .client()
            .config()
            .update_pipeline(
                &ConfigTarget::Opportunity,
                "$default-pipeline",
                &patch,
                options,
            )
            .await
            .unwrap_err();
        assert_eq!(err.metadata().unwrap().status, status);
        assert_eq!(err.stage_removal_id_hints, expected_hints);
        assert!(
            matches!(&*err.source, ClientError::Api { error, .. } if error.code.as_deref()==Some(code))
        );
        let request = server.only_request();
        assert!(request.path.ends_with("/pipelines/$default-pipeline"));
    }
}

#[tokio::test]
async fn definitions_discover_pipeline_options_and_group_stages_in_display_order() {
    let server = Server::new([Action::raw(200, DEFINITIONS)]);
    let target = ConfigTarget::Custom {
        slug: "renewals".into(),
    };
    let result = server
        .client()
        .config()
        .definitions(&target, false)
        .await
        .unwrap();
    let pipelines = result.data.pipelines().unwrap();
    assert_eq!(pipelines.len(), 2);
    assert_eq!(pipelines[0].option.label, "Renewals");
    assert_eq!(pipelines[0].option.slug.as_deref(), Some("renewal-flow"));
    assert_eq!(pipelines[0].option.forecast_enabled, Some(true));
    assert_eq!(
        pipelines[0]
            .stages
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ["opt_pending", "opt_signed"]
    );
    assert_eq!(
        pipelines[0].stages[0].forecast_percentage,
        Some(Some("12.5".parse().unwrap()))
    );
    assert_eq!(
        pipelines[1].stages[0].category.as_deref(),
        Some("FUTURE_CATEGORY")
    );
    let request = server.only_request();
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, "/v1/objects/renewals/definitions");
}

#[test]
fn duplicate_pipeline_ids_make_stage_membership_ambiguous() {
    let mut raw: Value = serde_json::from_str(DEFINITIONS).unwrap();
    let pipelines = raw["fieldDefinitions"]["$pipeline"]["typeConfiguration"]["options"]
        .as_array_mut()
        .unwrap();
    pipelines.push(pipelines[0].clone());
    let schema: ConfigDefinitions = serde_json::from_value(raw).unwrap();
    assert!(schema.pipelines().is_none());
}

#[test]
fn missing_stage_options_differ_from_an_explicit_empty_stage_list() {
    let mut raw: Value = serde_json::from_str(DEFINITIONS).unwrap();
    for missing_parent in [Value::Null, json!("unknown-pipeline")] {
        raw["fieldDefinitions"]["$stage"]["typeConfiguration"]["options"][0]["parentId"] =
            missing_parent;
        let incomplete: ConfigDefinitions = serde_json::from_value(raw.clone()).unwrap();
        assert!(incomplete.pipelines().is_none());
    }
    raw["fieldDefinitions"]["$stage"]["typeConfiguration"] = json!({"options":[]});
    let schema: ConfigDefinitions = serde_json::from_value(raw.clone()).unwrap();
    let pipelines = schema.pipelines().unwrap();
    assert_eq!(pipelines.len(), 2);
    assert!(pipelines.iter().all(|p| p.stages.is_empty()));
    raw["fieldDefinitions"]["$stage"]["typeConfiguration"] = json!({});
    let partial: ConfigDefinitions = serde_json::from_value(raw).unwrap();
    assert!(partial.pipelines().is_none());
    let legacy: ConfigDefinitions =
        serde_json::from_str(include_str!("fixtures/definitions.json")).unwrap();
    assert!(legacy.pipelines().is_none());
}
