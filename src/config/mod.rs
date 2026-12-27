mod app;
pub mod auctions;
mod cache;
pub mod database;
mod filesystems;
pub mod limits;
mod server;
pub mod services;
mod session;
pub mod site;
mod social;

use auctions::Auctions;
use services::BattleNet;

/// Says in the log what's off for want of Battle.net's credentials, and what was asked for in
/// vain.
pub fn warn_of_gaps() {
    let config = laravel::config();
    let auctions = config.section::<Auctions>();
    let battlenet = config.section::<BattleNet>();

    if !battlenet.is_enabled() {
        tracing::warn!("no Battle.net credentials: Armory lookups are off");
        if battlenet.login {
            tracing::warn!("BATTLENET_LOGIN needs Battle.net credentials: logging in is off");
        }
        if auctions.enabled {
            tracing::warn!("AUCTIONS_ENABLED needs Battle.net credentials: auction prices are off");
        }
    }
    if auctions.archive && !(auctions.enabled && battlenet.is_enabled()) {
        tracing::warn!("auction prices are off, so no dumps are archived");
    }
}
