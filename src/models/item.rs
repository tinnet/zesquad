use std::collections::HashMap;

use laravel::db;
use laravel::model::{BelongsToMany, Faker, IntoCreate, create, factory, model, update};
use laravel::time::Timestamp;
use zesquad_core::items::{self, Material, Source};

use super::{
    AuctionDay, AuctionDayPrice, AuctionDaySale, AuctionPrice, AuctionSale, AuctionSnapshot,
};

/// An item seen at an auction house, with what Battle.net says about it.
#[model]
pub struct Item {
    pub id: u32,
    /// Last time Battle.net was asked about it.
    pub fetched_at: Option<Timestamp>,
    /// Which item data had it.
    pub source: Option<String>,
    pub name: Option<String>,
    pub quality: Option<String>,
    pub class_id: Option<u32>,
    pub subclass_id: Option<u32>,
    pub sell_price: Option<u64>,
    /// Why the last ask failed.
    pub error: Option<String>,
    /// Its icon's file id.
    pub icon: Option<u32>,
    pub icon_fetched_at: Option<Timestamp>,
    pub icon_error: Option<String>,
    /// All the item data says about it.
    pub document: Option<serde_json::Value>,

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
            source: Source::Forever.as_str(),
            name: fake.unique().word(),
            quality: "COMMON",
        })
    }

    pub fn named(self, id: u32, name: &str) -> Self {
        let name = name.to_owned();

        self.state(move |item, _| item.id(id).name(&name))
    }

    pub fn documented(self, document: serde_json::Value) -> Self {
        self.state(move |item, _| item.document(&document))
    }
}

/// An item whose name is known, without its document: for lists of them.
#[model(table = "items")]
pub struct KnownItem {
    pub id: u32,
    pub name: String,
    pub quality: String,
    pub icon: Option<u32>,
    /// What a vendor pays for one, copper; `None` when it can't be sold or isn't known.
    pub sell_price: Option<u64>,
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
    /// Adds `ids` to the items whose details are looked up, as seeing them at a house does: for
    /// items priced without being sold there, such as a vendor's reagents.
    pub async fn want(ids: impl IntoIterator<Item = u32>) -> laravel::Result<()> {
        let rows: Vec<_> = ids.into_iter().map(|id| db::values! { id: id }).collect();

        db::table("items").insert_or_ignore(rows).await?;

        Ok(())
    }

    /// Items to ask Battle.net about next, at most `limit`: those never asked about first, then
    /// those it didn't have before `missing_before`, then those whose ask failed before
    /// `failed_before`.
    pub async fn due(
        missing_before: Timestamp,
        failed_before: Timestamp,
        limit: u64,
    ) -> laravel::Result<Vec<u32>> {
        let missing = Self::error.is_null() & Self::fetched_at.lt(missing_before);
        let failed = Self::error.is_not_null() & Self::fetched_at.lt(failed_before);

        Self::query()
            .filter(Self::fetched_at.is_null() | Self::name.is_null() & (missing | failed))
            .order_by(Self::fetched_at)
            .order_by(Self::id)
            .limit(limit)
            .pluck(Self::id)
            .await
    }

    /// Items whose icon to ask about next, in the same order as [`Self::due`].
    pub async fn icons_due(
        missing_before: Timestamp,
        failed_before: Timestamp,
        limit: u64,
    ) -> laravel::Result<Vec<u32>> {
        let missing = Self::icon_error.is_null() & Self::icon_fetched_at.lt(missing_before);
        let failed = Self::icon_error.is_not_null() & Self::icon_fetched_at.lt(failed_before);

        Self::query()
            .filter(Self::icon_fetched_at.is_null() | Self::icon.is_null() & (missing | failed))
            .order_by(Self::icon_fetched_at)
            .order_by(Self::id)
            .limit(limit)
            .pluck(Self::id)
            .await
    }

    /// Stores what asking about `id` came to: its details, where they were found and the whole
    /// document. A failure keeps details found before.
    pub async fn store_details(
        id: u32,
        fetched_at: Timestamp,
        asked: Asked<(items::Item, Source, String)>,
    ) -> laravel::Result<()> {
        let row = Self::query().filter(Self::id.eq(id));

        match asked {
            Ok(Some((item, source, document))) => {
                update!(row {
                    fetched_at,
                    source: source.as_str(),
                    name: item.name,
                    quality: item.quality,
                    class_id: item.class_id,
                    subclass_id: item.subclass_id,
                    sell_price: item.sell_price,
                    document: serde_json::from_str::<serde_json::Value>(&document)?,
                    error: None,
                })
                .await?
            }
            Ok(None) => {
                update!(row {
                    fetched_at,
                    source: None,
                    name: None,
                    quality: None,
                    class_id: None,
                    subclass_id: None,
                    sell_price: None,
                    document: None,
                    error: None,
                })
                .await?
            }
            Err(error) => update!(row { fetched_at, error }).await?,
        };

        Ok(())
    }

    /// Stores what asking for `id`'s icon came to. A failure keeps an icon found before.
    pub async fn store_icon(
        id: u32,
        icon_fetched_at: Timestamp,
        asked: Asked<u32>,
    ) -> laravel::Result<()> {
        let row = Self::query().filter(Self::id.eq(id));

        match asked {
            Ok(icon) => {
                update!(row {
                    icon,
                    icon_fetched_at,
                    icon_error: None,
                })
                .await?
            }
            Err(icon_error) => {
                update!(row {
                    icon_fetched_at,
                    icon_error,
                })
                .await?
            }
        };

        Ok(())
    }

    /// How far looking up the details has got. One read of the table for all of it.
    pub async fn counts() -> laravel::Result<ItemCounts> {
        let missing = Self::fetched_at.is_not_null() & Self::name.is_null() & Self::error.is_null();
        let failed = Self::name.is_null() & Self::error.is_not_null();
        let from = |source: Source| db::expr(Self::source.eq(source.as_str()));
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

    /// What vendors charge for one of each of `ids` that has a price, copper: the item data's
    /// `purchase_price` for its `purchase_quantity`. Only meaningful for items vendors sell; the
    /// data has a price for most items whether or not any vendor does.
    pub async fn buy_prices(ids: &[u32]) -> laravel::Result<HashMap<u32, u64>> {
        let prices: Vec<(u32, Option<u64>, Option<u64>)> = Self::query()
            .filter(Self::id.is_in(ids))
            .select_column(Self::id)
            .add_select((
                Self::document.path("purchase_price"),
                Self::document.path("purchase_quantity"),
            ))
            .get()
            .await?;

        Ok(prices
            .into_iter()
            .filter_map(|(id, price, quantity)| {
                let price = price.filter(|&price| price > 0)?;
                Some((id, price / quantity.unwrap_or(1).max(1)))
            })
            .collect())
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
}

impl KnownItem {
    /// The known items among `ids`, by id.
    pub async fn by_id(ids: &[u32]) -> laravel::Result<HashMap<u32, Self>> {
        let items = Self::query()
            .filter(Self::id.is_in(ids) & Item::name.is_not_null())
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
                Item::class_id.eq(items::TRADE_GOODS)
                    & Item::subclass_id.eq(material.subclass())
                    & Item::name.is_not_null(),
            )
            .order_by(Item::document.path("level"))
            .order_by(Self::name)
            .order_by(Self::id)
            .get()
            .await
    }
}
