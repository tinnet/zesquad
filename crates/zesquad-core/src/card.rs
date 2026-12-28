//! Link-preview cards: the pictures chat apps and social sites show for a shared link (Open
//! Graph's `og:image`), drawn as SVG here and turned into PNG by the server. 1200 by 630, the
//! size they all crop to, in the site's dark colours with Inter as the font (the server has it).

use std::fmt::Write as _;

use crate::auctions::Money;
use crate::sparkline::Sparkline;
use crate::text::is_not_xml;

pub const WIDTH: u32 = 1200;
pub const HEIGHT: u32 = 630;

/// How far everything stays from the edges.
const MARGIN: f64 = 72.0;
const BG: &str = "#15140f";
const TEXT: &str = "#ece8dc";
const MUTED: &str = "#a39d8d";
const LINE: &str = "#34312a";
const ACCENT: &str = "#e0a63a";
const UP: &str = "#4ac26b";
const DOWN: &str = "#ff6b6b";

/// The href an item card's icon is asked for by; the server hands over the icon's bytes for it.
pub const ICON_HREF: &str = "icon";

/// What an item's card shows.
#[derive(Debug, Clone, Default)]
pub struct ItemCard {
    pub name: String,
    /// As the item data says it: `EPIC`, `RARE`, ...; empty when unknown.
    pub quality: String,
    /// Whether the server has the icon to draw ([`ICON_HREF`]).
    pub icon: bool,
    /// The house: `Europe · Alliance PvE`.
    pub place: String,
    /// The latest snapshot's median; `None` when it isn't on sale.
    pub price: Option<Money>,
    /// Over the last 24 hours: `−3%`, and whether it went up.
    pub change: Option<(String, bool)>,
    /// `≈232 sold a day`, `143 on sale`: small facts after the change.
    pub facts: Vec<String>,
    /// The last 7 days' medians, drawn [`LINE_WIDTH`] by [`LINE_HEIGHT`].
    pub line: Option<Sparkline>,
    /// When the price is from: `Mon 1 Dec, 14:23 CET`.
    pub taken: String,
}

/// The price line's size on an item card.
pub const LINE_WIDTH: f64 = 1056.0;
pub const LINE_HEIGHT: f64 = 120.0;
/// Where the price line's box starts, from the top.
const LINE_TOP: f64 = 432.0;

