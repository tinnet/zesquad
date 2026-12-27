//! Links to the site's pages, relative: `route!` writes them with the host in front, which
//! pages don't need, and which would be the wrong host in a message to Discord.

use zesquad_core::Region;
use zesquad_core::guild::{self, Slug};
use zesquad_core::roster::Sort;

/// A squad's page; every form on it posts below this.
pub fn squad(id: &str) -> String {
    format!("/s/{id}")
}

pub fn settings(squad_id: &str) -> String {
    format!("{}/settings", squad(squad_id))
}

/// A squad's character's page.
pub fn character(squad_id: &str, page_id: &str) -> String {
    format!("{}/c/{}", squad(squad_id), urlencode(page_id))
}

/// A squad's page showing only characters tagged `filter`, in `sort`'s order.
pub fn roster(squad_id: &str, filter: Option<&str>, sort: Sort) -> String {
    format!("{}{}", squad(squad_id), roster_query(filter, sort))
}

/// `?tag=<key>&sort=<sort>`; each left out when not set (the default sort), so plain links stay
/// plain.
pub fn roster_query(filter: Option<&str>, sort: Sort) -> String {
    let parts = [
        filter.map(|tag| format!("tag={}", urlencode(tag))),
        (sort != Sort::default()).then(|| format!("sort={}", sort.as_str())),
    ];

    query(parts.into_iter().flatten())
}

/// The squads page with these pages and search; what's the default is left out.
pub fn squads(mine: u32, page: u32, search: &str) -> String {
    let parts = [
        (mine > 1).then(|| format!("mine={mine}")),
        (!search.is_empty()).then(|| format!("q={}", urlencode(search))),
        (page > 1).then(|| format!("page={page}")),
    ];

    format!("/squads{}", query(parts.into_iter().flatten()))
}

pub fn guild(region: Region, slug: &Slug) -> String {
    format!("/g/{region}/{}", urlencode(slug.as_str()))
}

/// A character's page on Blizzard's Armory (see `docs/battlenet-api.md`).
pub fn armory(region: Region, name: &str, surname: &str) -> String {
    format!(
        "https://worldofwarcraft.blizzard.com/{}/forever/{region}/armory/character/{}",
        region.locale().replace('_', "-").to_lowercase(),
        urlencode(&format!("{name}-{surname}").to_lowercase()),
    )
}

pub fn guild_card(region: Region, slug: &Slug, version: &str) -> String {
    format!("{}/card.png?v={version}", guild(region, slug))
}

/// A guild's page showing the members `q` asks for; what's the default is left out.
pub fn guild_members(region: Region, slug: &Slug, q: &guild::Query) -> String {
    let parts = [
        (!q.search.is_empty()).then(|| format!("q={}", urlencode(&q.search))),
        q.class
            .as_deref()
            .map(|c| format!("class={}", urlencode(c))),
        (q.level != guild::Level::All).then(|| format!("level={}", q.level.as_str())),
        q.rank.map(|rank| format!("rank={rank}")),
        (q.sort != guild::Sort::default()).then(|| format!("sort={}", q.sort.as_str())),
        (q.page > 1).then(|| format!("page={}", q.page)),
    ];

    format!(
        "{}{}",
        guild(region, slug),
        query(parts.into_iter().flatten())
    )
}

/// The shared password's page, coming back to `next` after.
pub fn password(next: &str) -> String {
    format!("/login?next={}", urlencode(next))
}

fn query(parts: impl Iterator<Item = String>) -> String {
    let parts: Vec<String> = parts.collect();

    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

/// Where an invite link points.
pub fn join(token: &str) -> String {
    format!("/join/{token}")
}

/// Logging in, to come back to `next`.
pub fn login(next: &str) -> String {
    format!("/auth/login?next={}", urlencode(next))
}

/// Percent-encodes everything but unreserved characters.
pub fn urlencode(s: &str) -> String {
    use std::fmt::Write as _;

    s.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn armory_urls() {
        assert_eq!(
            armory(Region::Eu, "Hôdor", "Stormwind"),
            "https://worldofwarcraft.blizzard.com/en-gb/forever/eu/armory/character/h%C3%B4dor-stormwind"
        );
    }

    #[test]
    fn urlencode_escapes_reserved() {
        assert_eq!(urlencode("a b&c/ä"), "a%20b%26c%2F%C3%A4");
    }
}
