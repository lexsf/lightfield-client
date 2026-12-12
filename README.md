# Lightfield client for Rust

An independent asynchronous Rust client for the Lightfield HTTP API. It is
not an official Lightfield SDK. This crate supports authentication validation,
standard and custom-object definitions, custom-type discovery, paginated record
and member reads, member retrieval, and record creation, updates, trash, and
restore. Its workspace configuration API covers custom types, fields and relationships,
pipelines and automations. Its default service is `https://api.lightfield.app` and its default
`Lightfield-Version` header is `2026-03-01`.

The client has no dependency on the importer, Tauri, a database, a credential
store, or a frontend. The caller supplies a credential and decides when to make
each request. Construction does not load environment files or contact the API.

## Reading from the API

```no_run
use lightfield_client::{ClientConfig, LightfieldClient, SecretString, Target};

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let key = SecretString::from("caller-supplied-api-key".to_owned());
let client = LightfieldClient::new(ClientConfig::default(), key)?;
let auth = client.validate_auth().await?;
println!("Token active: {}", auth.data.active);

let contact = client.retrieve(&Target::Contact, "con_example").await?;
// Inspect the Record variant before reading fields: a restricted record is not
// an empty readable record. The response also retains safe HTTP metadata.
let _record = contact.data;
let _metadata = contact.metadata;
# Ok(())
# }
```

Use `ListQuery` and `MemberQuery` to request explicit pages. Filters have validated
keys and typed operators; the transport URL-encodes their values. Read responses
retain `totalCount`. A short or empty page must not be treated as proof that no
later candidate exists. The caller owns pagination and matching policy. A
restricted record is represented separately from a readable record and must not
be treated as evidence that omitted fields are empty.

## Configuring a workspace

Call `client.config()` to use the same credential, HTTP client, protocol version
and timeouts. Configuration methods return the decoded result and response
metadata. Use `config.with_cancellation(token)` to pass a cancellation token.

This example reads an existing custom type and previews the impact of removing
one named stage. It carries forward the other stage IDs in their existing order.
The return value is the number of records whose stage would be cleared.

```no_run
use lightfield_client::LightfieldClient;
use lightfield_client::config::{
    ApplyMode, ConfigError, ConfigTarget, PipelinePatch, PipelineUpdateResult,
    StagePatch, UpdatePipelineOptions,
};

async fn preview_stage_removal(
    client: &LightfieldClient,
    type_slug: &str,
    pipeline_slug: &str,
    retiring_stage_id: &str,
) -> Result<Option<u64>, ConfigError> {
    let config = client.config();
    let settings = config.custom_type_settings(type_slug, false).await?.data;
    let target = ConfigTarget::Custom { slug: settings.slug };
    let schema = config.definitions(&target, false).await?.data;
    let Some(pipelines) = schema.pipelines() else { return Ok(None) };
    let Some(pipeline) = pipelines.into_iter()
        .find(|p| p.option.slug.as_deref() == Some(pipeline_slug)) else { return Ok(None) };
    if !pipeline.stages.iter().any(|s| s.id == retiring_stage_id) {
        return Ok(None);
    }
    let retained = pipeline.stages.iter().filter(|s| s.id != retiring_stage_id)
        .map(|s| StagePatch::retain(&s.id)).collect();
    let patch = PipelinePatch { stages: Some(retained), ..Default::default() };
    let options = UpdatePipelineOptions { mode: ApplyMode::Preview, force: true };
    let reply = config.update_pipeline(&target, &pipeline.option.id, &patch, options).await?;
    let PipelineUpdateResult::Preview(impact) = reply.data else { unreachable!() };
    Ok(Some(impact.affected_record_count))
}
```

The example returns `None` when a pipeline or stage cannot be identified. A
successful preview ends after one update request. Applying a change requires a
separate call with `ApplyMode::Apply`. Creating or updating an automation
publishes it immediately. This example only constructs a payload for a manual
trigger and requires no credential.

```rust
use lightfield_client::config::{
    AutomationStep, AutomationTrigger, CreateAutomation, SleepDuration, SleepUnit,
};
let automation = CreateAutomation::new(
    "Review renewals",
    vec![AutomationStep::Sleep {
        name: "Wait".into(), duration: SleepDuration::Number(1.into()), unit: SleepUnit::Second,
    }],
    vec![AutomationTrigger::Manual],
);
assert_eq!(serde_json::to_value(&automation).unwrap()["triggers"][0]["type"], "MANUAL");
```

Custom type administration uses `config:read/create/update/delete` scopes for
the corresponding operation. Definition and pipeline writes also need the object’s
read scope. Automations use their own `automations:read/create/update/delete`
scopes. Endpoint availability depends on the workspace entitlement and the API
key creator’s role. Config writes make one transport attempt. On a definitions
error, inspect `ConfigError.issues`, `applied` and `metadata()`: a 409 can carry
a nonempty list of paths that were already written. A missing list means the
service supplied no usable evidence. Use a separate definitions read to reconcile.

## Constructing a write

Stable request envelopes are typed; workspace-defined fields retain their exact
keys and JSON values. `FieldWrite::Omit` removes the key from the request,
`FieldWrite::Clear` produces JSON null, and `FieldWrite::Value` preserves false,
zero, empty text, and arrays. Do not use an omitted field to request a clear.

