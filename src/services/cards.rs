//! Link-preview cards as PNG: the SVG `zesquad_core::card` draws, rendered with the fonts in
//! `resources/fonts` (built in, so the server needs none), and kept for a while. Each card's
//! URL names the data it shows, so a URL's card never changes: Cloudflare and the apps keep
//! it, and here the most recent few are kept so each of Cloudflare's places asking doesn't
//! draw it again.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::config::Section;
use laravel::container::singleton;
use laravel::http::client;
use laravel::prelude::*;
use laravel::task;
use resvg::{tiny_skia, usvg};
use zesquad_core::card;

use crate::config::site::Site;

/// Cards kept, newest first; one is 50-150 KB.
const KEPT: usize = 64;
/// Item icons kept; one is a few KB.
const ICONS_KEPT: usize = 256;

pub struct Cards {
    fonts: Arc<usvg::FontdbResolver>,
    kept: Newest<Picture>,
    /// By URL; `None` when fetching it failed.
    icons: Newest<Option<Picture>>,
    /// Fetch item icons; else cards are drawn without.
    fetch_icons: bool,
}

/// A picture's bytes: a card, or the item's icon or character's render to put on one.
pub type Picture = Arc<Vec<u8>>;

#[singleton]
async fn cards(site: Section<Site>) -> laravel::Result<Cards> {
    Ok(Cards::new(site.card_icons))
}

impl Cards {
    fn new(fetch_icons: bool) -> Self {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_font_data(include_bytes!("../../resources/fonts/Inter-Regular.ttf").to_vec());
        fonts.load_font_data(include_bytes!("../../resources/fonts/Inter-Bold.ttf").to_vec());
        fonts.set_sans_serif_family("Inter");

        Self {
            fonts: Arc::new(usvg::FontdbResolver::new(move || fonts)),
            kept: Newest::new(KEPT),
            icons: Newest::new(ICONS_KEPT),
            fetch_icons,
        }
    }

    /// The card kept for `key`, else `svg` drawn (with `picture` for [`card::ICON_HREF`]) and
    /// kept, as a response that may be kept for good.
    pub async fn respond(
        &self,
        key: &str,
        svg: impl FnOnce() -> String,
        picture: Option<Picture>,
    ) -> laravel::Result<Response> {
        if let Some(kept) = self.kept(key) {
            return Ok(kept);
        }

        Ok(png(&self.draw(key, svg(), picture).await?))
    }

    /// The card kept for `key`, for callers with work to do before they can draw one.
    pub fn kept(&self, key: &str) -> Option<Response> {
        self.kept.get(key).map(|card| png(&card))
    }

    async fn draw(
        &self,
        key: &str,
        svg: String,
        picture: Option<Picture>,
    ) -> laravel::Result<Picture> {
        let fonts = Arc::clone(&self.fonts);
        let png = task::spawn_blocking(move || render(&svg, &fonts, picture)).await??;
        let png = Arc::new(png);
        self.kept.put(key, Arc::clone(&png));

        Ok(png)
    }

    /// The image at `url` (an item icon), fetched once and kept; `None` when icons are off or
    /// it can't be had, and the card is drawn without.
    pub async fn icon(&self, url: &str) -> Option<Picture> {
        if !self.fetch_icons {
            return None;
        }
        if let Some(icon) = self.icons.get(url) {
            return icon;
        }

        let icon = match fetch(url).await {
            Ok(icon) => Some(Arc::new(icon)),
            Err(error) => {
                tracing::warn!(url, %error, "fetching an icon for a card failed");
                None
            }
        };
        self.icons.put(url, icon.clone());

        icon
    }
}

/// A card as a response that may be kept for good.
fn png(card: &[u8]) -> Response {
    card.to_vec().with_headers([
        ("content-type", "image/png"),
        ("cache-control", "public, max-age=31536000, immutable"),
    ])
}

/// To the card as it is now, kept only briefly: it'll be another one soon.
pub fn moved(to: impl Into<String>) -> Response {
    Redirect::to(to.into())
        .with_header("cache-control", "public, max-age=300")
        .into_response()
}

async fn fetch(url: &str) -> laravel::Result<Vec<u8>> {
    let icon = client::get(url)
        .timeout(5.seconds())
        .ensure_successful()
        .await?;

    Ok(icon.bytes().to_vec())
}

/// The newest few of something, by key.
struct Newest<T> {
    room: usize,
    kept: Mutex<VecDeque<(String, T)>>,
}

impl<T: Clone> Newest<T> {
    fn new(room: usize) -> Self {
        Self {
            room,
            kept: Mutex::new(VecDeque::new()),
        }
    }

    fn get(&self, key: &str) -> Option<T> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);

        kept.iter()
            .find(|(k, _)| k == key)
            .map(|(_, value)| value.clone())
    }

    fn put(&self, key: &str, value: T) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);

        kept.retain(|(k, _)| k != key);
        kept.push_front((key.to_owned(), value));
        kept.truncate(self.room);
    }
}

/// A PNG's width and height, from its header.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.get(12..16) != Some(b"IHDR") {
        return None;
    }
    let number = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));

    Some((number(16)?, number(20)?))
}

/// `svg` as PNG, [`card::WIDTH`] by [`card::HEIGHT`]. Images come only from `picture` (an
/// item's JPEG icon or a character's PNG render): the default resolver would read files the
/// SVG names.
fn render(
    svg: &str,
    fonts: &usvg::FontdbResolver,
    picture: Option<Picture>,
) -> laravel::Result<Vec<u8>> {
    let options = usvg::Options {
        font_family: "Inter".to_owned(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(move |href, _, _| {
                let picture = (href == card::ICON_HREF)
                    .then(|| picture.clone())
                    .flatten()?;
                Some(if picture.starts_with(b"\x89PNG") {
                    usvg::ImageKind::PNG(picture)
                } else {
                    usvg::ImageKind::JPEG(picture)
                })
            }),
        },
        font: fonts,
    };
    let tree = usvg::Tree::from_str(svg, &options, &resolvers)?;
    let mut pixmap = tiny_skia::Pixmap::new(card::WIDTH, card::HEIGHT)
        .ok_or_else(|| laravel::Error::msg("no room for a card"))?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());

    Ok(pixmap.encode_png()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(svg: &str) -> Vec<u8> {
        render(svg, &Cards::new(false).fonts, None).unwrap()
    }

    #[test]
    fn cards_are_drawn_as_png() {
        let png = draw(&card::site());

        assert!(png.starts_with(b"\x89PNG"));
        assert!(png.len() > 10_000, "text was drawn: {} bytes", png.len());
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
            font: &*cards.fonts,
            ..usvg::Resolvers::default()
        };
        let tree = usvg::Tree::from_str(&svg, &options, &resolvers).unwrap();

        f64::from(tree.root().abs_bounding_box().unwrap().width())
    }

    #[test]
    fn widths_are_what_inter_draws() {
        // The table counts each letter's whole advance, so it's a little wider than the ink,
        // never narrower.
        let cards = Cards::new(false);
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
        let png = draw(&card::site());

        assert_eq!(png_size(&png), Some((card::WIDTH, card::HEIGHT)));
        assert_eq!(png_size(b"\xff\xd8\xff not a png"), None);
        assert_eq!(png_size(&png[..20]), None);
    }

    #[test]
    fn only_the_newest_are_kept() {
        let kept = Newest::new(2);
        for key in ["a", "b", "c"] {
            kept.put(key, ());
        }

        assert!(kept.get("a").is_none());
        assert!(kept.get("c").is_some());
    }
}
