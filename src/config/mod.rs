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
use site::Site;

/// Says in the log what's off for want of Battle.net's credentials, what was asked for in vain,
/// and what else will go wrong.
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
    let site = config.section::<Site>();
    if config.app.url.starts_with("https://") && site.trusted_proxies.is_empty() {
        tracing::warn!(
            "APP_URL is https, so something in front of zesquad ends TLS: name it in \
             TRUSTED_PROXIES, or redirects lead to http"
        );
    }
    if auctions.archive && !(auctions.enabled && battlenet.is_enabled()) {
        tracing::warn!("auction prices are off, so no dumps are archived");
    }
}
