use std::path::Path;
use std::process::Command;

/// Tells the code which commit it's built from, by asking the git CLI. Runs again when that
/// changes, or the migrations do, which `laravel::db::migrations!` reads.
fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    for path in ["HEAD", "index", "refs/tags", "packed-refs"] {
        let path = git(&["rev-parse", "--git-path", path]);
        // One that isn't there would count as changed every time.
        if Path::new(&path).exists() {
            println!("cargo::rerun-if-changed={path}");
        }
    }

    let tag = git(&["describe", "--tags", "--exact-match"]);
    let commit = git(&["rev-parse", "--short=8", "HEAD"]);
    let date = git(&["log", "-1", "--format=%cs"]);
    println!("cargo::rustc-env=GIT_TAG={tag}");
    println!("cargo::rustc-env=GIT_COMMIT={commit}");
    println!("cargo::rustc-env=GIT_DATE={date}");
}

/// What git says, or nothing without it: a build from a source archive is fine.
fn git(args: &[&str]) -> String {
    let output = Command::new("git").args(args).output();

    output
        .ok()
        .filter(|output| output.status.success())
        .map_or_default(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