/// An item's card as SVG.
#[must_use]
pub fn item(card: &ItemCard) -> String {
    let mut svg = open(&quality_colour(&card.quality), true);
    let text_x = if card.icon { MARGIN + 136.0 } else { MARGIN };
    if card.icon {
        let _ = write!(
            svg,
            r#"<clipPath id="i"><rect x="{MARGIN}" y="{MARGIN}" width="112" height="112" rx="14"/></clipPath><image href="{ICON_HREF}" x="{MARGIN}" y="{MARGIN}" width="112" height="112" clip-path="url(#i)"/><rect x="{MARGIN}" y="{MARGIN}" width="112" height="112" rx="14" fill="none" stroke="{}" stroke-width="3"/>"#,
            quality_colour(&card.quality)
        );
    }
    let name_room = f64::from(WIDTH) - text_x - MARGIN - mark_room();
    let (name, size) = fit(&card.name, name_room, (64.0, 30.0), true);
    svg.push_str(&text(
        (text_x, MARGIN + 66.0),
        size,
        true,
        &quality_colour(&card.quality),
        &name,
    ));
    svg.push_str(&text(
        (text_x, MARGIN + 108.0),
        30.0,
        false,
        MUTED,
        &card.place,
    ));

    match card.price {
        Some(price) => {
            let _ = write!(
                svg,
                r#"<text x="{MARGIN}" y="340" font-size="104" font-weight="700" fill="{TEXT}">"#
            );
            for (i, (n, coin, letter)) in price.coins().into_iter().enumerate() {
                let gap = if i == 0 { "" } else { " " };
                let _ = write!(
                    svg,
                    r#"<tspan>{gap}{n}</tspan><tspan fill="{}">{letter}</tspan>"#,
                    coin_colour(coin)
                );
            }
            svg.push_str("</text>");
        }
        None => svg.push_str(&text((MARGIN, 330.0), 64.0, true, MUTED, "Not on sale")),
    }
    let mut facts = format!(r#"<text x="{MARGIN}" y="398" font-size="32" fill="{MUTED}">"#);
    let mut first = true;
    if let Some((change, up)) = &card.change {
        let colour = if *up { UP } else { DOWN };
        let _ = write!(
            facts,
            r#"<tspan fill="{colour}" font-weight="700">{}</tspan><tspan> in 24 hours</tspan>"#,
            escape(change)
        );
        first = false;
    }
    for fact in &card.facts {
        let dot = if first { "" } else { "  ·  " };
        let _ = write!(facts, "<tspan>{dot}{}</tspan>", escape(fact));
        first = false;
    }
    facts.push_str("</text>");
    svg.push_str(&facts);

    if let Some(line) = &card.line {
        let bottom = LINE_TOP + LINE_HEIGHT;
        let right = MARGIN + LINE_WIDTH;
        let _ = write!(
            svg,
            r#"<g transform="translate({MARGIN} {LINE_TOP})"><path d="{path} L{x},{LINE_HEIGHT} L{start},{LINE_HEIGHT} Z" fill="{ACCENT}" fill-opacity="0.14"/><path d="{path}" fill="none" stroke="{ACCENT}" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"/><circle cx="{x}" cy="{y}" r="8" fill="{ACCENT}"/></g><line x1="{MARGIN}" x2="{right}" y1="{bottom}" y2="{bottom}" stroke="{LINE}" stroke-width="2"/>"#,
            path = line.path,
            x = line.last_x,
            y = line.last_y,
            start = line
                .path
                .split([' ', ','])
                .next()
                .unwrap_or("M0")
                .trim_start_matches('M'),
        );
    }
    let footer = if card.taken.is_empty() {
        "Last 7 days".to_owned()
    } else {
        format!("Last 7 days · latest snapshot {}", card.taken)
    };
    svg.push_str(&text((MARGIN, 596.0), 24.0, false, MUTED, &footer));
    close(svg)
}

/// What a squad's card shows. No character names: a card is kept for good wherever it was
/// shared, and a squad can go private later.
#[derive(Debug, Clone, Default)]
pub struct SquadCard {
    pub name: String,
    /// `6 characters · 5 at level 60 · 6 Alliance`.
    pub summary: String,
    /// How many of each class, most first: the class's key (`warrior`, for the colour; empty
    /// when unknown), its name, and the count.
    pub classes: Vec<(String, String, usize)>,
}

/// How far apart the class chips are, how tall, and their text's size.
const CHIP_GAP: f64 = 18.0;
const CHIP_HEIGHT: f64 = 76.0;
const CHIP_TEXT: f64 = 36.0;

/// A squad's card as SVG: the name big at the top, the class chips along the bottom.
#[must_use]
pub fn squad(card: &SquadCard) -> String {
    let mut svg = open(ACCENT, true);
    let (name, size) = fit(
        &card.name,
        f64::from(WIDTH) - 2.0 * MARGIN - mark_room(),
        (96.0, 44.0),
        true,
    );
    svg.push_str(&text((MARGIN, MARGIN + 88.0), size, true, TEXT, &name));
    svg.push_str(&text(
        (MARGIN, MARGIN + 148.0),
        36.0,
        false,
        MUTED,
        &card.summary,
    ));
    // A chip a class, in its colour, in rows from the left, as many rows as fit below the
    // summary; then the rows go to the bottom.
    let right = f64::from(WIDTH) - MARGIN;
    let most_rows = 3;
    let mut rows: Vec<Vec<(f64, &str, String)>> = vec![Vec::new()];
    let mut x = MARGIN;
    for (key, class, n) in &card.classes {
        let label = format!("{n} {class}");
        let wide = width(&label, CHIP_TEXT, true) + 2.0 * 28.0;
        if x + wide > right && x > MARGIN {
            if rows.len() == most_rows {
                break;
            }
            rows.push(Vec::new());
            x = MARGIN;
        }
        if let Some(row) = rows.last_mut() {
            row.push((wide, class_colour(key), label));
        }
        x += wide + CHIP_GAP;
    }
    #[allow(clippy::cast_precision_loss)] // at most three rows
    let mut y =
        f64::from(HEIGHT) - MARGIN - rows.len() as f64 * (CHIP_HEIGHT + CHIP_GAP) + CHIP_GAP;
    for row in rows {
        let mut x = MARGIN;
        for (wide, colour, label) in row {
            let _ = write!(
                svg,
                r#"<rect x="{x}" y="{y}" width="{wide}" height="{CHIP_HEIGHT}" rx="{r}" fill="{colour}" fill-opacity="0.12" stroke="{colour}" stroke-width="2"/><text x="{tx}" y="{ty}" font-size="{CHIP_TEXT}" font-weight="700" fill="{colour}">{}</text>"#,
                escape(&label),
                r = CHIP_HEIGHT / 2.0,
                tx = x + 28.0,
                ty = y + CHIP_HEIGHT / 2.0 + CHIP_TEXT * 0.36,
            );
            x += wide + CHIP_GAP;
        }
        y += CHIP_HEIGHT + CHIP_GAP;
    }
    close(svg)
}

/// What a guild's card shows. No member names, like a squad's.
#[derive(Debug, Clone, Default)]
pub struct GuildCard {
    pub name: String,
    /// `ALLIANCE` or `HORDE`, for the colour of the band and the place; empty when unknown.
    pub faction: String,
    /// `Horde · Europe`.
    pub place: String,
    /// `801 members · 421 at 60 · 380 levelling`.
    pub summary: String,
    /// How many of each class, most first: the class's key (for the colour), its name, and
    /// the count.
    pub classes: Vec<(String, String, usize)>,
}

/// Where a guild card's class bar is, and how tall.
const BAR_TOP: f64 = 396.0;
const BAR_HEIGHT: f64 = 44.0;
/// The class names under the bar: their size, and the rows' spacing.
const KEY_TEXT: f64 = 28.0;
const KEY_ROW: f64 = 50.0;

/// A guild's card as SVG: the name big at the top, its faction and region, the counts, and a
/// bar split by class with a key under it.
#[must_use]
pub fn guild(card: &GuildCard) -> String {
    let faction = faction_colour(&card.faction);
    let mut svg = open(faction.unwrap_or(ACCENT), true);
    let (name, size) = fit(
        &card.name,
        f64::from(WIDTH) - 2.0 * MARGIN - mark_room(),
        (96.0, 44.0),
        true,
    );
    svg.push_str(&text((MARGIN, MARGIN + 88.0), size, true, TEXT, &name));
    svg.push_str(&text(
        (MARGIN, MARGIN + 146.0),
        34.0,
        true,
        faction.unwrap_or(MUTED),
        &card.place,
    ));
    svg.push_str(&text(
        (MARGIN, MARGIN + 200.0),
        34.0,
        false,
        MUTED,
        &card.summary,
    ));
    let total: usize = card.classes.iter().map(|(_, _, n)| n).sum();
    if total == 0 {
        return close(svg);
    }
    // The bar: a piece a class, as wide as its share, with a hairline gap between.
    let full = f64::from(WIDTH) - 2.0 * MARGIN;
    let _ = write!(
        svg,
        r#"<clipPath id="b"><rect x="{MARGIN}" y="{BAR_TOP}" width="{full}" height="{BAR_HEIGHT}" rx="10"/></clipPath><g clip-path="url(#b)">"#
    );
    let mut x = MARGIN;
    let last = card.classes.len() - 1;
    for (i, (key, _, n)) in card.classes.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)] // counts are far below 2^52
        let wide = full * *n as f64 / total as f64;
        let gap = if i == last { 0.0 } else { 3.0 };
        let _ = write!(
            svg,
            r#"<rect x="{x:.1}" y="{BAR_TOP}" width="{w:.1}" height="{BAR_HEIGHT}" fill="{}"/>"#,
            class_colour(key),
            w = (wide - gap).max(1.0),
        );
        x += wide;
    }
    svg.push_str("</g>");
    // The key: a dot and "89 Warrior" a class, in rows from the left; two rows at most.
    let right = f64::from(WIDTH) - MARGIN;
    let mut x = MARGIN;
    let mut y = BAR_TOP + BAR_HEIGHT + 56.0;
    let mut rows = 1;
    for (key, class, n) in &card.classes {
        let label = format!("{n} {class}");
        let wide = 30.0 + width(&label, KEY_TEXT, false);
        if x + wide > right && x > MARGIN {
            if rows == 2 {
                break;
            }
            rows += 1;
            x = MARGIN;
            y += KEY_ROW;
        }
        let _ = write!(
            svg,
            r#"<circle cx="{cx}" cy="{cy}" r="9" fill="{colour}"/><text x="{tx}" y="{y}" font-size="{KEY_TEXT}" fill="{TEXT}"><tspan font-weight="700" fill="{colour}">{n}</tspan> {}</text>"#,
            escape(class),
            colour = class_colour(key),
            cx = x + 9.0,
            cy = y - KEY_TEXT * 0.36,
            tx = x + 30.0,
        );
        x += wide + 36.0;
    }
    close(svg)
}

