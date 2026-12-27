use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

/// One SQLite file. WAL lets pages read while a sync writes.
#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);
    database.default = "sqlite".into();

    database
        .add_connection(
            "sqlite",
            ConnectionConfig::new(
                "sqlite://storage/zesquad.db?mode=rwc&journal_mode=wal&synchronous=normal&busy_timeout=5000",
            ),
        )
        .apply_env(env);

    database
}
