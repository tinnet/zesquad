//! An item's link-preview card.

use laravel::prelude::route;
use laravel::task;
use zesquad_core::auctions::{self, House, ItemPrices, Money};
use zesquad_core::sales::{self, Sales};
use zesquad_core::sparkline::sparkline;
use zesquad_core::time_of_day::Zone;
use zesquad_core::{card, market};

use super::{PRICE_DAYS, sold_a_day};
use crate::http::handlers::auctions::item_cards;
use crate::links;
use crate::models::{AuctionHouse, Item, PricePoint};

/// Item `id`'s card in `house` as of its snapshot at `at` (0 when it's in none).
pub fn item_card_path(id: u32, house: House, at: i64) -> String {
    links::to(route!(
        item_cards::show,
        item = id,
        region = house.region.as_str(),
        house = house.id,
        at = at
    ))
}

/// `item`'s card in `house`, whose latest prices of it are `latest`.
pub struct ItemCard<'a> {
    item: &'a Item,
    house: House,
    latest: Option<(i64, ItemPrices)>,
}

impl<'a> ItemCard<'a> {
    /// The card as of the house's latest snapshot, if that has the item.
    pub async fn latest(item: &'a Item, house: House) -> laravel::Result<Self> {
        let latest = AuctionHouse::of(house)
            .await?
            .prices_now(&[item.id], None)
            .await?
            .and_then(|(at, prices)| Some((at, *prices.first()?)));

        Ok(Self {
            item,
            house,
            latest,
        })
    }

    /// When its snapshot was taken; 0 when it's in none.
    pub fn at(&self) -> i64 {
        self.latest.map_or(0, |(at, _)| at)
    }

    pub fn path(&self) -> String {
        item_card_path(self.item.id, self.house, self.at())
    }

    /// Draws it, with room for the item's icon if there's one.
    pub async fn draw(&self, icon: bool) -> laravel::Result<String> {
        let since = laravel::now().timestamp().as_second() - PRICE_DAYS * auctions::DAY;
        let ids = [self.item.id];
        let house = AuctionHouse::of(self.house).await?;
        let (series, sold) =
            task::try_join!(house.series(&ids, since), house.sales(since, Some(&ids)),)?;

        Ok(card::item(&item_card_of(
            self.item,
            self.house,
            self.latest,
            (&series, &sold),
            icon,
        )))
    }
}

/// What `item`'s card shows: its `latest` prices in `house`, and its prices and sales since
/// a week ago.
fn item_card_of(
    item: &Item,
    house: House,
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
    if let Some(n) = sold_a_day(sold, item.id).map(sales::rate) {
        let about = if n.starts_with('<') { "" } else { "≈" };
        facts.push(format!("{about}{n} sold a day"));
    }
    if let Some((_, p)) = latest {
        facts.push(format!("{} on sale", p.quantity));
    }
    let line = match (points.first(), points.last()) {
        (Some(&(from, _)), Some(_)) => sparkline(
            &points,
            from.min(laravel::now().timestamp().as_second() - PRICE_DAYS * auctions::DAY),
            latest.map_or_else(|| laravel::now().timestamp().as_second(), |(at, _)| at),
            card::LINE_WIDTH,
            card::LINE_HEIGHT,
            6.0,
        ),
        _ => None,
    };
    let zone = Zone::realm(house.region);
    card::ItemCard {
        name: item.label(),
        quality: item.quality.clone().unwrap_or_default(),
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
