//! Link-preview cards as PNG: the SVG `zesquad_core::card` draws, rendered with the fonts in
//! `fonts/` (built in, so the server needs none), and kept for a while. Each card's URL names
//! the data it shows (see `web`), so a URL's card never changes: Cloudflare and the apps keep
//! it, and here the most recent few are kept so each of Cloudflare's places asking doesn't
//! draw it again.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::Url;
use resvg::{tiny_skia, usvg};
use zesquad_core::{card, render};

/// Cards kept, newest first; one is 50-150 KB.
const KEPT: usize = 64;
/// Item icons kept; one is a few KB.
const ICONS_KEPT: usize = 256;
/// How long an icon that couldn't be had isn't asked for again, so that cards don't all wait
/// for a server that's down.
const ICON_RETRY: Duration = Duration::from_secs(60);

pub struct Cards {
    fonts: usvg::FontdbResolver,
    kept: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
    icons: Option<Icons>,
}

/// An icon's bytes, or when it was tried if fetching it failed.
type Icon = Result<Arc<Vec<u8>>, Instant>;

/// Where item icons come from: Blizzard's render server, or nowhere (tests).
struct Icons {
    http: reqwest::Client,
    host: Url,
    /// [`ICON_RETRY`], except in tests.
    retry: Duration,
    /// By URL.
    kept: Mutex<VecDeque<(String, Icon)>>,
}

impl Cards {
    /// Cards with item icons fetched from `icon_host`, Blizzard's render host; with `None`,
    /// drawn without.
    ///
    /// # Errors
    ///
    /// When the HTTP client can't be built.
    pub fn new(icon_host: Option<Url>) -> anyhow::Result<Self> {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_font_data(include_bytes!("../fonts/Inter-Regular.ttf").to_vec());
        fonts.load_font_data(include_bytes!("../fonts/Inter-Bold.ttf").to_vec());
        fonts.set_sans_serif_family("Inter");
        let icons = if let Some(host) = icon_host {
            Some(Icons {
                host,
                http: reqwest::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .user_agent(concat!("zesquad/", env!("CARGO_PKG_VERSION")))
                    .build()?,
                retry: ICON_RETRY,
                kept: Mutex::new(VecDeque::new()),
            })
        } else {
            None
        };
        Ok(Self {
            fonts: usvg::FontdbResolver::new(move || fonts),
            kept: Mutex::new(VecDeque::new()),
            icons,
        })
    }

    /// The card kept for `key`, if any.
    pub fn kept(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.iter()
            .find(|(k, _)| k == key)
            .map(|(_, png)| png.clone())
    }

    /// Draws `svg` (with `icon` for [`card::ICON_HREF`]) as PNG and keeps it for `key`.
    ///
    /// # Errors
    ///
    /// When the SVG doesn't parse or the PNG can't be encoded.
    pub fn draw(
        &self,
        key: &str,
        svg: &str,
        icon: Option<Arc<Vec<u8>>>,
    ) -> anyhow::Result<Arc<Vec<u8>>> {
        let png = Arc::new(render(svg, &self.fonts, icon)?);
        self.keep(key, png.clone());
        Ok(png)
    }

    fn keep(&self, key: &str, png: Arc<Vec<u8>>) {
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|(k, _)| k != key);
        kept.push_front((key.to_owned(), png));
        kept.truncate(KEPT);
    }

    /// Whether cards get item icons at all.
    #[must_use]
    pub fn has_icons(&self) -> bool {
        self.icons.is_some()
    }

    /// The image at `url` (an item icon), fetched once and kept; `None` when icons are off or
    /// it can't be had, and the card is drawn without. One that couldn't be had is tried again
    /// after [`ICON_RETRY`].
    pub async fn icon(&self, url: &str) -> Option<Arc<Vec<u8>>> {
        let icons = self.icons.as_ref()?;
        {
            let kept = icons
                .kept
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match kept.iter().find(|(u, _)| u == url) {
                Some((_, Ok(icon))) => return Some(icon.clone()),
                Some((_, Err(tried))) if tried.elapsed() < icons.retry => return None,
                _ => {}
            }
        }
        let fetched = async {
            let r = icons
                .http
                .get(icons.host.join(render::path(url)?).ok()?)
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            Some(Arc::new(r.bytes().await.ok()?.to_vec()))
        }
        .await;
        if fetched.is_none() {
            tracing::warn!(url, "fetching an icon for a card failed");
        }
        let mut kept = icons
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|(u, _)| u != url);
        kept.push_front((url.to_owned(), fetched.clone().ok_or_else(Instant::now)));
        kept.truncate(ICONS_KEPT);
        fetched
    }
}

