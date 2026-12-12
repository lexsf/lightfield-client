mod common;

use common::{record, Action, Server, TEST_SECRET};
use lightfield_client::{
    CancellationToken, ClientConfig, ClientError, CreateRelationship, CreateRequest, FieldWrite,
    LightfieldClient, MutationRequest, SecretString, Target, UpdateRelationship, UpdateRequest,
};
use serde_json::json;

fn update(body: UpdateRequest) -> MutationRequest {
    MutationRequest::Update {
        target: Target::Account,
        id: "record_1".into(),
        body,
        idempotency_key: Some("stable-intent".into()),
    }
}

#[test]
fn request_limit_defaults_to_32_mib_and_accepts_up_to_64_mib() {
    const MIB: usize = 1024 * 1024;
    let mut config = ClientConfig::default();
    assert_eq!(config.max_request_bytes, 32 * MIB);
    assert_eq!(config.max_response_bytes, 8 * MIB);

    for limit in [1, 32 * MIB, 64 * MIB] {
        config.max_request_bytes = limit;
        let client =
            LightfieldClient::new(config.clone(), SecretString::from(TEST_SECRET)).unwrap();
        assert_eq!(client.max_request_bytes(), limit);
    }
    for limit in [0, 64 * MIB + 1] {
        config.max_request_bytes = limit;
        assert!(matches!(
            LightfieldClient::new(config.clone(), SecretString::from(TEST_SECRET)),
            Err(ClientError::Configuration { .. })
        ));
    }
}

#[tokio::test]
async fn prepared_bytes_match_the_approved_payload_and_each_explicit_submission() {
    let amount = serde_json::from_str("9007199254740990.1234567890123456789").unwrap();
    let request = update(UpdateRequest {
        fields: [
            (
                "nested".into(),
                FieldWrite::Value(json!({"a":["line\n\"quote\"\\end","é"],"z":false})),
            ),
            ("omit".into(), FieldWrite::Omit),
            ("clear".into(), FieldWrite::Clear),
            ("amount".into(), FieldWrite::Value(amount)),
        ]
        .into(),
        relationships: [
            ("parent".into(), UpdateRelationship::Replace(None)),
            (
                "owners".into(),
                UpdateRelationship::Add(vec!["z".into(), "a".into()]),
            ),
            ("old".into(), UpdateRelationship::Remove(vec!["b".into()])),
        ]
        .into(),
    });
    let expected = concat!(
        r#"{"fields":{"amount":9007199254740990.1234567890123456789,"clear":null,"#,
        r#""nested":{"a":["line\n\"quote\"\\end","é"],"z":false}},"#,
        r#""relationships":{"old":{"remove":["b"]},"owners":{"add":["z","a"]},"parent":{"replace":null}}}"#,
    );
    assert_eq!(request.body().unwrap().unwrap().to_string(), expected);

    let server = Server::new(
        ["first", "replay"].map(|id| Action::json(record("record_1")).header("X-Request-ID", id)),
    );
    let client = server.client();
    let prepared = client.prepare(&request).unwrap();
    assert_eq!(prepared.body(), Some(expected.as_bytes()));

    let stop = CancellationToken::new();
    stop.cancel();
    assert!(matches!(
        prepared.submit_cancellable(&stop).await,
        Err(ClientError::Cancelled { metadata: None })
    ));
    assert!(server.requests().is_empty());

    for request_id in ["first", "replay"] {
        let receipt = prepared.submit().await.unwrap();
        assert_eq!(receipt.data.id(), "record_1");
        assert_eq!(receipt.metadata.request_id.as_deref(), Some(request_id));
    }
    let attempts = server.requests();
    assert_eq!(attempts.len(), 2);
    for wire in attempts {
        assert_eq!(wire.method, "POST");
        assert_eq!(wire.path, "/v1/accounts/record_1");
        assert_eq!(wire.body, expected.as_bytes());
        assert_eq!(wire.headers["idempotency-key"], "stable-intent");
    }
}

