use laravel::model::join_row;

/// An item's prices over a day, from that day's snapshots (see
/// [`zesquad_core::auctions::DailyPrices`]).
#[join_row(table = "auction_day_prices")]
pub struct AuctionDayPrice {
    pub auction_day_id: i64,
    pub item_id: u32,
    pub min_price: u64,
    pub median_price: u64,
    pub low_price: u64,
    pub max_price: u64,
    pub quantity: u64,
    pub auctions: u64,
    pub snapshots: u64,
}
