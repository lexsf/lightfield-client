//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};
use lightfield_client::{ListQuery, Target};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::new([
        Action::json(json!({"data":[], "totalCount":3})),
        Action::json(json!({"data":[common::record("con_last")], "totalCount":3})),
    ]);
    let client = server.client();
    let mut query = ListQuery::new(2, 0)?;
    let mut visible = 0;
    loop {
        let page = client.list(&Target::Contact, &query).await?.data;
        println!(
            "Offset {} returned {} records",
            query.offset(),
            page.data.len()
        );
        visible += page.data.iter().filter(|r| !r.is_restricted()).count();
        let Some(next) = query.advance(page.total_count) else {
            break;
        };
        query = next;
    }
    assert_eq!(visible, 1);
    Ok(())
}
