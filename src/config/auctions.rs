use laravel::config::Section;

/// Following auction house prices.
#[derive(Clone, Section)]
pub struct Auctions {
    /// Follow them (EU and US, PVE and PVP, both factions): a snapshot about hourly, kept two
    /// weeks, and daily prices kept for good. Needs Battle.net's credentials.
    #[env("AUCTIONS_ENABLED", default = false)]
    pub enabled: bool,

    /// Keep every auction dump, compressed, on the `archive` disk.
    #[env("AUCTIONS_ARCHIVE", default = false)]
    pub archive: bool,

    /// The bucket the archived dumps are uploaded to; without one they stay on the disk.
    #[env("AWS_BUCKET")]
    pub bucket: Option<String>,
}

impl Auctions {
    /// Whether archived dumps are uploaded.
    pub fn has_bucket(&self) -> bool {
        self.bucket.as_deref().is_some_and(|b| !b.is_empty())
    }
}
