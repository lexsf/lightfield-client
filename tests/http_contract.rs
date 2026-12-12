mod common;

use common::{assert_headers, auth, record, Action, Server};
use lightfield_client::{
    ClientError, CreateRelationship, CreateRequest, FieldWrite, Filter, FilterOperator, ListQuery,
    MemberQuery, MutationRequest, Record, Target, UpdateRelationship, UpdateRequest,
};
use serde_json::{json, Value};

fn create_body(target: &Target) -> CreateRequest {
    let mut body = CreateRequest::default();
    let key = match target {
        Target::Note | Target::Task => "$title",
        Target::Custom { .. } => "name",
        _ => "$name",
    };
    let name = if matches!(target, Target::Contact) {
        json!({"firstName":"Jo","lastName":"Reed"})
    } else {
        json!("Fixture")
    };
    body.fields.insert(key.into(), FieldWrite::Value(name));
    if matches!(target, Target::Task) {
        body.fields
            .insert("$status".into(), FieldWrite::Value(json!("TODO")));
        body.relationships.insert(
            "$assignedTo".into(),
            CreateRelationship::One("mem_1".into()),
        );
    }
    if matches!(target, Target::Opportunity) {
        body.relationships
            .insert("$account".into(), CreateRelationship::One("acc_1".into()));
    }
    body
}

fn definitions() -> Value {
    serde_json::from_str(include_str!("fixtures/definitions.json")).unwrap()
}

macro_rules! resource_contract {
    ($module:ident, $target:expr, $types:expr, $list_path:literal, $record_path:literal, $definition_path:literal) => {
        mod $module {
            use super::*;

            #[tokio::test]
            async fn create() {
                let target = $target;
                let server = Server::new([Action::json(record("record_1"))]);
                let result = server.client().submit(&MutationRequest::Create {
                    body: create_body(&target), target, idempotency_key: Some("intent-create-1".into()),
                }).await.unwrap();
                assert_eq!(result.data.id(), "record_1");
                let wire = server.only_request();
                assert_eq!(wire.method, "POST");
                assert_eq!(wire.path, $record_path);
                assert_headers(&wire);
                assert_eq!(wire.headers["idempotency-key"], "intent-create-1");
                assert!(wire.headers["content-type"].starts_with("application/json"));
                assert!(wire.json()["fields"].is_object());
            }

            #[tokio::test]
            async fn update_is_post() {
                let server = Server::new([Action::json(record("record_1"))]);
                let mut body = UpdateRequest::default();
                body.fields.insert("custom_text".into(), FieldWrite::Value(json!("Updated")));
                let result = server.client().submit(&MutationRequest::Update {
                    target: $target, id: "record_1".into(), body, idempotency_key: None,
                }).await.unwrap();
                assert_eq!(result.data.id(), "record_1");
                let wire = server.only_request();
                assert_eq!(wire.method, "POST");
                assert_eq!(wire.path, concat!($record_path, "/record_1"));
                assert_headers(&wire);
                assert_eq!(wire.json()["fields"], json!({"custom_text":"Updated"}));
                assert!(!wire.headers.contains_key("idempotency-key"));
            }

            #[tokio::test]
            async fn trash() {
                let server = Server::new([Action::json(record("record_1"))]);
                let result = server.client().submit(&MutationRequest::Trash {
                    target: $target, id: "record_1".into(),
                }).await.unwrap();
                assert_eq!(result.data.id(), "record_1");
                let wire = server.only_request();
                assert_eq!(wire.method, "DELETE");
                assert_eq!(wire.path, concat!($record_path, "/record_1"));
                assert_headers(&wire);
                assert!(wire.body.is_empty() || wire.json() == json!({}));
            }

            #[tokio::test]
            async fn restore() {
                let server = Server::new([Action::json(record("record_1"))]);
                let result = server.client().submit(&MutationRequest::Restore {
                    target: $target, id: "record_1".into(),
                }).await.unwrap();
                assert_eq!(result.data.id(), "record_1");
                let wire = server.only_request();
                assert_eq!(wire.method, "POST");
                assert_eq!(wire.path, concat!($record_path, "/record_1/restore"));
                assert_headers(&wire);
                assert!(wire.body.is_empty() || wire.json() == json!({}));
            }

            #[tokio::test]
            async fn retrieve() {
                let server = Server::new([Action::json(record("record_1"))]);
                let result = server.client().retrieve(&$target, "record_1").await.unwrap();
                assert_eq!(result.data.id(), "record_1");
                let wire = server.only_request();
                assert_eq!(wire.method, "GET");
                assert_eq!(wire.path, concat!($record_path, "/record_1"));
                assert_headers(&wire);
                assert!(wire.body.is_empty());
            }

            #[tokio::test]
            async fn list() {
                let server = Server::new([Action::json(json!({"data":[record("record_1")], "totalCount":1}))]);
                let result = server.client().list(&$target, &ListQuery::new(25, 0).unwrap()).await.unwrap();
                assert_eq!(result.data.total_count, 1);
                assert_eq!(result.data.data[0].id(), "record_1");
                let wire = server.only_request();
                assert_eq!(wire.method, "GET");
                let parsed = url::Url::parse(&format!("{}{}", server.url, wire.path)).unwrap();
                assert_eq!(parsed.path(), $list_path);
                assert_eq!(parsed.query_pairs().collect::<std::collections::BTreeMap<_, _>>(),
                    [("limit".into(), "25".into()), ("offset".into(), "0".into())].into());
                assert_headers(&wire);
            }

            #[tokio::test]
            async fn definitions() {
                for object_type in $types {
                    let schema = json!({"objectType": object_type, "fieldDefinitions": {}, "relationshipDefinitions": {}});
                    let server = Server::new([Action::json(schema)]);
                    let response = server.client().definitions(&$target).await.unwrap();
                    assert_eq!(response.data.object_type, object_type);
                    let wire = server.only_request();
                    assert_eq!(wire.method, "GET");
                    assert_eq!(wire.path, $definition_path);
                    assert_headers(&wire);
                }
            }
        }
    };
}

