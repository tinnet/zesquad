# Development

## Setup

```sh
just setup                 # mise install (Rust, just, lefthook, betterleaks, git-cliff) + git hooks
cp .env.example .env       # add Battle.net client credentials (optional for most work)
cargo run -- key:generate  # writes APP_KEY to .env
just run                   # http://localhost:8000, database in storage/
```

`just` lists every task.

## Tests

- `just test`: unit and property tests in `zesquad-core`, and feature tests in `tests/feature/`.
  Each of those sends requests to an app of its own with an in-memory database. Battle.net,
  Discord and the bucket are faked: `Services::fake()` serves the made-up character in
  `crates/zesquad-core/fixtures/`. No network needed. What a test needs from the database goes
  through a helper in `tests/feature/support/db.rs`, the only file there that knows the schema.
  Jobs run at once in tests, where they're queued; `tests/feature/queue.rs` has some wait for a
  worker. `tests/cli.rs` runs the real `zesquad start`.
- `just network-test`: calls the real API with `.env`'s credentials. Set
  `ZESQUAD_TEST_CHARACTER=Name-Surname` (in `.env` is fine) to a Forever character, and
  `ZESQUAD_TEST_REGION` to its region if that isn't `eu`. Any public character will do; never
  commit one.
- `just ci`: format check, clippy (pedantic, warnings are errors), tests. CI runs exactly this.

Fixtures and tests use made-up characters only; real names never go in the repo.

## Exploring the Battle.net API

`just api <path> [namespace]` prints any API response with the app token, e.g.

```sh
just api /data/wow/playable-race/index static-forever-eu
just api /profile/wow/character/<name>-<surname>/statistics
```

Record what you learn in [battlenet-api.md](battlenet-api.md), with the source.

## Hooks

lefthook (installed by `just setup`):

- pre-commit: betterleaks on staged changes, `just fmt` for Rust files and the justfile.
- commit-msg: Conventional Commits.
- pre-push: every pushed commit is signed.

## CI

`.github/workflows/ci.yml` on pushes to `main` and on PRs: `just ci`; the static musl binary for
x86_64 and aarch64, checked by `.github/scripts/smoke-test.sh` (static, serves and stops); and `gh actions-lock --verify`. Every action is
pinned in `.github/workflows/actions.lock`: after changing a `uses:`, run `gh actions-lock` and
commit the lockfile with it. Dependabot proposes action and crate updates weekly.

Built dependencies are cached with `actions/cache`, keyed by `mise.toml` (the toolchain),
`Cargo.toml` (the profiles) and `Cargo.lock`: `cargo-test-*` for `just ci`, and
`cargo-release-<target>` for the musl builds, which `release.yml` restores. Only pushes to
`main` save a cache, and only for a key not saved yet, with our own crates cleaned out first
(they're rebuilt every run anyway). Pull requests and tags only read `main`'s caches. It's
plain `actions/cache` rather than a Rust caching action: one fewer third party in the release
build.

## Releases

CalVer tags, `vYYYY.MM.DD` (`.N` for a second release that day). `just release` (from a clean
`main` that matches `origin/main`) writes `CHANGELOG.md` with git-cliff, commits, and pushes a
signed tag. `.github/workflows/release.yml` then:

1. builds `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` on native runners and
   runs CI's smoke test on them, plus a check that `zesquad --version` prints the tag's version
   (build.rs reads it from git);
2. publishes `zesquad-linux-<arch>.tar.gz` (the binary, `public/` and `resources/views/`), `SHA256SUMS` and build provenance as a GitHub
   release with the git-cliff notes;
3. pushes `ghcr.io/tinnet/zesquad:<version>` and `:latest` for amd64 and arm64. The
   `Dockerfile` only copies the prebuilt binaries, `public/` and `resources/views/` onto
   distroless.

`Cargo.toml`'s `version` stays `0.1.0`; untagged builds report `dev`.

`just docker` builds the image locally (needs `cargo-zigbuild` and zig for the musl build on
macOS).
