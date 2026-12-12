//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};
use lightfield_client::{Record, Target};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::new([
        Action::json(common::record("con_a")),
        Action::json(json!({"id":"con_b","restricted":{"name":"Example","reason":"NO_ACCESS"}})),
    ]);
    let client = server.client();
    for id in ["con_a", "con_b"] {
        match client.retrieve(&Target::Contact, id).await?.data {
            Record::Readable(contact) => println!("{id}: {} visible fields", contact.fields.len()),
            Record::Restricted { .. } => println!("{id}: access restricted"),
        }
    }
    Ok(())
}
