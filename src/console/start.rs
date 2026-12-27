use laravel::Application;
use laravel::console::command;

/// Run the pending migrations, then serve the application.
///
/// The container has no shell to do one after the other, and starting a new version is all an
/// update should take.
#[command("start")]
pub async fn start(app: &Application) -> laravel::Result<()> {
    let config = laravel::config();
    // Else it starts, and answers every page with an error.
    if config.app.key.is_none() {
        return Err(laravel::Error::msg(
            "set APP_KEY; `zesquad key:generate --show` makes one",
        ));
    }

    crate::config::warn_of_gaps();
    crate::config::database::create_folder()?;
    laravel::db::migrate().await?;

    let server = &config.server;
    app.clone()
        .serve((server.host.as_str(), server.port))
        .await?;

    Ok(())
}
