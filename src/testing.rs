use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// A fresh application for a test, with an empty in-memory database.
pub fn create() -> Application {
    configure().create()
}

/// Reads `.env.testing` or `.env`, with the overrides below: what a developer switched on there
/// is off in tests, unless a test switches it on.
pub fn configure() -> ApplicationBuilder {
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "false"),
            ("APP_URL", "https://zesquad.test"),
            ("CACHE_STORE", "memory"),
            ("DATABASE_URL", "sqlite::memory:"),
            ("OTEL_SDK_DISABLED", "true"),
            ("AUCTIONS_ARCHIVE", "false"),
            ("AUCTIONS_ENABLED", "false"),
            ("AWS_BUCKET", ""),
            ("BATTLENET_CLIENT_ID", ""),
            ("BATTLENET_CLIENT_SECRET", ""),
            ("BATTLENET_LOGIN", "false"),
            ("SITE_CARD_ICONS", "false"),
            ("SITE_PASSWORD", ""),
            ("TRUSTED_PROXIES", "*"),
        ])
        .refresh_database()
}
