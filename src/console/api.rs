use laravel::console::{Console, command};
use laravel::prelude::*;
use serde_json::Value;
use zesquad_core::Region;

use crate::services::battlenet::BattleNet;

/// GET a Battle.net API path with the app token and print the status and body. Read-only.
#[command("api")]
pub async fn api(
    /// Path on the API host, e.g. /data/wow/region/index.
    path: String,
    /// Battle.net namespace, e.g. dynamic-forever-eu.
    #[arg(long, default_value = "profile-forever-eu")]
    namespace: String,
    /// Whose host to ask: eu, us or tw.
    #[arg(long, default_value = "eu")]
    region: Region,
    battlenet: Inject<BattleNet>,
    console: &mut Console,
) -> laravel::Result<()> {
    let response = battlenet.raw(region, &path, &namespace).await?;

    console.line(response.status().to_string());
    match response.json::<Value>() {
        Ok(json) => console.line(serde_json::to_string_pretty(&json)?),
        Err(_) => console.line(response.text()),
    }

    Ok(())
}