resource_contract!(
    account,
    Target::Account,
    ["account", "$account"],
    "/v1/accounts",
    "/v1/accounts",
    "/v1/accounts/definitions"
);
resource_contract!(
    contact,
    Target::Contact,
    ["contact", "$contact"],
    "/v1/contacts",
    "/v1/contacts",
    "/v1/contacts/definitions"
);
resource_contract!(
    opportunity,
    Target::Opportunity,
    ["opportunity", "$opportunity"],
    "/v1/opportunities",
    "/v1/opportunities",
    "/v1/opportunities/definitions"
);
resource_contract!(
    note,
    Target::Note,
    ["note", "$note"],
    "/v1/notes",
    "/v1/notes",
    "/v1/notes/definitions"
);
resource_contract!(
    task,
    Target::Task,
    ["task", "$task"],
    "/v1/tasks",
    "/v1/tasks",
    "/v1/tasks/definitions"
);
resource_contract!(
    custom,
    Target::Custom {
        slug: "subscriptions".into()
    },
    ["subscriptions"],
    "/v1/objects/subscriptions",
    "/v1/objects/subscriptions/values",
    "/v1/objects/subscriptions/definitions"
);

#[tokio::test]
async fn definitions_reject_other_targets_and_keep_response_metadata() {
    for (target, returned) in [
        (Target::Account, "contact"),
        (Target::Note, "$$note"),
        (
            Target::Custom {
                slug: "account".into(),
            },
            "$account",
        ),
        (
            Target::Custom {
                slug: "$custom".into(),
            },
            "custom",
        ),
    ] {
        let schema =
            json!({"objectType": returned, "fieldDefinitions": {}, "relationshipDefinitions": {}});
        let server = Server::new([Action::json(schema).header("X-Request-ID", "wrong-schema")]);
        let error = server.client().definitions(&target).await.unwrap_err();
        let ClientError::Decode { metadata, .. } = error else {
            panic!("expected a decode error for {target:?}");
        };
        assert_eq!(metadata.status, 200);
        assert_eq!(metadata.request_id.as_deref(), Some("wrong-schema"));
        assert_eq!(server.only_request().method, "GET");
    }
}

