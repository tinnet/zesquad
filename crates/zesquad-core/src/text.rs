//! Free text people type: squad names and tags.

use std::fmt;

const MAX_SQUAD_NAME: usize = 64;
/// The longest a tag can be, in characters.
pub const MAX_TAG: usize = 32;
/// The most tags people can give a character; the automatic ones don't count.
pub const MAX_TAGS: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error("give the squad a name")]
    EmptyName,
    #[error("squad names are at most {MAX_SQUAD_NAME} characters")]
    LongName,
    #[error("tags are at most {MAX_TAG} characters")]
    LongTag,
    #[error("a character has at most {MAX_TAGS} tags")]
    ManyTags,
}

/// Trims and collapses runs of whitespace, and drops control and invisible characters, so that
/// names that look the same are the same and there's always something to see.
pub(crate) fn tidy(s: &str) -> String {
    let visible: String = s.chars().filter(|c| !is_invisible(*c)).collect();
    visible
        .split(|c: char| c.is_whitespace() || c.is_control() || is_blank(c))
        .map(|w| w.trim_start_matches(modifies).trim_end_matches(is_joiner))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Shows as nothing and isn't needed to write anything: zero-width spaces, soft hyphens, marks
/// and overrides of the text's direction, which could turn around what comes after a name, and
/// the two characters XML doesn't allow (a card is SVG).
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{61C}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
        || is_not_xml(c)
}

/// U+FFFE and U+FFFF aren't allowed in XML, besides most control characters.
pub(crate) fn is_not_xml(c: char) -> bool {
    matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

/// Looks like a space, though Unicode has it as a letter or symbol: Hangul fillers and the
/// Braille pattern without dots.
pub(crate) fn is_blank(c: char) -> bool {
    matches!(
        c,
        '\u{115F}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{FFA0}'
    )
}

/// The joiner that makes one emoji of several, and the non-joiner some scripts need. Between
/// two characters only.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200C}' | '\u{200D}')
}

/// Invisible itself, but changes the character before it: joiners, variation selectors (a
/// coloured heart) and the letters inside some flags.
fn modifies(c: char) -> bool {
    is_joiner(c)
        || matches!(c,
            '\u{34F}' | '\u{180B}'..='\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0000}'..='\u{E01EF}')
}

/// A squad's display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SquadName(String);

