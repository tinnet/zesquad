//! The services zesquad calls: Battle.net, Discord, Blizzard's render host and a bucket.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, UNIX_EPOCH};

use laravel::http::client::{self, FakeResponse, HttpFake, Request};
use laravel::storage::{self, FakeDisk};
use laravel::task::{self, SleepFake};
use serde_json::Value;
use zesquad_core::armory::Endpoint;

use super::*;

pub const CLIENT_ID: &str = "test-id";

pub const CLIENT_SECRET: &str = "test-secret";

const TOKEN: &str = "test-token";

/// The made-up character the Armory knows, in EU only (see zesquad-core/fixtures).
pub const KNOWN: &str = "aldric-thornwood";

/// The made-up guild the Armory knows, in EU only (see zesquad-core/fixtures).
pub const GUILD: &str = "order-of-the-lantern";

/// A made-up big guild in EU: [`BIG_GUILD_MEMBERS`] members, every fifth at 60, ranks 0 to 9.
pub const BIG_GUILD: &str = "hall-of-many";

pub const BIG_GUILD_MEMBERS: u64 = 250;

/// The code Battle.net sends Testhero#1234 back with, and their token.
pub const GOOD_CODE: &str = "good-code";

const USER_TOKEN: &str = "test-user-token";

pub const WEBHOOK_ID: &str = "123456789012345678";

pub const WEBHOOK_TOKEN: &str = "fake-Token_abc";

/// A webhook id Discord says is gone (404), like a deleted webhook.
pub const DELETED_WEBHOOK: &str = "404404404404404404";

/// When auction dumps last changed.
pub const DUMPS_MODIFIED: &str = "Fri, 20 Nov 2026 20:23:48 GMT";

/// When house 110's next dumps were made, an hour later.
pub const NEXT_MODIFIED: &str = "Fri, 20 Nov 2026 21:23:48 GMT";

pub fn webhook_url() -> String {
    format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}")
}

/// What the services say, for a test to change.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switches one answer, whatever the others say"
)]
pub struct World {
    /// Character lookups answer 503.
    pub armory_down: bool,
    /// The level the known character's summary says, instead of the fixture's.
    pub level: Option<u64>,
    /// Items the known character wears on top of the fixture's equipment.
    pub gear: Vec<Value>,
    /// Talent points the known character spent in Combat on top of the fixture's.
    pub talents: u64,
    /// Skill points and cap of the known character's professions, by name, instead of the
    /// fixture's.
    pub professions: HashMap<String, (u64, u64)>,
    /// The known character is a hunter, with the fixture's pets.
    pub hunter: bool,
    /// Character renders answer 404.
    pub renders_down: bool,
    /// The character render is another picture (`fixtures/render-2.png`).
    pub render_changed: bool,
    /// When Blizzard drew the render (Unix seconds), sent as Last-Modified and compared with
    /// If-Modified-Since.
    pub render_drawn: Option<u64>,
    /// Item lookups answer 429 with `Retry-After: 1`.
    pub items_limited: bool,
    /// House 110 serves its next dumps (see [`next_dump`]).
    pub next_dumps: bool,
    /// What Discord answers instead of taking a message.
    pub discord_refuses: Option<u16>,
    /// Messages posted to Discord so far.
    posted: u64,
}

/// The faked services, for as long as a test holds them. Pauses between requests take no time.
/// Every test of an app with Battle.net's credentials needs them: the app looks things up on its
/// own.
pub struct Services {
    /// Where archived auction dumps wait to be uploaded, and the bucket they're uploaded to.
    pub waiting: FakeDisk,
    pub bucket: FakeDisk,
    http: HttpFake,
    world: Arc<Mutex<World>>,
    _pauses: SleepFake,
}

/// An edit of a posted Discord message: its id, the JSON and the picture.
pub type Edit = (String, Value, Option<Vec<u8>>);

impl Services {
    pub fn fake() -> Self {
        let world = Arc::new(Mutex::new(World::default()));
        let service = |answer: fn(&mut World, &Request) -> FakeResponse| {
            let world = Arc::clone(&world);
            move |request: &Request| answer(&mut world.lock().unwrap(), request)
        };

        Self {
            waiting: storage::fake("archive").unwrap(),
            bucket: storage::fake("s3").unwrap(),
            http: client::fake()
                .with("https://oauth.battle.net/*", service(oauth))
                .with("https://*.api.blizzard.com/*", service(battle_net))
                .with("https://render.worldofwarcraft.com/*", service(render_host))
                .with("https://discord.com/*", service(discord))
                .prevent_stray_requests(),
            world,
            _pauses: task::fake_sleep(),
        }
    }

