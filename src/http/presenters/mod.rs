//! What pages show, worked out for the views.

mod guild;
mod member;
mod roster;
mod sheet;

pub use guild::{GuildPage, guild_card};
pub use member::{Colours, Member, TagChip};
pub use roster::{Outcome, Roster, RosterView, RowError};
pub use sheet::{Look, Sheet, Since, Story, visible_renders};

/// How far back "this week" and "new" look, in days.
pub const CHANGES_DAYS: i64 = 7;
pub mod auctions;

/// "3 hours ago": precise enough for "when was this character last played".
pub fn ago(secs: i64) -> String {
    let (n, unit) = match secs {
        ..60 => return "just now".to_owned(),
        60..3600 => (secs / 60, "minute"),
        3600..86_400 => (secs / 3600, "hour"),
        _ => (secs / 86_400, "day"),
    };

    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// A short digest of what a card shows, for its URL.
pub fn digest(svg: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    Sha256::digest(svg.as_bytes())
        .iter()
        .take(6)
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn ago_reads_naturally() {
        assert_eq!(ago(-5), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(7200), "2 hours ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }
}
