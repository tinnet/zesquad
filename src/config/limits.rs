use laravel::config::Section;

/// How often one client may do what's slowed down.
#[derive(Clone, Section)]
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
