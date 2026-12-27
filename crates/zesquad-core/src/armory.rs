//! What the pages show about a character, read from the Battle.net JSON documents we stored.
//!
//! Parsing is deliberately lenient: Forever's responses aren't documented, so every field is
//! optional and anything missing or oddly shaped is just not shown. Shapes are described in
//! `docs/battlenet-api.md`.

use std::collections::HashSet;
use std::fmt;
use std::hash::BuildHasher;

use serde_json::Value;

/// The character endpoints zesquad fetches, in the order it fetches them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Summary,
    Media,
    Equipment,
    Specializations,
    Professions,
    /// Only fetched for hunters; everyone else gets a 404.
    HunterPets,
}

impl Endpoint {
    pub const ALL: [Self; 6] = [
        Self::Summary,
        Self::Media,
        Self::Equipment,
        Self::Specializations,
        Self::Professions,
        Self::HunterPets,
    ];

    /// The name stored in the database.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Media => "media",
            Self::Equipment => "equipment",
            Self::Specializations => "specializations",
            Self::Professions => "professions",
            Self::HunterPets => "hunter-pets",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == s)
    }

    /// Path segments after `/profile/wow/character/{name}-{surname}`.
    #[must_use]
    pub fn path(self) -> &'static [&'static str] {
        match self {
            Self::Summary => &[],
            Self::Media => &["character-media"],
            Self::Equipment => &["equipment"],
            Self::Specializations => &["specializations"],
            Self::Professions => &["professions"],
            Self::HunterPets => &["hunter-pets"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown Armory endpoint {0:?}")]
pub struct EndpointError(String);

/// For reading it from the database.
impl TryFrom<String> for Endpoint {
    type Error = EndpointError;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s).ok_or(EndpointError(s))
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The stored documents for one character; any may be missing.
#[derive(Debug, Default)]
pub struct Documents {
    pub summary: Option<Value>,
    pub media: Option<Value>,
    pub equipment: Option<Value>,
    pub specializations: Option<Value>,
    pub professions: Option<Value>,
    pub hunter_pets: Option<Value>,
}

impl Documents {
    pub fn set(&mut self, endpoint: Endpoint, doc: Value) {
        let slot = match endpoint {
            Endpoint::Summary => &mut self.summary,
            Endpoint::Media => &mut self.media,
            Endpoint::Equipment => &mut self.equipment,
            Endpoint::Specializations => &mut self.specializations,
            Endpoint::Professions => &mut self.professions,
            Endpoint::HunterPets => &mut self.hunter_pets,
        };
        *slot = Some(doc);
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Profile {
    /// The game's spelling of the name and surname.
    pub name: Option<String>,
    pub surname: Option<String>,
    pub level: Option<u64>,
    pub race: Option<String>,
    pub class: Option<String>,
    /// `ALLIANCE` or `HORDE`.
    pub faction: Option<String>,
    pub guild: Option<String>,
    /// The guild's slug, for linking to its page.
    pub guild_slug: Option<String>,
    /// The ruleset the character plays on: `Normal`, `PvP`, `Roleplay` or `Roleplay PvP`.
    pub ruleset: Option<String>,
    /// Milliseconds since the epoch.
    pub last_login_ms: Option<i64>,
    pub avatar_url: Option<String>,
    /// The full-body render, a transparent PNG.
    pub render_url: Option<String>,
    /// Talent trees of the active group with points spent, most points first.
    pub talents: Vec<(String, u64)>,
    /// The same trees, with the talents taken in each.
    pub talent_trees: Vec<TalentTree>,
    pub professions: Vec<Profession>,
    pub gear: Vec<Item>,
    /// Hunters' pets, the active one first.
    pub pets: Vec<Pet>,
}

/// A talent tree of the active group: its points and the talents taken, in the API's order.
/// The API says nothing of where a talent sits in the tree or how many ranks it has.
#[derive(Debug, Clone, PartialEq)]
pub struct TalentTree {
    pub name: String,
    pub points: u64,
    pub talents: Vec<Talent>,
}

/// A talent taken, with what its spell's tooltip says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Talent {
    pub id: Option<u64>,
    pub name: String,
    /// Ranks taken.
    pub rank: Option<u64>,
    pub description: Option<String>,
    /// `Passive`, `Instant`, `1.5 sec cast`.
    pub cast_time: Option<String>,
    /// `7 Rage`, `58 Mana`.
    pub power_cost: Option<String>,
    /// `Melee Range`, `20 yd range`.
    pub range: Option<String>,
    /// `3 min cooldown`.
    pub cooldown: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Pet {
    pub name: String,
    pub level: Option<u64>,
    /// The beast it was tamed from, e.g. `Plainstrider`.
    pub creature: Option<String>,
    pub active: bool,
}

#[derive(Debug, PartialEq)]
pub struct Profession {
    pub name: String,
    pub skill: u64,
    pub max: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: Option<u64>,
    pub slot: String,
    pub name: String,
    /// Lower-case quality (`poor`, `common`, `uncommon`, `rare`, `epic`, `legendary`), for styling.
    pub quality: String,
    pub level: Option<u64>,
}

/// Wowhead's database for WoW Forever. It uses the game's item ids: Classic items keep theirs,
/// and items new in Forever are only there.
pub const WOWHEAD_ITEM: &str = "https://www.wowhead.com/forever/item=";

impl Item {
    /// The item on Wowhead, when its id is known.
    #[must_use]
    pub fn wowhead_url(&self) -> Option<String> {
        self.id.map(|id| format!("{WOWHEAD_ITEM}{id}"))
    }
}

impl Profile {
    #[must_use]
    pub fn from_documents(docs: &Documents) -> Self {
        let mut p = Self::default();
        if let Some(s) = &docs.summary {
            p.name = str_at(s, &["name"]);
            p.surname = str_at(s, &["surname"]);
            p.level = s["level"].as_u64();
            p.race = str_at(s, &["race", "name"]);
            p.class = str_at(s, &["character_class", "name"]);
            p.faction = str_at(s, &["faction", "type"]);
            p.guild = str_at(s, &["guild", "name"]);
            p.guild_slug = str_at(s, &["guild", "slug"]);
            p.ruleset = str_at(s, &["ruleset", "name"]);
            p.last_login_ms = s["last_login_timestamp"].as_i64();
        }
        p.avatar_url = docs
            .media
            .as_ref()
            .and_then(|m| asset(m, &["avatar", "avatar-sd"]));
        p.render_url = docs
            .media
            .as_ref()
            .and_then(|m| asset(m, &["main-raw", "main-sd-raw", "main"]));
        p.talent_trees = docs
            .specializations
            .as_ref()
            .map_or_else(Vec::new, talent_trees);
        p.talents = p
            .talent_trees
            .iter()
            .map(|t| (t.name.clone(), t.points))
            .collect();
        p.professions = docs.professions.as_ref().map_or_else(Vec::new, professions);
        p.gear = docs.equipment.as_ref().map_or_else(Vec::new, gear);
        p.pets = docs.hunter_pets.as_ref().map_or_else(Vec::new, pets);
        p
    }

    /// Whether to fetch an endpoint, given the summary: pets only exist for hunters.
    #[must_use]
    pub fn wants(summary: &Value, endpoint: Endpoint) -> bool {
        endpoint != Endpoint::HunterPets
            || summary["character_class"]["id"].as_u64() == Some(HUNTER)
    }

    /// CSS-friendly class name (`Death Knight` → `deathknight`), for colouring.
    #[must_use]
    pub fn class_key(&self) -> String {
        self.class
            .as_deref()
            .unwrap_or_default()
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    }
}

/// Playable class id of hunters, the same in every WoW flavour.
const HUNTER: u64 = 3;

fn str_at(v: &Value, path: &[&str]) -> Option<String> {
    path.iter()
        .try_fold(v, |v, k| v.get(k))?
        .as_str()
        .map(str::to_owned)
}

/// The first of the `wanted` keys the media document has an image for.
fn asset(media: &Value, wanted: &[&str]) -> Option<String> {
    let assets = media["assets"].as_array()?;
    wanted.iter().find_map(|want| {
        assets
            .iter()
            .find(|a| a["key"].as_str() == Some(want))
            .and_then(|a| a["value"].as_str())
            .map(str::to_owned)
    })
}

fn talent_trees(specs: &Value) -> Vec<TalentTree> {
    let Some(groups) = specs["specialization_groups"].as_array() else {
        return Vec::new();
    };
    let active = groups
        .iter()
        .find(|g| g["is_active"].as_bool() == Some(true))
        .or_else(|| groups.first());
    let mut trees: Vec<TalentTree> = active
        .and_then(|g| g["specializations"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let name = s["specialization_name"]
                .as_str()
                .or_else(|| s["specialization"]["name"].as_str())?;
            Some(TalentTree {
                name: name.to_owned(),
                points: s["spent_points"].as_u64().unwrap_or(0),
                talents: s["talents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(talent)
                    .collect(),
            })
        })
        .collect();
    trees.sort_by_key(|t| std::cmp::Reverse(t.points));
    trees
}

/// A talent taken; nameless ones are left out. Empty tooltip fields count as missing.
fn talent(t: &Value) -> Option<Talent> {
    let tip = &t["spell_tooltip"];
    let text = |k: &str| {
        tip[k]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let name = str_at(t, &["talent", "name"])
        .or_else(|| str_at(tip, &["spell", "name"]))
        .filter(|n| !n.trim().is_empty())?;
    Some(Talent {
        id: t["talent"]["id"].as_u64(),
        name,
        rank: t["talent_rank"].as_u64(),
        description: text("description"),
        cast_time: text("cast_time"),
        power_cost: text("power_cost"),
        range: text("range"),
        cooldown: text("cooldown"),
    })
}

fn professions(doc: &Value) -> Vec<Profession> {
    ["primaries", "secondaries"]
        .iter()
        .filter_map(|k| doc[k].as_array())
        .flatten()
        .filter_map(|p| {
            let name = p["profession"]["name"].as_str()?;
            let tier = p["tiers"].as_array()?.first()?;
            Some(Profession {
                name: name.to_owned(),
                skill: tier["skill_points"].as_u64()?,
                max: tier["max_skill_points"].as_u64()?,
            })
        })
        .collect()
}

fn gear(doc: &Value) -> Vec<Item> {
    doc["equipped_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            Some(Item {
                id: i["item"]["id"].as_u64(),
                slot: str_at(i, &["slot", "name"])?,
                name: i["name"].as_str()?.to_owned(),
                quality: str_at(i, &["quality", "type"])
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                level: i["level"]["value"].as_u64(),
            })
        })
        .collect()
}

/// What a worn item's in-game tooltip says, in Blizzard's own words (the equipment document's
/// `display_string`s), in the order the game shows it. Durability, sell price and transmog
/// are left out: they say nothing about the character.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ItemTip {
    /// `Binds when picked up`, `Binds when equipped`.
    pub binding: Option<String>,
    /// `Unique-Equipped`.
    pub unique: Option<String>,
    /// Where it's worn, `Two-Hand` or `Chest`, left on the slot line.
    pub worn: Option<String>,
    /// What it is, `Mace` or `Mail`, right on the slot line; not for items whose kind the
    /// game hides (rings, necks, cloaks).
    pub kind: Option<String>,
    /// `82 - 124 Damage`, left, and `Speed 3.30`, right.
    pub damage: Option<String>,
    pub speed: Option<String>,
    /// `(31.2 damage per second)`.
    pub dps: Option<String>,
    /// `126 Armor`.
    pub armor: Option<String>,
    /// A shield's `1,940 Block`.
    pub block: Option<String>,
    /// The item's own stats, `+5 Agility`, in white.
    pub stats: Vec<String>,
    /// Enchantments on it, `Enchanted: Stamina +2 and Armor +16`, in green.
    pub enchants: Vec<String>,
    /// `Requires Level 18`.
    pub requires: Option<String>,
    /// Equip bonuses (`+12 Attack Power`) and the item's spells (`Use: …`, `Equip: …`), in
    /// green.
    pub effects: Vec<String>,
    pub set: Option<ItemSet>,
    /// The flavour text, shown in quotes.
    pub description: Option<String>,
}

/// The set an item belongs to, as its tooltip lists it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ItemSet {
    /// `Lanternkeeper's Garb (2/3)`.
    pub name: String,
    /// The set's items, and whether the character wears each.
    pub pieces: Vec<(String, bool)>,
    /// `(2) Set: +10 Armor.`, and whether enough pieces are worn for it.
    pub bonuses: Vec<(String, bool)>,
}

/// The tooltips of the items in an equipment document, by slot name (as [`Item::slot`]).
#[must_use]
pub fn item_tips(doc: &Value) -> Vec<(String, ItemTip)> {
    doc["equipped_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            i["name"].as_str()?;
            Some((str_at(i, &["slot", "name"])?, item_tip(i)))
        })
        .collect()
}

/// A display string, when it says something.
fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn texts<'a>(v: &'a Value, path: &'a [&'a str]) -> impl Iterator<Item = &'a Value> + 'a {
    v.as_array()
        .into_iter()
        .flatten()
        .map(move |e| path.iter().fold(e, |e, k| &e[*k]))
}

