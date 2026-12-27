use std::collections::HashMap;
use std::sync::Arc;

use laravel::prelude::route;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};
use zesquad_core::armory::{Item, Pet, Profession, Profile};
use zesquad_core::card::CharacterCard;
use zesquad_core::guild::Slug;
use zesquad_core::refresh::Status;
use zesquad_core::tags::{self, Colour, TagGroup};
use zesquad_core::{Region, Tag, card, roster};

use super::{ago, digest, since};
use crate::http::handlers::guilds;
use crate::http::handlers::squads::characters;
use crate::links;
use crate::models::{Armory, Character, Squad};

/// The squad's picked tag colours, falling back to the defaults.
#[derive(Default)]
pub struct Colours(pub HashMap<String, Colour>);

/// A tag, coloured: on a character, in the filter, or in the colour picker.
#[derive(Clone, Serialize)]
pub struct TagChip {
    pub label: String,
    pub key: String,
    /// Extra classes for the chip.
    pub class: &'static str,
    /// CSS variables for the chip; empty without a colour.
    pub style: String,
    /// The colour input's value: grey for a tag without a colour.
    pub picker: String,
    /// Someone picked the colour (it isn't the default).
    pub picked: bool,
    /// From the Armory, not typed.
    pub auto: bool,
}

impl Colours {
    /// The squad's, whose `coloured_tags` have to be loaded.
    pub fn of(squad: &Squad) -> Self {
        let picked = squad.coloured_tags.iter();

        Self(
            picked
                .filter_map(|tag| Some((tag.key.clone(), tag.colour.as_ref()?.0.clone())))
                .collect(),
        )
    }

    pub fn chip(&self, label: String, key: String, auto: bool) -> TagChip {
        let picked = self.0.get(&key).cloned();
        let is_picked = picked.is_some();
        let colour = picked.or_else(|| tags::default_colour(&key));

        TagChip {
            class: if colour.is_some() { " coloured" } else { "" },
            style: colour.as_ref().map_or_else(String::new, |c| {
                format!("--tag: {c}; --tag-text: {}", c.text())
            }),
            picker: colour.map_or_else(|| "#888888".to_owned(), |c| c.as_str().to_owned()),
            picked: is_picked,
            label,
            key,
            auto,
        }
    }
}

/// A squad's character as its row in the roster and its page show it.
#[derive(Serialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub surname: String,
    /// Its page; the front page's made-up characters have none.
    pub link: Option<String>,
    pub class_key: String,
    pub status: &'static str,
    /// The Armory answered at some point; still shown while a refresh is pending or failed.
    pub has_profile: bool,
    /// Not resolved yet, or never will be: no Armory data to show.
    pub unresolved: bool,
    pub avatar_url: Option<String>,
    pub level: Option<u64>,
    /// Levels gained over the last week, when any.
    pub level_gain: Option<u64>,
    pub race: Option<String>,
    pub class: Option<String>,
    pub faction: Option<String>,
    /// The keys of the tags its race, class and faction are, to filter by.
    pub race_tag: Option<String>,
    pub class_tag: Option<String>,
    pub faction_tag: Option<String>,
    pub guild: Option<String>,
    /// The page of its guild, when lookups are on.
    pub guild_link: Option<String>,
    /// Its page on Blizzard's Armory, once the Armory has answered for it.
    pub armory_link: Option<String>,
    /// The ruleset when it's worth saying: not for the usual one.
    pub ruleset: Option<String>,
    pub last_login: Option<String>,
    pub checked: Option<String>,
    /// Talents, tree by tree; empty without any.
    pub details: String,
    pub has_details: bool,
    pub gear: Vec<Value>,
    pub pets: Vec<Value>,
    pub professions: Vec<Value>,
    /// The tags people typed; the automatic ones are the line above them.
    pub typed_tags: Vec<TagChip>,
    /// From the Armory first, then the typed ones.
    #[serde(skip)]
    pub tags: Vec<TagChip>,
    /// Its automatic tags' keys, with what each says about it.
    #[serde(skip)]
    pub groups: Vec<(String, TagGroup)>,
    #[serde(skip)]
    pub profile: Arc<Profile>,
}

/// Which character a row is about, as its squad knows it.
pub struct Who {
    /// The id in its page's URL.
    pub id: String,
    pub name: String,
    pub surname: String,
    pub link: Option<String>,
}

impl From<&Character> for Who {
    fn from(character: &Character) -> Self {
        Self {
            id: character.page_id.clone(),
            link: Some(links::to(route!(
                characters::show,
                &character.squad_id,
                character
            ))),
            name: character.name.clone(),
            surname: character.surname.clone(),
        }
    }
}

