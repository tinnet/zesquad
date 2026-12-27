use laravel::db::{self, Condition};
use laravel::model::{JoinRow, join_row};
use zesquad_core::auctions::ItemPrices;

/// An item's prices in a snapshot.
#[join_row(table = "auction_prices")]
#[derive(db::FromRow)]
pub struct AuctionPrice {
    pub auction_snapshot_id: i64,
    pub item_id: u32,
    pub min_price: u64,
    pub median_price: u64,
    pub quantity: u64,
    pub auctions: u64,
}

impl AuctionPrice {
    /// The rows meeting `condition`, by item. Reads this table alone: a snapshot has thousands,
    /// and whoever wants them seldom needs the items.
    pub(super) async fn read(condition: Condition) -> laravel::Result<Vec<ItemPrices>> {
        let rows: Vec<Self> = db::table(Self::TABLE)
            .filter(condition)
            .order_by(Self::item_id)
            .get()
            .await?;

        Ok(rows.iter().map(ItemPrices::from).collect())
    }
}

impl From<&AuctionPrice> for ItemPrices {
    fn from(price: &AuctionPrice) -> Self {
        Self {
            item: price.item_id,
            min_price: price.min_price,
            median_price: price.median_price,
            quantity: price.quantity,
            auctions: price.auctions,
        }
    }
}
