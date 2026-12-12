//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};
use lightfield_client::ClientError;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let body = json!({"error":{"type":"rate_limit_error","code":"rate_limit_exceeded","message":"Slow down"}});
    let server = Server::new([Action::raw(429, body.to_string()).header("Retry-After", "30")]);
    match server.client().validate_auth().await {
        Err(ClientError::Api { metadata, .. }) if metadata.status == 429 => {
            // Hand the raw hint to your scheduler. Do not retry in a tight loop.
            println!("Rate limited. Retry-After: {:?}", metadata.retry_after);
            assert_eq!(metadata.retry_after.as_deref(), Some("30"));
        }
        Err(other) => return Err(other.into()),
        Ok(_) => return Err("Expected a simulated rate limit".into()),
    }
    assert_eq!(server.requests().len(), 1);
    Ok(())
}
