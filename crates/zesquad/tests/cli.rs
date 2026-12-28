//! The command line itself, run as the built binary.

use std::path::Path;
use std::process::Command;

use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions as _, Connection as _};

fn run(arg: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_zesquad"))
        .arg(arg)
        .output()
        .expect("run zesquad");
    assert!(out.status.success(), "zesquad {arg}: {out:?}");
    String::from_utf8(out.stdout).expect("utf-8 version")
}

/// `--version` leads with the same version as `-V` (the release tag, or `dev`), not the Cargo
/// package version; the release smoke test relies on it.
#[test]
fn long_version_starts_with_the_short_version() {
    let short = run("-V");
    let long = run("--version");
    let short = short.trim_end();
    assert!(short.starts_with("zesquad "), "{short}");
    assert_ne!(short, "zesquad 0.1.0", "-V shows the Cargo version");
    assert_eq!(long.lines().next(), Some(short), "{long}");
    assert!(long.contains("commit_hash:"), "{long}");
}

fn backup(database: &Path, to: &Path) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_zesquad"))
        .arg("backup")
        .arg(to)
        .arg("--database")
        .arg(database)
        .output()
        .expect("run zesquad");
    let errors = String::from_utf8(out.stderr).expect("utf-8 errors");
    (out.status.success(), errors)
}

#[tokio::test]
async fn a_backup_changes_neither_the_database_nor_a_file_that_is_there() {
    let dir = tempfile::tempdir().unwrap();
    // From another version of zesquad, which knew only this table.
    let database = dir.path().join("zesquad.db");
    let mut db = SqliteConnectOptions::new()
        .filename(&database)
        .create_if_missing(true)
        .connect()
        .await
        .unwrap();
    sqlx::raw_sql("CREATE TABLE squads (name TEXT); INSERT INTO squads VALUES ('Raiders')")
        .execute(&mut db)
        .await
        .unwrap();
    db.close().await.unwrap();
    let before = std::fs::read(&database).unwrap();

    let copy = dir.path().join("backup.db");
    assert_eq!(backup(&database, &copy), (true, String::new()));
    assert!(std::fs::read(&database).unwrap() == before, "changed");
    let copied = std::fs::read(&copy).unwrap();
    let mut db = SqliteConnectOptions::new()
        .filename(&copy)
        .connect()
        .await
        .unwrap();
    let tables: Vec<String> = sqlx::query_scalar("SELECT name FROM sqlite_schema")
        .fetch_all(&mut db)
        .await
        .unwrap();
    assert_eq!(tables, ["squads"]);

    let (done, error) = backup(&database, &copy);
    assert!(!done);
    assert!(error.contains("exists already"), "{error}");
    assert!(std::fs::read(&copy).unwrap() == copied, "overwritten");

    // Nothing to copy: no empty database is made, here or there.
    let (missing, never) = (dir.path().join("missing.db"), dir.path().join("never.db"));
    assert!(!backup(&missing, &never).0);
    let mut left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|f| f.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["backup.db", "zesquad.db"]);
}
