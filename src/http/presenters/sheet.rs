//! A character's page below its header: gear, professions, talents, history and looks.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use laravel::prelude::route;
use serde::Serialize;
use serde_json::{Value, json};
use zesquad_core::archive::Utc;
use zesquad_core::armory::{ARTISAN_MAX, CraftStep, Endpoint, ItemTip, Profile, Talent};
use zesquad_core::armory::{doll, item_tips, rank};
use zesquad_core::history::{self, Event};
use zesquad_core::items::icon_url;

use super::CHANGES_DAYS;
use super::member::item;
use crate::http::handlers::squads::characters::looks;
use crate::links;
use crate::models::{ArmoryCharacter, ArmoryRender, Character, History, Item, Squad};

/// The most talent points a tree can hold: all 51 a level 60 character has.
const TALENT_TREE_MAX: u64 = 51;

/// How many history entries the page shows.
const HISTORY_SHOWN: usize = 60;

/// The character sheet, profession bars and talent bars of a profile.
#[derive(Serialize)]
pub struct Sheet {
    /// Left column, right column, weapons.
    doll: Vec<Vec<Slot>>,
    /// The slots with nothing in them, for the line that lists them on narrow screens.
    empty_slots: String,
    professions: Vec<Value>,
    talents: Vec<Value>,
    talent_tree_max: u64,
}

#[derive(Serialize)]
struct Slot {
    name: &'static str,
    /// The id of its tooltip: `tip-gear-main-hand`.
    tip_id: String,
    item: Option<Value>,
    /// The item's icon, once the item sync has found it.
    icon: Option<String>,
    /// First worn lately.
    new: bool,
    /// What the item's in-game tooltip says.
    tip: Option<Value>,
}

impl Sheet {
    /// `new` are the ids of items first worn lately.
    pub async fn of(
        character: &ArmoryCharacter,
        profile: &Profile,
        new: &HashSet<u64>,
    ) -> laravel::Result<Self> {
        // The icons found so far.
        let worn: Vec<u64> = profile.gear.iter().filter_map(|i| i.id).collect();
        let icons = Item::icons(&worn).await?;
        let document = character.document(Endpoint::Equipment).await?;
        let mut tips: HashMap<String, ItemTip> = document
            .map_or_else(Vec::new, |document| item_tips(&document))
            .into_iter()
            .rev()
            .collect();
        let doll = doll(&profile.gear).map(|column| {
            let slots = column.into_iter().map(|(slot, worn)| {
                let id = worn.and_then(|i| i.id);

                Slot {
                    name: slot,
                    tip_id: tip_id(slot),
                    item: worn.map(item),
                    icon: id
                        .and_then(|id| icons.get(&id))
                        .map(|icon| icon_url(Some(*icon), 36)),
                    new: id.is_some_and(|id| new.contains(&id)),
                    tip: worn.and_then(|_| tips.remove(slot)).as_ref().map(tip),
                }
            });

            slots.collect::<Vec<_>>()
        });

        Ok(Self {
            empty_slots: doll
                .iter()
                .flatten()
                .filter(|slot| slot.item.is_none())
                .map(|slot| slot.name)
                .collect::<Vec<_>>()
                .join(", "),
            doll: doll.into(),
            professions: professions(profile),
            talents: talents(profile),
            talent_tree_max: TALENT_TREE_MAX,
        })
    }
}

fn tip_id(slot: &str) -> String {
    let slug: String = slot
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();

    format!("tip-gear-{slug}")
}

fn tip(t: &ItemTip) -> Value {
    json!({
        "binding": t.binding, "unique": t.unique, "worn": t.worn, "kind": t.kind,
        "damage": t.damage, "speed": t.speed, "dps": t.dps, "armor": t.armor, "block": t.block,
        "stats": t.stats, "enchants": t.enchants, "requires": t.requires, "effects": t.effects,
        "description": t.description,
        "set": t.set.as_ref().map(|set| {
            json!({ "name": set.name, "pieces": set.pieces, "bonuses": set.bonuses })
        }),
    })
}

/// `n` in percent of `of`, for the bars.
fn percent(n: u64, of: u64) -> u64 {
    (n.min(of) * 100).checked_div(of).unwrap_or_default()
}

fn professions(profile: &Profile) -> Vec<Value> {
    let professions = profile.professions.iter().map(|p| {
        json!({
            "name": p.name,
            "skill": p.skill,
            "max": p.max,
            "rank": rank(p.max),
            "skill_pct": percent(p.skill, ARTISAN_MAX),
            "max_pct": percent(p.max, ARTISAN_MAX),
        })
    });

    professions.collect()
}

fn talents(profile: &Profile) -> Vec<Value> {
    let taken = |t: &Talent| {
        json!({
            "name": t.name, "rank": t.rank, "description": t.description, "range": t.range,
            "cast_time": t.cast_time, "power_cost": t.power_cost, "cooldown": t.cooldown,
        })
    };
    let trees = profile.talent_trees.iter().map(|tree| {
        json!({
            "tree": tree.name,
            "points": tree.points,
            "pct": percent(tree.points, TALENT_TREE_MAX),
            "taken": tree.talents.iter().map(taken).collect::<Vec<_>>(),
        })
    });

    trees.collect()
}

/// What happened since the squad added a character: what came before was seen because some
/// other squad had it, and isn't this squad's to know.
#[derive(Serialize)]
pub struct Story {
    since: Since,
    history: Vec<Happening>,
    /// How many older events the history leaves out.
    history_earlier: usize,
    /// Ids of the items first worn lately.
    #[serde(skip)]
    pub new_items: HashSet<u64>,
}

