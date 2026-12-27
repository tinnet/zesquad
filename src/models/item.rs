use std::collections::HashMap;

use laravel::db;
use laravel::model::{model, update};
use zesquad_core::items::{self, Material, Source, contains_pattern, prefix_pattern};

use super::UnixTime;

/// An item seen at an auction house, with what Battle.net says about it.
#[model]
pub struct Item {
    pub id: u32,
    /// Last time Battle.net was asked about it.
    pub fetched_at: Option<UnixTime>,
    /// Which item data had it.
    pub source: Option<String>,
    pub name: Option<String>,
    pub quality: Option<String>,
    pub class_id: Option<u32>,
    pub subclass_id: Option<u32>,
    pub sell_price: Option<u64>,
    pub json: Option<String>,
    /// Why the last ask failed.
    pub error: Option<String>,
    /// Its icon's file id.
    pub icon: Option<u32>,
    pub icon_fetched_at: Option<UnixTime>,
    pub icon_error: Option<String>,
}

/// An item whose name is known, without its document.
#[derive(Clone, Debug, PartialEq, Eq, db::FromRow)]
pub struct KnownItem {
    pub id: u32,
    pub name: String,
    pub quality: String,
    pub icon: Option<u32>,
    /// What a vendor pays for one, copper; `None` when it can't be sold or isn't known.
    pub sell_price: Option<u64>,
}

/// How far the item details have got.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, db::FromRow)]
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
    /// Its details, once its name is known.
    pub fn known(&self) -> Option<KnownItem> {
        Some(KnownItem {
            id: self.id,
            name: self.name.clone()?,
            quality: self.quality.clone().unwrap_or_default(),
            icon: self.icon,
            sell_price: self.sell_price,
        })
    }

    /// Adds `ids` to the items whose details are looked up, as seeing them at a house does: for
    /// items priced without being sold there, such as a vendor's reagents.
    pub async fn want(ids: &[u32]) -> laravel::Result<()> {
        let rows: Vec<_> = ids.iter().map(|&id| db::values! { id: id }).collect();

        db::table("items").insert_or_ignore(rows).await?;

        Ok(())
    }

    /// Items to ask Battle.net about next, at most `limit`: those never asked about first, then
    /// those it didn't have before `missing_before`, then those whose ask failed before
    /// `failed_before`.
    pub async fn due(
        missing_before: i64,
        failed_before: i64,
        limit: u32,
    ) -> laravel::Result<Vec<u32>> {
        db::query!(
            "SELECT id FROM items
             WHERE fetched_at IS NULL
                OR (name IS NULL AND error IS NULL AND fetched_at < {missing_before})
                OR (name IS NULL AND error IS NOT NULL AND fetched_at < {failed_before})
             ORDER BY fetched_at, id
             LIMIT {limit}"
        )
        .select_as()
        .await
    }

    /// Items whose icon to ask about next, in the same order as [`Self::due`].
    pub async fn icons_due(
        missing_before: i64,
        failed_before: i64,
        limit: u32,
    ) -> laravel::Result<Vec<u32>> {
        db::query!(
            "SELECT id FROM items
             WHERE icon_fetched_at IS NULL
                OR (icon IS NULL AND icon_error IS NULL AND icon_fetched_at < {missing_before})
                OR (icon IS NULL AND icon_error IS NOT NULL AND icon_fetched_at < {failed_before})
             ORDER BY icon_fetched_at, id
             LIMIT {limit}"
        )
        .select_as()
        .await
    }

    /// Stores what asking about `id` came to: its details, where they were found and the whole
    /// document. A failure keeps details found before.
    pub async fn store_details(
        id: u32,
        at: i64,
        asked: Asked<(items::Item, Source, String)>,
    ) -> laravel::Result<()> {
        let row = Self::query().filter(Self::id.eq(id));
        let fetched_at = UnixTime(at);

        match asked {
            Ok(Some((item, source, json))) => {
                update!(row {
                    fetched_at,
                    source: source.as_str(),
                    name: item.name,
                    quality: item.quality,
                    class_id: item.class_id,
                    subclass_id: item.subclass_id,
                    sell_price: item.sell_price,
                    json,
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
                    json: None,
                    error: None,
                })
                .await?
            }
            Err(error) => update!(row { fetched_at, error }).await?,
        };

        Ok(())
    }

    /// Stores what asking for `id`'s icon came to. A failure keeps an icon found before.
    pub async fn store_icon(id: u32, at: i64, asked: Asked<u32>) -> laravel::Result<()> {
        let row = Self::query().filter(Self::id.eq(id));
        let icon_fetched_at = UnixTime(at);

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

    /// How far looking up the details has got.
    pub async fn counts() -> laravel::Result<ItemCounts> {
        let counts = db::query!(
            "SELECT COUNT(*) AS seen,
                COALESCE(SUM(source = 'forever'), 0) AS forever,
                COALESCE(SUM(source = 'classic'), 0) AS classic,
                COALESCE(SUM(fetched_at IS NOT NULL AND name IS NULL AND error IS NULL), 0)
                    AS missing,
                COALESCE(SUM(name IS NULL AND error IS NOT NULL), 0) AS failed,
                COUNT(icon) AS icons
             FROM items"
        )
        .select_one_as()
        .await?;

        Ok(counts.unwrap_or_default())
    }

    /// What a vendor pays for each item that can be sold, by item.
    pub async fn vendor_prices() -> laravel::Result<HashMap<u32, u64>> {
        let prices: Vec<(u32, u64)> =
            db::query!("SELECT id, sell_price FROM items WHERE sell_price IS NOT NULL")
                .select_as()
                .await?;

        Ok(prices.into_iter().collect())
    }

    /// What vendors charge for one of each of `ids` that has a price, copper: the item data's
    /// `purchase_price` for its `purchase_quantity`. Only meaningful for items vendors sell; the
    /// data has a price for most items whether or not any vendor does.
    pub async fn buy_prices(ids: &[u32]) -> laravel::Result<HashMap<u32, u64>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let prices: Vec<(u32, u64)> = db::query!(
            "SELECT id, json_extract(json, '$.purchase_price')
                        / MAX(COALESCE(json_extract(json, '$.purchase_quantity'), 1), 1)
             FROM items
             WHERE id IN ({...ids}) AND json_extract(json, '$.purchase_price') > 0"
        )
        .select_as()
        .await?;

        Ok(prices.into_iter().collect())
    }

    /// When item details (and so vendor prices) were last stored.
    pub async fn changed_at() -> laravel::Result<Option<i64>> {
        let at: Option<Option<i64>> = db::query!("SELECT MAX(fetched_at) FROM items")
            .scalar()
            .await?;

        Ok(at.flatten())
    }

    /// The icons known for `ids`, by item id; items without one are left out.
    pub async fn icons(ids: &[u64]) -> laravel::Result<HashMap<u64, u32>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let icons: Vec<(u64, u32)> =
            db::query!("SELECT id, icon FROM items WHERE id IN ({...ids}) AND icon IS NOT NULL")
                .select_as()
                .await?;

        Ok(icons.into_iter().collect())
    }
}