```rust
use lightfield_client::{CreateRelationship, CreateRequest, FieldWrite, MutationRequest, Target};
use serde_json::{Value, json};

# fn example() -> Result<(), Box<dyn std::error::Error>> {
let mut body = CreateRequest::default();
body.fields.insert("$name".into(), FieldWrite::Value(json!({
    "firstName": "Jo", "lastName": "Reed"
})));
body.fields.insert("$email".into(), FieldWrite::Value(json!(["jo@example.test"])));
body.fields.insert("unmapped".into(), FieldWrite::Omit);
body.relationships.insert("$account".into(), CreateRelationship::One("acc_example".into()));
body.skip_enrichment = Some(true);

let request = MutationRequest::Create {
    target: Target::Contact,
    body,
    // The caller chooses and persists a key before sending a protected intent.
    idempotency_key: Some("550e8400-e29b-41d4-a716-446655440000".into()),
};
request.validate()?;
let json_body = request.body()?.expect("create has a body");
assert!(json_body["fields"].get("unmapped").is_none());

// Parse an exact decimal JSON number without passing through f64.
let number: Value = serde_json::from_str("9007199254740990.25")?;
assert_eq!(number.to_string(), "9007199254740990.25");
# Ok(())
# }
# example().unwrap();
```

`CreateRelationship` supplies a single ID or an ID list. `UpdateRelationship`
expresses add, remove, or single-link replacement, including explicit null only
where the destination permits clearing that relationship. `UpdateRequest`
separates those operations from create links. Normal record updates use HTTP
POST. A custom target carries its object slug on each operation.

The client validates the request envelope and transport inputs. It does not
infer required fields from a workspace, enforce an importer's mapping rules,
resolve related records, or establish that an arbitrary dynamic field is
writable. Applications must validate against current definitions and the
resource's operation rules before calling `submit`. An idempotency header does
not itself prove that an operation supports safe replay.

Run `cargo run --example build_contact` from this crate to print an illustrative
Contact payload. This example reads no credential and makes no request. Its
custom field names are synthetic and must not be sent to a real workspace
without matching definitions.

## Transport and failure contract

Each client call makes at most one HTTP attempt. Internal retries and redirects
are disabled. The caller chooses retry policy and, for an operation that supports
it, retains the same idempotency key and exact request body across attempts. The
client neither creates replacement retry keys nor sleeps through a rate limit.

For a write that requires approval, `client.prepare(&request)?` validates
the operation and encodes its JSON locally. Compare `prepared.body()` with
the approved bytes before calling `prepared.submit().await`. The prepared
handle retains those bytes, the route and the idempotency key for each
explicit submission. The request limit applies to the encoded body of one
HTTP request. The encoder checks the limit as it writes.

Default connection and overall request timeouts are five and thirty seconds.
`ClientConfig` makes timeouts, API version, base URL, and body-size bounds
explicit. The request limit defaults to 32 MiB and the response limit defaults
to 8 MiB. Each accepts 1 byte through 64 MiB. Timeouts must be positive, the
connection timeout cannot exceed the overall timeout, and the overall maximum
is five minutes. HTTPS is required for normal configuration. HTTP loopback servers are
available only through the explicit test-server configuration. Credentials in
URLs, invalid authorization header values, and invalid configuration are
rejected before sending. Normal proxy and certificate handling follow
reqwest/platform defaults; the test-server configuration disables proxies.

Successes retain safe HTTP metadata alongside typed data. Errors distinguish
configuration, transport, decoding/protocol failures, API failures, and explicit
cancellation. API failures preserve safe structured fields and response metadata
needed by the caller, including available retry hints. A response-body read
failure preserves headers already received, even if the body was truncated.
Explicit cancellation also retains metadata when headers have arrived.
Secrets are redacted from
formatted client/configuration/error output. Raw response bodies are not an
authoritative error or recovery record.

A timeout, cancellation, connection drop, or malformed success can happen after
a mutation has committed remotely. Dropping an async request future does not
undo a write. `submit_cancellable` supports an explicit cancellation token, but
it cannot promise rollback. The importer must journal the attempt, reconcile
uncertain outcomes, and own all additional attempts.

## Tests and independent packaging

The minimum supported compiler is currently Rust 1.100. The client crate
owns its dependencies, source, synthetic HTTP fixtures, tests, examples, and this
README. It has no workspace-inherited manifest values or sibling path dependency.

Run these commands from the repository root.

```sh
cargo test --locked
cargo run --example build_contact --locked
cargo package --locked
```

The HTTP tests use a local loopback server and synthetic credentials. They check
actual methods, paths, query encoding, headers, JSON bodies, pagination metadata,
errors, and connection failures. No normal test calls Lightfield. README examples
are compiled as crate documentation tests. The Rust tests run without Node. To check the test inventory as CI does,
use the Node version in `.node-version` and run the following commands.

```sh
node --test scripts/tests/check-test-inventory.test.mjs
node scripts/check-test-inventory.mjs
```

To verify independence, unpack the produced `.crate` archive into a fresh
directory outside the repository, then run `cargo test --locked` and
`cargo run --example build_contact --locked` from the extracted crate directory.
Inspect `cargo tree --edges normal --locked` to confirm the absence of application
and desktop dependencies. The repository and the packaged archive each include
a lockfile.

These offline tests verify the client against recorded protocol contracts.
Service permissions, workspace-specific definitions, and live mutation/replay
behavior require separately authorized tests in an appropriate workspace. This
crate's tests do not claim that live certification has occurred.

Cargo publication is disabled with `publish = false`.

## License

Copyright (c) 2026 Gunmetal Software LLC

You may use this client under either the [MIT License](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.
