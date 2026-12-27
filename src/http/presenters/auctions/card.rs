//! An item's link-preview card.

use laravel::task;
use zesquad_core::auctions::{self, House, ItemPrices, Money};
use zesquad_core::sales::{self, Sales};
use zesquad_core::sparkline::sparkline;
use zesquad_core::time_of_day::Zone;
use zesquad_core::{card, market};

use super::{PRICE_DAYS, sold_a_day};
use crate::models::{AuctionSales, AuctionSnapshot, KnownItem, PricePoint, UnixTime};

/// Item `id`'s card in `house` as of its snapshot at `at` (0 when it's in none).
pub fn item_card_path(id: u32, house: House, at: i64) -> String {
    format!(
        "/auctions/items/{id}/card.png?region={}&house={}&at={at}",
        house.region.as_str(),
        house.id
    )
}

/// Item `id`'s card in `house`, whose latest prices of it are `latest`.
pub struct ItemCard {
    pub id: u32,
    pub house: House,
    latest: Option<(i64, ItemPrices)>,
}

impl ItemCard {
    /// The card as of the house's latest snapshot with the item.
    pub async fn latest(id: u32, house: House) -> laravel::Result<Self> {
        let latest = AuctionSnapshot::item_now(house, id).await?;

        Ok(Self { id, house, latest })
    }

    /// When its snapshot was taken; 0 when it's in none.
    pub fn at(&self) -> i64 {
        self.latest.map_or(0, |(at, _)| at)
    }

    pub fn path(&self) -> String {
        item_card_path(self.id, self.house, self.at())
    }

    /// Draws it for `found`, the item when its name is known, with room for its icon if
    /// there's one.
    pub async fn draw(&self, found: Option<&KnownItem>, icon: bool) -> laravel::Result<String> {
        let since = UnixTime::now().0 - PRICE_DAYS * auctions::DAY;
        let ids = [self.id];
        let (series, sold) = task::try_join!(
            AuctionSnapshot::series(self.house, &ids, since),
            AuctionSales::of_items(self.house, &ids, since),
        )?;

        Ok(card::item(&item_card_of(
            self.id,
            self.house,
            found,
            self.latest,
            (&series, &sold),
            icon,
        )))
    }
}

/// What item `id`'s card shows: its `latest` prices in `house`, and its prices and sales since
/// a week ago.
fn item_card_of(
    id: u32,
    house: House,
    found: Option<&KnownItem>,
    latest: Option<(i64, ItemPrices)>,
    (series, sold): (&[PricePoint], &Sales),
    icon: bool,
) -> card::ItemCard {
    let points: Vec<(i64, u64)> = series.iter().map(|p| (p.at, p.median)).collect();
    let change = points.last().and_then(|&(last_at, last)| {
        let &(_, before) = points
            .iter()
            .rev()
            .find(|&&(at, _)| at <= last_at - auctions::DAY)?;
        Some((market::change(before, last), last >= before))
    });
    let mut facts = Vec::new();
    if let Some(n) = sold_a_day(sold, id).map(sales::rate) {
        let about = if n.starts_with('<') { "" } else { "≈" };
        facts.push(format!("{about}{n} sold a day"));
    }
    if let Some((_, p)) = latest {
        facts.push(format!("{} on sale", p.quantity));
    }
    let line = match (points.first(), points.last()) {
        (Some(&(from, _)), Some(_)) => sparkline(
            &points,
            from.min(UnixTime::now().0 - PRICE_DAYS * auctions::DAY),
            latest.map_or_else(|| UnixTime::now().0, |(at, _)| at),
            card::LINE_WIDTH,
            card::LINE_HEIGHT,
            6.0,
        ),
        _ => None,
    };
    let zone = Zone::realm(house.region);
    card::ItemCard {
        name: found.map_or_else(|| format!("Item {id}"), |f| f.name.clone()),
        quality: found.map_or_else(String::new, |f| f.quality.clone()),
        icon,
        place: format!("{} · {}", house.region.name(), house.label()),
        price: latest.map(|(_, p)| Money::from_copper(p.median_price)),
        change,
        facts,
        line,
        taken: latest.map_or_else(String::new, |(at, _)| {
            let day = (at + zone.offset(at)).div_euclid(auctions::DAY);
            format!("{}, {}", auctions::day_label(day), zone.time(at))
        }),
    }
}
