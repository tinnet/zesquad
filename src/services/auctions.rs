//! Follows the auction houses: a snapshot of each about hourly, condensed into daily prices, and
//! the details (names) of the items seen there. One tick a minute (see `app.rs`), beside the
//! Armory's, so a slow dump never holds up a character.

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use laravel::container::singleton;
use laravel::prelude::*;
use laravel::task;
use zesquad_core::auctions::{self, House, Snapshot};
use zesquad_core::items::{self, Source};
use zesquad_core::sales::{self, Listing, Sales};

use super::archive::Archive;
use super::battlenet::{BattleNet, Dump, Lookup, RateLimited};
use super::rankings;
use crate::models::{
    AuctionDay, AuctionHouse, AuctionListings, AuctionSnapshot, Item, Turnover, UnixTime,
};

/// How often a house is asked for. Battle.net updates the dumps about hourly at times of its
/// own, so a dump is fetched up to four times an hour; one that hasn't changed isn't stored.
const CHECK_EVERY: i64 = 15 * 60;
/// Whole days of snapshots kept; older days are only kept condensed.
pub const KEEP_DAYS: i64 = 14;
/// Items asked about per round, at most two requests each, and as many icons, one each: the
/// first 7,600 or so take about an hour, at most 21,600 requests, within Battle.net's 36,000 an
/// hour.
const ITEMS_PER_ROUND: u32 = 120;
/// How long before asking again about an item no item data had: Forever's grows with patches.
const ASK_MISSING_AGAIN: i64 = 7 * 24 * 60 * 60;
/// And about one whose ask failed.
const ASK_FAILED_AGAIN: i64 = 60 * 60;

pub struct AuctionFollower {
    battlenet: Arc<BattleNet>,
    archive: Arc<Archive>,
}

#[singleton]
async fn auction_follower(
    battlenet: Inject<BattleNet>,
    archive: Inject<Archive>,
) -> laravel::Result<AuctionFollower> {
    Ok(AuctionFollower {
        battlenet: battlenet.into(),
        archive: archive.into(),
    })
}

/// A round of following: every house that's due, then what follows from it. One part failing
/// doesn't stop the others.
pub async fn follow_auctions(follower: Inject<AuctionFollower>) {
    for house in auctions::followed() {
        report(follower.check(house).await);
    }
    for region in auctions::REGIONS {
        report(rankings::refresh(region).await.map(drop));
    }
    report(follower.learn_items().await);
    report(follower.learn_icons().await);
    report(follower.archive.upload().await.map(drop));
}

fn report(result: laravel::Result<()>) {
    if let Err(error) = result {
        laravel::report(error);
    }
}

/// A house's dumps, read.
struct Fetched {
    snapshot: Snapshot,
    /// Every auction, sorted by id.
    listings: Vec<Listing>,
    /// When Battle.net made the dumps, from their `Last-Modified`.
    taken: Option<i64>,
    /// Battle.net said both dumps were new: neither was fetched again only to make a whole
    /// snapshot, so both follow on from the last ones stored.
    both_new: bool,
    items_modified: Option<String>,
    commodities_modified: Option<String>,
}

impl AuctionFollower {
    /// Fetches a house if it's due, then condenses and prunes its snapshots.
    async fn check(&self, house: House) -> laravel::Result<()> {
        let now = UnixTime::now().0;
        let checked = AuctionHouse::of(house).await?.checked_at;

        if checked.is_none_or(|at| now - at >= CHECK_EVERY) {
            self.update(house, now).await?;
        }
        AuctionDay::condense(house, now, KEEP_DAYS).await
    }

