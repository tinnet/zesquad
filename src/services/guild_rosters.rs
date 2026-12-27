//! What the Armory said about guilds, parsed. A guild's page asks every 3 seconds while a
//! lookup runs and again for every filter, so documents are only read and parsed again once
//! newer ones are stored: a big roster is most of a megabyte.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::container::singleton;
use laravel::time::Timestamp;
use zesquad_core::guild::{self, Endpoint, Member};

use crate::models::{Guild, GuildDocument};

/// By guild id, with when the documents were fetched. One entry per guild ever shown.
#[derive(Default)]
pub struct GuildRosters(Mutex<HashMap<i64, (Timestamp, Arc<GuildData>)>>);

/// What a guild's stored documents add up to.
#[derive(Debug, Default)]
pub struct GuildData {
    pub guild: guild::Guild,
    pub members: Vec<Member>,
    /// The Armory has answered for this guild (kept through a failed refresh).
    pub answered: bool,
}

#[singleton]
async fn guild_rosters() -> laravel::Result<GuildRosters> {
    Ok(GuildRosters::default())
}

impl GuildRosters {
    /// What the stored documents of `guild` say; empty before its first fetch.
    pub async fn of(&self, guild: &Guild) -> laravel::Result<Arc<GuildData>> {
        let Some(fetched_at) = guild.fetched_at else {
            return Ok(Arc::default());
        };
        if let Some(data) = self.kept(guild.id, fetched_at) {
            return Ok(data);
        }

        let data = Arc::new(GuildData::new(&guild.documents().get().await?));
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(guild.id, (fetched_at, Arc::clone(&data)));

        Ok(data)
    }

    fn kept(&self, id: i64, fetched_at: Timestamp) -> Option<Arc<GuildData>> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        kept.get(&id)
            .filter(|(of, _)| *of == fetched_at)
            .map(|(_, data)| Arc::clone(data))
    }
}

impl GuildData {
    fn new(documents: &[GuildDocument]) -> Self {
        let mut data = Self::default();
        for document in documents {
            match *document.endpoint {
                Endpoint::Guild => {
                    data.guild = guild::Guild::parse(&document.body);
                    data.answered = true;
                }
                Endpoint::Roster => data.members = guild::roster(&document.body),
            }
        }

        data
    }
}