/// A faction's colour, as the site's dark theme has it.
fn faction_colour(faction: &str) -> Option<&'static str> {
    match faction.to_ascii_uppercase().as_str() {
        "ALLIANCE" => Some("#6c9cf0"),
        "HORDE" => Some("#f07a6c"),
        _ => None,
    }
}

/// What a character's card shows. Shown only where the page may name the character.
#[derive(Debug, Clone, Default)]
pub struct CharacterCard {
    /// The name, and the surname after it, when it has one.
    pub name: String,
    pub surname: String,
    /// The class's key, for its colour: `warrior`; empty when unknown.
    pub class: String,
    /// `Level 60 Human Warrior`.
    pub headline: String,
    /// The guild's name, without the brackets.
    pub guild: Option<String>,
    /// `Alliance · PvP`.
    pub place: String,
    /// `Arms 31 · Fury 20`.
    pub talents: String,
    /// `Tailoring 300 · Enchanting 275`.
    pub professions: String,
    /// The squad the page is in.
    pub squad: String,
    /// The size in pixels of the character's render, when the server has it to draw
    /// ([`ICON_HREF`]): a transparent full-body picture, cropped to the character, so wider
    /// when it holds something out.
    pub picture: Option<(u32, u32)>,
}

/// How tall a character's render is drawn, and how wide it may get.
const PICTURE_HEIGHT: f64 = 590.0;
const PICTURE_WIDEST: f64 = 500.0;
/// The text beside a render never runs wider than beside a slim one.
const TEXT_WIDEST: f64 = 720.0;

