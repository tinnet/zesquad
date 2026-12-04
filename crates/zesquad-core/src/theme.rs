//! The colour theme a visitor picked: the system's (the default), or always light or dark.
//!
//! Kept in a cookie. Anything but a known value reads as the system's, so a mangled cookie
//! costs the choice, never the page.

/// The cookie that holds the choice.
pub const COOKIE: &str = "zesquad_theme";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    /// Follow the system's light or dark setting.
    #[default]
    Auto,
    Light,
    Dark,
}

impl Theme {
    /// In the order the switch shows them.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Light, Self::Dark];

    /// Reads a cookie or form value leniently: unknown values are [`Theme::Auto`].
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    /// The value in the cookie and the form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// What the switch says.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Whether this is a fixed choice rather than following the system.
    #[must_use]
    pub fn is_fixed(self) -> bool {
        self != Self::Auto
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for theme in Theme::ALL {
            assert_eq!(Theme::parse(theme.as_str()), theme);
        }
    }

    #[test]
    fn reads_anything_else_as_auto() {
        for value in ["", "Dark", "dark ", "blue", "<b>"] {
            assert_eq!(Theme::parse(value), Theme::Auto, "{value:?}");
        }
    }
}
