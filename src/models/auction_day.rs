use laravel::db;
use laravel::model::{BelongsToMany, JoinRow, model};
use zesquad_core::market::DayPrice;

use super::{AuctionDayPrice, AuctionDaySale, Item};

/// A house's finished day (UTC): its snapshots condensed to a row of prices and sales per item,
/// kept for good.
#[model]
pub struct AuctionDay {
    pub id: i64,
    pub auction_house_id: i64,
    /// Counted from the epoch.
    pub day: i64,
    /// How many of its seconds were compared, so its sales can be read as a rate.
    pub compared: Option<i64>,

    #[belongs_to_many]
    pub items: BelongsToMany<Item, AuctionDayPrice>,
    #[belongs_to_many]
    pub sold_items: BelongsToMany<Item, AuctionDaySale>,
}

impl AuctionDay {
    /// The typical price of every item that day, with its auctions and units sold. Reads the two
    /// tables alone: its items come with their documents, thousands of them.
    pub async fn prices(&self) -> laravel::Result<Vec<DayPrice>> {
        let rows: Vec<(u32, u64, u64, u64, u64, Option<u64>)> = db::table(AuctionDayPrice::TABLE)
            .left_join(
                AuctionDaySale::TABLE,
                AuctionDaySale::auction_day_id.eq(AuctionDayPrice::auction_day_id)
                    & AuctionDaySale::item_id.eq(AuctionDayPrice::item_id),
            )
            .filter(AuctionDayPrice::auction_day_id.eq(self.id))
            .select((
                AuctionDayPrice::item_id,
                AuctionDayPrice::median_price,
                AuctionDayPrice::quantity,
                AuctionDayPrice::snapshots,
                AuctionDayPrice::auctions,
                AuctionDaySale::sold,
            ))
            .get()
            .await?;

        Ok(rows
            .into_iter()
            .map(
                |(item, median, quantity, snapshots, auctions, sold)| DayPrice {
                    item,
                    median,
                    quantity,
                    snapshots,
                    auctions,
                    sold: sold.unwrap_or_default(),
                },
            )
            .collect())
    }
}
