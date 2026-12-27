use laravel::config::app::App;
use laravel::config::social::Social;
use laravel::config::{self, Env};

/// Battle.net sends people back to `/auth/callback`, not to the framework's
/// `/auth/battlenet/callback`, and always on `APP_URL`'s host, whatever the request says.
#[config::section]
fn social(env: &Env) -> Social {
    let mut social = Social::from_env(env);

    if let Some(battlenet) = social.clients.get_mut("battlenet") {
        battlenet.redirect = Some(format!("{}/auth/callback", App::from_env(env).url));
    }

    social
}
