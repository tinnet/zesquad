//! The version, from the release tag (CalVer) that build.rs finds; `dev` for untagged builds.

use std::sync::LazyLock;

const TAG: &str = env!("GIT_TAG");
const COMMIT: &str = env!("GIT_COMMIT");
const DATE: &str = env!("GIT_DATE");

/// `2026.11.17` for a release built from tag `v2026.11.17`, `dev` otherwise.
pub fn short() -> &'static str {
    let tag = TAG.trim_start_matches('v');
    if tag.is_empty() { "dev" } else { tag }
}

/// Distinguishes static file URLs between builds: the version for releases, the commit for
/// dev builds.
pub fn asset_tag() -> &'static str {
    if TAG.is_empty() && !COMMIT.is_empty() {
        COMMIT
    } else {
        short()
    }
}

/// For `--version`: the version, then the commit it's built from and its date.
pub fn long() -> &'static str {
    static LONG: LazyLock<String> = LazyLock::new(|| {
        if COMMIT.is_empty() {
            short().to_owned()
        } else {
            format!("{}\ncommit_hash: {COMMIT}\ncommit_date: {DATE}", short())
        }
    });
    &LONG
}
