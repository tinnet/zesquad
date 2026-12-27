use std::collections::HashMap;

use laravel::db::{self, Builder, Condition};
use laravel::model::{
    BelongsToMany, Column, Faker, Fill, HasOne, IntoCreate, create, factory, model, row, update,
};
use laravel::time::{SignedDuration, Timestamp};
use serde_json::Value;
use zesquad_core::items::{self, Material, Source};

use super::{
    AuctionDay, AuctionDayPrice, AuctionDaySale, AuctionPrice, AuctionSale, AuctionSnapshot,
    ItemDocument, Text,
};

/// How long before asking again about an item no item data had: Forever's grows with patches.
const ASK_MISSING_AGAIN: SignedDuration = SignedDuration::from_hours(7 * 24);
/// And about one whose ask failed.
const ASK_FAILED_AGAIN: SignedDuration = SignedDuration::from_hours(1);

/// An item seen at an auction house or worn, with what Battle.net says about it.
#[model]
pub struct Item {
    /// Battle.net's.
    pub id: u32,
    /// Last time Battle.net was asked about it.
    pub fetched_at: Option<Timestamp>,
    /// Which item data had it.
    pub source: Option<Text<Source>>,
    pub name: Option<String>,
    pub quality: Option<String>,
    pub class_id: Option<u32>,
    pub subclass_id: Option<u32>,
    pub level: Option<u32>,
    /// What a vendor pays for one, copper; `None` when it can't be sold.
    pub sell_price: Option<u64>,
    /// What a vendor charges for `purchase_quantity` of it, copper.
    pub purchase_price: Option<u64>,
    pub purchase_quantity: Option<u64>,
    /// Why the last ask failed.
    pub error: Option<String>,
    /// Its icon's file id.
    pub icon: Option<u32>,
    pub icon_fetched_at: Option<Timestamp>,
    pub icon_error: Option<String>,

    #[has_one]
    pub document: HasOne<Option<ItemDocument>>,
    #[belongs_to_many]
    pub snapshots: BelongsToMany<AuctionSnapshot, AuctionPrice>,
    #[belongs_to_many]
    pub sales: BelongsToMany<AuctionSnapshot, AuctionSale>,
    #[belongs_to_many]
    pub days: BelongsToMany<AuctionDay, AuctionDayPrice>,
    #[belongs_to_many]
    pub day_sales: BelongsToMany<AuctionDay, AuctionDaySale>,
}

/// Makes items Forever's item data has.
#[must_use = "a factory makes nothing before `create`"]
#[factory(Item)]
pub struct ItemFactory;

impl ItemFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Item> {
        create!(Item {
            id: fake.unique().number(1_000_000..=9_999_999_u32),
            fetched_at: laravel::now(),
            source: Text(Source::Forever),
            name: fake.unique().word(),
            quality: "COMMON",
        })
    }

    pub fn named(self, id: u32, name: &str) -> Self {
        let name = name.to_owned();

        self.state(move |item, _| item.id(id).name(&name))
    }

    /// A trade good of this subclass.
    pub fn trade_good(self, subclass: u32) -> Self {
        self.state(move |item, _| item.class_id(items::TRADE_GOODS).subclass_id(subclass))
    }
}

/// What item data says about an item, as far as it has a column; empty when none has it.
#[derive(Debug, Default, Fill)]
#[fills(Item)]
struct Details {
    source: Option<Text<Source>>,
    name: Option<String>,
    quality: Option<String>,
    class_id: Option<u32>,
    subclass_id: Option<u32>,
    level: Option<u32>,
    sell_price: Option<u64>,
    purchase_price: Option<u64>,
    purchase_quantity: Option<u64>,
}

impl Details {
    fn new(found: &Found) -> Self {
        let number = |field| found.document.get(field).and_then(Value::as_u64);
        let item = found.item.clone();

        Self {
            source: Some(Text(found.source)),
            name: Some(item.name),
            quality: Some(item.quality),
            class_id: item.class_id,
            subclass_id: item.subclass_id,
            level: number("level").and_then(|level| level.try_into().ok()),
            sell_price: item.sell_price,
            purchase_price: number("purchase_price"),
            purchase_quantity: number("purchase_quantity"),
        }
    }
}

