//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::new([Action::json(common::auth(true))]);
    let auth = server.client().validate_auth().await?.data;
    if !auth.active || auth.token_type != "api_key" {
        return Err("Expected an active API key".into());
    }
    println!("Active API key for subject type {}", auth.subject_type);
    Ok(())
}
