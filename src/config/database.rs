use std::fs;

use laravel::config::database::{ConnectionConfig, Database, Source};
use laravel::config::{self, Env};
use laravel::prelude::*;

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

/// Makes the folder of the database's file: SQLite makes the file, but not where it goes.
pub fn create_folder() -> laravel::Result<()> {
    let config = laravel::config();
    let Some(Source::Url(url)) = config
        .database
        .connections
        .get(&config.database.default)
        .map(|connection| &connection.source)
    else {
        return Ok(());
    };
    let file = url.trim_start_matches("sqlite:").trim_start_matches("//");
    let file = file.split('?').next().unwrap_or_default();

    if let Some(folder) = config.app.base_path.join(file).parent() {
        fs::create_dir_all(folder).context(format!(
            "making the database's folder, {}",
            folder.display()
        ))?;
    }

    Ok(())
}