impl Member {
    /// `region` is where the squad's characters are, for links to the Armory; `None` with
    /// lookups off.
    pub fn new(
        who: Who,
        status: Status,
        fetched_at: Option<Timestamp>,
        armory: Armory,
        typed: Vec<(String, String)>,
        colours: &Colours,
        region: Option<Region>,
    ) -> Self {
        let now = laravel::now().timestamp().as_second();
        let profile = armory.profile;
        let auto = tags::auto_tag_groups(&profile);
        let groups: Vec<(String, TagGroup)> = auto
            .iter()
            .map(|(group, tag)| (tag.key().to_owned(), *group))
            .collect();
        let tags: Vec<TagChip> = tags::merge(auto.into_iter().map(|(_, tag)| tag).collect(), typed)
            .into_iter()
            .map(|tag| colours.chip(tag.label, tag.key, tag.auto))
            .collect();
        // Only a word the character has as an automatic tag filters.
        let tag_of = |word: &Option<String>| {
            let tag = Tag::new(word.as_deref()?).ok()??;
            groups
                .iter()
                .find(|(key, _)| key == tag.key())
                .map(|(key, _)| key.clone())
        };
        let name = profile.name.clone().unwrap_or(who.name);
        let surname = profile.surname.clone().unwrap_or(who.surname);

        Self {
            id: who.id,
            link: who.link,
            class_key: profile.class_key(),
            status: status.as_str(),
            has_profile: armory.answered,
            unresolved: !armory.answered && status != Status::Found,
            avatar_url: profile.avatar_url.clone(),
            level: profile.level,
            level_gain: None,
            race_tag: tag_of(&profile.race),
            class_tag: tag_of(&profile.class),
            faction_tag: tag_of(&profile.faction),
            race: profile.race.clone(),
            class: profile.class.clone(),
            faction: profile.faction.as_ref().map(|f| f.to_lowercase()),
            guild: profile.guild.clone(),
            guild_link: region
                .zip(profile.guild_slug.as_deref())
                .and_then(|(region, slug)| Some((region, Slug::parse(slug).ok()?)))
                .map(|(region, slug)| {
                    links::to(route!(guilds::show, region.as_str(), slug.as_str()))
                }),
            // Blizzard's page is an error for characters it doesn't know.
            armory_link: region
                .filter(|_| armory.answered)
                .map(|region| links::armory(region, &name, &surname)),
            ruleset: profile
                .ruleset
                .clone()
                .filter(|r| !r.eq_ignore_ascii_case("normal")),
            last_login: profile.last_login_ms.map(|ms| ago(now - ms / 1000)),
            checked: fetched_at.map(since),
            details: profile
                .talents
                .iter()
                .map(|(tree, points)| format!("{tree} {points}"))
                .collect::<Vec<_>>()
                .join(" / "),
            has_details: !(profile.gear.is_empty()
                && profile.professions.is_empty()
                && profile.pets.is_empty()),
            gear: profile.gear.iter().map(item).collect(),
            pets: profile.pets.iter().map(pet).collect(),
            professions: profile.professions.iter().map(profession).collect(),
            typed_tags: tags.iter().filter(|tag| !tag.auto).cloned().collect(),
            tags,
            groups,
            profile,
            name,
            surname,
        }
    }

    /// With its level a week ago, or when it was added.
    #[must_use]
    pub fn since_level(mut self, then: Option<u64>) -> Self {
        self.level_gain = self
            .level
            .zip(then)
            .map(|(now, then)| now.saturating_sub(then))
            .filter(|gain| *gain > 0);

        self
    }

    /// What the roster sorts it by; `added` is its place in the squad.
    pub fn sort_entry(&self, added: usize) -> roster::Entry {
        roster::Entry {
            added,
            name: format!("{} {}", self.name, self.surname).to_lowercase(),
            level: self.level.and_then(|level| i64::try_from(level).ok()),
            last_played: self.profile.last_login_ms,
        }
    }

    /// "played 1 day ago · updated 3 minutes ago"; empty with neither.
    pub fn freshness(&self) -> String {
        let updated = self.checked.as_ref().filter(|_| self.has_profile);
        let parts = [
            self.last_login
                .as_ref()
                .map(|seen| format!("played {seen}")),
            updated.map(|checked| format!("updated {checked}")),
        ];

        parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// What its link-preview card shows, with its render when it has one (`picture`, its size).
    pub fn card(&self, squad: &str, picture: Option<(u32, u32)>) -> CharacterCard {
        let p = &self.profile;
        let headline = [
            p.level.map(|level| format!("Level {level}")),
            p.race.clone(),
            p.class.clone(),
        ];
        let place = [p.faction.as_deref().map(title_case), p.ruleset.clone()];

        CharacterCard {
            name: self.name.clone(),
            surname: self.surname.clone(),
            class: self.class_key.clone(),
            headline: headline.into_iter().flatten().collect::<Vec<_>>().join(" "),
            guild: p.guild.clone(),
            place: place.into_iter().flatten().collect::<Vec<_>>().join(" · "),
            talents: p
                .talents
                .iter()
                .filter(|(_, points)| *points > 0)
                .map(|(tree, points)| format!("{tree} {points}"))
                .collect::<Vec<_>>()
                .join(" · "),
            professions: p
                .professions
                .iter()
                .map(|p| format!("{} {}", p.name, p.skill))
                .collect::<Vec<_>>()
                .join(" · "),
            squad: squad.to_owned(),
            picture,
        }
    }

    /// Its card's URL, named by what it says and which render it shows (whose size the page
    /// doesn't know, so it's left out).
    pub fn card_version(&self, squad: &str, render: Option<i64>) -> String {
        digest(&format!(
            "{}{render:?}",
            card::character(&self.card(squad, None))
        ))
    }
}

fn title_case(s: &str) -> String {
    let mut letters = s.chars();

    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + &letters.as_str().to_lowercase()
    })
}

pub fn item(i: &Item) -> Value {
    json!({
        "slot": i.slot,
        "name": i.name,
        "quality": i.quality,
        "level": i.level,
        "url": i.wowhead_url(),
    })
}

fn pet(p: &Pet) -> Value {
    json!({ "name": p.name, "level": p.level, "creature": p.creature, "active": p.active })
}

fn profession(p: &Profession) -> Value {
    json!({ "name": p.name, "skill": p.skill, "max": p.max })
}
