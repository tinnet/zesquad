use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use laravel::config::config;
use serde::Serialize;
use zesquad_core::armory::{Profession, Profile};
use zesquad_core::card::{self, SquadCard};
use zesquad_core::refresh::Status;
use zesquad_core::roster::{self as order, Sort};
use zesquad_core::tags::TagGroup;

use super::member::Who;
use super::{CHANGES_DAYS, Colours, Member, TagChip, digest};
use crate::config::services::BattleNet;
use crate::links;
use crate::models::{Armory, ArmoryCharacter, Character, Lookup, Squad, TagColour, UnixTime};
use crate::services::profiles::Profiles;

/// The tag and order a roster is looked at with.
#[derive(Clone, Default)]
pub struct RosterView {
    /// A tag's key.
    pub filter: Option<String>,
    pub sort: Sort,
}

impl RosterView {
    pub fn new(filter: Option<&str>, sort: Option<&str>) -> Self {
        Self {
            filter: filter.filter(|tag| !tag.is_empty()).map(str::to_lowercase),
            sort: Sort::parse(sort),
        }
    }

    pub fn link(&self, squad: &Squad) -> String {
        links::roster(&squad.id, self.filter.as_deref(), self.sort)
    }
}

/// The state of the roster's forms after a change. An error (bad input) is shown in the
/// roster, keeping what was typed.
#[derive(Default, Serialize)]
pub struct Outcome {
    pub error: Option<String>,
    /// Which of the add form's fields the error is about: `character` or `tags`.
    pub error_on: &'static str,
    /// What went wrong on one character's row, shown there.
    pub row_error: Option<RowError>,
    /// The character just added, to say so by the form.
    pub added: Option<String>,
    pub character_input: String,
    pub tags_input: String,
}

/// A form on one character's row that didn't fully work: which character, why, and what was
/// typed to try again with.
#[derive(Serialize)]
pub struct RowError {
    pub id: i64,
    /// Which of the row's forms: `tags` or `name`.
    pub field: &'static str,
    pub message: String,
    pub input: String,
}

impl Outcome {
    pub fn failed(&self) -> bool {
        self.error.is_some() || self.row_error.is_some()
    }
}

#[derive(Serialize)]
struct SortLink {
    label: &'static str,
    link: String,
    on: bool,
}

/// The automatic tags that say the same kind of thing: class, race, faction.
#[derive(Serialize)]
struct Group {
    label: &'static str,
    tags: Vec<TagChip>,
}

/// The roster section: add form, tag filter and members.
#[derive(Serialize)]
// Each is a question the view asks.
#[allow(clippy::struct_excessive_bools)]
pub struct Roster {
    /// The squad's page, which every form posts below.
    base: String,
    pub members: Vec<Member>,
    /// Characters in the squad, before the tag filter.
    pub total: usize,
    /// "6 characters · 4 at level 60 · …", for the members shown.
    pub summary: String,
    /// Key of the tag being filtered on.
    filter: Option<String>,
    sort: &'static str,
    /// `?tag=…&sort=…` for the current filter and sort, empty for neither.
    query: String,
    /// `&sort=…` to put after a tag's link, empty for the default.
    sort_suffix: String,
    all_link: String,
    sorts: Vec<SortLink>,
    /// The tags people typed, then the automatic ones.
    typed_tags: Vec<TagChip>,
    groups: Vec<Group>,
    /// "class, race and faction": the groups, for the line that opens them.
    groups_label: String,
    /// The filter is on an automatic tag, so its group is opened.
    filtering_by_auto: bool,
    /// While anything is waiting for its first fetch, the page polls for the result.
    polling: bool,
    armory_enabled: bool,
    /// Forms and links to change things are shown; the front page's example has none.
    editable: bool,
    form: Outcome,
}

impl Roster {
    /// A squad's roster as `view` asks.
    pub async fn of(
        squad: &Squad,
        editable: bool,
        view: RosterView,
        form: Outcome,
    ) -> laravel::Result<Self> {
        let colours = Colours(TagColour::of(squad).await?);
        let members = members(squad, &colours).await?;

        Ok(Self::new(&squad.id, members, &colours, view, form).editable(editable))
    }