/// An item as Battle.net's item data has it.
#[derive(Debug)]
pub struct Found {
    pub item: items::Item,
    pub source: Source,
    pub document: Value,
}

/// How far the item details have got.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ItemCounts {
    /// Items seen at the auction houses.
    pub seen: i64,
    /// With details from Forever's item data, and from Classic's.
    pub forever: i64,
    pub classic: i64,
    /// Asked about, but no item data has them.
    pub missing: i64,
    /// Whose last ask failed.
    pub failed: i64,
    /// With an icon.
    pub icons: i64,
}

/// What asking Battle.net about something came to: it, that there's none, or why it failed.
pub type Asked<T> = Result<Option<T>, String>;

impl Item {
    /// Whether its name is known: some item data had it.
    pub fn is_known() -> Condition {
        Self::name.is_not_null()
    }

    /// Adds `ids` to the items whose details are looked up, as seeing them at a house does: for
    /// items priced without being sold there, such as a vendor's reagents.
    pub async fn want(ids: impl IntoIterator<Item = u32>) -> laravel::Result<()> {
        let rows: Vec<_> = ids.into_iter().map(|id| db::values! { id: id }).collect();

        // A model's `insert` can't skip rows that are there.
        db::table("items").insert_or_ignore(rows).await?;

        Ok(())
    }

    /// Items to ask Battle.net about: those never asked about first, then the ones it didn't
    /// have or that failed, when that was long enough ago.
    pub fn due(query: Builder<Self>) -> Builder<Self> {
        let again = asked_long_ago(Self::fetched_at, Self::error);

        query
            .filter(Self::fetched_at.is_null() | !Self::is_known() & again)
            .order_by(Self::fetched_at)
            .order_by(Self::id)
    }

    /// Items whose icon to ask about, like [`Self::due`].
    pub fn icon_due(query: Builder<Self>) -> Builder<Self> {
        let again = asked_long_ago(Self::icon_fetched_at, Self::icon_error);

        query
            .filter(Self::icon_fetched_at.is_null() | Self::icon.is_null() & again)
            .order_by(Self::icon_fetched_at)
            .order_by(Self::id)
    }

    /// Stores what asking about it came to. A failure keeps details found before.
    pub async fn store_details(&mut self, asked: Asked<Found>) -> laravel::Result<()> {
        let fetched_at = laravel::now();
        let found = match asked {
            Ok(found) => found,
            Err(error) => {
                update!(self { fetched_at, error }).await?;
                return Ok(());
            }
        };
        let details = found.as_ref().map_or_default(Details::new);

        db::transaction(async |_| {
            update!(self {
                fetched_at,
                error: None,
                ..details
            })
            .await?;
            match found {
                Some(found) => {
                    let document = row!(ItemDocument {
                        item_id: self.id,
                        body: found.document,
                    });
                    ItemDocument::upsert([document], [ItemDocument::item_id], [ItemDocument::body])
                        .await?
                }
                None => self.document().delete().await?,
            };

            Ok(())
        })
        .await
    }

    /// Stores what asking for its icon came to. A failure keeps an icon found before.
    pub async fn store_icon(&mut self, asked: Asked<u32>) -> laravel::Result<()> {
        let icon_fetched_at = laravel::now();

        match asked {
            Ok(icon) => {
                update!(self {
                    icon,
                    icon_fetched_at,
                    icon_error: None,
                })
                .await
            }
            Err(icon_error) => {
                update!(self {
                    icon_fetched_at,
                    icon_error,
                })
                .await
            }
        }
    }

    /// How far looking up the details has got. One read of the table for all of it.
    pub async fn counts() -> laravel::Result<ItemCounts> {
        let missing = Self::fetched_at.is_not_null() & !Self::is_known() & Self::error.is_null();
        let failed = !Self::is_known() & Self::error.is_not_null();
        let from = |source: Source| db::expr(Self::source.eq(Text(source)));
        let counts: Option<(i64, _, _, _, _, i64)> = Self::query()
            .select_column(Self::id.count())
            .add_select((
                from(Source::Forever).sum(),
                from(Source::Classic).sum(),
                db::expr(missing).sum(),
                db::expr(failed).sum(),
                Self::icon.count(),
            ))
            .first()
            .await?;
        let (seen, forever, classic, missing, failed, icons) = counts.unwrap_or_default();
        // Without any items, their sum is NULL.
        let sum = |sum: Option<i64>| sum.unwrap_or_default();

        Ok(ItemCounts {
            seen,
            forever: sum(forever),
            classic: sum(classic),
            missing: sum(missing),
            failed: sum(failed),
            icons,
        })
    }