/// A PNG's width and height, from its header.
#[must_use]
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.get(12..16) != Some(b"IHDR") {
        return None;
    }
    let number = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    Some((number(16)?, number(20)?))
}

/// `svg` as PNG, [`card::WIDTH`] by [`card::HEIGHT`]. Images come only from `icon` (an item's
/// JPEG icon or a character's PNG render): the default resolver would read files the SVG names.
fn render(
    svg: &str,
    fonts: &usvg::FontdbResolver,
    icon: Option<Arc<Vec<u8>>>,
) -> anyhow::Result<Vec<u8>> {
    let options = usvg::Options {
        font_family: "Inter".to_owned(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(move |href, _, _| {
                let icon = (href == card::ICON_HREF).then(|| icon.clone()).flatten()?;
                Some(if icon.starts_with(b"\x89PNG") {
                    usvg::ImageKind::PNG(icon)
                } else {
                    usvg::ImageKind::JPEG(icon)
                })
            }),
        },
        font: fonts,
    };
    let tree = usvg::Tree::from_str(svg, &options, &resolvers)?;
    let mut pixmap = tiny_skia::Pixmap::new(card::WIDTH, card::HEIGHT)
        .ok_or_else(|| anyhow::anyhow!("no room for a card"))?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "writes sample cards for a look"]
    fn samples() {
        use zesquad_core::auctions::Money;
        let dir = std::env::var("CARD_DIR").unwrap();
        let cards = Cards::new(None).unwrap();
        let line = zesquad_core::sparkline::sparkline(
            &(0..168_u64)
                .map(|h| {
                    (
                        i64::try_from(h * 3600).unwrap(),
                        5_500_000 + (h * 7919) % 97 * 9_000 + h * 4_000,
                    )
                })
                .collect::<Vec<_>>(),
            0,
            167 * 3600,
            card::LINE_WIDTH,
            card::LINE_HEIGHT,
            6.0,
        );
        let icon = std::fs::read(format!("{dir}/icon.jpg")).ok().map(Arc::new);
        let item = card::item(&card::ItemCard {
            name: "Mooncloth".into(),
            quality: "COMMON".into(),
            icon: icon.is_some(),
            place: "Europe · Alliance PvE".into(),
            price: Some(Money::from_copper(603_000)),
            change: Some(("−3%".into(), false)),
            facts: vec!["≈232 sold a day".into(), "143 on sale".into()],
            line,
            taken: "Mon 1 Dec, 14:23 CET".into(),
        });
        std::fs::write(
            format!("{dir}/item.png"),
            &*cards.draw("i", &item, icon).unwrap(),
        )
        .unwrap();
        let c = |k: &str, n: usize| {
            (
                k.to_owned(),
                format!("{}{}", k[..1].to_uppercase(), &k[1..]),
                n,
            )
        };
        let squad = card::squad(&card::SquadCard {
            name: "Thursday raiders".into(),
            summary: "14 characters · 9 at level 60 · 14 Alliance".into(),
            classes: vec![
                c("warrior", 3),
                c("hunter", 3),
                c("mage", 2),
                c("priest", 2),
                c("rogue", 1),
                c("paladin", 1),
                c("warlock", 1),
                c("druid", 1),
            ],
        });
        std::fs::write(
            format!("{dir}/squad.png"),
            &*cards.draw("s", &squad, None).unwrap(),
        )
        .unwrap();
        let look = std::fs::read(format!("{dir}/look.png")).ok().map(Arc::new);
        let character = card::character(&card::CharacterCard {
            name: "Aldric".into(),
            surname: String::new(),
            class: "warrior".into(),
            headline: "Level 60 Human Warrior".into(),
            guild: Some("Made Up Guild".into()),
            place: "Alliance · PvP".into(),
            talents: "Arms 31 · Fury 20".into(),
            professions: "Mining 300 · Blacksmithing 285".into(),
            squad: "Thursday raiders".into(),
            picture: look.as_deref().and_then(|png| png_size(png)),
        });
        std::fs::write(
            format!("{dir}/character.png"),
            &*cards.draw("c", &character, look).unwrap(),
        )
        .unwrap();
        std::fs::write(
            format!("{dir}/site.png"),
            &*cards.draw("x", &card::site(), None).unwrap(),
        )
        .unwrap();
    }

    #[test]
    #[ignore = "writes a sample guild card for a look"]
    fn guild_sample() {
        let dir = std::env::var("CARD_DIR").unwrap();
        let cards = Cards::new(None).unwrap();
        let c = |k: &str, n: usize| {
            (
                k.to_owned(),
                format!("{}{}", k[..1].to_uppercase(), &k[1..]),
                n,
            )
        };
        let guild = card::guild(&card::GuildCard {
            name: "Order of the Lantern".into(),
            faction: "HORDE".into(),
            place: "Horde · Europe".into(),
            summary: "801 members · 421 at 60 · 380 levelling".into(),
            classes: vec![
                c("shaman", 101),
                c("druid", 101),
                c("paladin", 91),
                c("rogue", 91),
                c("warrior", 89),
                c("mage", 87),
                c("hunter", 86),
                c("priest", 82),
                c("warlock", 73),
            ],
        });
        std::fs::write(
            format!("{dir}/guild.png"),
            &*cards.draw("g", &guild, None).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn cards_are_drawn_as_png_and_kept() {
        let cards = Cards::new(None).unwrap();
        assert!(cards.kept("site").is_none());
        let png = cards.draw("site", &card::site(), None).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert!(png.len() > 10_000, "text was drawn: {} bytes", png.len());
        assert_eq!(cards.kept("site").unwrap(), png);
    }

    /// How wide `s` comes out drawn, from its first ink to its last.
    fn drawn(cards: &Cards, s: &str, size: f64, bold: bool) -> f64 {
        let weight = if bold { 700 } else { 400 };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="3000" height="300"><text x="10" y="200" font-size="{size}" font-weight="{weight}">{}</text></svg>"#,
            card::escape(s)
        );
        let options = usvg::Options {
            font_family: "Inter".to_owned(),
            ..usvg::Options::default()
        };
        let resolvers = usvg::Resolvers {
            font: &cards.fonts,
            ..usvg::Resolvers::default()
        };
        let tree = usvg::Tree::from_str(&svg, &options, &resolvers).unwrap();
        f64::from(tree.root().abs_bounding_box().unwrap().width())
    }

    #[test]
    fn widths_are_what_inter_draws() {
        // The table counts each letter's whole advance, so it's a little wider than the ink,
        // never narrower.
        let cards = Cards::new(None).unwrap();
        for (s, bold) in [
            ("2 Mage", true),
            ("14 Warrior", true),
            ("Pattern: Skulker's Leather Gauntlets", true),
            ("Level 60 Night Elf Druid", false),
            ("Europe · Alliance PvE", false),
        ] {
            let (table, ink) = (card::width(s, 36.0, bold), drawn(&cards, s, 36.0, bold));
            assert!(
                table >= ink && table < ink * 1.06 + 6.0,
                "{s}: {table} for {ink}"
            );
        }
    }

    #[test]
    fn png_sizes_come_from_the_header() {
        let png = Cards::new(None)
            .unwrap()
            .draw("site", &card::site(), None)
            .unwrap();
        assert_eq!(png_size(&png), Some((card::WIDTH, card::HEIGHT)));
        assert_eq!(png_size(b"\xff\xd8\xff not a png"), None);
        assert_eq!(png_size(&png[..20]), None);
    }

    #[test]
    fn only_the_newest_cards_are_kept() {
        let cards = Cards::new(None).unwrap();
        for n in 0..=KEPT {
            cards.keep(&n.to_string(), Arc::new(vec![]));
        }
        assert!(cards.kept("0").is_none());
        assert!(cards.kept(&KEPT.to_string()).is_some());
    }

    #[tokio::test]
    async fn an_icon_that_failed_is_asked_for_again() {
        use axum::http::StatusCode;
        use std::sync::atomic::{AtomicBool, Ordering};

        let down = Arc::new(AtomicBool::new(true));
        let seen = down.clone();
        let router = axum::Router::new().fallback(move || {
            let status = if seen.load(Ordering::SeqCst) {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::OK
            };
            async move { (status, "an icon") }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });

        let url = zesquad_core::items::icon_url(Some(1), 56);
        let mut cards = Cards::new(Some(host.parse().unwrap())).unwrap();
        assert!(cards.icon(&url).await.is_none());
        down.store(false, Ordering::SeqCst);
        assert!(cards.icon(&url).await.is_none(), "not right away");
        // As if the wait were over.
        cards.icons.as_mut().unwrap().retry = Duration::ZERO;
        assert!(cards.icon(&url).await.is_some());
        down.store(true, Ordering::SeqCst);
        assert!(cards.icon(&url).await.is_some(), "kept once it's there");
    }
}