    fn new(
        squad_id: &str,
        mut members: Vec<Member>,
        colours: &Colours,
        view: RosterView,
        form: Outcome,
    ) -> Self {
        let RosterView { filter, sort } = view;
        let armory_enabled = config().section::<BattleNet>().is_enabled();
        let (typed_tags, groups) = tags_of(&members, colours);
        let total = members.len();
        if let Some(key) = &filter {
            members.retain(|m| m.tags.iter().any(|tag| tag.key == *key));
        }
        let members = sorted(members, sort);
        let labels: Vec<String> = groups.iter().map(|g| g.label.to_lowercase()).collect();

        Self {
            base: links::squad(squad_id),
            total,
            summary: summarise(&members, total),
            sort: sort.as_str(),
            query: links::roster_query(filter.as_deref(), sort),
            sort_suffix: if sort == Sort::default() {
                String::new()
            } else {
                format!("&sort={}", sort.as_str())
            },
            all_link: links::roster(squad_id, None, sort),
            sorts: Sort::ALL
                .into_iter()
                .map(|s| SortLink {
                    label: s.label(),
                    link: links::roster(squad_id, filter.as_deref(), s),
                    on: s == sort,
                })
                .collect(),
            filtering_by_auto: groups
                .iter()
                .flat_map(|g| &g.tags)
                .any(|tag| filter.as_ref() == Some(&tag.key)),
            groups_label: match labels.split_last() {
                None => String::new(),
                Some((last, [])) => last.clone(),
                Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            },
            typed_tags,
            groups,
            polling: armory_enabled && members.iter().any(|m| m.status == Status::Pending.as_str()),
            armory_enabled,
            editable: false,
            filter,
            members,
            form,
        }
    }

    fn editable(self, editable: bool) -> Self {
        Self { editable, ..self }
    }

    /// Made-up characters for the front page, shown with the same rows as a real squad's.
    pub fn example() -> Self {
        let made_up = [
            Example {
                name: ("Maelis", "Duskwhisper"),
                level: 60,
                is: ("Night Elf", "Priest"),
                guild: Some("Lanterns of Ashwood"),
                talents: [("Holy", 31), ("Discipline", 20)],
                professions: &[("Tailoring", 300), ("Enchanting", 285)],
                hours_ago: 2,
                tags: &["raid", "healer"],
            },
            Example {
                name: ("Torvin", "Emberforge"),
                level: 60,
                is: ("Dwarf", "Warrior"),
                guild: Some("Lanterns of Ashwood"),
                talents: [("Protection", 31), ("Arms", 20)],
                professions: &[("Mining", 300), ("Blacksmithing", 300)],
                hours_ago: 26,
                tags: &["raid", "tank"],
            },
            Example {
                name: ("Sylra", "Thornbrook"),
                level: 47,
                is: ("Gnome", "Mage"),
                guild: None,
                talents: [("Frost", 26), ("Arcane", 10)],
                professions: &[("Herbalism", 210)],
                hours_ago: 120,
                tags: &["alt"],
            },
        ];
        let members = (1..).zip(made_up).map(|(id, e)| e.member(id)).collect();

        Self::new(
            "example",
            members,
            &Colours::default(),
            RosterView::default(),
            Outcome::default(),
        )
    }

    /// What the squad's link-preview card shows: its name, this summary and how many of each
    /// class it has.
    pub fn card(&self, squad: &Squad) -> SquadCard {
        let mut classes: Vec<(String, String, usize)> = Vec::new();
        for member in &self.members {
            let Some(class) = &member.class else {
                continue;
            };
            match classes.iter_mut().find(|(_, c, _)| c == class) {
                Some((_, _, n)) => *n += 1,
                None => classes.push((member.class_key.clone(), class.clone(), 1)),
            }
        }
        classes.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));

        SquadCard {
            name: squad.name.clone(),
            summary: self.summary.clone(),
            classes,
        }
    }

    /// The name of what the card shows, for its URL.
    pub fn card_version(&self, squad: &Squad) -> String {
        digest(&card::squad(&self.card(squad)))
    }
}

/// The squad's characters in the order they were added.
async fn members(squad: &Squad, colours: &Colours) -> laravel::Result<Vec<Member>> {
    let week_ago = UnixTime::now().0 - CHANGES_DAYS * 86_400;
    let mut tags = Character::tags_in(squad).await?;
    let mut lookups = Character::lookups_in(squad).await?;
    let levels = ArmoryCharacter::levels_since(squad, week_ago).await?;
    let mut members = Vec::new();
    for character in Character::of(squad).await? {
        let id = character.id;
        let lookup = lookups.remove(&id);
        let member = member(character, lookup, tags.remove(&id), colours).await?;
        members.push(member.since_level(levels.get(&id).copied()));
    }

    Ok(members)
}

impl Member {
    /// One of a squad's characters, for its page.
    pub async fn of(squad: &Squad, character: &Character) -> laravel::Result<Self> {
        let week_ago = UnixTime::now().0 - CHANGES_DAYS * 86_400;
        let colours = Colours(TagColour::of(squad).await?);
        let tags = Character::tags_in(squad).await?.remove(&character.id);
        let lookup = Character::lookups_in(squad).await?.remove(&character.id);
        let levels = ArmoryCharacter::levels_since(squad, week_ago).await?;
        let member = member(character.clone(), lookup, tags, &colours).await?;

        Ok(member.since_level(levels.get(&character.id).copied()))
    }
}

