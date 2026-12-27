use laravel::model::join_row;

/// What an item sold over a day.
#[join_row(table = "auction_day_sales")]
pub struct AuctionDaySale {
    pub auction_day_id: i64,
    pub item_id: u32,
    pub sold: u64,
    pub value: u64,
}
