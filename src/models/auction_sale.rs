use laravel::model::join_row;

/// What an item sold from one snapshot of a house to the next, estimated (see
/// [`zesquad_core::sales`]).
#[join_row(table = "auction_sales")]
pub struct AuctionSale {
    pub auction_snapshot_id: i64,
    pub item_id: u32,
    pub sold: u64,
    pub value: u64,
    /// The dearest unit sold; 0 when none had a price.
    pub high: u64,
}