/// A character's card as SVG: the render on the right, what they are on the left.
#[must_use]
pub fn character(card: &CharacterCard) -> String {
    let colour = class_colour(&card.class);
    let mut svg = open(colour, false);
    // The render stands on the bottom edge, as tall as the card allows, so every character is
    // drawn the same size; one holding a staff out is wider, and only when even the widest
    // room is too narrow is it made smaller.
    let room = match card.picture {
        Some((w, h)) if w > 0 && h > 0 => {
            let (w, h) = (f64::from(w), f64::from(h));
            let scale = (PICTURE_HEIGHT / h).min(PICTURE_WIDEST / w);
            let (pic_w, pic_h) = (w * scale, h * scale);
            let pic_x = f64::from(WIDTH) - MARGIN + 16.0 - pic_w;
            let _ = write!(
                svg,
                r#"<image href="{ICON_HREF}" x="{pic_x}" y="{y}" width="{pic_w}" height="{pic_h}"/>"#,
                y = f64::from(HEIGHT) - pic_h,
            );
            (pic_x - MARGIN - 24.0).min(TEXT_WIDEST)
        }
        _ => f64::from(WIDTH) - 2.0 * MARGIN,
    };
    let full = if card.surname.is_empty() {
        card.name.clone()
    } else {
        format!("{} {}", card.name, card.surname)
    };
    let (name, size) = fit(&full, room, (88.0, 44.0), true);
    // The surname, when it fits whole, is lighter.
    let named = match name.strip_prefix(&card.name) {
        Some(rest) if !rest.is_empty() && !name.ends_with('…') => format!(
            r#"<tspan>{}</tspan><tspan fill="{MUTED}" font-weight="400">{}</tspan>"#,
            escape(&card.name),
            escape(rest)
        ),
        _ => escape(&name),
    };
    let mut y = MARGIN + 80.0;
    let _ = write!(
        svg,
        r#"<text x="{MARGIN}" y="{y}" font-size="{size}" font-weight="700" fill="{colour}">{named}</text>"#
    );
    let mut line = |svg: &mut String, gap: f64, (size, bold, fill): (f64, bool, &str), s: &str| {
        if s.is_empty() {
            return;
        }
        y += gap;
        let (s, size) = fit(s, room, (size, size * 0.75), bold);
        svg.push_str(&text((MARGIN, y), size, bold, fill, &s));
    };
    line(&mut svg, 64.0, (40.0, true, TEXT), &card.headline);
    if let Some(guild) = &card.guild {
        line(&mut svg, 52.0, (34.0, false, TEXT), &format!("<{guild}>"));
    }
    line(&mut svg, 50.0, (30.0, false, MUTED), &card.place);
    let mut facts = |svg: &mut String, label: &str, s: &str| {
        if s.is_empty() {
            return;
        }
        line(svg, 66.0, (22.0, true, MUTED), label);
        line(svg, 42.0, (32.0, false, TEXT), s);
    };
    facts(&mut svg, "TALENTS", &card.talents);
    facts(&mut svg, "PROFESSIONS", &card.professions);
    // The site's name, and the squad's, at the bottom: the render has the top-right corner.
    let (squad, _) = fit(
        &card.squad,
        room - width("zesquad  ·  ", 26.0, true),
        (26.0, 26.0),
        false,
    );
    let _ = write!(
        svg,
        r#"<text x="{MARGIN}" y="{y}" font-size="26" fill="{MUTED}"><tspan font-weight="700" fill="{ACCENT}">zesquad</tspan><tspan>  ·  {}</tspan></text>"#,
        escape(&squad),
        y = f64::from(HEIGHT) - 48.0,
    );
    close(svg)
}

