use laravel::model::model;
use laravel::task;
use laravel::time::Timestamp;
use zesquad_core::pricing::OnSale;
use zesquad_core::sales::{self, Listing};

/// zstd level for the listings kept: they're rewritten hourly, so fast beats small.
const LEVEL: i32 = 3;

/// The auctions in a house's last stored dumps, to compare the next ones with and to price from:
/// encoded and compressed, a few MB for a big house.
#[model(table = "auction_listings")]
pub struct AuctionListings {
    pub id: i64,
    pub auction_house_id: i64,
    /// When Battle.net made the dumps.
    pub taken_at: Timestamp,
    pub listings: Vec<u8>,
}

impl AuctionListings {
    /// Packs `listings` to keep. Slow for a whole house: call it off the async threads.
    pub fn pack(listings: &[Listing]) -> laravel::Result<Vec<u8>> {
        Ok(zstd::bulk::compress(&sales::encode(listings), LEVEL)?)
    }

    /// Slow for a whole house, too.
    pub fn unpack(&self) -> laravel::Result<Vec<Listing>> {
        Ok(sales::decode(&zstd::stream::decode_all(
            self.listings.as_slice(),
        )?)?)
    }

    /// What's on sale of `items`, and when Battle.net made the dumps.
    pub async fn on_sale(self, items: &[u32]) -> laravel::Result<(i64, OnSale)> {
        let items = items.to_vec();

        task::spawn_blocking(move || {
            let on_sale = OnSale::of(&self.unpack()?, &items);
            Ok((self.taken_at.as_second(), on_sale))
        })
        .await?
    }
}