    /// What a vendor pays for each item that can be sold, by item.
    pub async fn vendor_prices() -> laravel::Result<HashMap<u32, u64>> {
        let prices: Vec<(u32, u64)> = Self::query()
            .filter(Self::sell_price.is_not_null())
            .select_column(Self::id)
            .add_select([Self::sell_price])
            .get()
            .await?;

        Ok(prices.into_iter().collect())
    }

    /// When item details (and so vendor prices) were last stored.
    pub async fn changed_at() -> laravel::Result<Option<Timestamp>> {
        Self::query().max(Self::fetched_at).await
    }

    /// The icons known for `ids` (the Armory's, which are longer), by item id; items without
    /// one are left out.
    pub async fn icons(ids: &[u64]) -> laravel::Result<HashMap<u64, u32>> {
        let ids: Vec<u32> = ids.iter().filter_map(|&id| id.try_into().ok()).collect();
        let icons: Vec<(u64, u32)> = Self::query()
            .filter(Self::id.is_in(ids) & Self::icon.is_not_null())
            .select_column(Self::id)
            .add_select([Self::icon])
            .get()
            .await?;

        Ok(icons.into_iter().collect())
    }
    /// Those of `ids` whose name is known, by id.
    pub async fn known(ids: &[u32]) -> laravel::Result<HashMap<u32, Self>> {
        let items = Self::query()
            .filter(Self::id.is_in(ids) & Self::is_known())
            .get()
            .await?;

        Ok(items.into_iter().map(|item| (item.id, item)).collect())
    }

    /// Items whose name contains `search` (as tidied by [`items::search`]), any case: names
    /// starting with it first, then shorter names, then by name. At most `limit`, and whether
    /// there were more.
    pub async fn search(search: &str, limit: usize) -> laravel::Result<(Vec<Self>, bool)> {
        let mut found = Self::query()
            .filter(Self::name.contains(search))
            .order_by(db::expr(Self::name.starts_with(search)).desc())
            // The builder has no length of a text.
            .order_by(db::raw!("length(name)"))
            .order_by(Self::name)
            .order_by(Self::id)
            .limit(limit as u64 + 1)
            .get()
            .await?;
        let more = found.len() > limit;
        found.truncate(limit);

        Ok((found, more))
    }

    /// The trade goods of this kind ever seen at a house, by item level, then name: cloth from
    /// Linen to Felcloth.
    pub async fn trade_goods(material: Material) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(
                Self::class_id.eq(items::TRADE_GOODS)
                    & Self::subclass_id.eq(material.subclass())
                    & Self::is_known(),
            )
            .order_by(Self::level)
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await
    }

    /// Its name, or `Item 1234` while that's not known.
    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| Self::unnamed(self.id))
    }

    /// What an item is called while its name isn't known.
    pub fn unnamed(id: u32) -> String {
        format!("Item {id}")
    }

    /// For the `q-<quality>` class; empty when unknown.
    pub fn quality_class(&self) -> String {
        let quality = self.quality.as_deref();

        quality.map_or_else(String::new, items::quality_class)
    }

    /// What a vendor charges for one, copper. Only meaningful for items vendors sell; the item
    /// data has a price for most items whether or not any vendor does.
    pub fn buy_price(&self) -> Option<u64> {
        let price = self.purchase_price.filter(|&price| price > 0)?;

        Some(price / self.purchase_quantity.unwrap_or(1).max(1))
    }
}

/// No item data had it, or asking failed, long enough before now to ask again.
fn asked_long_ago(
    at: Column<Item, Option<Timestamp>>,
    error: Column<Item, Option<String>>,
) -> Condition {
    let now = laravel::now().timestamp();
    let missing = error.is_null() & at.lt(now - ASK_MISSING_AGAIN);
    let failed = error.is_not_null() & at.lt(now - ASK_FAILED_AGAIN);

    missing | failed
}