#[tokio::test]
async fn preparation_distinguishes_empty_fields_empty_updates_and_absent_bodies() {
    let server = Server::new([]);
    let client = server.client();
    let create = MutationRequest::Create {
        target: Target::Contact,
        body: CreateRequest {
            relationships: [
                ("teams".into(), CreateRelationship::Many(vec![])),
                ("company".into(), CreateRelationship::One("acct_1".into())),
            ]
            .into(),
            skip_enrichment: Some(false),
            ..Default::default()
        },
        idempotency_key: None,
    };
    let empty_edit = update(UpdateRequest {
        fields: [("ignored".into(), FieldWrite::Omit)].into(),
        ..Default::default()
    });
    let trash = MutationRequest::Trash {
        target: Target::Account,
        id: "record_1".into(),
    };
    let restore = MutationRequest::Restore {
        target: Target::Account,
        id: "record_1".into(),
    };

    for (request, expected) in [
        (
            &create,
            Some(
                r#"{"fields":{},"relationships":{"company":"acct_1","teams":[]},"skipEnrichment":false}"#,
            ),
        ),
        (&empty_edit, Some("{}")),
        (&trash, None),
        (&restore, None),
    ] {
        assert_eq!(
            client.prepare(request).unwrap().body(),
            expected.map(str::as_bytes)
        );
    }
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn preparation_enforces_the_encoded_byte_limit_and_rejects_invalid_omitted_keys() {
    let server = Server::new([]);
    // The non-ASCII value is two UTF-8 bytes; JSON framing also counts.
    let exact = r#"{"fields":{"text":"é"}}"#;
    let mut config = server.config();
    config.max_request_bytes = exact.len();
    let client = LightfieldClient::new(config, SecretString::from(TEST_SECRET)).unwrap();
    let with_text = |text: &str| {
        update(UpdateRequest {
            fields: [("text".into(), FieldWrite::Value(json!(text)))].into(),
            ..Default::default()
        })
    };
    let fits = with_text("é");
    assert_eq!(
        client.prepare(&fits).unwrap().body(),
        Some(exact.as_bytes())
    );

    let oversized = with_text("é!");
    let invalid = update(UpdateRequest {
        fields: [("bad key".into(), FieldWrite::Omit)].into(),
        ..Default::default()
    });
    for request in [oversized, invalid] {
        assert!(matches!(
            client.prepare(&request),
            Err(ClientError::InvalidRequest { .. })
        ));
        assert!(matches!(
            client.submit(&request).await,
            Err(ClientError::InvalidRequest { .. })
        ));
    }
    assert!(server.requests().is_empty());
}

#[test]
fn typed_requests_round_trip_canonical_json_and_keep_nested_nulls() {
    let create_json = concat!(
        r#"{"fields":{"amount":123.456789012345678901,"clear":null,"detail":{"present":null}},"#,
        r#""relationships":{"company":"acct_1","owners":["a","b"]},"skipEnrichment":false}"#,
    );
    let create: CreateRequest = serde_json::from_str(create_json).unwrap();
    assert!(!create.fields.contains_key("omitted"));
    assert_eq!(create.fields["clear"], FieldWrite::Clear);
    let FieldWrite::Value(detail) = &create.fields["detail"] else {
        panic!("expected the nested object")
    };
    assert_eq!(detail.get("present"), Some(&serde_json::Value::Null));
    assert_eq!(detail.get("absent"), None);
    assert_eq!(serde_json::to_string(&create).unwrap(), create_json);
    assert_eq!(create.to_value().unwrap().to_string(), create_json);

    let update_json = concat!(
        r#"{"relationships":{"addOwners":{"add":["a"]},"clearOwner":{"replace":null},"#,
        r#""dropOwners":{"remove":["b"]},"setOwner":{"replace":"c"}}}"#,
    );
    let update: UpdateRequest = serde_json::from_str(update_json).unwrap();
    assert!(update.fields.is_empty());
    assert_eq!(serde_json::to_string(&update).unwrap(), update_json);
    assert_eq!(update.to_value().unwrap().to_string(), update_json);
}

#[test]
fn typed_requests_reject_unknown_and_duplicate_properties_and_wrong_relationship_shapes() {
    for input in [
        r#"{"fields":{},"extra":0}"#,
        r#"{"fields":{},"fields":{}}"#,
        r#"{"fields":null}"#,
        r#"{"fields":{},"relationships":null}"#,
    ] {
        assert!(
            serde_json::from_str::<CreateRequest>(input).is_err(),
            "{input}"
        );
        assert!(
            serde_json::from_str::<UpdateRequest>(input).is_err(),
            "{input}"
        );
    }
    assert!(serde_json::from_str::<CreateRequest>("{}").is_err());
    let create: CreateRequest = serde_json::from_str(r#"{"fields":{}}"#).unwrap();
    assert_eq!(create, CreateRequest::default());
    assert_eq!(
        serde_json::from_str::<UpdateRequest>("{}").unwrap(),
        UpdateRequest::default()
    );

    let update_link = r#"{"fields":{},"relationships":{"owner":{"replace":"a"}}}"#;
    assert!(serde_json::from_str::<CreateRequest>(update_link).is_err());
    let create_link = r#"{"relationships":{"owner":"a"}}"#;
    assert!(serde_json::from_str::<UpdateRequest>(create_link).is_err());
    assert!(serde_json::from_str::<UpdateRequest>(r#"{"skipEnrichment":true}"#).is_err());
}
