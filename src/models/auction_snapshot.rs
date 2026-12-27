use laravel::db::Condition;
use laravel::model::{BelongsToMany, model};
use laravel::time::Timestamp;
use zesquad_core::auctions::ItemPrices;

use super::{AuctionPrice, AuctionSale, Item};

/// What was on sale in a house at one time, about hourly, and what sold since the one before.
#[model]
pub struct AuctionSnapshot {
    pub id: i64,
    pub auction_house_id: i64,
    pub taken_at: Timestamp,
    pub items_count: u64,
    /// The seconds since the snapshot it was compared with; `None` when it wasn't compared.
    pub compared: Option<i64>,
    /// Units the whole house sold in that time.
    pub sold: Option<u64>,

    #[belongs_to_many]
    pub items: BelongsToMany<Item, AuctionPrice>,
    #[belongs_to_many]
    pub sold_items: BelongsToMany<Item, AuctionSale>,
}

impl AuctionSnapshot {
    /// Taken at `at` (seconds since the epoch) or later.
    pub fn since(at: i64) -> laravel::Result<Condition> {
        Ok(Self::taken_at.ge(Timestamp::from_second(at)?))
    }

    /// Taken before `at`.
    pub fn before(at: i64) -> laravel::Result<Condition> {
        Ok(Self::taken_at.lt(Timestamp::from_second(at)?))
    }

    /// Every item's prices in it.
    pub async fn prices(&self) -> laravel::Result<Vec<ItemPrices>> {
        AuctionPrice::read(AuctionPrice::auction_snapshot_id.eq(self.id)).await
    }

    /// The prices of those `items` it has.
    pub async fn prices_of(&self, items: &[u32]) -> laravel::Result<Vec<ItemPrices>> {
        let of_items = AuctionPrice::item_id.is_in(items);

        AuctionPrice::read(AuctionPrice::auction_snapshot_id.eq(self.id) & of_items).await
    }
}