impl SquadName {
    /// # Errors
    ///
    /// When the name is empty after tidying, or too long.
    pub fn new(s: &str) -> Result<Self, TextError> {
        let s = tidy(s);
        match s.chars().count() {
            0 => Err(TextError::EmptyName),
            n if n > MAX_SQUAD_NAME => Err(TextError::LongName),
            _ => Ok(Self(s)),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A free-form label on a character. Tags compare case-insensitively (`Raid` = `raid`) but
/// keep the spelling they were first entered with.
#[derive(Debug, Clone)]
pub struct Tag {
    label: String,
    key: String,
}

impl Tag {
    /// `None` for input that is empty after tidying.
    ///
    /// # Errors
    ///
    /// When the tag is too long.
    pub fn new(s: &str) -> Result<Option<Self>, TextError> {
        let label = tidy(s);
        match label.chars().count() {
            0 => Ok(None),
            n if n > MAX_TAG => Err(TextError::LongTag),
            _ => Ok(Some(Self {
                key: label.to_lowercase(),
                label,
            })),
        }
    }

    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl PartialEq for Tag {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Tag {}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// Splits a comma-separated tag list, dropping blanks and repeats.
///
/// # Errors
///
/// When any tag is too long, or there are more than a character can have.
pub fn parse_tags(s: &str) -> Result<Vec<Tag>, TextError> {
    let mut tags = Vec::new();
    for part in s.split(',') {
        if let Some(tag) = Tag::new(part)? {
            push_tag(&mut tags, tag)?;
        }
    }
    Ok(tags)
}

/// [`parse_tags`], keeping what it can: the tags that are fine, and the parts too long to be
/// one, trimmed, in the order typed.
///
/// # Errors
///
/// When there are more tags than a character can have.
pub fn split_tags(s: &str) -> Result<(Vec<Tag>, Vec<String>), TextError> {
    let mut tags = Vec::new();
    let mut rejected = Vec::new();
    for part in s.split(',') {
        match Tag::new(part) {
            Ok(Some(tag)) => push_tag(&mut tags, tag)?,
            Ok(None) => {}
            Err(_) => rejected.push(tidy(part)),
        }
    }
    Ok((tags, rejected))
}

/// Adds a tag that isn't there yet; an error once there are [`MAX_TAGS`], so that a long list
/// isn't read to its end.
fn push_tag(tags: &mut Vec<Tag>, tag: Tag) -> Result<(), TextError> {
    if tags.contains(&tag) {
        return Ok(());
    }
    if tags.len() == MAX_TAGS {
        return Err(TextError::ManyTags);
    }
    tags.push(tag);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn splitting_keeps_the_good_tags() {
        let long = "x".repeat(33);
        let (tags, rejected) = split_tags(&format!("raid, {long} ,tank, raid")).unwrap();
        let labels: Vec<_> = tags.iter().map(Tag::label).collect();
        assert_eq!(labels, ["raid", "tank"]);
        assert_eq!(rejected, [long]);
        assert_eq!(split_tags(" , "), Ok((Vec::new(), Vec::new())));
    }

    #[test]
    fn a_list_has_at_most_30_tags() {
        let list = |n: usize| {
            let tags: Vec<_> = (1..=n).map(|i| format!("t{i}")).collect();
            tags.join(", ")
        };
        let most = format!("{}, T1, t30", list(MAX_TAGS));
        assert_eq!(parse_tags(&most).unwrap().len(), MAX_TAGS);
        assert_eq!(split_tags(&most).unwrap().0.len(), MAX_TAGS);
        let more = list(MAX_TAGS + 1);
        assert_eq!(parse_tags(&more), Err(TextError::ManyTags));
        assert_eq!(split_tags(&more), Err(TextError::ManyTags));
    }

    #[test]
    fn squad_names_are_tidied() {
        assert_eq!(
            SquadName::new("  Thursday \t raiders ").unwrap().as_str(),
            "Thursday raiders"
        );
        assert_eq!(SquadName::new(" \n "), Err(TextError::EmptyName));
        assert_eq!(SquadName::new(&"x".repeat(65)), Err(TextError::LongName));
    }

    #[test]
    fn names_nobody_can_see_are_empty() {
        for unseen in [
            "\u{200B}",
            "\u{2060}\u{FEFF} \u{AD}",
            "\u{202E}",
            "\u{200D}",
            "\u{FE0F}",
            "\u{3164}\u{2800}",
            "\u{FFFF}",
        ] {
            assert_eq!(
                SquadName::new(unseen),
                Err(TextError::EmptyName),
                "{unseen:?}"
            );
            assert!(Tag::new(unseen).unwrap().is_none(), "{unseen:?}");
        }
    }

    #[test]
    fn invisible_characters_are_left_out() {
        for (typed, tidied) in [
            ("ra\u{200B}id", "raid"),
            ("abc\u{202E}fed\u{202C}", "abcfed"),
            ("\u{2067}raid\u{2069} \u{200F}night", "raid night"),
            ("raid\u{200D} \u{200C}night", "raid night"),
            ("raid\u{3164}night", "raid night"),
            ("Raid\u{FFFE}\u{FFFF}ers", "Raiders"),
        ] {
            assert_eq!(tidy(typed), tidied, "{typed:?}");
        }
    }

    #[test]
    fn emoji_and_scripts_that_need_joiners_stay_whole() {
        for name in [
            "👩‍👩‍👧 family",
            "❤️",
            "🏴‍☠️ crew",
            // Scotland's flag, spelled with invisible letters.
            "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
            // Persian, with a non-joiner in the word.
            "می\u{200C}خواهم",
            "שלום raiders",
        ] {
            assert_eq!(SquadName::new(name).unwrap().as_str(), name);
        }
    }

    #[test]
    fn tags_split_on_commas_and_dedupe_ignoring_case() {
        let tags = parse_tags(" Raid, alts ,, raid , Main  tank").unwrap();
        let labels: Vec<_> = tags.iter().map(Tag::label).collect();
        assert_eq!(labels, ["Raid", "alts", "Main tank"]);
        assert_eq!(tags[0].key(), "raid");
    }

    #[test]
    fn long_tags_are_rejected() {
        assert_eq!(parse_tags(&"x".repeat(33)), Err(TextError::LongTag));
    }

    proptest! {
        #[test]
        fn tidy_is_idempotent(s in "\\PC*") {
            let once = tidy(&s);
            prop_assert_eq!(tidy(&once), once.clone());
            prop_assert!(!once.starts_with(' ') && !once.ends_with(' '));
        }

        #[test]
        fn tidy_is_idempotent_with_invisible_characters(
            s in "[ab \u{AD}\u{200B}-\u{200F}\u{202E}\u{2060}\u{3164}\u{FE0F}\u{FFFF}\u{E0067}]{0,12}"
        ) {
            let once = tidy(&s);
            prop_assert_eq!(tidy(&once), once.clone());
            let seen = |s: &str| s.chars().filter(|c| matches!(c, 'a' | 'b')).count();
            prop_assert_eq!(seen(&once), seen(&s));
            prop_assert_eq!(once.is_empty(), seen(&s) == 0);
        }

        #[test]
        fn parsed_tags_have_unique_keys(s in "[a-zA-Z ,]{0,80}") {
            // Inputs with a tag over the length limit are rejected, which another test covers.
            let Ok(tags) = parse_tags(&s) else { return Ok(()) };
            let mut keys: Vec<_> = tags.iter().map(Tag::key).collect();
            keys.sort_unstable();
            keys.dedup();
            prop_assert_eq!(keys.len(), tags.len());
        }
    }
}
