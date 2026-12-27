use laravel::config::Section;

/// zesquad's own settings.
#[derive(Clone, Section)]
pub struct Site {
    /// Password everyone must enter before seeing any squad. Empty or unset: no password.
    #[env("SITE_PASSWORD")]
    pub password: Option<String>,

    /// Region new squads start in (eu, us or tw).
    #[env("SITE_REGION", default = "eu")]
    pub region: String,

    /// The reverse proxies whose `X-Forwarded-*` headers are believed, as networks, or `*` for
    /// whatever connects. Without a proxy, leave it empty: clients could claim any address.
    #[env("TRUSTED_PROXIES", separator = ",")]
    pub trusted_proxies: Vec<String>,

    /// Draw item icons, fetched from Blizzard, on link-preview cards.
    #[env("SITE_CARD_ICONS", default = true)]
    pub card_icons: bool,
}

impl Site {
    /// The shared password, when one is set.
    pub fn password(&self) -> Option<&str> {
        self.password.as_deref().filter(|p| !p.is_empty())
    }

    /// The region new squads start in.
    pub fn region(&self) -> laravel::Result<zesquad_core::Region> {
        Ok(self.region.parse()?)
    }
}
