use std::fmt::Display;
use std::future::ready;

use laravel::validation::{Field, Message, RuleError, ValidationRule};

/// Accepts what zesquad-core parses, and explains the rest in the parser's words: `:error`, and
/// `:typed` for what someone typed. A blank or missing field is parsed as an empty text.
pub fn parsed_by<F>(parse: F) -> ParsedBy<F> {
    ParsedBy {
        parse,
        implicit: true,
    }
}

pub struct ParsedBy<F> {
    parse: F,
    implicit: bool,
}

impl<F> ParsedBy<F> {
    /// Leaves a blank or missing field alone, as most rules do.
    #[must_use]
    pub fn if_given(self) -> Self {
        Self {
            implicit: false,
            ..self
        }
    }
}

impl<F, T, E> ValidationRule for ParsedBy<F>
where
    F: Fn(&str) -> Result<T, E> + Send + Sync,
    E: Display,
{
    fn validate(&self, field: &Field<'_>) -> impl Future<Output = Result<(), RuleError>> {
        let typed = field.value.and_then(|value| value.as_str());
        let typed = typed.unwrap_or_default();
        let parsed = (self.parse)(typed).map(drop).map_err(|error| {
            field.reject(
                Message::new(":error")
                    .with("error", error.to_string())
                    .with("typed", typed.trim()),
            )
        });

        ready(parsed)
    }

    fn implicit(&self) -> bool {
        self.implicit
    }
}
