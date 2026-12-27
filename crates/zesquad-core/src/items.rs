//! Item details (name, quality, class) from Battle.net's static game data, for the items seen at
//! the auction houses. Forever's own item data lacks many Classic items, so those are looked up
//! in Classic Era's. See "Items" in `docs/battlenet-api.md`.

use std::fmt;

use serde::Deserialize;

use crate::Region;

/// Item data is the same in every region; it's looked up in this one's, in its English.
pub const REGION: Region = Region::Eu;

/// Where an item's details came from, in the order they're tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Forever's own item data.
    Forever,
    /// Classic Era's, for the Classic items Forever's doesn't have.
    Classic,
}

impl Source {
    pub const ALL: [Self; 2] = [Self::Forever, Self::Classic];

    /// As stored in the database.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forever => "forever",
            Self::Classic => "classic",
        }
    }

    /// The static namespace to ask in `region`.
    #[must_use]
    pub fn namespace(self, region: Region) -> String {
        match self {
            Self::Forever => format!("static-forever-{}", region.as_str()),
            Self::Classic => format!("static-classic1x-{}", region.as_str()),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("no such item data: {0:?}")]
pub struct UnknownSource(String);

impl TryFrom<String> for Source {
    type Error = UnknownSource;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        let source = Self::ALL.into_iter().find(|source| source.as_str() == s);

        source.ok_or(UnknownSource(s))
    }
}

