mod common;

use common::{assert_headers, Action, Server};
use lightfield_client::config::{CreateCustomType, CustomTypeIcon, CustomTypePatch, Patch};
use lightfield_client::ClientError;
use serde_json::{json, Value};

fn settings() -> Value {
    serde_json::from_str(include_str!("fixtures/config/custom_type.json")).unwrap()
}

#[tokio::test]
async fn custom_type_lifecycle_uses_settings_and_type_paths() {
    let mut archived = settings();
    archived["archived"] = json!(true);
    archived["archivedAt"] = json!("2026-12-07T12:00:00Z");
    let server = Server::new([
        Action::json(settings()),
        Action::json(settings()),
        Action::json(settings()),
        Action::json(archived),
    ]);
    let client = server.client();
    let config = client.config();
    let mut create = CreateCustomType::new("renewals", "Renewal");
    create.icon = Patch::Set(CustomTypeIcon::Calendar);
    let created = config.create_custom_type(&create).await.unwrap();
    assert_eq!(created.data.id, "obj_renewals");
    assert_eq!(
        config
            .custom_type_settings(&created.slug, false)
            .await
            .unwrap()
            .label_plural
            .as_deref(),
        Some("Renewals")
    );
    let patch = CustomTypePatch {
        description: Patch::Clear,
        ..Default::default()
    };
    assert_eq!(
        config
            .update_custom_type_settings(&created.slug, &patch)
            .await
            .unwrap()
            .description,
        None
    );
    assert!(
        config
            .archive_custom_type(&created.slug)
            .await
            .unwrap()
            .archived
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    for (request, (method, path)) in requests.iter().zip([
        ("POST", "/v1/objects"),
        ("GET", "/v1/objects/renewals/settings"),
        ("POST", "/v1/objects/renewals/settings"),
        ("DELETE", "/v1/objects/renewals"),
    ]) {
        assert_headers(request);
        assert_eq!((&*request.method, &*request.path), (method, path));
        assert!(!request.headers.contains_key("idempotency-key"));
    }
    assert_eq!(
        requests[0].json(),
        json!({"slug":"renewals","labelSingular":"Renewal","icon":"Calendar"})
    );
    assert_eq!(requests[2].json(), json!({"description":null}));
    assert!(requests[1].body.is_empty() && requests[3].body.is_empty());
}

#[tokio::test]
async fn archived_lookup_encodes_slug_and_opts_in() {
    let mut response = settings();
    response["archived"] = json!(true);
    response["slug"] = json!("renewals/test");
    let server = Server::new([Action::json(response)]);
    let result = server
        .client()
        .config()
        .custom_type_settings("renewals/test", true)
        .await
        .unwrap();
    assert!(result.archived);
    assert_eq!(
        server.only_request().path,
        "/v1/objects/renewals%2Ftest/settings?includeArchived=true"
    );
}

#[tokio::test]
async fn custom_type_receipts_must_match_the_slug_and_confirm_archival() {
    let mut other = settings();
    other["slug"] = json!("other");
    let mut archived_other = other.clone();
    archived_other["archived"] = json!(true);
    let server = Server::new([
        Action::raw(201, other.to_string()).header("X-Request-Id", "create"),
        Action::json(other.clone()).header("X-Request-Id", "read"),
        Action::json(other).header("X-Request-Id", "update"),
        Action::json(archived_other).header("X-Request-Id", "wrong-archive"),
        Action::json(settings()).header("X-Request-Id", "still-active"),
    ]);
    let client = server.client();
    let config = client.config();
    let create = CreateCustomType::new("renewals", "Renewal");
    let patch = CustomTypePatch {
        description: Patch::Clear,
        ..Default::default()
    };
    let results = [
        config.create_custom_type(&create).await,
        config.custom_type_settings("renewals", false).await,
        config.update_custom_type_settings("renewals", &patch).await,
        config.archive_custom_type("renewals").await,
        config.archive_custom_type("renewals").await,
    ];
    let requests = server.requests();
    assert_eq!(requests.len(), results.len());
    let settings_path = "/v1/objects/renewals/settings";
    let archive_path = "/v1/objects/renewals";
    let expected = [
        ("create", 201, "POST", "/v1/objects"),
        ("read", 200, "GET", settings_path),
        ("update", 200, "POST", settings_path),
        ("wrong-archive", 200, "DELETE", archive_path),
        ("still-active", 200, "DELETE", archive_path),
    ];
    for ((result, request), (id, status, method, path)) in
        results.into_iter().zip(requests).zip(expected)
    {
        let error = result.expect_err(id);
        let ClientError::Decode { metadata, .. } = *error.source else {
            panic!("expected decode error for {id}");
        };
        assert_eq!(metadata.status, status);
        assert_eq!(metadata.request_id.as_deref(), Some(id));
        assert_eq!(request.method, method);
        assert_eq!(request.path, path);
    }
}

#[tokio::test]
async fn archive_conflict_is_returned_after_one_delete() {
    let server = Server::new([Action::raw(
        409,
        json!({"error":{"type":"conflict","message":"type has dependencies"}}).to_string(),
    )
    .header("X-Request-Id", "refused")]);
    let err = server
        .client()
        .config()
        .archive_custom_type("renewals")
        .await
        .unwrap_err();
    let metadata = err.metadata().unwrap();
    assert_eq!(metadata.status, 409);
    assert_eq!(metadata.request_id.as_deref(), Some("refused"));
    assert_eq!(server.only_request().method, "DELETE");
}