/// The site's own card, for pages without one of their own.
#[must_use]
pub fn site() -> String {
    let mut svg = open(ACCENT, false);
    let _ = write!(
        svg,
        r#"<text x="{MARGIN}" y="250" font-size="120" font-weight="700" fill="{ACCENT}">zesquad</text>"#
    );
    svg.push_str(&text(
        (MARGIN, 330.0),
        44.0,
        true,
        TEXT,
        "Squads and auction prices for WoW: Forever",
    ));
    svg.push_str(&text(
        (MARGIN, 400.0),
        32.0,
        false,
        MUTED,
        "The characters you play with, with their Armory details,",
    ));
    svg.push_str(&text(
        (MARGIN, 446.0),
        32.0,
        false,
        MUTED,
        "and what items sell for, hour by hour.",
    ));
    close(svg)
}

/// The SVG's start: the background, a band along the top in `band`'s colour, and with
/// `named` the site's name in the corner.
fn open(band: &str, named: bool) -> String {
    let right = f64::from(WIDTH) - MARGIN;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{HEIGHT}" viewBox="0 0 {WIDTH} {HEIGHT}" font-family="Inter"><rect width="{WIDTH}" height="{HEIGHT}" fill="{BG}"/><rect width="{WIDTH}" height="10" fill="{band}"/>"#
    );
    if named {
        let _ = write!(
            svg,
            r#"<text x="{right}" y="{y}" font-size="30" font-weight="700" fill="{ACCENT}" text-anchor="end">zesquad</text>"#,
            y = MARGIN + 30.0
        );
    }
    svg
}

/// How much of the top line the site's name in the corner takes, with a gap before it.
fn mark_room() -> f64 {
    width("zesquad", 30.0, true) + 32.0
}

fn close(mut svg: String) -> String {
    svg.push_str("</svg>");
    svg
}

/// A line of text at `(x, y)` (its baseline).
fn text((x, y): (f64, f64), size: f64, bold: bool, fill: &str, content: &str) -> String {
    let weight = if bold { 700 } else { 400 };
    format!(
        r#"<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" fill="{fill}">{}</text>"#,
        escape(content)
    )
}