/// What the pages need of an item; the whole document is kept beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub name: String,
    /// `POOR`, `COMMON`, `UNCOMMON`, `RARE`, `EPIC`, ...; empty when missing.
    pub quality: String,
    pub class_id: Option<u32>,
    pub subclass_id: Option<u32>,
    /// Copper a vendor pays for one, as the tooltip says; `None` when it can't be sold.
    pub sell_price: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ItemError {
    #[error("item data isn't JSON in the expected shape: {0}")]
    Json(#[from] serde_json::Error),
    #[error("item data has no name")]
    NoName,
}

#[derive(Deserialize)]
struct Doc {
    id: u32,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    quality: Option<Typed>,
    #[serde(default)]
    item_class: Option<Class>,
    #[serde(default)]
    item_subclass: Option<Class>,
    #[serde(default)]
    sell_price: Option<u64>,
    #[serde(default)]
    preview_item: Option<Preview>,
}

/// The tooltip, as the game shows it.
#[derive(Deserialize)]
struct Preview {
    #[serde(default)]
    sell_price: Option<PreviewPrice>,
}

#[derive(Deserialize)]
struct PreviewPrice {
    #[serde(default)]
    value: Option<u64>,
}

#[derive(Deserialize)]
struct Typed {
    #[serde(rename = "type", default)]
    kind: String,
}

#[derive(Deserialize)]
struct Class {
    #[serde(default)]
    id: Option<u32>,
}

/// What a vendor pays: the tooltip's price, which is what the game shows. Forever repriced
/// some items without changing the top-level `sell_price` (which can even be 0), so that's only
/// used without a tooltip price. 0 means it can't be sold.
fn sell_price(preview: Option<PreviewPrice>, top: Option<u64>) -> Option<u64> {
    preview
        .and_then(|p| p.value)
        .or(top)
        .filter(|&copper| copper > 0)
}

/// Reads an item document. Leniently: only the id and a name are needed.
///
/// # Errors
///
/// When it isn't JSON with an id, or has no name.
pub fn parse(json: &str) -> Result<Item, ItemError> {
    let doc: Doc = serde_json::from_str(json)?;
    let name = doc
        .name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .ok_or(ItemError::NoName)?;
    let class_id = doc.item_class.and_then(|c| c.id);
    let subclass_id = doc.item_subclass.and_then(|c| c.id);
    Ok(Item {
        id: doc.id,
        name,
        quality: doc.quality.map_or_else(String::new, |q| q.kind),
        class_id,
        subclass_id,
        sell_price: sell_price(doc.preview_item.and_then(|p| p.sell_price), doc.sell_price),
    })
}

/// The game's own icon for an unknown item, a red question mark (`INV_Misc_QuestionMark`), for
/// items without one.
pub const UNKNOWN_ICON: u32 = 134_400;

#[derive(Deserialize)]
struct Media {
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    #[serde(default)]
    key: String,
    #[serde(default)]
    file_data_id: Option<u32>,
}

/// The icon's file id from an item's media document (`/data/wow/media/item/{id}`); `None`
/// when it has none.
///
/// # Errors
///
/// When it isn't JSON in the expected shape.
pub fn icon(media: &serde_json::Value) -> Result<Option<u32>, serde_json::Error> {
    let media = Media::deserialize(media)?;
    Ok(media
        .assets
        .into_iter()
        .find(|a| a.key == "icon")
        .and_then(|a| a.file_data_id))
}

/// Where Blizzard serves an icon, `size` pixels square (18, 36 or 56); the unknown item's
/// question mark for `None`. Forever's media names icons by file id.
#[must_use]
pub fn icon_url(icon: Option<u32>, size: u32) -> String {
    format!(
        "https://render.worldofwarcraft.com/forever-{}/icons/{size}/{}.jpg",
        REGION.as_str(),
        icon.unwrap_or(UNKNOWN_ICON)
    )
}

/// Longest search kept, in characters; item names are shorter.
pub const SEARCH_MAX: usize = 60;

/// What someone typed to search items by name, tidied like names (spaces trimmed and runs of
/// them made one, control characters dropped), at most [`SEARCH_MAX`] characters. `None` when
/// nothing's left.
#[must_use]
pub fn search(typed: &str) -> Option<String> {
    let tidy: String = crate::text::tidy(typed).chars().take(SEARCH_MAX).collect();
    let tidy = tidy.trim_end().to_owned();
    (!tidy.is_empty()).then_some(tidy)
}

/// Shorter searches to try, in order, when `search` (tidied, see [`search`]) found nothing, as
/// names are matched as typed: each of its words, longest first, then the first four letters
/// of each long word, which gets past a typo further on. At most [`SHORTER_MAX`], none under
/// three letters.
#[must_use]
pub fn shorter(search: &str) -> Vec<String> {
    let mut words: Vec<&str> = search.split(' ').collect();
    // Longest first, ties in the order typed.
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    let whole = (words.len() > 1).then(|| words.iter().map(|w| (*w).to_owned()));
    let starts = words
        .iter()
        .filter(|w| w.chars().count() >= 6)
        .map(|w| w.chars().take(4).collect::<String>());
    let mut out: Vec<String> = Vec::new();
    for s in whole.into_iter().flatten().chain(starts) {
        if s.chars().count() >= 3 && !out.contains(&s) {
            out.push(s);
        }
    }
    out.truncate(SHORTER_MAX);
    out
}

/// Shorter searches tried at most.
pub const SHORTER_MAX: usize = 4;

/// A SQL `LIKE` pattern (with `ESCAPE '\\'`) matching names that contain `search` literally.
#[must_use]
pub fn contains_pattern(search: &str) -> String {
    format!("%{}%", escape_like(search))
}

/// A SQL `LIKE` pattern (with `ESCAPE '\\'`) matching names that start with `search`.
#[must_use]
pub fn prefix_pattern(search: &str) -> String {
    format!("{}%", escape_like(search))
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Lower case, for the `q-<quality>` CSS classes.
#[must_use]
pub fn quality_class(quality: &str) -> String {
    quality.to_ascii_lowercase()
}

/// Battle.net's item class for trade goods.
pub const TRADE_GOODS: u32 = 7;

/// A kind of crafting material with its own page: a subclass of trade goods in the item data
/// (Linen Cloth is class 7, subclass 5, "Cloth").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    Cloth,
    Leather,
    Metal,
    Herbs,
    Elemental,
    Enchanting,
}

impl Material {
    pub const ALL: [Self; 6] = [
        Self::Cloth,
        Self::Leather,
        Self::Metal,
        Self::Herbs,
        Self::Elemental,
        Self::Enchanting,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Cloth => "Cloth",
            Self::Leather => "Leather",
            Self::Metal => "Metal & stone",
            Self::Herbs => "Herbs",
            Self::Elemental => "Elemental",
            Self::Enchanting => "Enchanting",
        }
    }

    /// Its page's path segment: `/auctions/materials/cloth`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Cloth => "cloth",
            Self::Leather => "leather",
            Self::Metal => "metal",
            Self::Herbs => "herbs",
            Self::Elemental => "elemental",
            Self::Enchanting => "enchanting",
        }
    }

    /// The trade goods subclass in the item data.
    #[must_use]
    pub fn subclass(self) -> u32 {
        match self {
            Self::Cloth => 5,
            Self::Leather => 6,
            Self::Metal => 7,
            Self::Herbs => 9,
            Self::Elemental => 10,
            Self::Enchanting => 12,
        }
    }

    /// The material a slug names, also as `ore` and `herb`.
    #[must_use]
    pub fn parse(slug: &str) -> Option<Self> {
        match slug {
            "ore" => Some(Self::Metal),
            "herb" => Some(Self::Herbs),
            _ => Self::ALL.into_iter().find(|m| m.slug() == slug),
        }
    }
}

