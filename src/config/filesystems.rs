use laravel::config::filesystems::{Filesystems, LocalDisk};
use laravel::config::{self, Env};

/// `archive` holds auction dumps: all of them, or with a bucket (the `s3` disk, set up by
/// `AWS_*`) the ones that wait to be uploaded.
#[config::section]
fn filesystems(env: &Env) -> Filesystems {
    let mut filesystems = Filesystems::from_env(env);
    let dir: Option<String> = env.get("AUCTIONS_ARCHIVE_DIR");

    filesystems.add_disk(
        "archive",
        LocalDisk::new(dir.unwrap_or_else(|| "storage/archive".into())),
    );

    filesystems
}