/// How far Inter moves on after each printable ASCII character, from `' '` to `'~'`, in
/// thousandths of the font size: regular, then bold. Measured by drawing them (the server's
/// card tests check a few); kerning is left out, which errs wide.
const ADVANCES: [[u16; 95]; 2] = [
    [
        281, 288, 466, 633, 642, 982, 644, 300, 365, 365, 645, 662, 288, 460, 288, 360, 631, 407,
        610, 618, 646, 593, 620, 566, 619, 620, 288, 302, 662, 662, 662, 511, 966, 690, 654, 730,
        722, 601, 590, 746, 743, 269, 571, 672, 565, 903, 753, 765, 639, 765, 644, 642, 646, 744,
        690, 985, 682, 679, 629, 365, 360, 365, 471, 490, 323, 562, 612, 571, 612, 583, 370, 613,
        591, 242, 242, 549, 242, 876, 591, 600, 612, 612, 392, 528, 342, 591, 572, 818, 546, 572,
        552, 426, 333, 426, 662,
    ],
    [
        237, 338, 552, 649, 655, 1016, 672, 339, 377, 377, 673, 679, 334, 468, 334, 388, 674, 431,
        630, 646, 676, 622, 649, 582, 651, 649, 334, 343, 679, 679, 679, 560, 1016, 747, 662, 740,
        722, 607, 587, 750, 747, 281, 584, 719, 565, 932, 762, 771, 648, 777, 657, 655, 667, 732,
        747, 1038, 738, 731, 664, 377, 388, 377, 487, 528, 365, 581, 630, 588, 630, 596, 398, 632,
        623, 271, 271, 580, 271, 913, 623, 613, 630, 630, 423, 560, 383, 623, 612, 850, 580, 615,
        573, 469, 372, 469, 679,
    ],
];
/// What anything else is taken to need: about a wide letter, so accented names still fit.
const OTHER_ADVANCE: u16 = 680;

/// How wide `text` is drawn at `size`, in pixels.
#[must_use]
pub fn width(text: &str, size: f64, bold: bool) -> f64 {
    let table = &ADVANCES[usize::from(bold)];
    let thousandths: u32 = text
        .chars()
        .map(|c| {
            u32::from(c)
                .checked_sub(u32::from(' '))
                .and_then(|i| table.get(usize::try_from(i).ok()?))
                .copied()
                .unwrap_or(OTHER_ADVANCE)
        })
        .map(u32::from)
        .sum();
    f64::from(thousandths) * size / 1000.0
}

/// `text` at the largest size from `max` down to `min` that fits in `room` pixels, cut short
/// with `…` when even `min` doesn't.
#[must_use]
pub fn fit(text: &str, room: f64, (max, min): (f64, f64), bold: bool) -> (String, f64) {
    let at_one = width(text, 1.0, bold);
    let size = if at_one > 0.0 {
        (room / at_one).clamp(min, max)
    } else {
        max
    };
    if width(text, size, bold) <= room {
        return (text.to_owned(), size);
    }
    let mut cut = text.to_owned();
    while !cut.is_empty() && width(&format!("{}…", cut.trim_end()), size, bold) > room {
        cut.pop();
    }
    (format!("{}…", cut.trim_end()), size)
}

/// `s` safe inside SVG text and attributes.
#[must_use]
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Not allowed in XML.
            c if c.is_control() || is_not_xml(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// An item quality's colour, as the game shows it on a dark background.
fn quality_colour(quality: &str) -> String {
    match quality.to_ascii_lowercase().as_str() {
        "poor" => "#9d9d9d",
        "uncommon" => "#1eff00",
        "rare" => "#3a9bff",
        "epic" => "#b65cff",
        "legendary" => "#ff8000",
        _ => TEXT,
    }
    .to_owned()
}

/// A class's colour, as the site's dark theme has it.
fn class_colour(class: &str) -> &'static str {
    match class {
        "warrior" => "#c69b6d",
        "paladin" => "#f48cba",
        "hunter" => "#aad372",
        "rogue" => "#fff468",
        "priest" => "#ffffff",
        "shaman" => "#3a9bff",
        "mage" => "#3fc7eb",
        "warlock" => "#8788ee",
        "druid" => "#ff7c0a",
        _ => TEXT,
    }
}

