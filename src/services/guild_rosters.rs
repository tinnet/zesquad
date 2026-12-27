//! What the Armory said about guilds, parsed. A guild's page asks every 3 seconds while a
//! lookup runs and again for every filter, so documents are only read and parsed again once
//! newer ones are stored.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::container::singleton;
use zesquad_core::refresh::Status;

use crate::models::{Guild, GuildData, GuildKey, UnixTime};

/// When the documents were fetched, and the status, which tells apart two fetches in the same
/// second that stored different results (found, then not found).
type Version = (UnixTime, Status);

/// One entry per guild ever shown.
#[derive(Default)]
pub struct GuildRosters(Mutex<HashMap<GuildKey, (Version, Arc<GuildData>)>>);

#[singleton]
async fn guild_rosters() -> laravel::Result<GuildRosters> {
    Ok(GuildRosters::default())
}

impl GuildRosters {
    /// What the stored documents of `guild` say; empty before its first fetch.
    pub async fn of(&self, key: &GuildKey, guild: &Guild) -> laravel::Result<Arc<GuildData>> {
        let Some(fetched_at) = guild.fetched_at else {
            return Ok(Arc::default());
        };
        let version = (fetched_at, guild.status());
        if let Some(data) = self.kept(key, version) {
            return Ok(data);
        }

        let data = Arc::new(Guild::load(key).await?);
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone(), (version, Arc::clone(&data)));

        Ok(data)
    }

    fn kept(&self, key: &GuildKey, version: Version) -> Option<Arc<GuildData>> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        kept.get(key)
            .filter(|(of, _)| *of == version)
            .map(|(_, data)| Arc::clone(data))
    }
}
