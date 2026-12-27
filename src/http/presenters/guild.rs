use laravel::prelude::route;
use laravel::time::Timestamp;
use laravel::url;
use serde::Serialize;
use zesquad_core::card::{self, GuildCard};
use zesquad_core::guild::{self, Level, MAX_LEVEL, Member, Query, Slug, Sort};
use zesquad_core::refresh::Status;
use zesquad_core::{Region, paging, tags};

use super::{ago, digest};
use crate::http::handlers::guilds;
use crate::links;
use crate::models::Guild;
use crate::services::guild_rosters::GuildData;

/// A guild's page: what's known of it, and its roster once the Armory has sent one.
#[derive(Serialize)]
pub struct GuildPage {
    link: String,
    /// The guild's name, or a guess from its slug until the Armory says.
    title: String,
    guessed: bool,
    region: &'static str,
    status: &'static str,
    /// The Armory has answered for this guild.
    answered: bool,
    /// While the first lookup is waiting, the page polls for it.
    polling: bool,
    /// When the Armory was last asked, as "5 minutes ago".
    checked: Option<String>,
    /// "61 members · Alliance · founded 12 days ago · Europe", for previews.
    about: String,
    /// Under the heading: `about` without the member count when the roster's summary says it.
    facts: String,
    /// The same guild's page in the other regions, for a guild that isn't in this one.
    elsewhere: Vec<(&'static str, String)>,
    card: Option<CardLink>,
    roster: Option<Roster>,
}

/// Where a link-preview card is, and what it shows.
#[derive(Serialize)]
struct CardLink {
    link: String,
    alt: String,
}

#[derive(Serialize)]
struct Roster {
    search: String,
    /// The filters other than the search, as hidden fields of the search form, so a search
    /// keeps them.
    kept: Vec<(&'static str, String)>,
    /// All classes, then each.
    classes: Vec<ClassChip>,
    levels: Vec<Choice>,
    /// Every rank, then each; empty when there's only one.
    ranks: Vec<Choice>,
    sorts: Vec<Choice>,
    /// "12 of 61 members · 4 at level 60 · 8 levelling" with a filter, else "61 members · …",
    /// each part with a link to show just those when it isn't already.
    summary: Vec<(String, Option<String>)>,
    members: Vec<MemberRow>,
    /// What was looked for when nobody matches, as "No one called "ash" among the Priests."
    nobody: String,
    /// Links that widen a search that found nobody.
    widen: Vec<(&'static str, String)>,
    pager: Option<Pager>,
}

/// One of a filter's or sort's choices.
#[derive(Serialize)]
struct Choice {
    label: String,
    link: String,
    on: bool,
}

/// A class to filter on, with how many members have it.
#[derive(Serialize)]
struct ClassChip {
    label: &'static str,
    /// Empty for all classes.
    key: String,
    count: usize,
    link: String,
    on: bool,
    /// Its colour as CSS variables. Only the chosen class is filled in its colour; the others
    /// show it as a dot.
    style: Option<String>,
}

#[derive(Serialize)]
struct MemberRow {
    name: String,
    surname: String,
    rank: String,
    level: Option<u64>,
    race: Option<&'static str>,
    class: Option<&'static str>,
    class_key: String,
    /// Shows just that class, unless it's the one shown.
    class_link: Option<String>,
}

#[derive(Serialize)]
struct Pager {
    previous: Option<String>,
    next: Option<String>,
    /// The pages to jump to, `None` for a run left out.
    pages: Vec<Option<Choice>>,
}

impl GuildPage {
    pub fn new(guild: &Guild, data: &GuildData, query: Query) -> Self {
        let (region, slug) = (*guild.region, &*guild.slug);
        let status = *guild.status;
        let title = data.guild.name.clone();

        Self {
            link: guild_link(region, slug),
            guessed: title.is_none(),
            title: title.unwrap_or_else(|| slug.name_guess()),
            region: region.name(),
            status: status.as_str(),
            answered: data.answered,
            polling: status == Status::Pending && !data.answered,
            checked: guild.fetched_at.map(since),
            about: describe(region, data, true),
            facts: describe(region, data, data.members.is_empty()),
            elsewhere: Region::ALL
                .into_iter()
                .filter(|r| *r != region)
                .map(|r| (r.name(), guild_link(r, slug)))
                .collect(),
            card: guild_card(guild, data).map(|shown| CardLink {
                link: links::to(route!(
                    guilds::card::show,
                    region = region.as_str(),
                    slug = slug.as_str(),
                    v = digest(&card::guild(&shown))
                )),
                alt: format!("{}: {}", shown.name, shown.summary),
            }),
            roster: (!data.members.is_empty()).then(|| Roster::new(guild, &data.members, query)),
        }
    }
}

/// The count is the roster's when there is one, so it agrees with the summary; the guild
/// document's `member_count` until then.
fn describe(region: Region, data: &GuildData, count: bool) -> String {
    let guild = &data.guild;
    let founded = guild
        .created_ms
        .and_then(|ms| Timestamp::from_millisecond(ms).ok());
    let members = match data.members.len() {
        0 => guild.member_count,
        n => n.try_into().ok(),
    };

    joined([
        members
            .filter(|_| count)
            .map(|n| format!("{n} member{}", if n == 1 { "" } else { "s" })),
        guild.faction.as_deref().map(title_case),
        guild
            .achievement_points
            .filter(|points| *points > 0)
            .map(|points| format!("{points} achievement points")),
        founded.map(|at| format!("founded {}", since(at))),
        Some(region.name().to_owned()),
    ])
}

/// A guild's link-preview card, once the Armory has sent its roster: "801 members · 421 at 60
/// · 380 levelling" and its classes, most first.
pub fn guild_card(guild: &Guild, data: &GuildData) -> Option<GuildCard> {
    if data.members.is_empty() {
        return None;
    }

    let everyone = Query::default();
    let shown = guild::page(&data.members, &everyone);
    let mut classes: Vec<(String, String, usize)> = guild::classes(&data.members, &everyone)
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(label, count)| (label.to_lowercase(), label.to_owned(), count))
        .collect();
    classes.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));