async fn member(
    character: Character,
    lookup: Option<Lookup>,
    tags: Option<Vec<(String, String)>>,
    colours: &Colours,
) -> laravel::Result<Member> {
    let status = lookup.as_ref().map_or(Status::Pending, Lookup::status);
    let fetched_at = lookup.as_ref().and_then(|l| l.fetched_at);
    let armory = match (lookup, fetched_at) {
        (Some(lookup), Some(at)) => {
            laravel::resolve::<Profiles>()
                .await?
                .of(ArmoryCharacter::from(&character), (at.0, lookup.status))
                .await?
        }
        // Never fetched, so nothing stored.
        _ => Armory::default(),
    };
    let region = config()
        .section::<BattleNet>()
        .is_enabled()
        .then_some(*character.region);

    Ok(Member::new(
        character.into(),
        status,
        fetched_at,
        armory,
        tags.unwrap_or_default(),
        colours,
        region,
    ))
}

/// Every tag on `members`, alphabetically, spelled the way it first appears: the typed ones,
/// and the automatic ones by group, leaving out empty groups. A tag is automatic if any
/// character has it automatically.
fn tags_of(members: &[Member], colours: &Colours) -> (Vec<TagChip>, Vec<Group>) {
    let mut labels = BTreeMap::new();
    for tag in members.iter().flat_map(|m| &m.tags) {
        labels.entry(&tag.key).or_insert(&tag.label);
    }
    let kinds: HashMap<&String, TagGroup> = members
        .iter()
        .flat_map(|m| &m.groups)
        .map(|(key, group)| (key, *group))
        .collect();
    let of = |group: Option<TagGroup>| -> Vec<TagChip> {
        labels
            .iter()
            .filter(|(key, _)| kinds.get(*key).copied() == group)
            .map(|(key, label)| colours.chip((*label).clone(), (*key).clone(), group.is_some()))
            .collect()
    };
    let groups = TagGroup::ALL
        .into_iter()
        .map(|group| Group {
            label: group.label(),
            tags: of(Some(group)),
        })
        .filter(|group| !group.tags.is_empty())
        .collect();

    (of(None), groups)
}

/// In `sort`'s order; characters the Armory hasn't answered for go last: mostly alts it hasn't
/// published yet.
fn sorted(members: Vec<Member>, sort: Sort) -> Vec<Member> {
    let mut entries: Vec<(order::Entry, Member)> = members
        .into_iter()
        .enumerate()
        .map(|(added, member)| (member.sort_entry(added), member))
        .collect();
    entries.sort_by(|(a, _), (b, _)| sort.compare(a, b));
    entries.sort_by_key(|(_, member)| member.unresolved);

    entries.into_iter().map(|(_, member)| member).collect()
}

/// The line above a roster for `members` out of `total`.
fn summarise(members: &[Member], total: usize) -> String {
    let counted: Vec<order::Counted> = members
        .iter()
        .map(|m| order::Counted {
            level: m.level,
            faction: m.profile.faction.clone(),
        })
        .collect();

    order::summary(&counted, total)
}

/// One of the front page's characters.
struct Example {
    name: (&'static str, &'static str),
    level: u64,
    is: (&'static str, &'static str),
    guild: Option<&'static str>,
    talents: [(&'static str, u64); 2],
    professions: &'static [(&'static str, u64)],
    hours_ago: i64,
    tags: &'static [&'static str],
}

impl Example {
    fn member(self, id: i64) -> Member {
        let now = UnixTime::now();
        let (name, surname) = self.name;
        let profile = Profile {
            level: Some(self.level),
            race: Some(self.is.0.into()),
            class: Some(self.is.1.into()),
            faction: Some("ALLIANCE".into()),
            guild: self.guild.map(Into::into),
            last_login_ms: Some((now.0 - self.hours_ago * 3600) * 1000),
            talents: self.talents.map(|(tree, n)| (tree.into(), n)).into(),
            professions: self
                .professions
                .iter()
                .map(|(name, skill)| Profession {
                    name: (*name).into(),
                    skill: *skill,
                    max: 300,
                })
                .collect(),
            ..Profile::default()
        };
        let who = Who {
            id,
            name: name.into(),
            surname: surname.into(),
            link: None,
        };
        let tags = self.tags.iter().map(|t| ((*t).into(), (*t).into()));

        Member::new(
            who,
            Status::Found,
            Some(now),
            Armory {
                profile: Arc::new(profile),
                answered: true,
            },
            tags.collect(),
            &Colours::default(),
            None,
        )
    }
}