    /// What the services say. Let go of it before the app asks them.
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    /// The paths asked for so far below `path`, with their requests.
    fn asked(&self, path: &str) -> Vec<(Vec<String>, Request)> {
        self.http
            .sent()
            .into_iter()
            .filter_map(|request| {
                let rest = path_of(&request).strip_prefix(path)?;
                let segments = rest.split('/').map(str::to_owned).collect();

                Some((segments, request))
            })
            .collect()
    }

    pub fn character_lookups(&self) -> usize {
        self.asked("/profile/wow/character/").len()
    }

    /// Guild and roster lookups.
    pub fn guild_lookups(&self) -> usize {
        self.asked("/data/wow/guild/").len()
    }

    /// Item lookups, as `namespace/id`.
    pub fn item_lookups(&self) -> Vec<String> {
        self.asked("/data/wow/item/")
            .iter()
            .map(|(path, request)| format!("{}/{}", query(request, "namespace"), path[0]))
            .collect()
    }

    /// Item media lookups.
    pub fn media_lookups(&self) -> usize {
        self.asked("/data/wow/media/item/").len()
    }

    /// Auction dumps asked for, as `region/house[/commodities]`, with ` if-modified-since` for
    /// conditional requests.
    pub fn dump_requests(&self) -> Vec<String> {
        self.asked("/data/wow/ruleset/")
            .iter()
            .map(|(path, request)| {
                let region = query(request, "namespace").replace("dynamic-forever-", "");
                let since = request.header("if-modified-since");

                format!(
                    "{region}/{}{}",
                    path[2..].join("/"),
                    since.map_or("", |_| " if-modified-since")
                )
            })
            .collect()
    }

    /// Messages Discord took: the webhook path (with query), the JSON and the picture.
    fn posts(&self) -> Vec<(String, Value, Option<Vec<u8>>)> {
        self.asked("/api/webhooks/")
            .into_iter()
            .filter(|(path, _)| path.len() == 2 && path[0] != DELETED_WEBHOOK)
            .map(|(_, request)| {
                let (body, picture) = message(&request);
                let url = request.url().replace("https://discord.com", "");

                (url, body, picture)
            })
            .collect()
    }

    /// The text of every message posted to Discord so far, or for a card its title.
    pub fn discord_messages(&self) -> Vec<String> {
        self.posts()
            .iter()
            .map(|(_, body, _)| {
                body["content"]
                    .as_str()
                    .or_else(|| body["embeds"][0]["title"].as_str())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }

    /// The webhook path (with query) and the JSON of the `n`th message posted to Discord.
    pub fn discord_post(&self, n: usize) -> (String, Value) {
        let (path, body, _) = self.posts().swap_remove(n);

        (path, body)
    }

    /// The card of the `n`th message posted to Discord.
    pub fn discord_embed(&self, n: usize) -> Value {
        self.discord_post(n).1["embeds"][0].take()
    }

    /// The picture uploaded with the `n`th message posted to Discord.
    pub fn discord_picture(&self, n: usize) -> Option<Vec<u8>> {
        self.posts().swap_remove(n).2
    }

    /// Edits of posted Discord messages.
    pub fn discord_edits(&self) -> Vec<Edit> {
        self.asked("/api/webhooks/")
            .into_iter()
            .filter(|(path, _)| path.len() == 4)
            .map(|(mut path, request)| {
                let (body, picture) = message(&request);

                (path.remove(3), body, picture)
            })
            .collect()
    }
}

/// A Discord message's JSON and picture: sent as JSON, or as a form when there's a picture.
fn message(request: &Request) -> (Value, Option<Vec<u8>>) {
    let picture = request.files().iter().find(|f| f.name() == "files[0]");
    let data = request.data();
    let body = match data["payload_json"].as_str() {
        Some(json) => serde_json::from_str(json).unwrap(),
        None => data,
    };

    (body, picture.map(|f| f.contents().to_vec()))
}

fn path_of(request: &Request) -> &str {
    let (_, rest) = request.url().split_once("://").unwrap();
    let path = &rest[rest.find('/').unwrap_or(rest.len())..];

    path.split('?').next().unwrap()
}

/// A query parameter that needs no decoding.
fn query<'a>(request: &'a Request, name: &str) -> &'a str {
    let (_, query) = request.url().split_once('?').unwrap_or_default();

    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))
        .unwrap_or_default()
}

