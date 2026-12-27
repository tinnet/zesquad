use laravel::db;
use zesquad_core::auctions::House;
use zesquad_core::sales::{ItemSales, Sales};

/// Units sold from one snapshot of a house to the next, estimated.
pub struct AuctionSales;

impl AuctionSales {
    /// `house`'s sales of every item since `since`, by item; `seconds` is how much of that time
    /// was compared.
    pub async fn since(house: House, since: i64) -> laravel::Result<Sales> {
        let region = house.region.as_str();
        let rows = db::query!(
            "SELECT item, SUM(sold), SUM(value) FROM auction_sales
             WHERE region = {region} AND house = {house.id} AND at >= {since}
             GROUP BY item ORDER BY item"
        )
        .select_as()
        .await?;

        summed(house, since, rows).await
    }

    /// [`Self::since`], of `items` only.
    pub async fn of_items(house: House, items: &[u32], since: i64) -> laravel::Result<Sales> {
        if items.is_empty() {
            return Ok(Sales::default());
        }
        let region = house.region.as_str();
        let rows = db::query!(
            "SELECT item, SUM(sold), SUM(value) FROM auction_sales
             WHERE region = {region} AND house = {house.id} AND at >= {since}
               AND item IN ({...items})
             GROUP BY item ORDER BY item"
        )
        .select_as()
        .await?;

        summed(house, since, rows).await
    }

    /// The dearest unit of `item` sold in each comparison since `since`, in `house`: how far up
    /// its listings buying reached, an hour at a time.
    pub async fn reach(house: House, item: u32, since: i64) -> laravel::Result<Vec<u64>> {
        let region = house.region.as_str();

        // Looked up by key in each snapshot, like the item's history: a few hundred lookups.
        db::query!(
            "SELECT x.high
             FROM auction_snapshot_times t
             JOIN auction_sales x
               ON x.region = t.region AND x.house = t.house AND x.at = t.at AND x.item = {item}
             WHERE t.region = {region} AND t.house = {house.id} AND t.at >= {since}
               AND x.high > 0"
        )
        .select_as()
        .await
    }
}

async fn summed(house: House, since: i64, rows: Vec<(u32, u64, u64)>) -> laravel::Result<Sales> {
    let region = house.region.as_str();
    let seconds: Option<i64> = db::query!(
        "SELECT COALESCE(SUM(compared), 0) FROM auction_snapshot_times
         WHERE region = {region} AND house = {house.id} AND at >= {since}"
    )
    .scalar()
    .await?;

    Ok(Sales {
        seconds: seconds.unwrap_or_default(),
        items: rows
            .into_iter()
            .map(|(item, sold, value)| ItemSales {
                item,
                sold,
                value,
                // Summed over many comparisons: not kept.
                high: 0,
            })
            .collect(),
    })
}