#[tokio::test]
async fn validates_auth_without_guessing_workspace_identity() {
    let server = Server::new([Action::json(auth(true))]);
    let result = server.client().validate_auth().await.unwrap();
    assert!(result.data.active);
    assert!(result.data.scopes.is_empty());
    let wire = server.only_request();
    assert_eq!(wire.method, "GET");
    assert_eq!(wire.path, "/v1/auth/validate");
    assert_headers(&wire);
}

#[tokio::test]
async fn custom_catalog_uses_object_type_as_slug() {
    let server = Server::new([Action::json(
        json!({"data":[{"label":"Subscriptions", "objectType":"subscriptions"}]}),
    )]);
    let result = server.client().list_custom_types().await.unwrap();
    assert_eq!(result.data.data[0].object_type, "subscriptions");
    assert_eq!(server.only_request().path, "/v1/objects");
}

#[tokio::test]
async fn lists_members_by_page() {
    let server = Server::new([Action::json(
        json!({"data":[record("mem_1")], "totalCount":26}),
    )]);
    let result = server
        .client()
        .list_members(&MemberQuery::new(25, 25).unwrap())
        .await
        .unwrap();
    assert_eq!(result.data.total_count, 26);
    assert_eq!(result.data.data[0].id, "mem_1");
    assert_eq!(server.only_request().path, "/v1/members?limit=25&offset=25");
}

#[tokio::test]
async fn retrieves_member_for_verified_assignment() {
    let server = Server::new([Action::json(record("mem_1"))]);
    let result = server.client().retrieve_member("mem_1").await.unwrap();
    assert_eq!(result.data.id, "mem_1");
    assert_eq!(server.only_request().path, "/v1/members/mem_1");
}

