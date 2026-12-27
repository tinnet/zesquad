use laravel::auth::social::{Driver, Error, Profile, Tokens};
use laravel::http::client;
use serde_json::Value;
use zesquad_core::account::parse_userinfo;

/// Logging in with Battle.net. zesquad asks for the `openid` scope only, which gives the
/// account id and BattleTag and nothing else.
pub struct BattleNetLogin {
    pub url: String,
}

impl Driver for BattleNetLogin {
    fn authorize_url(&self) -> String {
        format!("{}/authorize", self.url)
    }

    fn token_url(&self) -> String {
        format!("{}/token", self.url)
    }

    fn scopes(&self) -> &[&str] {
        &["openid"]
    }

    async fn user(&self, tokens: &Tokens<'_>) -> Result<Profile, Error> {
        let raw: Value = client::get(format!("{}/userinfo", self.url))
            .token(tokens.access_token())
            .ensure_successful()
            .await
            .and_then(|response| response.json())
            .map_err(|error| Error::Provider(error.to_string()))?;
        let identity = parse_userinfo(&raw)
            .ok_or_else(|| Error::Provider("no account id or BattleTag".to_owned()))?;

        Ok(Profile {
            id: identity.id,
            nickname: Some(identity.battletag),
            name: None,
            email: None,
            avatar: None,
            raw,
        })
    }
}