    Some(GuildCard {
        name: data.guild.name.clone()?,
        faction: data.guild.faction.clone().unwrap_or_default(),
        place: joined([
            data.guild.faction.as_deref().map(title_case),
            Some(guild.region.name().to_owned()),
        ]),
        summary: joined([
            Some(members(data.members.len())),
            (shown.at_max > 0).then(|| format!("{} at {MAX_LEVEL}", shown.at_max)),
            (shown.levelling > 0).then(|| format!("{} levelling", shown.levelling)),
        ]),
        classes,
    })
}

impl Roster {
    fn new(guild: &Guild, everyone: &[Member], query: Query) -> Self {
        let shown = guild::page(everyone, &query);
        let ask = Ask {
            guild,
            query: &query,
        };

        Self {
            kept: filters(&query),
            classes: ask.classes(everyone),
            levels: Level::ALL.map(|level| ask.level(level)).into(),
            ranks: ask.ranks(everyone),
            sorts: Sort::ALL.map(|sort| ask.sort(sort)).into(),
            summary: ask.summary(everyone.len(), &shown),
            members: shown.members.iter().map(|m| ask.member(m)).collect(),
            nobody: ask.nobody(everyone),
            widen: ask.widen(),
            pager: ask.pager(&shown),
            search: query.search,
        }
    }
}

/// What the page was asked for, to say it in words and link to the same with a change.
struct Ask<'a> {
    guild: &'a Guild,
    query: &'a Query,
}

