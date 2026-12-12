//! Construct a typed request without reading credentials or making an API call.

use lightfield_client::{CreateRelationship, CreateRequest, FieldWrite, MutationRequest, Target};
use serde_json::{json, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut body = CreateRequest::default();
    body.fields.insert(
        "$name".into(),
        FieldWrite::Value(json!({"firstName": "Jo", "lastName": "Reed"})),
    );
    body.fields.insert(
        "$email".into(),
        FieldWrite::Value(json!(["jo@example.test"])),
    );
    // Dynamic workspace field keys retain their exact spelling.
    body.fields
        .insert("approved".into(), FieldWrite::Value(json!(false)));
    body.fields.insert(
        "prior_balance".into(),
        FieldWrite::Value(serde_json::from_str::<Value>("9007199254740990.25")?),
    );
    body.fields.insert("unmapped".into(), FieldWrite::Omit);
    body.relationships.insert(
        "$account".into(),
        CreateRelationship::One("acc_example".into()),
    );
    body.skip_enrichment = Some(true);
    let request = MutationRequest::Create {
        target: Target::Contact,
        body,
        idempotency_key: Some("550e8400-e29b-41d4-a716-446655440000".into()),
    };
    request.validate()?;
    println!("{}", serde_json::to_string_pretty(&request.body()?)?);
    Ok(())
}