#[tokio::test]
async fn null_is_not_omission() {
    let server = Server::new([Action::json(record("record_1"))]);
    let mut body = UpdateRequest::default();
    body.fields.insert("omitted".into(), FieldWrite::Omit);
    body.fields.insert("cleared".into(), FieldWrite::Clear);
    body.fields
        .insert("checkbox".into(), FieldWrite::Value(json!(false)));
    body.fields
        .insert("number".into(), FieldWrite::Value(json!(0)));
    body.fields
        .insert("text".into(), FieldWrite::Value(json!("")));
    body.fields
        .insert("list".into(), FieldWrite::Value(json!([])));
    server
        .client()
        .submit(&MutationRequest::Update {
            target: Target::Account,
            id: "record_1".into(),
            body,
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(
        server.only_request().json()["fields"],
        json!({
            "cleared":null, "checkbox":false, "number":0, "text":"", "list":[]
        })
    );
}

#[tokio::test]
async fn contact_create_sends_bare_structured_fields_and_raw_link_id() {
    let server = Server::new([Action::json(record("record_1"))]);
    let mut body = create_body(&Target::Contact);
    body.fields.insert(
        "$email".into(),
        FieldWrite::Value(json!(["jo@example.test"])),
    );
    body.relationships
        .insert("$account".into(), CreateRelationship::One("acc_1".into()));
    body.skip_enrichment = Some(true);
    server
        .client()
        .submit(&MutationRequest::Create {
            target: Target::Contact,
            body,
            idempotency_key: Some("preserve-this-key".into()),
        })
        .await
        .unwrap();
    let wire = server.only_request();
    assert_eq!(
        wire.json(),
        json!({
            "fields":{"$name":{"firstName":"Jo","lastName":"Reed"}, "$email":["jo@example.test"]},
            "relationships":{"$account":"acc_1"}, "skipEnrichment":true
        })
    );
    assert_eq!(wire.headers["idempotency-key"], "preserve-this-key");
}

#[tokio::test]
async fn create_many_links_sends_id_array() {
    let server = Server::new([Action::json(record("record_1"))]);
    let mut body = create_body(&Target::Account);
    body.relationships.insert(
        "partners".into(),
        CreateRelationship::Many(vec!["acc_a".into(), "acc_b".into()]),
    );
    server
        .client()
        .submit(&MutationRequest::Create {
            target: Target::Account,
            body,
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(
        server.only_request().json()["relationships"],
        json!({"partners":["acc_a","acc_b"]})
    );
}

#[tokio::test]
async fn update_links_encode_operations_separately_from_fields() {
    let server = Server::new([Action::json(record("record_1"))]);
    let mut body = UpdateRequest::default();
    body.relationships.insert(
        "$account".into(),
        UpdateRelationship::Replace(Some("acc_1".into())),
    );
    body.relationships
        .insert("clear_link".into(), UpdateRelationship::Replace(None));
    body.relationships.insert(
        "partners".into(),
        UpdateRelationship::Add(vec!["acc_a".into()]),
    );
    body.relationships.insert(
        "old_links".into(),
        UpdateRelationship::Remove(vec!["acc_b".into()]),
    );
    server
        .client()
        .submit(&MutationRequest::Update {
            target: Target::Contact,
            id: "record_1".into(),
            body,
            idempotency_key: None,
        })
        .await
        .unwrap();
    assert_eq!(
        server.only_request().json()["relationships"],
        json!({
            "$account":{"replace":"acc_1"}, "clear_link":{"replace":null},
            "partners":{"add":["acc_a"]}, "old_links":{"remove":["acc_b"]}
        })
    );
}

#[tokio::test]
async fn exact_decimal_reaches_wire_without_binary_float_rounding() {
    let number: Value = serde_json::from_str("9007199254740990.1234567890123456789").unwrap();
    let server = Server::new([Action::json(record("record_1"))]);
    let mut body = UpdateRequest::default();
    body.fields
        .insert("amount".into(), FieldWrite::Value(number));
    server
        .client()
        .submit(&MutationRequest::Update {
            target: Target::Account,
            id: "record_1".into(),
            body,
            idempotency_key: None,
        })
        .await
        .unwrap();
    let wire = String::from_utf8(server.only_request().body).unwrap();
    assert!(wire.contains("\"amount\":9007199254740990.1234567890123456789"));
    assert!(!wire.contains("\"amount\":\""));
}

#[tokio::test]
async fn custom_slug_is_encoded() {
    let server = Server::new([Action::json(record("record_1"))]);
    server
        .client()
        .retrieve(
            &Target::Custom {
                slug: "subscriptions /?#ü".into(),
            },
            "record_1",
        )
        .await
        .unwrap();
    assert_eq!(
        server.only_request().path,
        "/v1/objects/subscriptions%20%2F%3F%23%C3%BC/values/record_1"
    );
}

#[tokio::test]
async fn record_id_is_one_encoded_path_segment() {
    let server = Server::new([Action::json(record("id/with?query#fragment"))]);
    server
        .client()
        .retrieve(&Target::Contact, "id/with?query#fragment")
        .await
        .unwrap();
    assert_eq!(
        server.only_request().path,
        "/v1/contacts/id%2Fwith%3Fquery%23fragment"
    );
}

#[tokio::test]
async fn filter_value_cannot_inject_query_parameters() {
    let server = Server::new([Action::json(json!({"data":[], "totalCount":0}))]);
    let query = ListQuery::new(25, 0).unwrap().with_filter(
        Filter::new(
            "$email",
            FilterOperator::Contains,
            "a+b@example.test&limit=1",
        )
        .unwrap(),
    );
    server
        .client()
        .list(&Target::Contact, &query)
        .await
        .unwrap();
    let wire = server.only_request();
    let url = url::Url::parse(&format!("{}{}", server.url, wire.path)).unwrap();
    let pairs = url
        .query_pairs()
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(pairs.len(), 3);
    assert_eq!(pairs["limit"], "25");
    assert_eq!(pairs["$email[contains]"], "a+b@example.test&limit=1");
}

#[tokio::test]
async fn restricted_record_does_not_become_an_empty_readable_record() {
    let body = serde_json::from_str(include_str!("fixtures/restricted.json")).unwrap();
    let server = Server::new([Action::json(body)]);
    let result = server
        .client()
        .retrieve(&Target::Contact, "con_restricted")
        .await
        .unwrap();
    assert!(matches!(result.data, Record::Restricted { .. }));
    assert_eq!(result.data.id(), "con_restricted");
}

#[tokio::test]
async fn unknown_field_type_and_definition_metadata_survive_reads() {
    let server = Server::new([Action::json(definitions())]);
    let result = server.client().definitions(&Target::Contact).await.unwrap();
    assert_eq!(
        result.data.field_definitions["future_field"].value_type,
        "FUTURE_TYPE"
    );
    assert!(!result.data.field_definitions["future_field"].is_known_value_type());
    assert_eq!(result.data.field_definitions["$name"].label, "Name");
    assert_eq!(
        result.data.relationship_definitions["$account"].object_type,
        "account"
    );
    assert_eq!(result.data.extra["futureMetadata"], json!({"enabled":true}));
}

#[tokio::test]
async fn pagination_retains_total_when_middle_page_is_empty() {
    let server = Server::new([
        Action::json(json!({"data":[record("first")], "totalCount":60})),
        Action::json(json!({"data":[], "totalCount":60})),
        Action::json(json!({"data":[record("last")], "totalCount":60})),
    ]);
    let client = server.client();
    let mut query = ListQuery::default();
    for offset in [0, 25, 50] {
        assert_eq!(query.offset(), offset);
        let page = client.list(&Target::Contact, &query).await.unwrap();
        assert_eq!(page.data.total_count, 60);
        assert_eq!(page.data.data.is_empty(), offset == 25);
        let next = query.advance(page.data.total_count);
        if offset == 50 {
            assert!(next.is_none());
        } else {
            query = next.unwrap();
        }
    }
    assert_eq!(
        server
            .requests()
            .iter()
            .map(|r| r.path.clone())
            .collect::<Vec<_>>(),
        [
            "/v1/contacts?limit=25&offset=0",
            "/v1/contacts?limit=25&offset=25",
            "/v1/contacts?limit=25&offset=50"
        ]
    );
}

#[tokio::test]
async fn successful_response_preserves_request_and_rate_metadata() {
    let server = Server::new([Action::json(record("record_1"))
        .header("X-Request-ID", "request-fixture")
        .header("Retry-After", "2")
        .header("X-RateLimit-Remaining", "24")]);
    let result = server
        .client()
        .retrieve(&Target::Contact, "record_1")
        .await
        .unwrap();
    assert_eq!(result.metadata.status, 200);
    assert_eq!(
        result.metadata.request_id.as_deref(),
        Some("request-fixture")
    );
    assert_eq!(result.metadata.retry_after.as_deref(), Some("2"));
    assert_eq!(
        result
            .metadata
            .rate_limits
            .get("x-ratelimit-remaining")
            .map(String::as_str),
        Some("24")
    );
}

#[tokio::test]
async fn one_call_makes_one_wire_attempt() {
    let server = Server::new([Action::Disconnect, Action::json(record("record_1"))]);
    let request = MutationRequest::Create {
        target: Target::Contact,
        body: create_body(&Target::Contact),
        idempotency_key: Some("stable-key".into()),
    };
    assert!(server.client().submit(&request).await.is_err());
    let wire = server.only_request();
    assert_eq!(wire.method, "POST");
    assert_eq!(wire.headers["idempotency-key"], "stable-key");
}

#[tokio::test]
async fn member_pagination_advances_past_an_empty_page() {
    let server = Server::new([
        Action::json(json!({"data":[], "totalCount":3})),
        Action::json(json!({"data":[record("mem_3")], "totalCount":3})),
    ]);
    let client = server.client();
    let first = MemberQuery::new(2, 0).unwrap();
    let page = client.list_members(&first).await.unwrap().data;
    assert!(page.data.is_empty());
    let next = first.advance(page.total_count).unwrap();
    assert_eq!((next.limit(), next.offset()), (2, 2));
    let last = client.list_members(&next).await.unwrap().data;
    assert_eq!(last.data[0].id, "mem_3");
    assert_eq!(server.requests()[1].path, "/v1/members?limit=2&offset=2");
    assert!(next.advance(last.total_count).is_none());
    assert!(first.advance(0).is_none());
    assert!(first.advance(2).is_none());
    let end = MemberQuery::new(1, 9_007_199_254_740_991).unwrap();
    assert!(end.advance(u64::MAX).is_none());
}
