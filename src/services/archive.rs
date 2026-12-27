//! Keeps every auction dump as Battle.net sent it, for uses nobody has thought of yet. Each new
//! dump is compressed onto the `archive` disk; with a bucket configured (the `s3` disk) the
//! files are uploaded and then removed, so the folder only holds what hasn't been uploaded yet.

use std::sync::Arc;

use laravel::config::Section;
use laravel::container::singleton;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;
use laravel::{storage, task};
use zesquad_core::archive::dump_key;

use crate::config::auctions::Auctions;
use crate::models::AuctionHouse;

/// zstd level. On a dump-shaped 24 MB of JSON: 13% smaller than gzip in a quarter of a second;
/// level 19 would save another fifth but take 20 seconds.
const LEVEL: i32 = 9;

pub struct Archive {
    enabled: bool,
    upload: bool,
}

#[singleton]
async fn archive(config: Section<Auctions>) -> laravel::Result<Archive> {
    Ok(Archive {
        enabled: config.archive,
        upload: config.has_bucket(),
    })
}

impl Archive {
    /// Keeps `house`'s dump made at `at`, when archiving is on.
    pub async fn save(
        &self,
        house: &AuctionHouse,
        commodities: bool,
        at: i64,
        body: Arc<str>,
    ) -> laravel::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let key = dump_key(*house.region, house.number, commodities, at);
        let compressed =
            task::spawn_blocking(move || zstd::bulk::compress(body.as_bytes(), LEVEL)).await??;

        // Renamed into place when written, so a crash never leaves half a dump.
        storage::disk("archive")?.put(&key, compressed).await
    }

    /// Whether saved dumps are uploaded.
    pub fn has_uploads(&self) -> bool {
        self.enabled && self.upload
    }

    /// Uploads the saved dumps, oldest first, removing each once it's in the bucket. Stops at
    /// the first failure; the rest wait for the next call. Returns how many were uploaded.
    pub async fn upload(&self) -> laravel::Result<usize> {
        if !self.has_uploads() {
            return Ok(0);
        }
        let (waiting, bucket) = (storage::disk("archive")?, storage::disk("s3")?);
        let mut keys: Vec<String> = waiting.all_files("").try_collect().await?;
        keys.retain(|key| key.ends_with(".json.zst"));
        keys.sort();

        for (done, key) in keys.iter().enumerate() {
            bucket
                .put(key, waiting.get(key).await?)
                .await
                .with_context(|| format!("{done} of {} archived dumps uploaded", keys.len()))?;
            waiting.delete(key).await?;

            // The day's folder, once it's empty.
            if let Some((day, _)) = key.rsplit_once('/')
                && waiting.files(day).try_next().await?.is_none()
            {
                waiting.delete_directory(day).await?;
            }
        }

        Ok(keys.len())
    }
}