/// Since the squad added a character: when, and what changed, in a few words each.
#[derive(Serialize)]
pub struct Since {
    added: String,
    figures: Vec<String>,
}

#[derive(Serialize)]
struct Happening {
    #[serde(skip)]
    at: i64,
    when: String,
    kind: &'static str,
    text: String,
    gear: Vec<Value>,
}

impl Story {
    /// Of a character loaded with [`Character::load_member`], in the squad called `squad`.
    pub fn new(kept: &History, profile: &Profile, character: &Character, squad: &str) -> Self {
        let now = laravel::now().timestamp().as_second();
        let added = character.added_at.as_second();
        let entries = history::history(&kept.levels, &kept.equipment, &kept.professions, added);
        let then = character.armory.level_at(character.added_at);
        let summary = history::summarise(&entries);
        let levels = then
            .zip(profile.level)
            .filter(|(from, to)| to > from)
            .map(|(from, to)| format!("Level {from} → {to}"));
        let items = match summary.new_items {
            0 => None,
            1 => Some("1 new item".to_owned()),
            n => Some(format!("{n} new items")),
        };
        let crafts = summary.crafts.iter().map(|c| match c.step {
            CraftStep::Mastered => format!("Mastered {}", c.profession),
            CraftStep::Rank(rank) => format!("{rank} {}", c.profession),
        });
        let since = Since {
            added: day(added, now),
            figures: levels.into_iter().chain(items).chain(crafts).collect(),
        };
        let new_items = history::new_since(&entries, now - CHANGES_DAYS * 86_400);
        let joined = Happening {
            at: added,
            when: day(added, now),
            kind: "join",
            text: match then {
                Some(level) => format!("Added to {squad} at level {level}"),
                None => format!("Added to {squad}"),
            },
            gear: Vec::new(),
        };
        let events = entries
            .into_iter()
            .map(|e| Happening::new(e, now))
            .collect();
        let (history, history_earlier) = shown(events, joined);

        Self {
            since,
            history,
            history_earlier,
            new_items,
        }
    }
}

impl Happening {
    fn new(entry: history::Entry, now: i64) -> Self {
        let (kind, text, gear) = match entry.event {
            Event::Levelled { level } => ("level", format!("Reached level {level}"), Vec::new()),
            Event::Geared { gear } => ("gear", "Put on".to_owned(), gear),
            Event::Crafted { craft } => {
                let text = match craft.step {
                    CraftStep::Mastered => format!("Mastered {}", craft.profession),
                    CraftStep::Rank(rank) => format!("{rank} in {}", craft.profession),
                };
                ("craft", text, Vec::new())
            }
        };

        Self {
            at: entry.at,
            when: day(entry.at, now),
            kind,
            text,
            gear: gear.iter().map(item).collect(),
        }
    }
}

/// The newest [`HISTORY_SHOWN`] events, ending with the character's adding, and how many older
/// ones were left out. A day's events say the day once.
fn shown(mut events: Vec<Happening>, joined: Happening) -> (Vec<Happening>, usize) {
    events.push(joined);
    // Stable, so at the same time the order `history` gave stays.
    events.sort_by_key(|event| Reverse(event.at));
    let earlier = events.len().saturating_sub(HISTORY_SHOWN);
    if earlier > 0 {
        // The adding is the oldest; keep it, as where the story starts.
        let joined = events.pop();
        events.truncate(HISTORY_SHOWN - 1);
        events.extend(joined);
    }
    let mut day_before = String::new();
    for event in &mut events {
        if event.when == day_before {
            event.when.clear();
        } else {
            day_before.clone_from(&event.when);
        }
    }

    (events, earlier)
}

/// "today", "yesterday", "27 Nov" in the same year, "27 Nov 2025" before.
fn day(at: i64, now: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (then, today) = (Utc::from_unix(at), Utc::from_unix(now));
    let month = MONTHS[usize::try_from(then.month.saturating_sub(1)).unwrap_or_default() % 12];

    match now.div_euclid(86_400) - at.div_euclid(86_400) {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        _ if then.year == today.year => format!("{} {month}", then.day),
        _ => format!("{} {month} {}", then.day, then.year),
    }
}

/// A kept render on the character's page.
#[derive(Serialize)]
pub struct Look {
    url: String,
    caption: String,
}

impl Look {
    pub fn new(render: &ArmoryRender, squad: &Squad, character: &Character) -> Self {
        let level = render.level.map(|level| format!("Level {level}"));
        let now = laravel::now().timestamp();
        let when = day(render.fetched_at.as_second(), now.as_second());
        let look = format!("{}.png", render.id);

        Self {
            url: links::to(route!(looks::show, squad, character, look)),
            caption: level
                .into_iter()
                .chain([when])
                .collect::<Vec<_>>()
                .join(" · "),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_history_is_cut_but_keeps_its_start_and_says_so() {
        let (start, now) = (1_000_000, 10_000_000);
        let levels: Vec<(i64, u64)> = (0..=80_u32)
            .map(|n| (start + i64::from(n) * 3600, u64::from(n) + 1))
            .collect();
        let entries = history::history(&levels, &[], &[], start);
        let all = entries.len() + 1;
        let joined = Happening {
            at: start,
            when: day(start, now),
            kind: "join",
            text: "Added to Test".to_owned(),
            gear: Vec::new(),
        };
        let events = entries
            .into_iter()
            .map(|e| Happening::new(e, now))
            .collect();

        let (history, earlier) = shown(events, joined);

        assert_eq!(history.len(), HISTORY_SHOWN);
        assert_eq!(earlier, all - HISTORY_SHOWN);
        assert_eq!(history.last().map(|e| e.kind), Some("join"));
    }
}