fn bearer(request: &Request) -> &str {
    request
        .header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
}

fn status(status: u16) -> FakeResponse {
    client::response().status(status)
}

/// JSON that's already text.
fn document(json: String) -> FakeResponse {
    client::response()
        .header("content-type", "application/json")
        .body(json)
}

fn not_found() -> FakeResponse {
    status(404).json(json!({"code": 404, "type": "BLZWEBAPI00000404", "detail": "Not Found"}))
}

/// Battle.net's login: the app's own token, a player's for the one good code and the app's
/// registered redirect, and who that player is.
fn oauth(_: &mut World, request: &Request) -> FakeResponse {
    if path_of(request) == "/userinfo" {
        return match bearer(request) {
            USER_TOKEN => client::response()
                .json(json!({"sub": "424242", "id": 424_242, "battletag": "Testhero#1234"})),
            _ => status(401),
        };
    }

    let form = request.data();
    // Laravel sends the client's credentials in the form when it swaps a login's code.
    let in_form = form["client_id"] == CLIENT_ID && form["client_secret"] == CLIENT_SECRET;
    // base64("test-id:test-secret")
    if !in_form && !request.has_header("authorization", "Basic dGVzdC1pZDp0ZXN0LXNlY3JldA==") {
        return status(401);
    }
    let token = if form["grant_type"] == "authorization_code" {
        let redirect = format!("{PUBLIC_URL}/auth/callback");
        if form["code"] != GOOD_CODE || form["redirect_uri"] != redirect {
            return status(400).json(json!({"error": "invalid_grant"}));
        }
        USER_TOKEN
    } else {
        TOKEN
    };

    client::response().json(json!({
        "access_token": token, "token_type": "bearer", "expires_in": 86399, "scope": "openid"
    }))
}

fn battle_net(world: &mut World, request: &Request) -> FakeResponse {
    if bearer(request) != TOKEN {
        return status(401);
    }

    let path: Vec<&str> = path_of(request).split('/').skip(1).collect();
    match path[..] {
        ["profile", "wow", "character", key, ref endpoint @ ..] => {
            character(world, request, key, endpoint)
        }
        ["data", "wow", "guild", slug, ref endpoint @ ..] => guild(request, slug, endpoint),
        ["data", "wow", "item", id] => item(world, request, id.parse().unwrap()),
        ["data", "wow", "media", "item", id] => item_media(request, id.parse().unwrap()),
        [
            "data",
            "wow",
            "ruleset",
            ruleset,
            "auctions",
            house,
            ref dump @ ..,
        ] => auctions(world, request, ruleset, house, dump),
        _ => not_found(),
    }
}

/// Every region answers, but the known character is in EU only.
fn character(world: &World, request: &Request, key: &str, path: &[&str]) -> FakeResponse {
    if world.armory_down {
        return status(503);
    }
    let in_eu = match query(request, "namespace") {
        "profile-forever-eu" => true,
        "profile-forever-us" | "profile-forever-tw" => false,
        _ => return status(403),
    };
    // No hunter pets unless the fixture character is made a hunter.
    let endpoint = Endpoint::ALL
        .into_iter()
        .find(|e| e.path() == path && (world.hunter || *e != Endpoint::HunterPets));
    let Some(endpoint) = endpoint.filter(|_| key == KNOWN && in_eu) else {
        return not_found();
    };

    let mut doc: Value = serde_json::from_str(&fixture(endpoint.as_str())).unwrap();
    match endpoint {
        Endpoint::Summary => {
            if let Some(level) = world.level {
                doc["level"] = level.into();
            }
            if world.hunter {
                doc["character_class"] = json!({"name": "Hunter", "id": 3});
            }
        }
        Endpoint::Equipment => {
            let items = doc["equipped_items"].as_array_mut().unwrap();
            items.extend(world.gear.iter().cloned());
        }
        Endpoint::Specializations => {
            let combat = &mut doc["specialization_groups"][1]["specializations"][1];
            let points = combat["spent_points"].as_u64().unwrap();
            combat["spent_points"] = (points + world.talents).into();
        }
        Endpoint::Professions => {
            for kind in ["primaries", "secondaries"] {
                for p in doc[kind].as_array_mut().unwrap() {
                    let name = p["profession"]["name"].as_str().unwrap().to_owned();
                    if let Some((skill, max)) = world.professions.get(&name) {
                        p["tiers"][0]["skill_points"] = (*skill).into();
                        p["tiers"][0]["max_skill_points"] = (*max).into();
                    }
                }
            }
        }
        _ => {}
    }

    client::response().json(doc)
}