fn item_tip(i: &Value) -> ItemTip {
    // Equip bonuses come green: flagged, or coloured pure green.
    let (green, white): (Vec<&Value>, Vec<&Value>) =
        i["stats"].as_array().into_iter().flatten().partition(|s| {
            let c = &s["display"]["color"];
            s["is_equip_bonus"].as_bool() == Some(true)
                || (c["r"].as_u64() == Some(0)
                    && c["g"].as_u64() == Some(255)
                    && c["b"].as_u64() == Some(0))
        });
    let stat = |s: &&Value| text(&s["display"]["display_string"]);
    let hidden = i["is_subclass_hidden"].as_bool() == Some(true);
    ItemTip {
        binding: text(&i["binding"]["name"]),
        unique: text(&i["unique_equipped"]),
        worn: text(&i["inventory_type"]["name"]),
        kind: if hidden {
            None
        } else {
            text(&i["item_subclass"]["name"])
        },
        damage: text(&i["weapon"]["damage"]["display_string"]),
        speed: text(&i["weapon"]["attack_speed"]["display_string"]),
        dps: text(&i["weapon"]["dps"]["display_string"]),
        armor: text(&i["armor"]["display"]["display_string"]),
        block: text(&i["shield_block"]["display"]["display_string"]),
        stats: white.iter().filter_map(stat).collect(),
        enchants: texts(&i["enchantments"], &["display_string"])
            .filter_map(text)
            .collect(),
        requires: text(&i["requirements"]["level"]["display_string"]),
        effects: green
            .iter()
            .filter_map(stat)
            .chain(texts(&i["spells"], &["description"]).filter_map(text))
            .collect(),
        set: item_set(&i["set"]),
        description: text(&i["description"]),
    }
}

