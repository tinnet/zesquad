use laravel::cookie::Cookie;
use laravel::prelude::*;
use zesquad_core::redirect::safe_next;
use zesquad_core::theme::{self, Theme};

#[laravel::input]
pub struct PickTheme {
    theme: Option<String>,
    next: Option<String>,
}

/// Keeps the picked colour theme in a cookie and goes back to the page.
pub async fn update(request: Request) -> laravel::Result<Redirect> {
    let input: PickTheme = request.parse()?;
    let back = Redirect::to(safe_next(input.next.as_deref()));

    Ok(
        match Theme::parse(input.theme.as_deref().unwrap_or_default()) {
            Theme::Auto => back.without_cookie(theme::COOKIE),
            // theme.js changes it too.
            picked => back.with_cookie(
                Cookie::new(theme::COOKIE, picked.as_str())
                    .forever()
                    .http_only(false),
            ),
        },
    )
}