/// The fixture guild and its 61 members, and the big one.
fn guild(request: &Request, slug: &str, endpoint: &[&str]) -> FakeResponse {
    let in_eu = query(request, "namespace") == "profile-forever-eu";

    match (slug, endpoint) {
        (GUILD, []) if in_eu => document(fixture("guild")),
        (GUILD, ["roster"]) if in_eu => document(fixture("guild-roster")),
        (BIG_GUILD, []) if in_eu => client::response().json(json!({
            "name": "Hall of Many",
            "faction": {"type": "HORDE"},
            "member_count": BIG_GUILD_MEMBERS,
        })),
        (BIG_GUILD, _) if in_eu => client::response().json(big_roster()),
        _ => not_found(),
    }
}

fn big_roster() -> Value {
    let members: Vec<Value> = (0..BIG_GUILD_MEMBERS)
        .map(|i| {
            let class = [1, 3, 4, 5, 8][usize::try_from(i % 5).unwrap()];
            json!({
                "rank": if i == 0 { 0 } else { 1 + i % 9 },
                "character": {
                    "name": format!("Many{i:03}"),
                    "surname": "Hallwood",
                    "level": if i % 5 == 0 { 60 } else { 10 + i % 50 },
                    "playable_class": {"id": class},
                    "playable_race": {"id": 2},
                    "faction": {"type": "HORDE"},
                },
            })
        })
        .collect();

    json!({ "members": members })
}

/// House 110 has the fixture auctions in every region and other houses are empty, except US
/// house 111, which is down.
fn auctions(
    world: &World,
    request: &Request,
    ruleset: &str,
    house: &str,
    dump: &[&str],
) -> FakeResponse {
    let Some(region) = query(request, "namespace").strip_prefix("dynamic-forever-") else {
        return status(403);
    };
    let commodities = match dump {
        [] => false,
        ["commodities"] => true,
        _ => return status(404),
    };
    if !["1", "2", "3", "15"].contains(&ruleset) {
        return status(404);
    }
    if (region, house) == ("us", "111") {
        return status(503);
    }

    let next = house == "110" && world.next_dumps;
    // EU house 113's commodities changed later than the rest.
    let modified = if (region, house, commodities) == ("eu", "113", true) || next {
        NEXT_MODIFIED
    } else {
        DUMPS_MODIFIED
    };
    if modified == DUMPS_MODIFIED && request.has_header("if-modified-since", DUMPS_MODIFIED) {
        return status(304);
    }
    let body = match (house, next) {
        ("110", true) => next_dump(commodities),
        ("110", false) => fixture(if commodities {
            "commodities"
        } else {
            "auctions"
        }),
        _ => r#"{"auctions":[]}"#.to_owned(),
    };

    document(body).header("last-modified", modified)
}

/// House 110's fixture dumps an hour on: 1001 (11208, 16s, long left) and 1002 (11208, short
/// left) are gone, so is 2004 (3 of 2592 at 60c, long left), 8 of 2001's 20 of 2589 (10c) were
/// bought, and 3000 is new.
fn next_dump(commodities: bool) -> String {
    let name = if commodities {
        "commodities"
    } else {
        "auctions"
    };
    let mut dump: Value = serde_json::from_str(&fixture(name)).unwrap();
    let auctions = dump["auctions"].as_array_mut().unwrap();
    auctions.retain(|a| ![1001, 1002, 2004].contains(&a["id"].as_u64().unwrap()));
    if commodities {
        for a in auctions.iter_mut().filter(|a| a["id"] == 2001) {
            a["quantity"] = 12.into();
        }
        auctions.push(json!(
            {"id": 3000, "item": {"id": 2589}, "quantity": 5, "unit_price": 11, "time_left": "VERY_LONG"}
        ));
    }

    dump.to_string()
}