fn item_set(set: &Value) -> Option<ItemSet> {
    let name = text(&set["display_string"]).or_else(|| text(&set["item_set"]["name"]))?;
    let pieces: Vec<(String, bool)> = texts(&set["items"], &[])
        .filter_map(|p| {
            Some((
                text(&p["item"]["name"])?,
                p["is_equipped"].as_bool() == Some(true),
            ))
        })
        .collect();
    let worn = pieces.iter().filter(|(_, on)| *on).count();
    let bonuses = texts(&set["effects"], &[])
        .filter_map(|e| {
            let active = e["is_active"].as_bool().unwrap_or_else(|| {
                e["required_count"]
                    .as_u64()
                    .is_some_and(|n| bonus_active(worn, n))
            });
            Some((text(&e["display_string"])?, active))
        })
        .collect();
    Some(ItemSet {
        name,
        pieces,
        bonuses,
    })
}

/// Whether a set bonus needing `required` pieces holds with `worn` of them on.
fn bonus_active(worn: usize, required: u64) -> bool {
    u64::try_from(worn).is_ok_and(|w| w >= required)
}

/// Ranks item qualities from poor (0) to legendary and beyond; unknown ones rank with poor.
#[must_use]
pub fn quality_rank(quality: &str) -> u8 {
    match quality {
        "common" => 1,
        "uncommon" => 2,
        "rare" => 3,
        "epic" => 4,
        "legendary" => 5,
        "artifact" => 6,
        "heirloom" => 7,
        _ => 0,
    }
}

