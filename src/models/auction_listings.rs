use laravel::db;
use laravel::task;
use zesquad_core::auctions::House;
use zesquad_core::pricing::OnSale;
use zesquad_core::sales::{self, Listing};

/// zstd level for the listings kept: they're rewritten hourly, so fast beats small.
const LEVEL: i32 = 3;

/// The auctions in a house's last stored dumps, to compare the next ones with and to price from:
/// encoded and compressed, a few MB for a big house.
#[derive(Clone, Debug, db::FromRow)]
pub struct AuctionListings {
    /// When Battle.net made the dumps.
    pub taken: i64,
    pub listings: Vec<u8>,
}

impl AuctionListings {
    /// Packs `listings` to keep. Slow for a whole house: call it off the async threads.
    pub fn pack(taken: i64, listings: &[Listing]) -> laravel::Result<Self> {
        Ok(Self {
            taken,
            listings: zstd::bulk::compress(&sales::encode(listings), LEVEL)?,
        })
    }

    /// Slow for a whole house, too.
    pub fn unpack(&self) -> laravel::Result<Vec<Listing>> {
        Ok(sales::decode(&zstd::stream::decode_all(
            self.listings.as_slice(),
        )?)?)
    }

    /// The ones kept from `house`'s last stored snapshot.
    pub async fn last(house: House) -> laravel::Result<Option<Self>> {
        let region = house.region.as_str();

        db::query!(
            "SELECT taken, listings FROM auction_listings
             WHERE region = {region} AND house = {house.id}"
        )
        .select_one_as()
        .await
    }

    /// What's on sale of `items` in `house`'s last stored dumps, and when Battle.net made them;
    /// `None` without listings made at or after `since`, so an old dump never passes for now.
    pub async fn on_sale(
        house: House,
        items: &[u32],
        since: i64,
    ) -> laravel::Result<Option<(i64, OnSale)>> {
        let Some(last) = Self::last(house).await?.filter(|l| l.taken >= since) else {
            return Ok(None);
        };
        let items = items.to_vec();

        task::spawn_blocking(move || Ok(Some((last.taken, OnSale::of(&last.unpack()?, &items)))))
            .await?
    }
}
