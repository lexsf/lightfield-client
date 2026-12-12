//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};
use lightfield_client::{ListQuery, Target};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::new([Action::json(json!({
        "data":[common::record("acc_example")], "totalCount":1
    }))]);
    let page = server
        .client()
        .list(&Target::Account, &ListQuery::default())
        .await?
        .data;
    println!(
        "{} returned out of {} positions",
        page.data.len(),
        page.total_count
    );
    for account in page.data {
        println!(
            "Account {} restricted={}",
            account.id(),
            account.is_restricted()
        );
    }
    Ok(())
}
