//! Synthetic responses on loopback only. No Lightfield credential is needed.
#[path = "../tests/common/mod.rs"]
mod common;

use common::{Action, Server};
use lightfield_client::{ListQuery, Target};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = Server::new([
        Action::json(json!({"data":[{"label":"Subscriptions","objectType":"subscriptions"}]})),
        Action::json(json!({"data":[common::record("sub_example")],"totalCount":1})),
    ]);
    let client = server.client();
    let catalog = client.list_custom_types().await?.data;
    for object in catalog.data {
        let target = Target::Custom {
            slug: object.object_type,
        };
        let page = client.list(&target, &ListQuery::default()).await?.data;
        println!("{}: {} total", object.label, page.total_count);
    }
    Ok(())
}