impl Ask<'_> {
    /// This page with the query changed by `change` and back on its first page.
    fn link(&self, change: impl FnOnce(&mut Query)) -> String {
        let mut query = self.query.clone();
        query.page = 1;
        change(&mut query);

        let search = Some(&query.search).filter(|search| !search.is_empty());
        let page = (query.page > 1).then(|| query.page.to_string());
        let mut asked = links::given([
            ("region", Some(self.guild.region.to_string())),
            ("slug", Some(self.guild.slug.as_str().to_owned())),
            ("q", search.cloned()),
        ]);
        asked.extend(filters(&query));
        asked.extend(page.map(|page| ("page", page)));

        links::to(url::route(guilds::show, asked))
    }

    fn class_link(&self, class: Option<&str>) -> String {
        self.link(|q| q.class = class.map(str::to_owned))
    }

    fn level(&self, level: Level) -> Choice {
        Choice {
            label: level.label().to_owned(),
            link: self.link(|q| q.level = level),
            on: self.query.level == level,
        }
    }

    fn sort(&self, sort: Sort) -> Choice {
        Choice {
            label: sort.label().to_owned(),
            link: self.link(|q| q.sort = sort),
            on: self.query.sort == sort,
        }
    }

    fn ranks(&self, everyone: &[Member]) -> Vec<Choice> {
        let ranks = guild::ranks(everyone);
        if ranks.len() < 2 {
            return Vec::new();
        }

        [None]
            .into_iter()
            .chain(ranks.into_iter().map(Some))
            .map(|rank| Choice {
                label: rank.map_or_else(|| "All".to_owned(), |rank| rank.to_string()),
                link: self.link(|q| q.rank = rank),
                on: self.query.rank == rank,
            })
            .collect()
    }

    fn classes(&self, everyone: &[Member]) -> Vec<ClassChip> {
        let any_class = Query {
            class: None,
            ..self.query.clone()
        };
        let all = ClassChip {
            label: "All classes",
            key: String::new(),
            count: guild::count(everyone, &any_class),
            link: self.class_link(None),
            on: self.query.class.is_none(),
            style: None,
        };

        [all]
            .into_iter()
            .chain(
                guild::classes(everyone, self.query)
                    .into_iter()
                    .map(|(label, count)| self.class(label, count)),
            )
            .collect()
    }

    fn class(&self, label: &'static str, count: usize) -> ClassChip {
        let key = label.to_lowercase();
        let on = self.query.class.as_deref() == Some(key.as_str());

        ClassChip {
            label,
            count,
            link: self.class_link(Some(&key)),
            on,
            style: tags::default_colour(&key)
                .filter(|_| on)
                .map(|colour| format!("--tag: {colour}; --tag-text: {}", colour.text())),
            key,
        }
    }

    fn member(&self, member: &Member) -> MemberRow {
        let class_key = member.class_key();

        MemberRow {
            name: member.name.clone(),
            surname: member.surname.clone(),
            rank: member.rank_label(),
            level: member.level,
            race: member.race,
            class: member.class,
            class_link: (self.query.class.as_ref() != Some(&class_key))
                .then(|| self.class_link(Some(&class_key))),
            class_key,
        }
    }

    fn summary(&self, total: usize, shown: &guild::Page) -> Vec<(String, Option<String>)> {
        let count = if shown.matched == total && !self.query.narrows() {
            members(total)
        } else {
            format!("{} of {}", shown.matched, members(total))
        };
        let band = |n: usize, text: String, level| {
            let level = self.level(level);

            (n > 0).then_some((text, (!level.on).then_some(level.link)))
        };

        [
            Some((count, None)),
            band(
                shown.at_max,
                format!("{} at level {MAX_LEVEL}", shown.at_max),
                Level::Max,
            ),
            band(
                shown.levelling,
                format!("{} levelling", shown.levelling),
                Level::Levelling,
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn nobody(&self, everyone: &[Member]) -> String {
        let query = self.query;
        let class = query.class.as_deref().map(|key| {
            let label = guild::classes(everyone, query)
                .into_iter()
                .map(|(label, _)| label)
                .find(|label| label.to_lowercase() == key)
                .map_or_else(|| title_case(key), str::to_owned);

            format!(" among the {label}s")
        });
        let said: String = [
            (!query.search.is_empty()).then(|| format!(" called \u{201c}{}\u{201d}", query.search)),
            class,
            match query.level {
                Level::All => None,
                Level::Max => Some(format!(" at level {MAX_LEVEL}")),
                Level::Levelling => Some(" still levelling".to_owned()),
            },
            query.rank.map(|rank| format!(" at rank {rank}")),
        ]
        .into_iter()
        .flatten()
        .collect();

        format!("No one{said}.")
    }

    /// One for each thing the search narrowed by, then one for everyone when it narrowed by
    /// more than one.
    fn widen(&self) -> Vec<(&'static str, String)> {
        let query = self.query;
        let searching = !query.search.is_empty();
        let all_classes = if searching {
            "Search all classes"
        } else {
            "All classes"
        };
        let mut ways: Vec<(&str, String)> = [
            query
                .class
                .is_some()
                .then(|| (all_classes, self.class_link(None))),
            searching.then(|| ("Clear search", self.link(|q| q.search.clear()))),
            (query.level != Level::All).then(|| ("All levels", self.level(Level::All).link)),
            query
                .rank
                .map(|_| ("All ranks", self.link(|q| q.rank = None))),
        ]
        .into_iter()
        .flatten()
        .collect();
        if ways.len() > 1 {
            let everyone = self.link(|q| {
                *q = Query {
                    sort: q.sort,
                    ..Query::default()
                }
            });
            ways.push(("Show everyone", everyone));
        }

        ways
    }

    /// `None` when everyone fits on one page.
    fn pager(&self, shown: &guild::Page) -> Option<Pager> {
        let (page, pages) = (shown.page, shown.pages);
        let link = |page| self.link(|q| q.page = page);

        (pages > 1).then(|| Pager {
            previous: (page > 1).then(|| link(page - 1)),
            next: (page < pages).then(|| link(page + 1)),
            pages: paging::numbers(page, pages)
                .into_iter()
                .map(|number| {
                    number.map(|n| Choice {
                        label: n.to_string(),
                        link: link(n),
                        on: n == page,
                    })
                })
                .collect(),
        })
    }
}

/// `query` but for its search and page, as a link or form sends it; what's the default is left
/// out.
fn filters(query: &Query) -> Vec<(&'static str, String)> {
    let level = Some(query.level).filter(|level| *level != Level::All);
    let sort = Some(query.sort).filter(|sort| *sort != Sort::default());

    links::given([
        ("class", query.class.clone()),
        ("level", level.map(|level| level.as_str().to_owned())),
        ("rank", query.rank.map(|rank| rank.to_string())),
        ("sort", sort.map(|sort| sort.as_str().to_owned())),
    ])
}

fn guild_link(region: Region, slug: &Slug) -> String {
    links::to(route!(guilds::show, region.as_str(), slug.as_str()))
}

fn members(n: usize) -> String {
    format!("{n} member{}", if n == 1 { "" } else { "s" })
}

fn since(at: Timestamp) -> String {
    ago(laravel::now().timestamp().as_second() - at.as_second())
}

fn joined<const N: usize>(parts: [Option<String>; N]) -> String {
    let parts: Vec<String> = parts.into_iter().flatten().collect();

    parts.join(" · ")
}

/// `ALLIANCE` → `Alliance`.
fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut chars = lower.chars();

    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}