    /// Fetches a house now and stores a snapshot if its dumps changed, with what sold since the
    /// last one. Fails only on database errors; Battle.net's are stored for the house instead.
    #[tracing::instrument(name = "auction house update", skip_all, fields(region = %house.region, house = house.id))]
    pub async fn update(&self, house: House, now: i64) -> laravel::Result<()> {
        let last = AuctionHouse::of(house).await?;

        match self.fetch(house, &last, now).await {
            Ok(None) => AuctionHouse::checked(house, now, None).await,
            Ok(Some(fetched)) => store(house, now, fetched).await,
            Err(error) => {
                let error = format!("{error:#}");
                tracing::warn!(region = %house.region, house = house.id, "auction house fetch failed: {error}");
                AuctionHouse::checked(house, now, Some(&error)).await
            }
        }
    }

    /// Both dumps of a house read; `None` when neither changed since `last`. Each is asked for
    /// with `If-Modified-Since`, which Battle.net answers with a 304 and no body when the dump
    /// hasn't changed: polite, and saves downloading megabytes three checks out of four.
    async fn fetch(
        &self,
        house: House,
        last: &AuctionHouse,
        now: i64,
    ) -> laravel::Result<Option<Fetched>> {
        let ask = async |commodities, since: Option<&str>| {
            self.battlenet
                .auctions(house.region, house.id, commodities, since)
                .await
        };
        let items = ask(false, last.items_modified.as_deref()).await?;
        let commodities = ask(true, last.commodities_modified.as_deref()).await?;

        // Only dumps Battle.net says are new get archived, not one fetched again below.
        let new = (
            matches!(items, Dump::Changed { .. }),
            matches!(commodities, Dump::Changed { .. }),
        );
        let (items, commodities) = match (items, commodities) {
            (Dump::NotModified, Dump::NotModified) => return Ok(None),
            // A snapshot needs both: ask again, unconditionally, for the one that didn't change.
            (items, Dump::NotModified) => (items, ask(true, None).await?),
            (Dump::NotModified, commodities) => (ask(false, None).await?, commodities),
            both => both,
        };
        let (
            Dump::Changed {
                body: items,
                last_modified: items_modified,
            },
            Dump::Changed {
                body: commodities,
                last_modified: commodities_modified,
            },
        ) = (items, commodities)
        else {
            return Err(laravel::Error::msg(
                "Battle.net answered 304 to a request without If-Modified-Since",
            ));
        };
        let (items, commodities): (Arc<str>, Arc<str>) = (items.into(), commodities.into());
        let items_at = items_modified.as_deref().and_then(unix_time);
        let commodities_at = commodities_modified.as_deref().and_then(unix_time);

        // Before reading them, so a dump in a shape we don't understand is kept too.
        for (is_new, is_commodities, body, at) in [
            (new.0, false, &items, items_at),
            (new.1, true, &commodities, commodities_at),
        ] {
            if is_new {
                let at = at.unwrap_or(now);
                let saved = self
                    .archive
                    .save(house, is_commodities, at, Arc::clone(body))
                    .await;
                report(saved);
            }
        }

        // Reading 50 MB of JSON takes a while; keep it off the threads serving pages.
        let (snapshot, listings) =
            task::spawn_blocking(move || auctions::read(&[&items, &commodities]))
                .await?
                .context("Battle.net sent auctions in an unexpected shape")?;

        Ok(Some(Fetched {
            snapshot,
            listings,
            taken: items_at.max(commodities_at),
            both_new: new.0 && new.1,
            items_modified,
            commodities_modified,
        }))
    }

    /// Asks Battle.net about the items due. Stops at the first failure, which is likely to hit
    /// the rest too. A 429 isn't the item's fault, so it isn't stored: the round just stops, and
    /// nothing is sent until the `Retry-After` has passed.
    pub async fn learn_items(&self) -> laravel::Result<()> {
        let now = UnixTime::now().0;
        let (missing, failed) = (now - ASK_MISSING_AGAIN, now - ASK_FAILED_AGAIN);

        for id in Item::due(missing, failed, ITEMS_PER_ROUND).await? {
            let Some(asked) = asked(id, self.item(id).await) else {
                break;
            };
            let stop = asked.is_err();
            Item::store_details(id, now, asked).await?;
            if stop {
                break;
            }
        }

        Ok(())
    }