/// Items in `gear` the character never wore before (their ids aren't in `worn`), of at least
/// `min_quality`, best first. Swapping back into a set worn earlier finds nothing new.
#[must_use]
pub fn new_items<S: BuildHasher>(
    gear: &[Item],
    worn: &HashSet<u64, S>,
    min_quality: &str,
) -> Vec<Item> {
    let min = quality_rank(min_quality);
    let mut items: Vec<Item> = gear
        .iter()
        .filter(|i| i.id.is_some_and(|id| !worn.contains(&id)))
        .filter(|i| quality_rank(&i.quality) >= min)
        .cloned()
        .collect();
    items.sort_by_key(|i| {
        (
            std::cmp::Reverse(quality_rank(&i.quality)),
            std::cmp::Reverse(i.level),
        )
    });
    items
}

/// Talent points spent since `before`, per tree, most first.
#[must_use]
pub fn talent_gains(before: &[(String, u64)], after: &[(String, u64)]) -> Vec<(String, u64)> {
    let mut gains: Vec<(String, u64)> = after
        .iter()
        .filter_map(|(tree, points)| {
            let had = before
                .iter()
                .find(|(t, _)| t == tree)
                .map_or(0, |(_, p)| *p);
            let gained = points.checked_sub(had).filter(|g| *g > 0)?;
            Some((tree.clone(), gained))
        })
        .collect();
    gains.sort_by_key(|g| std::cmp::Reverse(g.1));
    gains
}

/// The slots of a character sheet: the left column, the right one and the weapons below, as
/// the Armory names them.
pub const DOLL: [&[&str]; 3] = [
    &[
        "Head",
        "Neck",
        "Shoulders",
        "Back",
        "Chest",
        "Shirt",
        "Tabard",
        "Wrist",
    ],
    &[
        "Hands",
        "Waist",
        "Legs",
        "Feet",
        "Ring 1",
        "Ring 2",
        "Trinket 1",
        "Trinket 2",
    ],
    &["Main Hand", "Off Hand", "Ranged"],
];

/// The gear laid out as a character sheet ([`DOLL`]): each column's slots with what's in them.
/// Gear in a slot the sheet doesn't have (ammo) is left out.
#[must_use]
pub fn doll(gear: &[Item]) -> [Vec<(&'static str, Option<&Item>)>; 3] {
    DOLL.map(|column| {
        column
            .iter()
            .map(|slot| (*slot, gear.iter().find(|item| item.slot == *slot)))
            .collect()
    })
}

/// The skill cap of the last rank, Artisan. Reaching it is mastering the profession.
pub const ARTISAN_MAX: u64 = 300;

/// The rank a profession's skill cap stands for, from Apprentice (75) to Artisan (300).
#[must_use]
pub fn rank(max_skill: u64) -> Option<&'static str> {
    Some(match max_skill {
        75 => "Apprentice",
        150 => "Journeyman",
        225 => "Expert",
        ARTISAN_MAX => "Artisan",
        _ => return None,
    })
}