/// Forever's item data has the fixture auctions' items but two: 2589 is only in Classic's (Forever
/// has a document for it, but one without a name), and 19019 in neither. 2318 is the real
/// document (see zesquad-core/fixtures).
fn item(world: &World, request: &Request, id: u32) -> FakeResponse {
    if world.items_limited {
        return status(429).header("retry-after", "1");
    }

    match (query(request, "namespace"), id) {
        ("static-forever-eu", 2318) => document(fixture("item")),
        ("static-forever-eu", 2589) => client::response().json(json!({"id": 2589})),
        ("static-forever-eu", 2592 | 4306 | 11208) | ("static-classic1x-eu", 2589) => {
            client::response().json(json!({
                "id": id,
                "name": format!("Made-up Item {id}"),
                "quality": {"type": "COMMON", "name": "Common"},
                "item_class": {"id": 7, "name": "Trade Goods"},
                "item_subclass": {"id": 5, "name": "Cloth"},
                // Like Forever's repriced items: the tooltip has the real price. 4306 can't be
                // sold; 11208 sells for 2g 3c, with no silver.
                "sell_price": match id { 2592 | 4306 => 0, 11208 => 20_003, _ => 3 },
                "preview_item": if id == 2592 {
                    json!({"sell_price": {"value": 42_088}})
                } else {
                    json!({})
                }
            }))
        }
        ("static-forever-eu" | "static-classic1x-eu", _) => status(404),
        _ => status(403),
    }
}

/// Forever's media has icons for the fixture auctions' items, 19019 included (like the real
/// one, it has media for items its item data lacks), but not 2589. 2318's is the real document.
fn item_media(request: &Request, id: u32) -> FakeResponse {
    if query(request, "namespace") != "static-forever-eu" {
        return status(403);
    }
    let icon = match id {
        2318 => return document(fixture("item-media")),
        2592 => 1001,
        4306 => 1002,
        11208 => 1003,
        19019 => 1004,
        _ => return status(404),
    };

    client::response().json(json!({
        "assets": [{"key": "icon", "value": format!("https://render.example/{icon}.jpg"), "file_data_id": icon}],
        "id": id
    }))
}

/// Blizzard's render host: the fixture render for the known character.
fn render_host(world: &mut World, request: &Request) -> FakeResponse {
    if world.renders_down || path_of(request) != "/forever-eu/character/1-main-raw.png" {
        return status(404);
    }
    let response = client::response()
        .header("content-type", "image/png")
        .body(render(world.render_changed));
    let Some(drawn) = world.render_drawn else {
        return response;
    };

    let drawn = UNIX_EPOCH + Duration::from_secs(drawn);
    let since = request
        .header("if-modified-since")
        .and_then(|since| httpdate::parse_http_date(since).ok());
    if since.is_some_and(|since| drawn <= since) {
        return status(304);
    }

    response.header("last-modified", &httpdate::fmt_http_date(drawn))
}

/// Discord's webhooks: they take messages and edits, except the deleted one.
fn discord(world: &mut World, request: &Request) -> FakeResponse {
    if let Some(refusal) = world.discord_refuses {
        return status(refusal);
    }
    let path: Vec<&str> = path_of(request).split('/').skip(1).collect();

    match (request.method().as_str(), &path[..]) {
        ("POST", ["api", "webhooks", DELETED_WEBHOOK, _]) => {
            status(404).json(json!({"message": "Unknown Webhook", "code": 10015}))
        }
        ("POST", ["api", "webhooks", _, _]) => {
            world.posted += 1;
            // Message ids are snowflakes; the nth message posted is 100000000000000000 + n.
            let id = 100_000_000_000_000_000 + world.posted;
            client::response().json(json!({ "id": id.to_string() }))
        }
        ("PATCH", ["api", "webhooks", _, _, "messages", id]) => {
            client::response().json(json!({ "id": id }))
        }
        _ => status(405),
    }
}

/// An item as the equipment endpoint lists it.
pub fn equipped(id: u64, name: &str, slot: &str, quality: &str) -> Value {
    json!({
        "item": { "id": id },
        "slot": { "type": slot.to_uppercase(), "name": slot },
        "quality": { "type": quality.to_uppercase(), "name": quality },
        "name": name,
        "level": { "value": 30 },
    })
}

/// A document from zesquad-core/fixtures.
pub fn fixture(name: &str) -> String {
    String::from_utf8(fixture_file(&format!("{name}.json"))).unwrap()
}

/// The known character's render as Blizzard serves it, or the `changed` one.
fn render(changed: bool) -> Vec<u8> {
    fixture_file(if changed {
        "render-2.png"
    } else {
        "render.png"
    })
}

/// A render as zesquad keeps and sends it.
pub fn cropped_render(changed: bool) -> Vec<u8> {
    zesquad_core::render::crop(&render(changed)).unwrap()
}

fn fixture_file(name: &str) -> Vec<u8> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/crates/zesquad-core/fixtures");

    std::fs::read(format!("{fixtures}/{name}")).unwrap()
}
