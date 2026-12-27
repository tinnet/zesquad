# zesquad

Friend squads for **WoW: Forever**. A squad is a page with a name and the characters you play
with, each tagged however you like (`raid`, `alts`, `tank`, ...). zesquad looks every character
up on the Battle.net Armory and shows their level, race, class, guild, talents,
professions, gear, hunter pets and when they last played.

- A squad lives at its own unguessable link (`/s/<random id>`). With logging in on (see below),
  whoever starts a squad owns it: anyone with the link can look, and friends who join with its
  invite link edit it. With logging in off there are no accounts, and anyone with the link can
  see and edit the squad, so share it with your friends only. (Squads started while logging in
  was on keep who can see them, and stay read-only until it's back.) Set `SITE_PASSWORD` to put one
  shared password in front of the whole site as well.
- Characters are entered as `Name-Surname`, the way Forever names them. EU only for now.
- Details refresh in the background every hour, or on demand with **Refresh**. Battle.net only
  updates a character when it logs out.
- A character's guild links to the guild's page: its whole roster, searchable by name, by
  class, and sorted by rank, name or level.
- Each character has a page: its gear laid out like the in-game character sheet around its
  render, professions and talents, a history of levels, new gear and profession ranks, and
  every look it has had. Gear links to Wowhead.
- A squad can post joins, level-ups, new gear at 60 and profession ranks to a Discord channel.

## Run it

zesquad is one static binary, the `public/` and `resources/views/` folders it serves from, and a
SQLite database file.

With Docker:

```sh
docker run --rm ghcr.io/tinnet/zesquad:latest key:generate --show   # the APP_KEY; keep it
docker run -d -p 8080:8080 -v zesquad-data:/data \
  -e APP_KEY=... -e APP_URL=http://localhost:8080 \
  -e BATTLENET_CLIENT_ID=... -e BATTLENET_CLIENT_SECRET=... \
  ghcr.io/tinnet/zesquad:latest
```

Or download `zesquad-linux-<arch>.tar.gz` from the
[releases](https://github.com/tinnet/zesquad/releases), unpack it, and run `./zesquad start` in
its folder with `APP_KEY` set (from `./zesquad key:generate --show`). To start it from
elsewhere, set `APP_BASE_PATH` to that folder.

Armory lookups need a Battle.net API client: create one at
<https://community.developer.battle.net/access/clients> (it's free; your account needs an
authenticator). Without credentials zesquad still works, showing just names and tags.

To let people log in with Battle.net, set `BATTLENET_LOGIN=true` and `APP_URL`, and add
`<APP_URL>/auth/callback` as a redirect URL of the same API client. Logging in asks Battle.net
for nothing but the account id and BattleTag.

## Configuration

Environment variables (a `.env` file in the working directory is read too; see
[`.env.example`](.env.example)):

| Variable                        | Default              | Meaning |
|---------------------------------|----------------------|---------|
| `APP_KEY`                       |                      | secret that signs and encrypts cookies, `base64:…` from `zesquad key:generate --show`; required, and a new one logs everyone out |
| `APP_URL`                       | `http://localhost`   | where people reach zesquad, e.g. `https://zesquad.example`; in production only this host is answered, and squads in Discord posts link to it |
| `APP_ENV`                       | `production`         | `local` answers any host, for development |
| `BATTLENET_CLIENT_ID`           |                      | Battle.net API client id |
| `BATTLENET_CLIENT_SECRET`       |                      | Battle.net API client secret |
| `BATTLENET_LOGIN`               | `false`              | let people log in with Battle.net |
| `BATTLENET_REFRESH_MINUTES`     | `60`                 | how often a character's details are refreshed |
| `SITE_REGION`                   | `eu`                 | region new squads start in: `eu`, `us`, `tw` |
| `SITE_PASSWORD`                 |                      | shared password for the whole site; empty: none |
| `TRUSTED_PROXIES`               |                      | behind a reverse proxy, its networks (`10.0.0.0/8,…`), or `*` for whatever connects: whose `X-Forwarded-*` headers to believe, for `https` in links and for the rate limits. Behind a proxy it's needed: without it, redirects lead to `http` and all clients share one set of limits. Without a proxy leave it empty, or clients could pick their address |
| `SERVER_HOST`                   | `127.0.0.1`          | address to listen on (`0.0.0.0` in Docker) |
| `SERVER_PORT`                   | `8000`               | port to listen on (`8080` in Docker) |
| `DATABASE_URL`                  | `storage/zesquad.db` | SQLite file, created if missing, as `sqlite:///path/zesquad.db?mode=rwc&journal_mode=wal&synchronous=normal&busy_timeout=5000` (in Docker `/data/zesquad.db`) |
| `SERVER_SHUTDOWN_TIMEOUT`       | `3`                  | seconds that requests and background jobs in progress get when it stops; a job cut off runs again |
| `QUEUE_CONNECTION`, `CACHE_STORE` | `database`         | where background jobs wait, and locks and limits are kept; the default survives restarts |
| `AUCTIONS_ENABLED`              | `false`              | follow auction house prices (EU, US) |
| `AUCTIONS_ARCHIVE`              | `false`              | keep every auction dump (zstd) |
| `AUCTIONS_ARCHIVE_DIR`          | `storage/archive`    | the folder they're kept in (in Docker `/data/archive`) |
| `AWS_BUCKET`                    |                      | upload them to this S3-compatible bucket instead |
| `AWS_ENDPOINT`                  |                      | the bucket's service, when it isn't AWS; `AWS_USE_PATH_STYLE_ENDPOINT=true` for `https://ENDPOINT/BUCKET` |
| `AWS_PREFIX`                    |                      | folder in the bucket |
| `AWS_DEFAULT_REGION`            |                      | the bucket's signing region (`auto` for R2) |
| `AWS_ACCESS_KEY_ID`             |                      | the bucket's access key id |
| `AWS_SECRET_ACCESS_KEY`         |                      | the bucket's secret access key |
| `LOG_FORMAT`                    | `text`               | `json` logs JSON lines (the default in Docker) |
| `LOG_LEVEL`                     | `info`               | log level, e.g. `info,app=debug` (`app` is zesquad's own code) |
| `OTEL_EXPORTER_OTLP_ENDPOINT`   |                      | send traces (each request with its path, and its queries: invite links are paths too, so only to a collector you trust) over OTLP/HTTP to a collector such as Honeycomb (`https://api.honeycomb.io`, or `https://api.eu1.honeycomb.io`); off when unset |
| `OTEL_EXPORTER_OTLP_HEADERS`    |                      | headers for it, e.g. `x-honeycomb-team=<ingest key>`; the other standard `OTEL_*` variables apply too |

Log lines written while a request is answered name its path, and invite links are paths too: give
the log only to people who may open every squad.

Back up the database file (or the `/data` volume). `/healthz` answers 200 while the database
is readable, 503 when it isn't; the image's health check uses `zesquad healthcheck`.

## Development

See [docs/development.md](docs/development.md). What the Battle.net API offers for Forever, and
how we know, is in [docs/battlenet-api.md](docs/battlenet-api.md).

## License

MIT