    /// Asks Battle.net for the icons due, like [`Self::learn_items`].
    pub async fn learn_icons(&self) -> laravel::Result<()> {
        let now = UnixTime::now().0;
        let (missing, failed) = (now - ASK_MISSING_AGAIN, now - ASK_FAILED_AGAIN);

        for id in Item::icons_due(missing, failed, ITEMS_PER_ROUND).await? {
            let Some(asked) = asked(id, self.battlenet.item_media(items::REGION, id).await) else {
                break;
            };
            let stop = asked.is_err();
            let icon = asked.and_then(|media| match media {
                Lookup::Found(json) => items::icon(&json)
                    .map_err(|error| format!("media in an unexpected shape: {error}")),
                Lookup::NotFound => Ok(None),
            });
            Item::store_icon(id, now, icon).await?;
            if stop {
                break;
            }
        }

        Ok(())
    }

    /// An item, where it was found and its document: Forever's item data first, then Classic's.
    /// `None` when neither has a usable one: a document we can't read (one without a name, say)
    /// counts as not there.
    async fn item(&self, id: u32) -> laravel::Result<Option<(items::Item, Source, String)>> {
        for source in Source::ALL {
            if let Lookup::Found(json) = self.battlenet.item(items::REGION, id, source).await? {
                let json = json.to_string();
                match items::parse(&json) {
                    Ok(item) => return Ok(Some((item, source, json))),
                    Err(error) => {
                        tracing::debug!(item = id, source = source.as_str(), "unusable: {error}");
                    }
                }
            }
        }

        Ok(None)
    }
}

/// An answer about item `id`, or why there's none, to store; `None` while Battle.net asks us to
/// wait.
fn asked<T>(id: u32, answer: laravel::Result<T>) -> Option<Result<T, String>> {
    match answer {
        Ok(answer) => Some(Ok(answer)),
        Err(error) if error.downcast_ref::<RateLimited>().is_some() => None,
        Err(error) => {
            let error = format!("{error:#}");
            tracing::warn!(item = id, "item lookup failed: {error}");
            Some(Err(error))
        }
    }
}

/// Stores a house's snapshot with what sold since the one before.
async fn store(house: House, now: i64, fetched: Fetched) -> laravel::Result<()> {
    let Fetched {
        snapshot,
        listings,
        taken,
        both_new,
        ..
    } = fetched;
    let before = AuctionListings::last(house).await?.filter(|_| both_new);
    let taken = taken.unwrap_or(now);
    let (listings, sales) = task::spawn_blocking(move || -> laravel::Result<_> {
        let sales = before.and_then(|before| sold_since(&before, &listings, taken));

        Ok((AuctionListings::pack(taken, &listings)?, sales))
    })
    .await??;

    let turnover = Turnover {
        listings: &listings,
        sales: sales.as_ref(),
    };
    let stored = AuctionSnapshot::store(house, now, &snapshot, Some(turnover)).await?;
    AuctionHouse::set_modified(
        house,
        fetched.items_modified.as_deref(),
        fetched.commodities_modified.as_deref(),
    )
    .await?;

    tracing::info!(
        region = %house.region, house = house.id, items = snapshot.items.len(), stored,
        compared = sales.is_some(), "auction house checked"
    );

    Ok(())
}

/// Compares `listings`, made at `taken`, with the ones kept from the last snapshot. Kept
/// listings that can't be read (from an older format, say) are only logged: the next snapshot
/// compares.
fn sold_since(before: &AuctionListings, listings: &[Listing], taken: i64) -> Option<Sales> {
    match before.unpack() {
        Ok(then) => sales::compare(&then, listings, taken - before.taken),
        Err(error) => {
            tracing::warn!("kept auction listings unreadable: {error:#}");
            None
        }
    }
}

/// An HTTP date as seconds since the epoch.
fn unix_time(date: &str) -> Option<i64> {
    let at = httpdate::parse_http_date(date).ok()?;

    i64::try_from(at.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}