/// Where a material mostly comes from, for the sections of its page. Battle.net's item data
/// doesn't say, so [`origin`] goes by lists written down from Classic (see
/// `docs/materials.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// What the material's own gathering gives: skinned, mined, picked, disenchanted, or cloth
    /// from humanoids.
    Gathered,
    /// Made by a recipe from other materials.
    Made,
    /// Dropped by creatures.
    Dropped,
    /// Sold by vendors.
    Vendor,
    /// Not in the lists yet, such as a material new with Forever.
    Other,
}

impl Origin {
    pub const ALL: [Self; 5] = [
        Self::Gathered,
        Self::Made,
        Self::Dropped,
        Self::Vendor,
        Self::Other,
    ];

    /// The section's heading on `material`'s page.
    #[must_use]
    pub fn label(self, material: Material) -> &'static str {
        match (self, material) {
            (Self::Gathered, Material::Cloth) => "From humanoids",
            (Self::Gathered, Material::Leather) => "Skinned",
            (Self::Gathered, Material::Metal) => "Mined",
            (Self::Gathered, Material::Herbs) => "Picked",
            (Self::Gathered, Material::Enchanting) => "Disenchanted",
            (Self::Gathered, Material::Elemental) => "Gathered",
            (Self::Made, _) => "Made from them",
            (Self::Dropped, _) => "Dropped by creatures",
            (Self::Vendor, _) => "From vendors",
            (Self::Other, _) => "Not sorted yet",
        }
    }
}

/// Skinned (leather, hides, scales), mined (ore, stone) or disenchanted (dust, essences,
/// shards): Classic's.
const GATHERED: &[u32] = &[
    // Skinned.
    2934, 783, 2318, 4232, 2319, 4235, 4234, 8169, 4304, 8171, 8170, 8154, 15408, 8167, 8165, 15412,
    15414, 15415, 15416, 15417, 15419, 15422, 15423, 17012, 19767, 19768, // Mined.
    2770, 2771, 2775, 2776, 2772, 3858, 7911, 10620, 11370, 2835, 2836, 2838, 7912, 12365, 8150,
    // Disenchanted.
    10940, 11083, 11137, 11176, 16204, 10938, 10939, 10998, 11082, 11134, 11135, 11174, 11175,
    16202, 16203, 10978, 11084, 11138, 11139, 11177, 11178, 14343, 14344, 20725,
];

/// Made by recipes not in `crafting::RECIPES`: blacksmiths' grinding stones and enchanters'
/// rods.
const MADE: &[u32] = &[
    3470, 3478, 3486, 7966, 12644, 6217, 6338, 11128, 11144, 16206,
];

/// Dropped by creatures: whelp, murloc and deviate scales, raptor and shadowcat hides, kodo
/// leather, feathers, spider silk, Elementium Ore.
const DROPPED: &[u32] = &[
    7286, 7287, 7392, 5784, 5785, 6470, 6471, 4461, 5082, 5116, 7428, 8168, 3182, 4337, 10285,
    14227, 18562,
];

/// Sold by vendors: thread, salt, coal, flux.
const VENDOR: &[u32] = &[2320, 2321, 4291, 8343, 14341, 4289, 3857, 2880, 3466, 18567];

