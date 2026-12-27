use laravel::config::Section;
use laravel::http::middleware::Throttle;

/// How often one person may do what's slowed down.
#[derive(Clone, Copy, Section)]
pub struct Limits {
    /// Starting a login, with Battle.net or the shared password.
    #[env("LIMIT_LOGINS_PER_MINUTE", default = 10)]
    pub logins: u32,

    /// Starting a squad.
    #[env("LIMIT_NEW_SQUADS_PER_HOUR", default = 10)]
    pub new_squads: u32,

    /// Every other form: characters, tags, joining, settings.
    #[env("LIMIT_CHANGES_PER_MINUTE", default = 60)]
    pub changes: u32,

    /// Opening the page of a guild nobody opened before, which makes us ask Battle.net.
    #[env("LIMIT_NEW_GUILDS_PER_HOUR", default = 10)]
    pub new_guilds: u32,
}

impl Limits {
    pub fn throttle_logins(&self) -> Throttle {
        Throttle::per_minute(self.logins).bucket("logins")
    }

    pub fn throttle_new_squads(&self) -> Throttle {
        Throttle::per_hour(self.new_squads).bucket("new-squads")
    }

    pub fn throttle_changes(&self) -> Throttle {
        Throttle::per_minute(self.changes).bucket("changes")
    }

    /// Only for guilds nobody opened before, see the middleware of this name.
    pub fn throttle_new_guilds(&self) -> Throttle {
        Throttle::per_hour(self.new_guilds).bucket("new-guilds")
    }
}
