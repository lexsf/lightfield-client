//! Inspect a proposed update locally. This program never submits it.
use lightfield_client::{FieldWrite, MutationRequest, Target, UpdateRequest};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut body = UpdateRequest::default();
    body.fields
        .insert("newsletter".into(), FieldWrite::Value(json!(false)));
    body.fields.insert("nickname".into(), FieldWrite::Clear);
    body.fields.insert("region".into(), FieldWrite::Omit);
    let request = MutationRequest::Update {
        target: Target::Contact,
        id: "con_example".into(),
        body,
        idempotency_key: None,
    };
    let payload = request.body()?.expect("updates have a body");
    assert_eq!(
        payload["fields"],
        json!({"newsletter":false,"nickname":null})
    );
    println!("{}", serde_json::to_string_pretty(&payload)?);
    Ok(())
}
