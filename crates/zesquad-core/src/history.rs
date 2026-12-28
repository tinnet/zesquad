//! A character's story, told from its Armory snapshots: levels reached, gear put on for the
//! first time, profession ranks trained. The same events Discord posts about, for every
//! fetch kept.

use std::collections::HashSet;

use crate::armory::{Craft, Item, Profession, craft_gains, new_items};

/// One thing that happened, and when it was first seen (Unix seconds).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub at: i64,
    pub event: Event,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Levelled {
        level: u64,
    },
    /// Uncommon or better gear never worn before, best first.
    Geared {
        gear: Vec<Item>,
    },
    Crafted {
        craft: Craft,
    },
}

/// The snapshots from `from` on, of one endpoint's, oldest first.
fn starting<T>(snapshots: &[(i64, T)], from: i64) -> &[(i64, T)] {
    &snapshots[snapshots.partition_point(|(at, _)| *at < from)..]
}

/// The character's level at `at`: the last one seen before then, or else the first seen from
/// then on (a character is added before its first fetch). Levels from before `from` don't
/// count, as in [`history`].
#[must_use]
pub fn level_at(levels: &[(i64, u64)], from: i64, at: i64) -> Option<u64> {
    // Seconds are coarse: a refresh in the second it was added comes after.
    let levels = starting(levels, from);
    levels
        .iter()
        .rev()
        .find(|(seen, _)| *seen < at)
        .or_else(|| levels.iter().find(|(seen, _)| *seen >= at))
        .map(|(_, level)| *level)
}

/// The events in a character's snapshots from `since` on, newest first. Each list is one
/// endpoint's snapshots, oldest first, with when they were fetched. Earlier snapshots still
/// count as what came before: gear worn before `since` isn't new after it.
///
/// Those from before `from` are too old to compare with (nobody followed the character for a
/// while): the first from then on is where it starts, not news. They only say what gear it
/// has worn.
#[must_use]
pub fn history(
    levels: &[(i64, u64)],
    equipment: &[(i64, Vec<Item>)],
    professions: &[(i64, Vec<Profession>)],
    from: i64,
    since: i64,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    for pair in starting(levels, from).windows(2) {
        let ((_, was), (at, level)) = (pair[0], pair[1]);
        if level > was {
            entries.push(Entry {
                at,
                event: Event::Levelled { level },
            });
        }
    }
    let mut worn: HashSet<u64> = HashSet::new();
    let start = equipment.len() - starting(equipment, from).len();
    for (i, (at, gear)) in equipment.iter().enumerate() {
        if i > start {
            let gear = new_items(gear, &worn, "uncommon");
            if !gear.is_empty() {
                entries.push(Entry {
                    at: *at,
                    event: Event::Geared { gear },
                });
            }
        }
        worn.extend(gear.iter().filter_map(|item| item.id));
    }
    for pair in starting(professions, from).windows(2) {
        for craft in craft_gains(&pair[0].1, &pair[1].1) {
            entries.push(Entry {
                at: pair[1].0,
                event: Event::Crafted { craft },
            });
        }
    }
    entries.retain(|e| e.at >= since);
    // Newest first; at the same time, levels before gear before crafts, as the cards read.
    let rank = |e: &Event| match e {
        Event::Crafted { .. } => 2,
        Event::Geared { .. } => 1,
        Event::Levelled { .. } => 0,
    };
    entries.sort_by_key(|e| (std::cmp::Reverse(e.at), rank(&e.event)));
    entries
}

/// What some history adds up to, for a line about it: how many items were put on for the first
/// time, and the newest step in each profession, newest first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Summary {
    pub new_items: usize,
    pub crafts: Vec<Craft>,
}

/// Sums up `entries`, newest first as [`history`] gives them.
#[must_use]
pub fn summarise(entries: &[Entry]) -> Summary {
    let mut summary = Summary::default();
    for entry in entries {
        match &entry.event {
            Event::Levelled { .. } => {}
            Event::Geared { gear } => summary.new_items += gear.len(),
            Event::Crafted { craft } => {
                if !summary
                    .crafts
                    .iter()
                    .any(|c| c.profession == craft.profession)
                {
                    summary.crafts.push(craft.clone());
                }
            }
        }
    }
    summary
}