/// Where `item`, a `material`, mostly comes from: the lists above, else a product of a recipe
/// priced, else what most of its kind are (herbs are picked, cloth comes from humanoids,
/// elementals' drops are dropped), else [`Origin::Other`].
#[must_use]
pub fn origin(material: Material, item: u32) -> Origin {
    let lists = [
        (GATHERED, Origin::Gathered),
        (MADE, Origin::Made),
        (DROPPED, Origin::Dropped),
        (VENDOR, Origin::Vendor),
    ];
    if let Some(&(_, origin)) = lists.iter().find(|(list, _)| list.contains(&item)) {
        return origin;
    }
    if crate::crafting::recipe_for(item).is_some() {
        return Origin::Made;
    }
    match material {
        Material::Herbs | Material::Cloth => Origin::Gathered,
        Material::Elemental => Origin::Dropped,
        Material::Leather | Material::Metal | Material::Enchanting => Origin::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_are_sorted_by_where_they_come_from() {
        use Origin::{Dropped, Gathered, Made, Other, Vendor};
        let leather = |item| origin(Material::Leather, item);
        // Light Leather is skinned, though leatherworkers also make it from scraps.
        assert_eq!(leather(2318), Gathered);
        assert_eq!(leather(4231), Made, "Cured Light Hide, a recipe's");
        assert_eq!(leather(4461), Dropped, "Raptor Hide");
        assert_eq!(leather(4289), Vendor, "Salt");
        assert_eq!(leather(999_999), Other);
        assert_eq!(origin(Material::Metal, 3576), Made, "Tin Bar");
        assert_eq!(origin(Material::Metal, 3470), Made, "Rough Grinding Stone");
        assert_eq!(origin(Material::Cloth, 2320), Vendor, "Coarse Thread");
        assert_eq!(origin(Material::Cloth, 2589), Gathered, "Linen Cloth");
        assert_eq!(origin(Material::Herbs, 250_000), Gathered);
        assert_eq!(Gathered.label(Material::Leather), "Skinned");
    }

    #[test]
    fn no_material_is_in_two_lists() {
        let all = [GATHERED, MADE, DROPPED, VENDOR].concat();
        let mut seen = all.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), all.len());
    }

    #[test]
    fn materials_are_found_by_their_slugs() {
        for m in Material::ALL {
            assert_eq!(Material::parse(m.slug()), Some(m));
        }
        assert_eq!(Material::parse("ore"), Some(Material::Metal));
        assert_eq!(Material::parse("herb"), Some(Material::Herbs));
        assert_eq!(Material::parse("Cloth"), None);
        assert_eq!(Material::parse(""), None);
    }

    #[test]
    fn a_shorter_search_is_a_word_or_the_start_of_one() {
        assert_eq!(
            shorter("Light Lether"),
            ["Lether", "Light", "Leth"],
            "each word, then a long one's start"
        );
        assert_eq!(shorter("Mooncloht"), ["Moon"]);
        assert_eq!(shorter("Moon"), Vec::<String>::new());
        assert_eq!(shorter("of a bee"), ["bee"]);
        assert_eq!(shorter("Ärmelschoner"), ["Ärme"]);
        assert_eq!(shorter("aaa bbb ccc ddd eee").len(), SHORTER_MAX);
    }
    use proptest::prelude::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn reads_an_item() {
        let item = parse(&fixture("item")).unwrap();
        assert_eq!(
            item,
            Item {
                id: 2318,
                name: "Light Leather".into(),
                quality: "COMMON".into(),
                class_id: Some(7),
                subclass_id: Some(6),
                sell_price: Some(15),
            }
        );
    }

    #[test]
    fn sell_price_is_the_tooltips() {
        let epic = parse(&fixture("item-epic")).unwrap();
        assert_eq!(epic.name, "Red Dragonscale Leggings");
        assert_eq!(epic.quality, "EPIC");
        assert_eq!(epic.sell_price, Some(42_088), "not the top-level 0");
        let price = |json: &str| parse(json).unwrap().sell_price;
        assert_eq!(
            price(
                r#"{"id": 1, "name": "a", "sell_price": 45267, "preview_item": {"sell_price": {"value": 47649}}}"#
            ),
            Some(47_649)
        );
        assert_eq!(
            price(r#"{"id": 1, "name": "a", "sell_price": 1, "preview_item": {}}"#),
            Some(1)
        );
        assert_eq!(
            price(r#"{"id": 1, "name": "a", "sell_price": 0}"#),
            None,
            "can't be sold"
        );
        assert_eq!(price(r#"{"id": 1, "name": "a"}"#), None);
    }

    #[test]
    fn needs_only_an_id_and_a_name() {
        let item = parse(r#"{"id": 5, "name": " Thing "}"#).unwrap();
        assert_eq!(item.name, "Thing");
        assert_eq!(item.quality, "");
        assert_eq!(item.class_id, None);
        assert!(matches!(parse(r#"{"id": 5}"#), Err(ItemError::NoName)));
        assert!(matches!(
            parse(r#"{"id": 5, "name": "  "}"#),
            Err(ItemError::NoName)
        ));
        assert!(matches!(parse(r#"{"name": "x"}"#), Err(ItemError::Json(_))));
    }

    #[test]
    fn sources_have_their_namespaces() {
        assert_eq!(Source::Forever.namespace(Region::Eu), "static-forever-eu");
        assert_eq!(Source::Classic.namespace(Region::Us), "static-classic1x-us");
        assert_eq!(Source::ALL[0], Source::Forever, "Forever's own first");
    }

    #[test]
    fn sources_round_trip() {
        for source in Source::ALL {
            assert_eq!(Source::try_from(source.to_string()).unwrap(), source);
        }
        assert!(Source::try_from("retail".to_owned()).is_err());
    }

    #[test]
    fn reads_an_icon() {
        let icon = |json: &str| icon(&serde_json::from_str(json).unwrap());
        assert_eq!(icon(&fixture("item-media")).unwrap(), Some(134_252));
        assert_eq!(icon(r#"{"assets": []}"#).unwrap(), None);
        assert_eq!(icon("{}").unwrap(), None);
        assert_eq!(
            icon(r#"{"assets": [{"key": "zoom", "file_data_id": 1}]}"#).unwrap(),
            None
        );
        assert!(icon(r#""icon""#).is_err());
    }

    #[test]
    fn icons_are_served_by_blizzard() {
        assert_eq!(
            icon_url(Some(134_252), 36),
            "https://render.worldofwarcraft.com/forever-eu/icons/36/134252.jpg"
        );
        assert_eq!(
            icon_url(None, 18),
            "https://render.worldofwarcraft.com/forever-eu/icons/18/134400.jpg"
        );
    }

    #[test]
    fn searches_are_tidied() {
        assert_eq!(search("  light   leather "), Some("light leather".into()));
        assert_eq!(search(" \t "), None);
        assert_eq!(search(&"x".repeat(100)).unwrap().len(), SEARCH_MAX);
    }

    #[test]
    fn like_patterns_match_literally() {
        assert_eq!(contains_pattern("leather"), "%leather%");
        assert_eq!(prefix_pattern("50%_off\\"), "50\\%\\_off\\\\%");
    }

    proptest! {
        #[test]
        fn tidy_searches_are_short_and_trimmed(s in ".*") {
            if let Some(t) = search(&s) {
                prop_assert!(t.chars().count() <= SEARCH_MAX);
                prop_assert_eq!(t.trim(), t.as_str());
                prop_assert!(!t.contains("  "));
            }
        }

        #[test]
        fn never_panics(s in ".*") {
            let _ = parse(&s);
        }

        #[test]
        fn keeps_any_name_trimmed(id in any::<u32>(), name in "[^\\x00-\\x1f\"\\\\]{0,40}") {
            let json = serde_json::json!({"id": id, "name": name}).to_string();
            match parse(&json) {
                Ok(item) => {
                    prop_assert_eq!(item.id, id);
                    prop_assert_eq!(item.name, name.trim());
                }
                Err(ItemError::NoName) => prop_assert!(name.trim().is_empty()),
                Err(e) => prop_assert!(false, "{e}"),
            }
        }
    }
}