impl KnownItem {
    /// `id`'s details, once they're known.
    pub async fn find(id: u32) -> laravel::Result<Option<Self>> {
        Ok(Self::by_id(&[id]).await?.remove(&id))
    }

    /// The known items among `ids`, by id.
    pub async fn by_id(ids: &[u32]) -> laravel::Result<HashMap<u32, Self>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let items: Vec<Self> = db::query!(
            "SELECT id, name, COALESCE(quality, '') AS quality, icon, sell_price FROM items
             WHERE id IN ({...ids}) AND name IS NOT NULL"
        )
        .select_as()
        .await?;

        Ok(items.into_iter().map(|item| (item.id, item)).collect())
    }

    /// Items whose name contains `search` (as tidied by [`items::search`]), any case: names
    /// starting with it first, then shorter names, then by name. At most `limit`, and whether
    /// there were more.
    pub async fn search(search: &str, limit: usize) -> laravel::Result<(Vec<Self>, bool)> {
        let (contains, starts) = (contains_pattern(search), prefix_pattern(search));
        let one_more = limit + 1;
        // char(92) is a backslash, which the macro would read as escaping the quote after it.
        let mut found: Vec<Self> = db::query!(
            "SELECT id, name, COALESCE(quality, '') AS quality, icon, sell_price FROM items
              WHERE name LIKE {contains} ESCAPE char(92)
              ORDER BY name LIKE {starts} ESCAPE char(92) DESC, length(name), name, id
              LIMIT {one_more}"
        )
        .select_as()
        .await?;
        let more = found.len() > limit;
        found.truncate(limit);

        Ok((found, more))
    }

    /// The trade goods of this kind ever seen at a house, by item level, then name: cloth from
    /// Linen to Felcloth.
    pub async fn trade_goods(material: Material) -> laravel::Result<Vec<Self>> {
        let (class, subclass) = (items::TRADE_GOODS, material.subclass());

        db::query!(
            "SELECT id, name, COALESCE(quality, '') AS quality, icon, sell_price FROM items
             WHERE class_id = {class} AND subclass_id = {subclass} AND name IS NOT NULL
             ORDER BY COALESCE(json_extract(json, '$.level'), 0), name, id"
        )
        .select_as()
        .await
    }
}