/// The ids of the items in `entries` put on at `since` or later.
#[must_use]
pub fn new_since(entries: &[Entry], since: i64) -> HashSet<u64> {
    entries
        .iter()
        .filter(|e| e.at >= since)
        .flat_map(|e| match &e.event {
            Event::Geared { gear } => gear.iter().filter_map(|i| i.id).collect(),
            _ => Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::armory::CraftStep;

    #[test]
    fn sums_up_items_and_the_newest_step_per_profession() {
        let craft = |profession: &str, step| Entry {
            at: 0,
            event: Event::Crafted {
                craft: Craft {
                    profession: profession.into(),
                    step,
                },
            },
        };
        let entries = [
            craft("Tailoring", CraftStep::Rank("Artisan")),
            Entry {
                at: 50,
                event: Event::Geared {
                    gear: vec![item(1, "rare"), item(2, "uncommon")],
                },
            },
            Entry {
                at: 40,
                event: Event::Levelled { level: 30 },
            },
            craft("Tailoring", CraftStep::Rank("Expert")),
            craft("Mining", CraftStep::Rank("Journeyman")),
            Entry {
                at: 10,
                event: Event::Geared {
                    gear: vec![item(3, "rare")],
                },
            },
        ];
        let summary = summarise(&entries);
        assert_eq!(summary.new_items, 3);
        let crafts: Vec<(&str, CraftStep)> = summary
            .crafts
            .iter()
            .map(|c| (c.profession.as_str(), c.step))
            .collect();
        assert_eq!(
            crafts,
            [
                ("Tailoring", CraftStep::Rank("Artisan")),
                ("Mining", CraftStep::Rank("Journeyman"))
            ]
        );
        assert_eq!(new_since(&entries, 20), HashSet::from([1, 2]));
        assert_eq!(summarise(&[]), Summary::default());
    }

    fn item(id: u64, quality: &str) -> Item {
        Item {
            id: Some(id),
            slot: "Head".into(),
            name: format!("Item {id}"),
            quality: quality.into(),
            level: None,
        }
    }

    fn tailoring(skill: u64, max: u64) -> Vec<Profession> {
        vec![Profession {
            name: "Tailoring".into(),
            skill,
            max,
        }]
    }

    #[test]
    fn tells_what_happened_newest_first() {
        let levels = [(10, 11), (20, 11), (30, 12), (40, 13)];
        let equipment = [
            (10, vec![item(1, "uncommon")]),
            (
                30,
                vec![item(1, "uncommon"), item(2, "rare"), item(3, "poor")],
            ),
            // Back into the first piece: not new.
            (35, vec![item(1, "uncommon")]),
        ];
        let professions = [(10, tailoring(70, 75)), (40, tailoring(75, 150))];
        assert_eq!(
            history(&levels, &equipment, &professions, 0, 0),
            [
                Entry {
                    at: 40,
                    event: Event::Levelled { level: 13 }
                },
                Entry {
                    at: 40,
                    event: Event::Crafted {
                        craft: Craft {
                            profession: "Tailoring".into(),
                            step: CraftStep::Rank("Journeyman")
                        }
                    }
                },
                Entry {
                    at: 30,
                    event: Event::Levelled { level: 12 }
                },
                Entry {
                    at: 30,
                    event: Event::Geared {
                        gear: vec![item(2, "rare")]
                    }
                },
            ]
        );
        // From a later time on, only what happened since; the earlier gear still isn't new.
        assert_eq!(
            history(&levels, &equipment, &professions, 0, 35),
            [
                Entry {
                    at: 40,
                    event: Event::Levelled { level: 13 }
                },
                Entry {
                    at: 40,
                    event: Event::Crafted {
                        craft: Craft {
                            profession: "Tailoring".into(),
                            step: CraftStep::Rank("Journeyman")
                        }
                    }
                },
            ]
        );
    }

    #[test]
    fn nothing_kept_is_no_history() {
        assert_eq!(history(&[], &[], &[], 0, 0), []);
    }

    #[test]
    fn what_changed_while_nobody_followed_is_not_history() {
        let levels = [(10, 26), (100, 40), (120, 41)];
        let equipment = [
            (10, vec![item(1, "rare")]),
            (100, vec![item(2, "rare")]),
            // Back into the piece from long ago, and a new one.
            (120, vec![item(1, "rare"), item(3, "rare")]),
        ];
        let professions = [
            (10, tailoring(70, 75)),
            (100, tailoring(140, 150)),
            (120, tailoring(150, 225)),
        ];
        let told = history(&levels, &equipment, &professions, 100, 100);
        assert_eq!(
            told,
            [
                Entry {
                    at: 120,
                    event: Event::Levelled { level: 41 }
                },
                Entry {
                    at: 120,
                    event: Event::Geared {
                        gear: vec![item(3, "rare")]
                    }
                },
                Entry {
                    at: 120,
                    event: Event::Crafted {
                        craft: Craft {
                            profession: "Tailoring".into(),
                            step: CraftStep::Rank("Expert")
                        }
                    }
                },
            ]
        );
        // Followed all along, the same snapshots tell what happened by 100 too.
        assert_eq!(history(&levels, &equipment, &professions, 0, 100).len(), 6);
    }

    #[test]
    fn the_level_a_character_was_added_at() {
        let levels = [(10, 26), (100, 40), (120, 41)];
        // The last seen before, or the first there is.
        assert_eq!(level_at(&levels, 0, 110), Some(40));
        assert_eq!(level_at(&levels, 0, 5), Some(26));
        // In the second it was added, the one seen then comes after.
        assert_eq!(level_at(&levels, 0, 100), Some(26));
        // Nobody followed it before 90: 26 is too old to say.
        assert_eq!(level_at(&levels, 90, 90), Some(40));
        assert_eq!(level_at(&levels, 90, 110), Some(40));
        assert_eq!(level_at(&levels, 130, 130), None);
        assert_eq!(level_at(&[], 0, 0), None);
    }
}
