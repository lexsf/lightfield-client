//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};
use lightfield_client::config::{
    ApplyMode, ConfigTarget, PipelinePatch, PipelineUpdateResult, UpdatePipelineOptions,
};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::new([Action::json(json!({"affectedRecordCount":2}))]);
    let patch = PipelinePatch {
        name: Some("Renewals".into()),
        ..Default::default()
    };
    let options = UpdatePipelineOptions {
        mode: ApplyMode::Preview,
        force: false,
    };
    let response = server
        .client()
        .config()
        .update_pipeline(&ConfigTarget::Opportunity, "renewals", &patch, options)
        .await?;
    let PipelineUpdateResult::Preview(impact) = response.data else {
        return Err("Expected preview".into());
    };
    println!("Preview affects {} records", impact.affected_record_count);
    assert!(server.only_request().path.ends_with("?dryRun=true"));
    Ok(())
}