fn coin_colour(coin: &str) -> &'static str {
    match coin {
        "gold" => "#e9b62c",
        "silver" => "#c3c7cf",
        _ => "#c8743c",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn item_cards_show_the_price_in_coins_and_the_change() {
        let svg = item(&ItemCard {
            name: "Mooncloth".into(),
            quality: "COMMON".into(),
            place: "Europe · Alliance PvE".into(),
            price: Some(Money::from_copper(603_000)),
            change: Some(("−3%".into(), false)),
            facts: vec!["≈232 sold a day".into()],
            taken: "Mon 1 Dec, 14:23 CET".into(),
            ..ItemCard::default()
        });
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
        assert!(svg.contains(">Mooncloth</text>"), "{svg}");
        assert!(
            svg.contains(r##"<tspan>60</tspan><tspan fill="#e9b62c">g</tspan><tspan> 30</tspan><tspan fill="#c3c7cf">s</tspan>"##),
            "{svg}"
        );
        assert!(svg.contains(r##"<tspan fill="#ff6b6b" font-weight="700">−3%</tspan>"##));
        assert!(svg.contains("  ·  ≈232 sold a day"));
        assert!(svg.contains("latest snapshot Mon 1 Dec, 14:23 CET"));
        // No icon asked for, none drawn.
        assert!(!svg.contains("<image"));
    }

    #[test]
    fn item_cards_without_a_price_say_so() {
        let svg = item(&ItemCard {
            name: "Made-up Item".into(),
            icon: true,
            ..ItemCard::default()
        });
        assert!(svg.contains(">Not on sale</text>"));
        assert!(svg.contains(r#"<image href="icon""#));
    }

    #[test]
    fn squad_cards_count_classes_and_name_nobody() {
        let svg = squad(&SquadCard {
            name: "Thursday <raiders>".into(),
            summary: "5 characters".into(),
            classes: vec![
                ("warrior".into(), "Warrior".into(), 3),
                ("mage".into(), "Mage".into(), 2),
            ],
        });
        assert!(svg.contains(">Thursday &lt;raiders&gt;</text>"), "{svg}");
        assert!(
            svg.contains(r##"fill="#c69b6d">3 Warrior</text>"##),
            "{svg}"
        );
        assert!(svg.contains(r##"fill="#3fc7eb">2 Mage</text>"##), "{svg}");
    }

    #[test]
    fn guild_cards_split_a_bar_by_class_and_name_nobody() {
        let svg = guild(&GuildCard {
            name: "Order of the Lantern".into(),
            faction: "HORDE".into(),
            place: "Horde · Europe".into(),
            summary: "61 members · 1 at 60 · 60 levelling".into(),
            classes: vec![
                ("warrior".into(), "Warrior".into(), 40),
                ("mage".into(), "Mage".into(), 20),
                ("priest".into(), "Priest".into(), 1),
            ],
        });
        assert!(svg.contains(">Order of the Lantern</text>"), "{svg}");
        // The band and the place in the faction's colour.
        assert!(svg.contains(r##"height="10" fill="#f07a6c""##), "{svg}");
        assert!(
            svg.contains(r##"fill="#f07a6c">Horde · Europe</text>"##),
            "{svg}"
        );
        assert!(svg.contains(">61 members · 1 at 60 · 60 levelling</text>"));
        // Each class's piece is as wide as its share of the 1056 across.
        assert!(
            svg.contains(r##"width="689.5" height="44" fill="#c69b6d""##),
            "{svg}"
        );
        assert!(
            svg.contains(r##"fill="#3fc7eb">20</tspan> Mage</text>"##),
            "{svg}"
        );
        assert!(
            svg.contains(r##"fill="#ffffff">1</tspan> Priest</text>"##),
            "{svg}"
        );
        // Nobody's there yet: no bar.
        let empty = guild(&GuildCard {
            name: "New".into(),
            ..GuildCard::default()
        });
        assert!(!empty.contains("clipPath"), "{empty}");
    }

    #[test]
    fn character_cards_say_what_they_are_beside_their_picture() {
        let svg = character(&CharacterCard {
            name: "Aldric".into(),
            surname: "the Bold".into(),
            class: "warrior".into(),
            headline: "Level 60 Human Warrior".into(),
            guild: Some("Made Up".into()),
            place: "Alliance · PvP".into(),
            talents: "Arms 31 · Fury 20".into(),
            professions: String::new(),
            squad: "Thursday raiders".into(),
            picture: Some((338, 600)),
        });
        assert!(
            svg.contains(r##"fill="#c69b6d"><tspan>Aldric</tspan><tspan fill="#a39d8d" font-weight="400"> the Bold</tspan>"##),
            "{svg}"
        );
        assert!(svg.contains(">&lt;Made Up&gt;</text>"));
        assert!(svg.contains(">Arms 31 · Fury 20</text>"));
        assert!(svg.contains(">TALENTS</text>") && !svg.contains("PROFESSIONS"));
        assert!(svg.contains("  ·  Thursday raiders</tspan>"));
        assert!(svg.contains(r#"<image href="icon""#));
    }

    /// The drawn render's `(x, width, height)`.
    fn drawn_picture(svg: &str) -> (f64, f64, f64) {
        let image = &svg[svg.find("<image").unwrap()..];
        let attr = |name: &str| -> f64 {
            let at = image.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
            image[at..at + image[at..].find('"').unwrap()]
                .parse()
                .unwrap()
        };
        (attr("x"), attr("width"), attr("height"))
    }

    #[test]
    fn renders_are_drawn_the_same_height_however_wide() {
        let card = |picture| {
            character(&CharacterCard {
                name: "Aldric".into(),
                professions: "Alchemy 225 · Herbalism 250".into(),
                picture: Some(picture),
                ..CharacterCard::default()
            })
        };
        let (slim_x, _, slim) = drawn_picture(&card((338, 600)));
        // Holding a staff out.
        let (wide_x, wide_w, wide) = drawn_picture(&card((617, 740)));
        assert!((slim - PICTURE_HEIGHT).abs() < 1.0 && (wide - PICTURE_HEIGHT).abs() < 1.0);
        assert!(wide_x < slim_x && wide_w <= PICTURE_WIDEST);
        // Wider than any room: smaller, but never past the text.
        let (x, w, h) = drawn_picture(&card((1600, 600)));
        assert!((w - PICTURE_WIDEST).abs() < 1.0 && h < PICTURE_HEIGHT);
        assert!(x > MARGIN + 300.0);
    }

    #[test]
    fn widths_add_up_and_bold_is_wider() {
        assert!((width("", 30.0, true)).abs() < f64::EPSILON);
        assert!((width("Mage", 1000.0, false) - 2661.0).abs() < 1.0);
        assert!(width("Warrior", 30.0, true) > width("Warrior", 30.0, false));
        // Anything past ASCII still counts.
        assert!(width("Zoë", 30.0, true) > width("Zo", 30.0, true));
    }

    #[test]
    fn long_names_shrink_then_get_cut() {
        assert_eq!(
            fit("Mooncloth", 700.0, (64.0, 36.0), true),
            ("Mooncloth".into(), 64.0)
        );
        // An item card's room for the name, beside the icon.
        let (name, size) = fit(
            "Pattern: Skulker's Leather Gauntlets",
            730.0,
            (64.0, 30.0),
            true,
        );
        assert!((30.0..64.0).contains(&size));
        assert_eq!(name, "Pattern: Skulker's Leather Gauntlets");
        assert!(width(&name, size, true) <= 730.0);
        let (name, size) = fit(&"x".repeat(100), 700.0, (64.0, 36.0), true);
        assert!((size - 36.0).abs() < f64::EPSILON);
        assert!(name.ends_with('…') && name.chars().count() < 100);
        assert!(width(&name, size, true) <= 700.0);
    }

    proptest! {
        #[test]
        fn anything_typed_stays_text(name in "\\PC{0,80}") {
            let svg = squad(&SquadCard { name: name.clone(), ..SquadCard::default() });
            // Nothing from the name opens an element of its own.
            prop_assert_eq!(svg.matches('<').count(), squad(&SquadCard::default()).matches('<').count());
            let (fitted, size) = fit(&name, 700.0, (64.0, 36.0), true);
            prop_assert!(fitted.chars().count() <= name.chars().count().max(1));
            prop_assert!(width(&fitted, size, true) <= 700.0);
        }
    }
}
