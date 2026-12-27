//! What routes don't say about links: how pages write them, and a site of Blizzard's.

use zesquad_core::Region;

/// A route's URL as pages link it: `links::to(route!(squads::show, &squad))`. One that can't be
/// made is reported and leads home: that's no reason to fail the page.
pub fn to(url: laravel::Result<String>) -> String {
    url.map_or_else(
        |error| {
            laravel::report(error);
            "/".to_owned()
        },
        |url| relative(&url),
    )
}

/// `url` without its scheme and host. Routes take those from the request as it arrived, which is
/// `http://` behind a proxy that ends TLS and doesn't say so: on an https page such links are
/// blocked.
pub fn relative(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find(['/', '?']).map_or("", |start| &rest[start..]);

    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }
}

/// The parameters that are set, for `url::route`: it writes a `None` as `name=`.
pub fn given<T>(
    parameters: impl IntoIterator<Item = (&'static str, Option<T>)>,
) -> Vec<(&'static str, T)> {
    parameters
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

/// A character's page on Blizzard's Armory (see `docs/battlenet-api.md`).
pub fn armory(region: Region, name: &str, surname: &str) -> String {
    format!(
        "https://worldofwarcraft.blizzard.com/{}/forever/{region}/armory/character/{}",
        region.locale().replace('_', "-").to_lowercase(),
        encoded(&format!("{name}-{surname}").to_lowercase()),
    )
}

/// Percent-encodes everything but unreserved characters.
fn encoded(segment: &str) -> String {
    use std::fmt::Write as _;

    segment.bytes().fold(String::new(), |mut out, byte| {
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
    fn links_leave_out_the_host() {
        assert_eq!(relative("https://zesquad.test"), "/");
        assert_eq!(relative("https://zesquad.test?a=b"), "/?a=b");
        assert_eq!(relative("http://[::1]:8099/s/a?b=/c"), "/s/a?b=/c");
    }

    #[test]
    fn armory_urls() {
        assert_eq!(
            armory(Region::Eu, "Hôdor", "Stormwind"),
            "https://worldofwarcraft.blizzard.com/en-gb/forever/eu/armory/character/h%C3%B4dor-stormwind"
        );
    }

    #[test]
    fn encoding_escapes_reserved() {
        assert_eq!(encoded("a b&c/ä"), "a%20b%26c%2F%C3%A4");
    }
}