/// Progress in a profession worth telling a squad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Craft {
    pub profession: String,
    pub step: CraftStep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CraftStep {
    /// Trained a rank past Apprentice: `Journeyman`, `Expert` or `Artisan`.
    Rank(&'static str),
    /// Reached the Artisan cap, 300 of 300.
    Mastered,
}

/// Ranks trained and professions mastered since `before`, primaries first. The rank shows in
/// the skill cap, which only goes up at a trainer, so skill points gained on the way don't
/// count. A profession `before` doesn't have is left out: learning one is Apprentice, and a
/// missing document would make every profession look new.
#[must_use]
pub fn craft_gains(before: &[Profession], after: &[Profession]) -> Vec<Craft> {
    after
        .iter()
        .filter_map(|p| {
            let was = before.iter().find(|b| b.name == p.name)?;
            let step = if p.max == ARTISAN_MAX && p.skill >= ARTISAN_MAX && was.skill < ARTISAN_MAX
            {
                CraftStep::Mastered
            } else if p.max > was.max && p.max > 75 {
                CraftStep::Rank(rank(p.max)?)
            } else {
                return None;
            };
            Some(Craft {
                profession: p.name.clone(),
                step,
            })
        })
        .collect()
}

fn pets(doc: &Value) -> Vec<Pet> {
    let mut pets: Vec<Pet> = doc["hunter_pets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(Pet {
                name: p["name"].as_str()?.to_owned(),
                level: p["level"].as_u64(),
                creature: str_at(p, &["creature", "name"]),
                active: p["is_active"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    pets.sort_by_key(|p| !p.active);
    pets
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(name: &str) -> Value {
        let path = format!("{}/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn full() -> Documents {
        let mut docs = Documents::default();
        for e in Endpoint::ALL {
            docs.set(e, fixture(e.as_str()));
        }
        docs
    }

    fn prof(name: &str, skill: u64, max: u64) -> Profession {
        Profession {
            name: name.into(),
            skill,
            max,
        }
    }

    #[test]
    fn gear_goes_on_the_sheet() {
        let p = Profile::from_documents(&full());
        let [left, right, weapons] = doll(&p.gear);
        assert_eq!(left.len(), 8);
        assert_eq!(right.len(), 8);
        assert_eq!(weapons.len(), 3);
        assert_eq!(left[0].0, "Head");
        assert_eq!(left[0].1.map(|i| i.name.as_str()), Some("Red Defias Mask"));
        assert_eq!(right[4], ("Ring 1", None));
    }

    #[test]
    fn ranks_and_mastery_are_craft_gains() {
        let before = [
            prof("Tailoring", 148, 150),
            prof("Skinning", 299, 300),
            prof("Cooking", 70, 75),
            prof("Fishing", 10, 75),
        ];
        let after = [
            prof("Tailoring", 150, 225),
            prof("Skinning", 300, 300),
            prof("Cooking", 75, 150),
            prof("Fishing", 40, 75),
            prof("Mining", 1, 75),
        ];
        assert_eq!(
            craft_gains(&before, &after),
            [
                Craft {
                    profession: "Tailoring".into(),
                    step: CraftStep::Rank("Expert")
                },
                Craft {
                    profession: "Skinning".into(),
                    step: CraftStep::Mastered
                },
                Craft {
                    profession: "Cooking".into(),
                    step: CraftStep::Rank("Journeyman")
                },
            ]
        );
        // Nothing new, nothing known before, or a profession dropped: nothing.
        assert_eq!(craft_gains(&after, &after), []);
        assert_eq!(craft_gains(&[], &after), []);
        assert_eq!(craft_gains(&after, &[]), []);
        // A cap that isn't a rank isn't news.
        assert_eq!(
            craft_gains(&[prof("Odd", 1, 150)], &[prof("Odd", 1, 175)]),
            []
        );
    }

    #[test]
    fn reads_the_summary() {
        let p = Profile::from_documents(&full());
        assert_eq!(p.name.as_deref(), Some("Aldric"));
        assert_eq!(p.surname.as_deref(), Some("Thornwood"));
        assert_eq!(p.level, Some(26));
        assert_eq!(p.race.as_deref(), Some("Night Elf"));
        assert_eq!(p.class.as_deref(), Some("Rogue"));
        assert_eq!(p.faction.as_deref(), Some("ALLIANCE"));
        assert_eq!(p.guild.as_deref(), Some("Order of the Lantern"));
        assert_eq!(p.guild_slug.as_deref(), Some("order-of-the-lantern"));
        assert_eq!(p.ruleset.as_deref(), Some("Normal"));
        assert_eq!(p.last_login_ms, Some(1_794_955_893_000));
        assert_eq!(p.class_key(), "rogue");
    }

    #[test]
    fn reads_the_other_documents() {
        let p = Profile::from_documents(&full());
        assert_eq!(
            p.avatar_url.as_deref(),
            Some("https://render.worldofwarcraft.com/forever-eu/character/1-avatar.jpg")
        );
        assert_eq!(
            p.talents,
            [("Combat".to_owned(), 17), ("Assassination".to_owned(), 5)]
        );
        assert_eq!(
            p.professions,
            [
                Profession {
                    name: "Skinning".into(),
                    skill: 158,
                    max: 225
                },
                Profession {
                    name: "Cooking".into(),
                    skill: 40,
                    max: 75
                },
            ]
        );
        assert_eq!(
            p.render_url.as_deref(),
            Some("https://render.worldofwarcraft.com/forever-eu/character/1-main-raw.png")
        );
        assert_eq!(p.gear.len(), 3);
        assert_eq!(p.gear[1].id, Some(2));
        assert_eq!(p.gear[0].quality, "poor");
        assert_eq!(p.gear[1].level, Some(18));
        assert_eq!(
            p.pets,
            [
                Pet {
                    name: "Biscuit".into(),
                    level: Some(24),
                    creature: Some("Plainstrider".into()),
                    active: true
                },
                Pet {
                    name: "Mossy".into(),
                    level: Some(22),
                    creature: Some("Forest Spider".into()),
                    active: false
                },
            ]
        );
    }

    #[test]
    fn pets_only_for_hunters() {
        let hunter = json!({"character_class": {"id": 3}});
        let rogue = fixture("summary");
        assert!(Profile::wants(&hunter, Endpoint::HunterPets));
        assert!(!Profile::wants(&rogue, Endpoint::HunterPets));
        assert!(Profile::wants(&rogue, Endpoint::Equipment));
    }

    #[test]
    fn tolerates_missing_and_odd_documents() {
        let mut docs = Documents::default();
        assert_eq!(Profile::from_documents(&docs), Profile::default());
        docs.set(Endpoint::Summary, json!({"level": "high", "race": []}));
        docs.set(Endpoint::Media, json!({"assets": "none"}));
        docs.set(
            Endpoint::Specializations,
            json!({"specialization_groups": [{}]}),
        );
        assert_eq!(Profile::from_documents(&docs), Profile::default());
    }

    fn item(id: u64, slot: &str, quality: &str, level: u64) -> Item {
        Item {
            id: Some(id),
            slot: slot.into(),
            name: format!("Item {id}"),
            quality: quality.into(),
            level: Some(level),
        }
    }

    #[test]
    fn new_items_are_ones_never_worn() {
        let gear = [
            item(1, "Head", "rare", 50),
            item(2, "Chest", "epic", 60),
            item(3, "Finger 1", "rare", 58),
            item(4, "Finger 2", "uncommon", 55),
            item(5, "Shirt", "common", 1),
            Item {
                id: None,
                ..item(6, "Back", "epic", 60)
            },
        ];
        let worn: HashSet<u64> = [1].into();
        let ids = |items: Vec<Item>| items.iter().map(|i| i.id.unwrap()).collect::<Vec<_>>();
        // Best first; what was worn before and items without an id don't count.
        assert_eq!(ids(new_items(&gear, &worn, "uncommon")), [2, 3, 4]);
        assert_eq!(ids(new_items(&gear, &worn, "rare")), [2, 3]);
        assert_eq!(ids(new_items(&gear, &worn, "poor")), [2, 3, 4, 5]);
        // Putting an old set back on is nothing new.
        let all: HashSet<u64> = (1..=6).collect();
        assert_eq!(new_items(&gear, &all, "poor"), []);
    }

    #[test]
    fn talent_gains_per_tree() {
        let before = [("Combat".to_owned(), 17), ("Assassination".to_owned(), 5)];
        let after = [
            ("Combat".to_owned(), 18),
            ("Assassination".to_owned(), 5),
            ("Subtlety".to_owned(), 2),
        ];
        assert_eq!(
            talent_gains(&before, &after),
            [("Subtlety".to_owned(), 2), ("Combat".to_owned(), 1)]
        );
        // A respec that took points away gains nothing there.
        assert_eq!(talent_gains(&after, &before), []);
    }

    #[test]
    fn qualities_rank_upwards() {
        let order = ["poor", "common", "uncommon", "rare", "epic", "legendary"];
        assert!(
            order
                .windows(2)
                .all(|w| quality_rank(w[0]) < quality_rank(w[1]))
        );
        assert_eq!(quality_rank("shiny"), 0);
    }

    #[test]
    fn reads_item_tooltips() {
        let tips = item_tips(&fixture("equipment"));
        let slots: Vec<&str> = tips.iter().map(|(s, _)| s.as_str()).collect();
        // The empty shirt slot has no item, so no tooltip.
        assert_eq!(slots, ["Head", "Chest", "Main Hand"]);
        let mask = &tips[0].1;
        assert_eq!(mask.binding.as_deref(), Some("Binds when equipped"));
        assert_eq!(
            (mask.worn.as_deref(), mask.kind.as_deref()),
            (Some("Head"), Some("Leather"))
        );
        assert_eq!(mask.armor.as_deref(), Some("41 Armor"));
        assert_eq!(mask.stats, ["+2 Agility", "-1 Spirit"]);
        assert_eq!(mask.requires.as_deref(), Some("Requires Level 10"));
        assert_eq!((mask.enchants.len(), mask.effects.len()), (0, 0));
        assert_eq!(mask.set, None);

        let jerkin = &tips[1].1;
        assert_eq!(jerkin.unique.as_deref(), Some("Unique-Equipped"));
        assert_eq!(jerkin.stats, ["+3 Stamina"]);
        assert_eq!(jerkin.enchants, ["Enchanted: Stamina +2 and Armor +16"]);
        assert_eq!(
            jerkin.effects,
            [
                "+6 Attack Power",
                "Use: Light a small lantern, revealing nearby footprints. (10 Min Cooldown)"
            ]
        );
        assert_eq!(
            jerkin.set,
            Some(ItemSet {
                name: "Lanternkeeper's Garb (2/3)".into(),
                pieces: vec![
                    ("Tanned Leather Jerkin".into(), true),
                    ("Lanternkeeper's Gloves".into(), true),
                    ("Lanternkeeper's Boots".into(), false),
                ],
                bonuses: vec![
                    ("(2) Set: +10 Armor.".into(), true),
                    ("(3) Set: +5 Stamina.".into(), false),
                ],
            })
        );
        assert_eq!(
            jerkin.description.as_deref(),
            Some("Smells faintly of lamp oil.")
        );

        let cudgel = &tips[2].1;
        assert_eq!(
            (cudgel.worn.as_deref(), cudgel.kind.as_deref()),
            (Some("Two-Hand"), Some("Mace"))
        );
        assert_eq!(cudgel.damage.as_deref(), Some("21 - 33 Damage"));
        assert_eq!(cudgel.speed.as_deref(), Some("Speed 3.00"));
        assert_eq!(cudgel.dps.as_deref(), Some("(9.0 damage per second)"));
    }

    #[test]
    fn tooltips_hide_what_the_game_hides() {
        let doc = json!({"equipped_items": [{
            "slot": {"name": "Finger 1"},
            "name": "Plain Band",
            "inventory_type": {"name": "Finger"},
            "item_subclass": {"name": "Miscellaneous"},
            "is_subclass_hidden": true,
            "stats": [{"display": {"display_string": "+1 Defense", "color": {"r": 0, "g": 255, "b": 0}}}],
            "set": {"display_string": "Odd Pair (1/2)", "is_active": "yes", "effects": [
                {"display_string": "(2) Set: Shiny.", "required_count": 2, "is_active": true},
                {"display_string": "  "}
            ]},
            "spells": [{"description": ""}],
            "enchantments": "none",
            "durability": {"display_string": "Durability 20 / 20"}
        }]});
        let tips = item_tips(&doc);
        let ring = &tips[0].1;
        assert_eq!(ring.kind, None);
        // Pure green is an equip bonus even unflagged.
        assert_eq!(ring.stats, Vec::<String>::new());
        assert_eq!(ring.effects, ["+1 Defense"]);
        // Blizzard's word on a bonus wins; blank lines are dropped.
        let set = ring.set.as_ref().unwrap();
        assert_eq!(set.bonuses, [("(2) Set: Shiny.".to_owned(), true)]);
        assert_eq!(set.pieces, []);
        assert_eq!(
            *ring,
            ItemTip {
                worn: Some("Finger".into()),
                effects: vec!["+1 Defense".into()],
                set: ring.set.clone(),
                ..ItemTip::default()
            }
        );
        assert_eq!(item_tips(&json!({"equipped_items": {}})), []);
        assert_eq!(item_tips(&json!([])), []);
    }

    proptest::proptest! {
        #[test]
        fn set_bonuses_hold_with_enough_pieces(
            worn in proptest::collection::vec(proptest::bool::ANY, 0..8),
            required in 0u64..10,
        ) {
            let items: Vec<Value> = worn
                .iter()
                .enumerate()
                .map(|(n, on)| json!({"item": {"name": format!("Piece {n}")}, "is_equipped": on}))
                .collect();
            let set = item_set(&json!({
                "display_string": "Some Set",
                "items": items,
                "effects": [{"display_string": "(n) Set: Something.", "required_count": required}],
            }))
            .unwrap();
            let on = worn.iter().filter(|w| **w).count();
            proptest::prop_assert_eq!(set.pieces.len(), worn.len());
            proptest::prop_assert_eq!(set.bonuses[0].1, u64::try_from(on).unwrap() >= required);
        }

        #[test]
        fn tooltips_never_have_blank_lines(lines in proptest::collection::vec("[ a-z+0-9]{0,6}", 0..6)) {
            let stats: Vec<Value> = lines
                .iter()
                .map(|l| json!({"display": {"display_string": l}}))
                .collect();
            let spells: Vec<Value> = lines.iter().map(|l| json!({"description": l})).collect();
            let doc = json!({"equipped_items": [{
                "slot": {"name": "Head"},
                "name": "Thing",
                "stats": stats,
                "spells": spells,
                "binding": {"name": lines.first()},
            }]});
            let tip = &item_tips(&doc)[0].1;
            let kept = lines.iter().filter(|l| !l.trim().is_empty()).count();
            proptest::prop_assert_eq!(tip.stats.len(), kept);
            proptest::prop_assert_eq!(tip.effects.len(), kept);
            proptest::prop_assert!(tip.stats.iter().chain(&tip.effects).chain(&tip.binding).all(|s| !s.trim().is_empty()));
        }
    }

    #[test]
    fn endpoint_names_round_trip() {
        for e in Endpoint::ALL {
            assert_eq!(Endpoint::parse(e.as_str()), Some(e));
        }
    }

    #[test]
    fn reads_the_talents_taken() {
        let p = Profile::from_documents(&full());
        let names: Vec<(&str, Vec<_>)> = p
            .talent_trees
            .iter()
            .map(|t| {
                (
                    t.name.as_str(),
                    t.talents
                        .iter()
                        .map(|x| (x.name.as_str(), x.rank))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("Combat", vec![("Precision", Some(5)), ("Riposte", Some(1))]),
                ("Assassination", vec![("Malice", Some(5))]),
            ]
        );
        assert_eq!(
            p.talent_trees[0].talents[1],
            Talent {
                id: Some(900_002),
                name: "Riposte".into(),
                rank: Some(1),
                description: Some(
                    "A strike that becomes active after parrying an opponent's attack. \
                     It deals 150% weapon damage and disarms the target for 6 sec."
                        .into()
                ),
                cast_time: Some("Instant".into()),
                power_cost: Some("10 Energy".into()),
                range: Some("Melee Range".into()),
                cooldown: Some("6 sec cooldown".into()),
            }
        );
        // A passive talent has no cost, range or cooldown.
        let precision = &p.talent_trees[0].talents[0];
        assert_eq!(precision.cast_time.as_deref(), Some("Passive"));
        assert_eq!(
            (&precision.power_cost, &precision.range, &precision.cooldown),
            (&None, &None, &None)
        );
    }

    #[test]
    fn talents_make_do_with_what_is_there() {
        let doc = json!({"specialization_groups": [{"is_active": true, "specializations": [{
            "specialization_name": "Arms",
            "spent_points": 3,
            "talents": [
                // No talent name: the spell's will do.
                {"spell_tooltip": {"spell": {"name": "Deflection"}, "description": " ", "power_cost": ""}},
                // Nothing to call it by: left out.
                {"talent_rank": 2},
                {"talent": {"name": "  "}},
                "junk",
            ],
        }]}]});
        let trees = talent_trees(&doc);
        assert_eq!(
            trees,
            [TalentTree {
                name: "Arms".into(),
                points: 3,
                talents: vec![Talent {
                    name: "Deflection".into(),
                    ..Talent::default()
                }],
            }]
        );
        assert_eq!(talent_trees(&json!({})), []);
        assert_eq!(talent_trees(&json!({"specialization_groups": "no"})), []);
    }

    proptest::proptest! {
        /// Whatever talents a tree lists, the ones with names come back in order, with their
        /// ranks and descriptions, and the trees keep the totals `talents` reports.
        #[test]
        fn talents_round_trip(
            trees in proptest::collection::vec(
                (
                    "[A-Z][a-z]{1,10}",
                    0u64..=51,
                    proptest::collection::vec(
                        ("[A-Za-z ]{0,12}", proptest::option::of(1u64..=5), proptest::option::of("[ -~]{0,40}")),
                        0..6,
                    ),
                ),
                0..4,
            )
        ) {
            let doc = json!({"specialization_groups": [{"is_active": true, "specializations":
                trees.iter().enumerate().map(|(i, (name, points, talents))| json!({
                    // Numbered, so no two trees share a name.
                    "specialization_name": format!("{name}{i}"),
                    "spent_points": points,
                    "talents": talents.iter().map(|(t, rank, desc)| json!({
                        "talent": {"name": t},
                        "talent_rank": rank,
                        "spell_tooltip": {"description": desc},
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            }]});
            let mut docs = Documents::default();
            docs.set(Endpoint::Specializations, doc);
            let p = Profile::from_documents(&docs);
            proptest::prop_assert_eq!(p.talent_trees.len(), trees.len());
            let totals: Vec<(String, u64)> =
                p.talent_trees.iter().map(|t| (t.name.clone(), t.points)).collect();
            proptest::prop_assert_eq!(&p.talents, &totals);
            for tree in &p.talent_trees {
                let (_, (_, _, talents)) = trees
                    .iter()
                    .enumerate()
                    .find(|(i, (n, _, _))| format!("{n}{i}") == tree.name)
                    .unwrap();
                let named: Vec<_> = talents
                    .iter()
                    .filter(|(t, _, _)| !t.trim().is_empty())
                    .map(|(t, rank, desc)| {
                        (
                            t.clone(),
                            *rank,
                            desc.as_deref().map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned),
                        )
                    })
                    .collect();
                let got: Vec<_> = tree
                    .talents
                    .iter()
                    .map(|t| (t.name.clone(), t.rank, t.description.clone()))
                    .collect();
                proptest::prop_assert_eq!(got, named);
            }
        }
    }
}
