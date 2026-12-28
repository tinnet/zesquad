//! Black-box tests: the real app on a random port with a temporary database, talking to a fake
//! Battle.net in the same process, driven over HTTP the way a browser (or htmx) would.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use reqwest::redirect::Policy;
use tempfile::TempDir;
use zesquad::Settings;
use zesquad_core::Region;
use zesquad_core::armory::Endpoint;

const CLIENT_ID: &str = "test-id";
const CLIENT_SECRET: &str = "test-secret";
const TOKEN: &str = "test-token";
/// The made-up character the fake Armory knows (see zesquad-core/fixtures).
const KNOWN: &str = "aldric-thornwood";

// ---- fake Battle.net ----

/// An edit of a posted Discord message: its id, the JSON and the picture.
type Edit = (String, serde_json::Value, Option<Vec<u8>>);

#[derive(Clone, Default)]
struct Fake {
    lookups: Arc<AtomicUsize>,
    /// Character lookups wait while a test holds this for writing.
    gate: Arc<tokio::sync::RwLock<()>>,
    /// Character lookups answer 503.
    down: Arc<AtomicBool>,
    /// The known character and guild answer 404.
    gone: Arc<AtomicBool>,
    /// Character and guild lookups answer 429 with `Retry-After: 1`.
    limited: Arc<AtomicBool>,
    /// Auction dumps asked for, as `region/house[/commodities]`, with ` if-modified-since`
    /// for conditional requests.
    auction_requests: Arc<std::sync::Mutex<Vec<String>>>,
    /// The fake bucket: what was uploaded, by path (bucket and key).
    archived: Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>,
    /// Uploads answer 503.
    archive_down: Arc<AtomicBool>,
    /// The level the known character's summary says; 0 keeps the fixture's.
    level: Arc<AtomicU64>,
    /// Items the known character wears on top of the fixture's equipment.
    gear: Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    /// Talent points the known character spent in Combat on top of the fixture's.
    talents: Arc<AtomicU64>,
    /// Skill points and cap of the known character's professions, by name, instead of the
    /// fixture's.
    professions: Arc<std::sync::Mutex<std::collections::HashMap<String, (u64, u64)>>>,
    /// Messages posted to the fake Discord: the webhook path (with query) and the JSON body.
    discord: Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>,
    /// Posts to Discord wait while a test holds this for writing.
    discord_gate: Arc<tokio::sync::RwLock<()>>,
    /// Posts to Discord answer 404 with this error code; 0 takes them.
    discord_error: Arc<AtomicU64>,
    /// Posts to Discord refused.
    discord_refused: Arc<AtomicUsize>,
    /// The picture uploaded with each of those messages, if any.
    discord_pictures: Arc<std::sync::Mutex<Vec<Option<Vec<u8>>>>>,
    /// The known character is a hunter, with the fixture's pets.
    hunter: Arc<AtomicBool>,
    /// Character renders answer 404.
    renders_down: Arc<AtomicBool>,
    /// Character renders wait while a test holds this for writing.
    render_gate: Arc<tokio::sync::RwLock<()>>,
    /// The character render is another picture (`fixtures/render-2.png`).
    render_changed: Arc<AtomicBool>,
    /// When Blizzard drew the render (Unix seconds), sent as Last-Modified and compared with
    /// If-Modified-Since; 0 sends no Last-Modified.
    render_drawn: Arc<AtomicI64>,
    /// Edits of posted Discord messages: the message id, the JSON and the picture.
    discord_edits: Arc<std::sync::Mutex<Vec<Edit>>>,
    /// Guild and roster requests.
    guild_lookups: Arc<AtomicUsize>,
    /// Item lookups, as `namespace/id`.
    item_requests: Arc<std::sync::Mutex<Vec<String>>>,
    /// Item lookups answer 429 with `Retry-After: 1`.
    items_limited: Arc<AtomicBool>,
    /// Item media requests.
    media_requests: Arc<AtomicUsize>,
    /// Icons asked for by the server, for its link-preview cards.
    icon_requests: Arc<AtomicUsize>,
    /// Icons answer 503.
    icons_down: Arc<AtomicBool>,
    /// House 110 serves its next dumps (see [`next_dump`]).
    next_dumps: Arc<AtomicBool>,
    /// House 110's next dumps come out right after its items dump was asked for once more.
    dumps_due: Arc<AtomicBool>,
    /// House 110's items dump lists no auctions.
    empty_items: Arc<AtomicBool>,
}

/// Whether a request to the fake Battle.net carries the app's token.
fn authorised(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(&format!("Bearer {TOKEN}"))
}

/// A webhook id the fake Discord says is gone (404), like a deleted webhook.
const DELETED_WEBHOOK: &str = "404404404404404404";
/// Discord's error codes for a webhook, and for a channel or thread, that doesn't exist.
const UNKNOWN_WEBHOOK: u64 = 10015;
const UNKNOWN_CHANNEL: u64 = 10003;

/// Discord's webhook endpoint: takes JSON messages, or a picture and the JSON as multipart
/// form data, except on the deleted webhook.
async fn fake_discord(
    State(fake): State<Fake>,
    Path((id, token)): Path<(String, String)>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
    raw: axum::body::Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let (body, picture) = match content_type.split_once("boundary=") {
        Some((_, boundary)) => {
            let parts = multipart(&raw, boundary);
            let json = &parts
                .iter()
                .find(|(name, _)| name == "payload_json")
                .unwrap()
                .1;
            let file = parts.iter().find(|(name, _)| name == "files[0]");
            (
                serde_json::from_slice(json).unwrap(),
                file.map(|(_, bytes)| bytes.clone()),
            )
        }
        None => (serde_json::from_slice(&raw).unwrap(), None),
    };
    let _open = fake.discord_gate.read().await;
    let error = match fake.discord_error.load(Ordering::SeqCst) {
        0 if id == DELETED_WEBHOOK => UNKNOWN_WEBHOOK,
        error => error,
    };
    if error != 0 {
        fake.discord_refused.fetch_add(1, Ordering::SeqCst);
        let body = serde_json::json!({ "message": "Unknown", "code": error });
        return (StatusCode::NOT_FOUND, axum::Json(body)).into_response();
    }
    let path = format!("/api/webhooks/{id}/{token}?{}", query.unwrap_or_default());
    let mut posts = fake.discord.lock().unwrap();
    fake.discord_pictures.lock().unwrap().push(picture);
    posts.push((path, body));
    // Message ids are snowflakes; the nth message posted is 100000000000000000 + n.
    let id = 100_000_000_000_000_000 + posts.len();
    axum::Json(serde_json::json!({ "id": id.to_string() })).into_response()
}

/// Edits one of a webhook's messages.
async fn fake_discord_edit(
    State(fake): State<Fake>,
    Path((_, _, message)): Path<(String, String, String)>,
    headers: HeaderMap,
    raw: axum::body::Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let (body, picture) = match content_type.split_once("boundary=") {
        Some((_, boundary)) => {
            let parts = multipart(&raw, boundary);
            let json = &parts
                .iter()
                .find(|(name, _)| name == "payload_json")
                .unwrap()
                .1;
            let file = parts.iter().find(|(name, _)| name == "files[0]");
            (
                serde_json::from_slice(json).unwrap(),
                file.map(|(_, bytes)| bytes.clone()),
            )
        }
        None => (serde_json::from_slice(&raw).unwrap(), None),
    };
    fake.discord_edits
        .lock()
        .unwrap()
        .push((message.clone(), body, picture));
    axum::Json(serde_json::json!({ "id": message })).into_response()
}

/// The parts of a multipart form, by name: enough of RFC 7578 for what reqwest sends.
fn multipart(body: &[u8], boundary: &str) -> Vec<(String, Vec<u8>)> {
    let delimiter = format!("--{boundary}");
    let mut parts = Vec::new();
    let mut rest = body;
    while let Some(start) = find(rest, delimiter.as_bytes()) {
        rest = &rest[start + delimiter.len()..];
        let Some(end) = find(rest, delimiter.as_bytes()) else {
            break;
        };
        let part = &rest[..end];
        let head_end = find(part, b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&part[..head_end]);
        let name = head
            .split("name=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap()
            .to_owned();
        let content = &part[head_end + 4..part.len() - 2];
        parts.push((name, content.to_vec()));
    }
    parts
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Blizzard's render host again: some picture for every item icon.
async fn fake_icon(State(fake): State<Fake>) -> Response {
    fake.icon_requests.fetch_add(1, Ordering::SeqCst);
    if fake.icons_down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    include_bytes!("../../zesquad-core/fixtures/render.png").into_response()
}

/// Blizzard's render host: the fixture render for the known character.
async fn fake_render(
    State(fake): State<Fake>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
    let _open = fake.render_gate.read().await;
    if fake.renders_down.load(Ordering::SeqCst) || file != "1-main-raw.png" {
        return StatusCode::NOT_FOUND.into_response();
    }
    let drawn = fake.render_drawn.load(Ordering::SeqCst);
    let drawn_at = std::time::UNIX_EPOCH + Duration::from_secs(drawn.unsigned_abs());
    let since = headers
        .get(header::IF_MODIFIED_SINCE)
        .and_then(|v| httpdate::parse_http_date(v.to_str().ok()?).ok());
    if drawn > 0 && since.is_some_and(|since| drawn_at <= since) {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let file = if fake.render_changed.load(Ordering::SeqCst) {
        "render-2.png"
    } else {
        "render.png"
    };
    let render = std::fs::read(format!(
        "{}/../zesquad-core/fixtures/{file}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut response = ([(header::CONTENT_TYPE, "image/png")], render).into_response();
    if drawn > 0 {
        response.headers_mut().insert(
            header::LAST_MODIFIED,
            httpdate::fmt_http_date(drawn_at).parse().unwrap(),
        );
    }
    response
}

impl Fake {
    /// The text of every message posted to Discord so far, or for a card its title.
    fn discord_messages(&self) -> Vec<String> {
        self.discord
            .lock()
            .unwrap()
            .iter()
            .map(|(_, body)| {
                body["content"]
                    .as_str()
                    .or_else(|| body["embeds"][0]["title"].as_str())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }

    /// The picture uploaded with the `n`th message posted to Discord.
    fn discord_picture(&self, n: usize) -> Option<Vec<u8>> {
        self.discord_pictures.lock().unwrap()[n].clone()
    }

    /// The card of the `n`th message posted to Discord.
    fn discord_embed(&self, n: usize) -> serde_json::Value {
        self.discord.lock().unwrap()[n].1["embeds"][0].clone()
    }
}

/// The fixture render, cropped as zesquad sends it.
fn cropped_render() -> Vec<u8> {
    let render = std::fs::read(format!(
        "{}/../zesquad-core/fixtures/render.png",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    zesquad_core::render::crop(&render).unwrap()
}

/// An item as the equipment endpoint lists it.
fn equipped(id: u64, name: &str, slot: &str, quality: &str) -> serde_json::Value {
    serde_json::json!({
        "item": { "id": id },
        "slot": { "type": slot.to_uppercase(), "name": slot },
        "quality": { "type": quality.to_uppercase(), "name": quality },
        "name": name,
        "level": { "value": 30 },
    })
}

const ARCHIVE_KEY_ID: &str = "test-archive-key";

/// A bucket that takes presigned PUTs: the signature itself is rusty-s3's; here, that the
/// request carries one for our key and region, and no secret.
async fn fake_archive(
    State(fake): State<Fake>,
    Path(path): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
    body: axum::body::Bytes,
) -> Response {
    let param = |name: &str| q.get(name).map_or("", String::as_str);
    let signed = param("X-Amz-Algorithm") == "AWS4-HMAC-SHA256"
        && param("X-Amz-Credential").starts_with(&format!("{ARCHIVE_KEY_ID}/"))
        && param("X-Amz-Credential").ends_with("/auto/s3/aws4_request")
        && param("X-Amz-Signature").len() == 64
        && !q.values().any(|v| v.contains("test-archive-secret"));
    if !signed {
        return StatusCode::FORBIDDEN.into_response();
    }
    if fake.archive_down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    fake.archived.lock().unwrap().insert(path, body.to_vec());
    StatusCode::OK.into_response()
}

/// Archives into `dir`, uploading to the fake's bucket under a prefix.
fn archive_config(fake_url: &str, dir: &std::path::Path) -> zesquad::archive::Config {
    zesquad::archive::Config {
        dir: dir.to_owned(),
        bucket: Some(zesquad::archive::BucketConfig {
            url: format!("{fake_url}/bucket/zesquad/").parse().unwrap(),
            region: "auto".into(),
            access_key_id: ARCHIVE_KEY_ID.into(),
            secret_access_key: "test-archive-secret".into(),
        }),
    }
}

/// A dump as archived: zstd-compressed JSON.
fn unzstd(bytes: &[u8]) -> String {
    String::from_utf8(zstd::decode_all(bytes).unwrap()).unwrap()
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/../zesquad-core/fixtures/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// When the fake's auction dumps last changed.
const DUMPS_MODIFIED: &str = "Fri, 20 Nov 2026 20:23:48 GMT";
/// When house 110's next dumps were made, an hour later.
const NEXT_MODIFIED: &str = "Fri, 20 Nov 2026 21:23:48 GMT";

/// House 110's fixture dumps an hour on: 1001 (11208, 16s, long left) and 1002 (11208, short
/// left) are gone, so is 2004 (3 of 2592 at 60c, long left), 8 of 2001's 20 of 2589 (10c) were
/// bought, and 3000 is new.
fn next_dump(commodities: bool) -> String {
    let name = if commodities {
        "commodities"
    } else {
        "auctions"
    };
    let mut dump: serde_json::Value = serde_json::from_str(&fixture(name)).unwrap();
    let auctions = dump["auctions"].as_array_mut().unwrap();
    auctions.retain(|a| ![1001, 1002, 2004].contains(&a["id"].as_u64().unwrap()));
    if commodities {
        for a in auctions.iter_mut().filter(|a| a["id"] == 2001) {
            a["quantity"] = 12.into();
        }
        auctions.push(serde_json::json!(
            {"id": 3000, "item": {"id": 2589}, "quantity": 5, "unit_price": 11, "time_left": "VERY_LONG"}
        ));
    }
    dump.to_string()
}

/// A player's token from the fake login, and the code it's swapped for.
const USER_TOKEN: &str = "test-user-token";
const GOOD_CODE: &str = "good-code";
/// Another player, a friend, logs in with this code.
const FRIEND_CODE: &str = "friend-code";
const FRIEND_TOKEN: &str = "test-friend-token";
/// And a third, a stranger.
const STRANGER_CODE: &str = "stranger-code";
const STRANGER_TOKEN: &str = "test-stranger-token";
/// Where the test app says it lives; Battle.net must be told the same redirect.
const PUBLIC_URL: &str = "https://zesquad.test";

/// The fake's token endpoint: the app's own token, or (with `grant_type=authorization_code`)
/// a player's, for the one good code and the app's registered redirect.
async fn fake_token(
    headers: HeaderMap,
    axum::Form(form): axum::Form<std::collections::HashMap<String, String>>,
) -> Response {
    // base64("test-id:test-secret")
    let expected = "Basic dGVzdC1pZDp0ZXN0LXNlY3JldA==";
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        != Some(expected)
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if form.get("grant_type").map(String::as_str) == Some("authorization_code") {
        let redirect = format!("{PUBLIC_URL}/auth/callback");
        let token = match form.get("code").map(String::as_str) {
            Some(GOOD_CODE) => USER_TOKEN,
            Some(FRIEND_CODE) => FRIEND_TOKEN,
            Some(STRANGER_CODE) => STRANGER_TOKEN,
            _ => return (StatusCode::BAD_REQUEST, r#"{"error":"invalid_grant"}"#).into_response(),
        };
        if form.get("redirect_uri") != Some(&redirect) {
            return (StatusCode::BAD_REQUEST, r#"{"error":"invalid_grant"}"#).into_response();
        }
        return axum::Json(serde_json::json!({
            "access_token": token, "token_type": "bearer", "expires_in": 86399,
            "scope": "openid"
        }))
        .into_response();
    }
    axum::Json(serde_json::json!({
        "access_token": TOKEN, "token_type": "bearer", "expires_in": 86399
    }))
    .into_response()
}

/// Who a player token belongs to: made-up accounts.
async fn fake_userinfo(headers: HeaderMap) -> Response {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let (id, battletag) = match bearer {
        Some(USER_TOKEN) => (424_242, "Testhero#1234"),
        Some(FRIEND_TOKEN) => (515_151, "Friendly#5678"),
        Some(STRANGER_TOKEN) => (616_161, "Stranger#9012"),
        _ => return StatusCode::UNAUTHORIZED.into_response(),
    };
    axum::Json(serde_json::json!({
        "sub": id.to_string(), "id": id, "battletag": battletag
    }))
    .into_response()
}

fn fake_character(
    fake: &Fake,
    headers: &HeaderMap,
    q: &std::collections::HashMap<String, String>,
    segments: &[&str],
) -> Response {
    fake.lookups.fetch_add(1, Ordering::SeqCst);
    if !authorised(headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if fake.down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if fake.limited.load(Ordering::SeqCst) {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "1")]).into_response();
    }
    // The fake answers for every region; the known character is in EU only.
    let namespace = q.get("namespace").map_or("", String::as_str);
    let in_eu = match namespace {
        "profile-forever-eu" => true,
        "profile-forever-us" | "profile-forever-tw" => false,
        _ => return StatusCode::FORBIDDEN.into_response(),
    };
    let not_found = (
        StatusCode::NOT_FOUND,
        r#"{"code":404,"type":"BLZWEBAPI00000404","detail":"Not Found"}"#,
    )
        .into_response();
    let Some((&key, path)) = segments.split_first() else {
        return not_found;
    };
    // No hunter pets unless the fixture character is made a hunter.
    let hunter = fake.hunter.load(Ordering::SeqCst);
    let Some(endpoint) = Endpoint::ALL
        .into_iter()
        .find(|e| e.path() == path && (hunter || *e != Endpoint::HunterPets))
    else {
        return not_found;
    };
    if key != KNOWN || !in_eu || fake.gone.load(Ordering::SeqCst) {
        return not_found;
    }
    let path = format!(
        "{}/../zesquad-core/fixtures/{}.json",
        env!("CARGO_MANIFEST_DIR"),
        endpoint.as_str()
    );
    let mut body = std::fs::read_to_string(path).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&body).unwrap();
    match endpoint {
        Endpoint::Summary => {
            let level = fake.level.load(Ordering::SeqCst);
            if level > 0 {
                doc["level"] = level.into();
            }
            if hunter {
                doc["character_class"] = serde_json::json!({"name": "Hunter", "id": 3});
            }
        }
        Endpoint::Equipment => {
            let items = doc["equipped_items"].as_array_mut().unwrap();
            items.extend(fake.gear.lock().unwrap().iter().cloned());
        }
        Endpoint::Specializations => {
            let combat = &mut doc["specialization_groups"][1]["specializations"][1];
            let points = combat["spent_points"].as_u64().unwrap();
            combat["spent_points"] = (points + fake.talents.load(Ordering::SeqCst)).into();
        }
        Endpoint::Professions => {
            let skills = fake.professions.lock().unwrap();
            for kind in ["primaries", "secondaries"] {
                for p in doc[kind].as_array_mut().unwrap() {
                    let name = p["profession"]["name"].as_str().unwrap().to_owned();
                    if let Some((skill, max)) = skills.get(&name) {
                        p["tiers"][0]["skill_points"] = (*skill).into();
                        p["tiers"][0]["max_skill_points"] = (*max).into();
                    }
                }
            }
        }
        _ => {}
    }
    body = doc.to_string();
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// House 110 has the fixture auctions in every region and other houses are empty, except US
/// house 111, which is down.
async fn fake_auctions(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Path((ruleset, rest)): Path<(u32, String)>,
) -> Response {
    if !authorised(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let region = match q.get("namespace").map(String::as_str) {
        Some("dynamic-forever-eu") => "eu",
        Some("dynamic-forever-us") => "us",
        Some("dynamic-forever-tw") => "tw",
        _ => return StatusCode::FORBIDDEN.into_response(),
    };
    if !(1..=3).contains(&ruleset) && ruleset != 15 {
        return StatusCode::NOT_FOUND.into_response();
    }
    let since = headers
        .get(header::IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok());
    fake.auction_requests.lock().unwrap().push(match since {
        Some(_) => format!("{region}/{rest} if-modified-since"),
        None => format!("{region}/{rest}"),
    });
    let (house, commodities) = match rest.split_once('/') {
        Some((house, "commodities")) => (house, true),
        None => (rest.as_str(), false),
        Some(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    if (region, house) == ("us", "111") {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let next = house == "110" && fake.next_dumps.load(Ordering::SeqCst);
    if house == "110" && !commodities && fake.dumps_due.swap(false, Ordering::SeqCst) {
        fake.next_dumps.store(true, Ordering::SeqCst);
    }
    // EU house 113's commodities changed later than the rest.
    let modified = if (region, house, commodities) == ("eu", "113", true) || next {
        NEXT_MODIFIED
    } else {
        DUMPS_MODIFIED
    };
    if since == Some(DUMPS_MODIFIED) && modified == DUMPS_MODIFIED {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let body = if house == "110" && !commodities && fake.empty_items.load(Ordering::SeqCst) {
        r#"{"auctions":[]}"#.to_owned()
    } else if next {
        next_dump(commodities)
    } else if house == "110" {
        let name = if commodities {
            "commodities"
        } else {
            "auctions"
        };
        std::fs::read_to_string(format!(
            "{}/../zesquad-core/fixtures/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    } else {
        r#"{"auctions":[]}"#.to_owned()
    };
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::LAST_MODIFIED, modified),
        ],
        body,
    )
        .into_response()
}

/// Forever's item data has the fixture auctions' items but two: 2589 is only in Classic's (Forever
/// has a document for it, but one without a name), and 19019 in neither. 2318 is the real
/// document (see zesquad-core/fixtures).
async fn fake_item(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Path(id): Path<u32>,
) -> Response {
    if !authorised(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let namespace = q.get("namespace").cloned().unwrap_or_default();
    fake.item_requests
        .lock()
        .unwrap()
        .push(format!("{namespace}/{id}"));
    if fake.items_limited.load(Ordering::SeqCst) {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "1")]).into_response();
    }
    let body = match (namespace.as_str(), id) {
        ("static-forever-eu", 2318) => fixture("item"),
        ("static-forever-eu", 2589) => serde_json::json!({"id": 2589}).to_string(),
        ("static-forever-eu", 2592 | 4306 | 11208) | ("static-classic1x-eu", 2589) => {
            serde_json::json!({
                "id": id,
                "name": format!("Made-up Item {id}"),
                "quality": {"type": "COMMON", "name": "Common"},
                "item_class": {"id": 7, "name": "Trade Goods"},
                "item_subclass": {"id": 5, "name": "Cloth"},
                // Like Forever's repriced items: the tooltip has the real price. 4306 can't be
                // sold; 11208 sells for 2g 3c, with no silver.
                "sell_price": match id { 2592 | 4306 => 0, 11208 => 20_003, _ => 3 },
                "preview_item": if id == 2592 {
                    serde_json::json!({"sell_price": {"value": 42_088}})
                } else {
                    serde_json::json!({})
                }
            })
            .to_string()
        }
        ("static-forever-eu" | "static-classic1x-eu", _) => {
            return StatusCode::NOT_FOUND.into_response();
        }
        _ => return StatusCode::FORBIDDEN.into_response(),
    };
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// Forever's media has icons for the fixture auctions' items, 19019 included (like the real
/// one, it has media for items its item data lacks), but not 2589. 2318's is the real document.
async fn fake_item_media(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Path(id): Path<u32>,
) -> Response {
    if !authorised(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    fake.media_requests.fetch_add(1, Ordering::SeqCst);
    if q.get("namespace").map(String::as_str) != Some("static-forever-eu") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let icon = match id {
        2318 => {
            return (
                [(header::CONTENT_TYPE, "application/json")],
                fixture("item-media"),
            )
                .into_response();
        }
        2592 => 1001,
        4306 => 1002,
        11208 => 1003,
        19019 => 1004,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let body = serde_json::json!({
        "assets": [{"key": "icon", "value": format!("https://render.example/{icon}.jpg"), "file_data_id": icon}],
        "id": id
    });
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn start_fake() -> (String, Fake) {
    let fake = Fake::default();
    let app = Router::new()
        .route("/token", post(fake_token))
        .route("/userinfo", get(fake_userinfo))
        .route("/profile/wow/character/{*rest}", get(fake_character_path))
        .route("/data/wow/guild/{*rest}", get(fake_guild))
        .route(
            "/data/wow/ruleset/{ruleset}/auctions/{*rest}",
            get(fake_auctions),
        )
        .route("/data/wow/item/{id}", get(fake_item))
        .route("/data/wow/media/item/{id}", get(fake_item_media))
        .route("/bucket/{*path}", put(fake_archive))
        .route("/api/webhooks/{id}/{token}", post(fake_discord))
        .route(
            "/api/webhooks/{id}/{token}/messages/{message}",
            patch(fake_discord_edit),
        )
        .route("/forever-eu/character/{file}", get(fake_render))
        .route("/forever-eu/icons/56/{file}", get(fake_icon))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}"), fake)
}

/// Splits the wildcard into segments for `fake_character`.
async fn fake_character_path(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Path(rest): Path<String>,
) -> Response {
    let _open = fake.gate.read().await;
    let segments: Vec<&str> = rest.split('/').collect();
    fake_character(&fake, &headers, &q, &segments)
}

/// The made-up guild the fake Armory knows, in EU only (see zesquad-core/fixtures).
const GUILD: &str = "order-of-the-lantern";

/// A made-up big guild the fake Armory makes up in EU: [`BIG_GUILD_MEMBERS`] members, every
/// fifth at 60, ranks 0 to 9.
const BIG_GUILD: &str = "hall-of-many";
const BIG_GUILD_MEMBERS: u64 = 250;

fn big_guild(roster: bool) -> String {
    if !roster {
        return serde_json::json!({
            "name": "Hall of Many",
            "faction": {"type": "HORDE"},
            "member_count": BIG_GUILD_MEMBERS,
        })
        .to_string();
    }
    let members: Vec<serde_json::Value> = (0..BIG_GUILD_MEMBERS)
        .map(|i| {
            let class = [1, 3, 4, 5, 8][usize::try_from(i % 5).unwrap()];
            serde_json::json!({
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
    serde_json::json!({ "members": members }).to_string()
}

/// `/data/wow/guild/{slug}[/roster]`: the fixture guild and its 61 members, and the big one.
async fn fake_guild(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Path(rest): Path<String>,
) -> Response {
    fake.guild_lookups.fetch_add(1, Ordering::SeqCst);
    if !authorised(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if fake.limited.load(Ordering::SeqCst) {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "1")]).into_response();
    }
    let in_eu = q.get("namespace").map(String::as_str) == Some("profile-forever-eu");
    let fixture_name = match rest.split_once('/') {
        None if rest == GUILD => "guild",
        Some((GUILD, "roster")) => "guild-roster",
        _ => "",
    };
    if in_eu && rest.split('/').next() == Some(BIG_GUILD) {
        return (
            [(header::CONTENT_TYPE, "application/json")],
            big_guild(rest.ends_with("/roster")),
        )
            .into_response();
    }
    if fixture_name.is_empty() || !in_eu || fake.gone.load(Ordering::SeqCst) {
        return (
            StatusCode::NOT_FOUND,
            r#"{"code":404,"type":"BLZWEBAPI00000404","detail":"Not Found"}"#,
        )
            .into_response();
    }
    (
        [(header::CONTENT_TYPE, "application/json")],
        fixture(fixture_name),
    )
        .into_response()
}

// ---- the app ----

struct App {
    base: String,
    http: reqwest::Client,
    fake: Fake,
    /// Where the fake Battle.net listens.
    fake_url: String,
    dir: TempDir,
}

async fn app(with_armory: bool) -> App {
    app_with(with_armory, None).await
}

async fn app_with(with_armory: bool, password: Option<&str>) -> App {
    app_with_auctions(with_armory, password, false).await
}

async fn app_with_auctions(with_armory: bool, password: Option<&str>, auctions: bool) -> App {
    app_full(with_armory, password, auctions, false).await
}

/// With logging in through the fake Battle.net.
async fn app_with_login(password: Option<&str>) -> App {
    app_full(true, password, false, true).await
}

async fn app_full(with_armory: bool, password: Option<&str>, auctions: bool, login: bool) -> App {
    app_tweaked(with_armory, password, auctions, login, |_| {}).await
}

/// `app_full`, with the settings changed by `tweak` before starting.
async fn app_tweaked(
    with_armory: bool,
    password: Option<&str>,
    auctions: bool,
    login: bool,
    tweak: impl FnOnce(&mut Settings),
) -> App {
    let never = std::future::pending();
    app_until(never, with_armory, password, auctions, login, tweak)
        .await
        .0
}

/// `app_tweaked`, stopping when `shutdown` completes; also gives back the running server.
async fn app_until(
    shutdown: impl Future<Output = ()> + Send + 'static,
    with_armory: bool,
    password: Option<&str>,
    auctions: bool,
    login: bool,
    tweak: impl FnOnce(&mut Settings),
) -> (App, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let dir = tempfile::tempdir().unwrap();
    let (fake_url, fake) = start_fake().await;
    let armory = with_armory.then(|| {
        zesquad::armory::Config::new(
            CLIENT_ID.into(),
            CLIENT_SECRET.into(),
            Some(&fake_url),
            &format!("{fake_url}/token"),
        )
        .unwrap()
    });
    let mut settings = Settings {
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        database: dir.path().join("zesquad.db"),
        refresh: Duration::from_secs(3600),
        default_region: Region::Eu,
        armory,
        password: password.map(str::to_owned),
        auctions,
        login: login.then(|| zesquad::login::Config {
            client_id: CLIENT_ID.into(),
            client_secret: CLIENT_SECRET.into(),
            oauth_url: reqwest::Url::parse(&format!("{fake_url}/")).unwrap(),
            token_url: reqwest::Url::parse(&format!("{fake_url}/token")).unwrap(),
            public_url: reqwest::Url::parse(PUBLIC_URL).unwrap(),
        }),
        archive: auctions.then(|| archive_config(&fake_url, &dir.path().join("archive"))),
        discord: zesquad::discord::Config {
            api_url: reqwest::Url::parse(&fake_url).unwrap(),
            public_url: Some(reqwest::Url::parse(PUBLIC_URL).unwrap()),
            render_url: reqwest::Url::parse(&fake_url).unwrap(),
        },
        limits: zesquad::limits::Limits::default(),
        trust_proxy: zesquad::limits::TrustProxy::None,
        card_icons: false,
    };
    tweak(&mut settings);
    let running = zesquad::start(settings, shutdown).await.unwrap();
    let app = App {
        base: format!("http://{}", running.addr),
        http: reqwest::Client::builder()
            .redirect(Policy::none())
            .build()
            .unwrap(),
        fake,
        fake_url,
        dir,
    };
    (app, running.server)
}

impl App {
    async fn get(&self, path: &str) -> (StatusCode, String) {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        (r.status(), r.text().await.unwrap())
    }

    async fn post(&self, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .form(form)
            .send()
            .await
            .unwrap()
    }

    /// Posts like htmx does and returns the swapped-in roster.
    async fn htmx(&self, path: &str, form: &[(&str, &str)]) -> (StatusCode, String) {
        let r = self
            .http
            .post(format!("{}{path}", self.base))
            .header("HX-Request", "true")
            .form(form)
            .send()
            .await
            .unwrap();
        (r.status(), r.text().await.unwrap())
    }

    /// Creates a squad and returns its path, `/s/<id>`.
    async fn squad(&self, name: &str) -> String {
        let r = self.post("/squads", &[("name", name)]).await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
        r.headers()[header::LOCATION].to_str().unwrap().to_owned()
    }

    async fn add(&self, squad: &str, character: &str, tags: &str) -> reqwest::Response {
        self.post(
            &format!("{squad}/characters"),
            &[("character", character), ("tags", tags)],
        )
        .await
    }

    /// Polls the squad page until it contains `text` (the Armory sync runs in the background).
    async fn wait_for(&self, path: &str, text: &str) -> String {
        for _ in 0..100 {
            let (_, body) = self.get(path).await;
            if body.contains(text) {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{path} never showed {text:?}");
    }
}

/// The id of the n-th member on a page, from its `id="member-<id>"`.
/// The link to the `n`th character's page on a roster page.
fn character_page(page: &str, n: usize) -> String {
    page.split("<h2 class=\"name\"><a href=\"")
        .nth(n + 1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned()
}

fn member_id(page: &str, n: usize) -> String {
    page.split("id=\"member-")
        .nth(n + 1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned()
}

// ---- tests ----

#[tokio::test]
async fn health_version_and_static_files() {
    let app = app(false).await;
    assert_eq!(app.get("/healthz").await, (StatusCode::OK, "ok".into()));
    let (status, body) = app.get("/version").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"version\""), "{body}");

    let (_, page) = app.get("/").await;
    let css = page
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.ends_with("style.css")))
        .unwrap();
    let r = app
        .http
        .get(format!("{}{css}", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "text/css");
    // Every script the page asks for is there, among them the ones that say a change failed,
    // send a form once and fill the search box on the way back.
    let scripts: Vec<&str> = page
        .split("<script src=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .collect();
    for name in ["/slow-down.js", "/send-once.js", "/search-back.js"] {
        assert!(scripts.iter().any(|s| s.ends_with(name)), "{scripts:?}");
    }
    for script in scripts {
        assert_eq!(app.get(script).await.0, StatusCode::OK, "{script}");
    }
    assert_eq!(app.get("/static/x/nope.js").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unreadable_database_is_not_healthy() {
    use std::io::Write as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zesquad.db");
    // Closed, so that everything is in the file itself.
    let db = zesquad::db::open(&path, Region::Eu).await.unwrap();
    db.close().await;
    let there = |s: &mut Settings| s.database.clone_from(&path);
    let app = app_tweaked(false, None, false, false, there).await;
    for _ in 0..3 {
        assert_eq!(app.get("/healthz").await.0, StatusCode::OK);
    }
    let size = std::fs::metadata(&path).unwrap().len();
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all(&vec![0; usize::try_from(size).unwrap()])
        .unwrap();
    let broken = StatusCode::SERVICE_UNAVAILABLE;
    assert_eq!(app.get("/healthz").await.0, broken);
}

/// How many squads a copy of the database file alone holds.
async fn squads_in_a_copy(app: &App) -> i64 {
    let copy = app.dir.path().join("copy.db");
    std::fs::copy(app.dir.path().join("zesquad.db"), &copy).unwrap();
    let db = zesquad::db::open(&copy, Region::Eu).await.unwrap();
    sqlx::query_scalar("SELECT COUNT(*) FROM squads")
        .fetch_one(&db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_stopped_servers_database_file_holds_everything() {
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone().notified_owned();
    let (app, server) = app_until(stopped, true, None, false, false, |_| {}).await;
    // Battle.net is taking its time: the sync is in the middle of a character.
    let _held = app.fake.gate.write().await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    stop.notify_one();
    server.await.unwrap().unwrap();
    assert_eq!(squads_in_a_copy(&app).await, 1);
}

#[tokio::test]
async fn a_stopped_servers_file_holds_everything_even_with_a_connection_left_open() {
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone().notified_owned();
    let (app, server) = app_until(stopped, false, None, false, false, |_| {}).await;
    app.squad("Raiders").await;
    // Has read the database and keeps it open, so the server's last connection isn't the last.
    let path = app.dir.path().join("zesquad.db");
    let other = zesquad::db::open(&path, Region::Eu).await.unwrap();
    stop.notify_one();
    server.await.unwrap().unwrap();
    assert_eq!(squads_in_a_copy(&app).await, 1);
    other.close().await;
}

#[tokio::test]
async fn a_request_that_never_ends_does_not_hold_up_a_stop() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone().notified_owned();
    let (app, server) = app_until(stopped, false, None, false, false, |_| {}).await;
    app.squad("Raiders").await;
    // Announces a form and never sends it; the 100 says the server is waiting for it.
    let mut slow = tokio::net::TcpStream::connect(app.base.trim_start_matches("http://"))
        .await
        .unwrap();
    slow.write_all(
        b"POST /squads HTTP/1.1\r\nHost: zesquad.test\r\nExpect: 100-continue\r\n\
          Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 10\r\n\r\n",
    )
    .await
    .unwrap();
    let mut answer = [0; 12];
    slow.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"HTTP/1.1 100");
    stop.notify_one();
    // Docker would kill it after ten seconds.
    tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .expect("still not stopped")
        .unwrap()
        .unwrap();
    assert_eq!(squads_in_a_copy(&app).await, 1);
}

#[tokio::test]
async fn a_backup_can_be_made_while_the_server_writes_and_be_started_from() {
    let rules = |s: &mut Settings| s.limits.new_squad.max = u32::MAX;
    let app = app_tweaked(false, None, false, false, rules).await;
    app.squad("Raiders").await;
    let backup = app.dir.path().join("backup.db");
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_zesquad"));
    command.arg("backup").arg(&backup);
    command.env("ZESQUAD_DATABASE", app.dir.path().join("zesquad.db"));
    let mut running = tokio::task::spawn_blocking(move || command.output().unwrap());
    let mut squads = 1;
    let out = loop {
        tokio::select! {
            out = &mut running => break out.unwrap(),
            _ = app.squad("Raiders") => squads += 1,
        }
    };
    assert!(out.status.success(), "{out:?}");
    app.squad("Too late").await;

    let from_backup = |s: &mut Settings| s.database.clone_from(&backup);
    let restored = app_tweaked(false, None, false, false, from_backup).await;
    let db = zesquad::db::open(&backup, Region::Eu).await.unwrap();
    let check: String = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(check, "ok");
    let found: Vec<(String, String)> = sqlx::query_as("SELECT id, name FROM squads")
        .fetch_all(&db)
        .await
        .unwrap();
    assert!((1..=squads + 1).contains(&found.len()), "{}", found.len());
    assert!(found.iter().all(|(_, name)| name == "Raiders"));
    let (status, page) = restored.get(&format!("/s/{}", found[0].0)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(">Raiders</h1>"), "{page}");
}

#[tokio::test]
async fn creating_a_squad_leads_to_its_page() {
    let app = app(false).await;
    let squad = app.squad("  Thursday   raiders ").await;
    let id = squad.strip_prefix("/s/").unwrap();
    assert_eq!(id.len(), 26, "{id}");
    assert!(
        id.bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() && !b"ilou".contains(&c)),
        "{id}"
    );
    let (status, page) = app.get(&squad).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(">Thursday raiders</h1>"), "{page}");
    assert!(page.contains("No characters yet"));
}

#[tokio::test]
async fn squads_with_an_old_uuid_link_still_open() {
    let app = app(false).await;
    let old = "3f2b9c1e-8a4d-4e7f-9b21-6c0d5a7e8f13";
    let db = zesquad::db::open(&app.dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at) VALUES (?, 'Old raiders', 'eu', 0)",
    )
    .bind(old)
    .execute(&db)
    .await
    .unwrap();
    let (status, page) = app.get(&format!("/s/{old}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(">Old raiders</h1>"), "{page}");
}

#[tokio::test]
async fn a_squad_needs_a_name() {
    let app = app(false).await;
    let r = app.post("/squads", &[("name", "   ")]).await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.text().await.unwrap().contains("give the squad a name"));
}

#[tokio::test]
async fn names_and_tags_are_text_people_can_see() {
    let app = app(false).await;
    // Zero-width spaces, a lone emoji joiner and a blank letter: nothing to see or click.
    for unseen in [
        "\u{200B}",
        "\u{2060}\u{FEFF}",
        "\u{200D}",
        "\u{3164}\u{3164}",
    ] {
        let r = app.post("/squads", &[("name", unseen)]).await;
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "{unseen:?}");
        assert!(r.text().await.unwrap().contains("give the squad a name"));
    }

    // A character that turns the text after it around is left out.
    let squad = app.squad("Night\u{202E} raiders").await;
    let (_, page) = app.get(&squad).await;
    assert!(page.contains(">Night raiders</h1>"), "{page}");

    // The same tag with something invisible in it is the same tag; emoji stay whole.
    app.add(
        &squad,
        "Aldric-Thornwood",
        "raid, ra\u{200B}id, \u{200B}, 👩‍👩‍👧 family, ❤️",
    )
    .await;
    let (_, page) = app.get(&squad).await;
    assert_eq!(shown_tags(&page), 3, "{page}");
    for tag in ["raid", "👩‍👩‍👧 family", "❤️"] {
        assert!(chip(&page, tag).is_some(), "{tag}: {page}");
    }
}

#[tokio::test]
async fn unknown_squads_and_pages_are_404() {
    let app = app(false).await;
    let (status, body) = app.get("/s/00000000-0000-0000-0000-000000000000").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("Not found"));
    assert_eq!(app.get("/nope").await.0, StatusCode::NOT_FOUND);
    let r = app
        .add(
            "/s/00000000-0000-0000-0000-000000000000",
            "Aldric-Thornwood",
            "",
        )
        .await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
}

/// The `zesquad_recent` cookie a response sets, as `name=value`.
fn recent_cookie(r: &reqwest::Response) -> String {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("zesquad_recent="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

impl App {
    /// GETs `path` with `cookie`, returning the response.
    async fn get_with(&self, path: &str, cookie: &str) -> reqwest::Response {
        self.http
            .get(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn the_squads_page_lists_squads_you_opened() {
    let app = app(false).await;
    let (_, page) = app.get("/squads").await;
    assert!(!page.contains("Your squads"), "{page}");

    let raiders = app.squad("Raiders").await;
    let alts = app.squad("Alt army").await;
    app.add(&raiders, "Aldric-Thornwood", "").await;

    // Each squad page remembers itself, newest first.
    let r = app.get_with(&raiders, "").await;
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap().to_owned();
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && !set.contains("Secure"),
        "{set}"
    );
    let cookie = recent_cookie(&r);
    let cookie = recent_cookie(&app.get_with(&alts, &cookie).await);
    let page = app.get_with("/squads", &cookie).await.text().await.unwrap();
    let (first, second) = (
        page.find("Alt army").unwrap(),
        page.find("Raiders").unwrap(),
    );
    assert!(first < second, "{page}");
    assert!(
        page.contains("1 character<") && page.contains("0 characters"),
        "{page}"
    );
    assert!(page.contains(&format!("href=\"{raiders}\"")), "{page}");

    // Opening one again moves it to the top.
    let cookie = recent_cookie(&app.get_with(&raiders, &cookie).await);
    let page = app.get_with("/squads", &cookie).await.text().await.unwrap();
    assert!(page.find("Raiders").unwrap() < page.find("Alt army").unwrap());

    // Forgetting takes it off the list and leaves the squad alone.
    let alts_id = alts.strip_prefix("/s/").unwrap();
    let r = app
        .http
        .post(format!("{}/recent/{alts_id}/forget", app.base))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/squads");
    let cookie = recent_cookie(&r);
    let page = app.get_with("/squads", &cookie).await.text().await.unwrap();
    assert!(
        page.contains("Raiders") && !page.contains("Alt army"),
        "{page}"
    );
    assert_eq!(app.get(&alts).await.0, StatusCode::OK);

    // Forgetting the last one clears the cookie.
    let raiders_id = raiders.strip_prefix("/s/").unwrap();
    let r = app
        .http
        .post(format!("{}/recent/{raiders_id}/forget", app.base))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert!(
        r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
}

#[tokio::test]
async fn the_front_page_shows_what_the_site_has() {
    let app = app(false).await;
    let (_, page) = app.get("/").await;
    // A card each for squads and the auction house, leading to them.
    let cards: Vec<&str> = page
        .split("<section class=\"home-card\">")
        .skip(1)
        .collect();
    assert_eq!(cards.len(), 2, "{page}");
    assert!(cards[0].contains(r#"<h2><a href="/squads">Squads</a></h2>"#));
    assert!(cards[0].contains(r#"<a href="/squads" class="button">Start a squad</a>"#));
    assert!(cards[1].contains(r#"<h2><a href="/auctions">Auction house</a></h2>"#));
    // No squad form or lists of its own; those are on the squads page.
    let main = page.split("<main>").nth(1).unwrap();
    assert!(!main.contains("<form"), "{main}");

    let example = page.split("What a squad looks like").nth(1).unwrap();
    assert_eq!(example.matches("class=\"member ").count(), 3, "{example}");
    assert!(example.contains("Level 60"), "{example}");
    assert!(
        example.contains("3 characters · 2 at level 60 · 3 Alliance"),
        "{example}"
    );
    // Class tags from the made-up Armory data, typed tags, and nothing to click that changes
    // anything or leads to a squad that doesn't exist.
    assert!(
        example.contains(">Priest<") && example.contains(">raid<"),
        "{example}"
    );
    for absent in ["<form", "/s/example", "Remove", "+ tag"] {
        assert!(!example.contains(absent), "{absent} in {example}");
    }

    // Newcomers get how squads work on the squads page.
    let (_, squads) = app.get("/squads").await;
    assert!(squads.contains("How it works"), "{squads}");
    assert!(squads.contains("<h1>Start a squad</h1>"), "{squads}");

    // Someone with squads gets their list there instead, and the way to it on the front page.
    let squad = app.squad("Raiders").await;
    let cookie = recent_cookie(&app.get_with(&squad, "").await);
    let squads = app.get_with("/squads", &cookie).await.text().await.unwrap();
    assert!(
        squads.contains("Your squads") && !squads.contains("How it works"),
        "{squads}"
    );
    let page = app.get_with("/", &cookie).await.text().await.unwrap();
    assert!(
        page.contains(r#"<a href="/squads" class="button">Your squads (1)</a>"#),
        "{page}"
    );
}

#[tokio::test]
async fn squads_that_are_gone_or_made_up_drop_off_the_list() {
    let app = app(false).await;
    let raiders = app.squad("Raiders").await;
    let raiders_id = raiders.strip_prefix("/s/").unwrap();
    let gone = "00000000000000000000000001";
    let cookie = format!("zesquad_recent={gone}.{raiders_id}.<b>nope</b>");
    let r = app.get_with("/squads", &cookie).await;
    assert_eq!(r.status(), StatusCode::OK);
    // The cookie is written back without the squad that doesn't exist.
    assert_eq!(recent_cookie(&r), format!("zesquad_recent={raiders_id}"));
    let page = r.text().await.unwrap();
    assert!(page.contains("Raiders") && !page.contains("nope"), "{page}");

    // A 404 isn't remembered.
    let r = app.get_with(&format!("/s/{gone}"), "").await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    assert!(r.headers().get(header::SET_COOKIE).is_none());
}

#[tokio::test]
async fn the_recent_cookie_is_secure_behind_https() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let r = app
        .http
        .get(format!("{}{squad}", app.base))
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap();
    assert!(
        r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("; Secure")
    );
}

#[tokio::test]
async fn the_theme_switch_remembers_a_fixed_theme() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;

    // Every page offers it, following the system until picked.
    let (_, page) = app.get(&squad).await;
    assert!(page.contains(r#"class="theme-switch"#), "{page}");
    assert!(page.contains(r#"<html lang="en">"#), "{page}");
    assert!(
        page.contains(r#"value="auto" class="theme-option on" aria-pressed="true""#),
        "{page}"
    );

    // Picking one sets the cookie and goes back to the page.
    let r = app
        .post("/theme", &[("theme", "dark"), ("next", &squad)])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], squad.as_str());
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap().to_owned();
    assert!(
        set.starts_with("zesquad_theme=dark;") && set.contains("SameSite=Lax"),
        "{set}"
    );
    let page = app
        .get_with(&squad, "zesquad_theme=dark")
        .await
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(r#"<html lang="en" data-theme="dark">"#),
        "{page}"
    );
    assert!(
        page.contains(r#"value="dark" class="theme-option on" aria-pressed="true""#),
        "{page}"
    );
    assert!(
        page.contains(r##"content="#15140f" data-for="dark" media="all""##),
        "{page}"
    );

    // Auto forgets it; a cookie it doesn't know is auto too, and so is anywhere but here.
    let r = app
        .post(
            "/theme",
            &[("theme", "auto"), ("next", "https://evil.example/")],
        )
        .await;
    assert_eq!(r.headers()[header::LOCATION], "/");
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("zesquad_theme=;") && set.contains("Max-Age=0"),
        "{set}"
    );
    let page = app
        .get_with(&squad, "zesquad_theme=<b>")
        .await
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"<html lang="en">"#), "{page}");
}

#[tokio::test]
async fn the_password_page_has_the_theme_switch_too() {
    let app = app_with(false, Some(PASSWORD)).await;
    // Picking needs no session, and the login page shows the pick.
    let r = app
        .post(
            "/theme",
            &[("theme", "light"), ("next", "/login?next=%2Fsquads")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2Fsquads");
    let page = app
        .get_with("/login?next=%2Fsquads", "zesquad_theme=light")
        .await
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(r#"<html lang="en" data-theme="light">"#),
        "{page}"
    );
    assert!(
        page.contains(r#"name="next" value="/login?next=%2Fsquads""#),
        "{page}"
    );
}

#[tokio::test]
async fn the_theme_cookie_is_secure_behind_https() {
    let app = app(false).await;
    let r = app
        .http
        .post(format!("{}/theme", app.base))
        .header("x-forwarded-proto", "https")
        .form(&[("theme", "light")])
        .send()
        .await
        .unwrap();
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set.contains("; Secure"), "{set}");
}

#[tokio::test]
async fn a_squad_page_shows_its_full_link_to_copy() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let (_, page) = app.get(&squad).await;
    let link = format!("{}{squad}", app.base);
    assert!(
        page.contains(&format!("data-copy-text=\"{link}\" hidden>Copy link<")),
        "{page}"
    );
    let script = page
        .split("src=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.ends_with("share.js")))
        .unwrap();
    assert_eq!(app.get(script).await.0, StatusCode::OK);
    // Empty, the form stays above, where the empty roster says it is; with characters, a
    // phone shows them first.
    assert!(
        !page.contains("has-members") && page.contains("Add the first one above"),
        "{page}"
    );
    app.add(&squad, "Aldric-Thornwood", "").await;
    assert!(
        app.get(&squad)
            .await
            .1
            .contains("<section id=\"roster\" class=\"has-members\"")
    );

    // Behind a proxy, the link is the one the browser used.
    let page = app
        .http
        .get(format!("{}{squad}", app.base))
        .header("x-forwarded-host", "squads.example")
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(&format!("data-copy-text=\"https://squads.example{squad}\"")),
        "{page}"
    );

    // A host that isn't one leaves just the path.
    let page = app
        .http
        .get(format!("{}{squad}", app.base))
        .header("x-forwarded-host", "evil.example/\"><script>")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(&format!("data-copy-text=\"{squad}\"")),
        "{page}"
    );
}

#[tokio::test]
async fn link_previews_show_the_squad_and_pages_have_an_icon() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(
        front.contains(r#"<meta property="og:title" content="zesquad">"#),
        "{front}"
    );
    let icon = front
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.ends_with("favicon.svg")))
        .unwrap();
    let r = app
        .http
        .get(format!("{}{icon}", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "image/svg+xml");

    let squad = app.squad("Thursday <raiders>").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.add(&squad, "Brena-Ashvale", "").await;
    // The count is the whole squad's, whatever the filter.
    let (_, page) = app.get(&format!("{squad}?tag=raid")).await;
    assert!(
        page.contains(r#"<meta property="og:title" content="Thursday &#60;raiders&#62;">"#),
        "{page}"
    );
    assert!(
        page.contains(
            r#"<meta property="og:description" content="2 characters in Europe on zesquad"#
        ),
        "{page}"
    );
    assert_eq!(page.matches("property=\"og:title\"").count(), 1, "{page}");
}

#[tokio::test]
async fn renaming_a_squad() {
    let app = app(false).await;
    let squad = app.squad("Old name").await;
    let (_, page) = app.get(&squad).await;
    assert!(
        page.contains(&format!("href=\"{squad}/settings\"")),
        "{page}"
    );
    let r = app
        .post(&format!("{squad}/name"), &[("name", "New name")])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], format!("{squad}/settings"));
    assert!(
        app.get(&format!("{squad}/settings"))
            .await
            .1
            .contains("value=\"New name\"")
    );
    assert!(app.get(&squad).await.1.contains(">New name</h1>"));
}

#[tokio::test]
async fn added_characters_get_their_armory_details() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let r = app.add(&squad, " aldric-THORNWOOD ", "Raid, alts").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);

    let page = app.wait_for(&squad, "Night Elf").await;
    for shown in [
        "Aldric <span class=\"surname\">Thornwood</span>",
        "Level 26",
        "Rogue",
        "&lt;Order of the Lantern&gt;</a>",
        "Talents Combat 17 / Assassination 5",
        ">Gear, professions and history<span aria-hidden=\"true\"> →</span></a>",
        // When the Armory last answered, beside when it last played.
        ">updated just now</span>",
        "https://render.worldofwarcraft.com/forever-eu/character/1-avatar.jpg",
        "class-rogue",
        "href=\"https://worldofwarcraft.blizzard.com/en-gb/forever/eu/armory/character/aldric-thornwood\"",
        ">Raid<",
        ">alts<",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    assert!(!page.contains("Pets"), "a rogue has no pets section");
    assert!(
        !page.contains("class=\"ruleset\""),
        "the usual ruleset goes without saying: {page}"
    );
    // The Armory gives item levels only for profiles from before 2026-11-25, so none show.
    assert!(!page.contains("item level"), "{page}");
    // Gear and professions are on the character's page, not repeated on the squad's.
    assert!(!page.contains("Red Defias Mask"), "{page}");
    let (_, character) = app.get(&character_page(&page, 0)).await;
    for shown in [
        "href=\"https://www.wowhead.com/forever/item=7997\" target=\"_blank\" rel=\"external noopener\" title=\"On Wowhead\">Red Defias Mask</a>",
        "<span class=\"rank\">Expert</span> · 158 / 225",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
}

#[tokio::test]
async fn characters_the_armory_doesnt_know_are_marked() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Nobody-Atall", "").await;
    let page = app.wait_for(&squad, "Not on the Armory").await;
    assert!(
        !page.contains("/armory/character/"),
        "no link to an Armory page that doesn't exist: {page}"
    );
}

#[tokio::test]
async fn a_squad_looks_its_characters_up_in_its_region() {
    let app = app(true).await;
    let (status, index) = app.get("/squads").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        index.contains(r#"<option value="eu" selected>Europe</option>"#),
        "{index}"
    );
    assert!(
        index.contains(r#"<option value="us">Americas</option>"#),
        "{index}"
    );

    let r = app
        .post("/squads", &[("name", "Raiders"), ("region", "us")])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let squad = r.headers()[header::LOCATION].to_str().unwrap().to_owned();
    let (_, page) = app.get(&squad).await;
    assert!(page.contains("Characters from Americas"), "{page}");
    // The fake knows this character in EU only.
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.wait_for(&squad, "Not on the Armory").await;

    let eu = app.squad("Raiders").await;
    app.add(&eu, "Aldric-Thornwood", "").await;
    app.wait_for(&eu, "Level ").await;
}

#[tokio::test]
async fn a_squad_needs_a_known_region() {
    let app = app(false).await;
    let r = app
        .post("/squads", &[("name", "Raiders"), ("region", "kr")])
        .await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = r.text().await.unwrap();
    assert!(page.contains("unknown region"), "{page}");
    assert!(page.contains(r#"value="Raiders""#), "{page}");
}

/// A new database at `path` as it was before migration `version`.
async fn database_before(version: i64, path: &std::path::Path) -> sqlx::SqlitePool {
    let old = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = before
        .migrations
        .iter()
        .filter(|m| m.version < version)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    before.run(&old).await.unwrap();
    old
}

#[tokio::test]
async fn squads_from_before_regions_get_their_characters_region_or_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zesquad.db");
    // As it was before migration 0004 gave squads a region.
    let old = database_before(4, &path).await;
    sqlx::query(
        "INSERT INTO squads (id, name, created_at) VALUES ('empty', 'Empty', 0), ('full', 'Full', 0);
         INSERT INTO characters (squad_id, region, name, surname, char_key, added_at)
         VALUES ('full', 'us', 'Bryn', 'Ashvale', 'bryn-ashvale', 0);",
    )
    .execute(&old)
    .await
    .unwrap();
    old.close().await;

    let db = zesquad::db::open(&path, Region::Tw).await.unwrap();
    for (id, region) in [("empty", Region::Tw), ("full", Region::Us)] {
        let squad = zesquad::db::squad(&db, id).await.unwrap().unwrap();
        assert_eq!(squad.region, region, "{id}");
    }
}

#[tokio::test]
async fn refresh_fetches_again() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Night Elf").await;
    let before = app.fake.lookups.load(Ordering::SeqCst);
    let id = member_id(&page, 0);
    let r = app
        .post(&format!("{squad}/characters/{id}/refresh"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    for _ in 0..100 {
        if app.fake.lookups.load(Ordering::SeqCst) >= before + 5 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no new lookups after refresh");
}

const WEBHOOK_ID: &str = "123456789012345678";
const WEBHOOK_TOKEN: &str = "fake-Token_abc";

impl App {
    /// Waits for the fake Discord to have `n` messages and returns their text.
    async fn discord_messages(&self, n: usize) -> Vec<String> {
        for _ in 0..100 {
            let messages = self.fake.discord_messages();
            if messages.len() >= n {
                return messages;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "Discord got {:?}, not {n} messages",
            self.fake.discord_messages()
        );
    }
}

#[tokio::test]
async fn a_squad_posts_joins_and_level_ups_to_discord() {
    let app = app(true).await;
    let squad = app.squad("Thursday raiders").await;
    let id = squad.strip_prefix("/s/").unwrap();
    let settings = format!("{squad}/settings");
    // It's set up on the settings page, out of the roster's way.
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("Discord"), "{page}");
    let (_, page) = app.get(&settings).await;
    assert!(page.contains("Post to Discord"), "{page}");

    // Setting it up says hello, so whoever pasted the URL sees it work.
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    let r = app
        .post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let hello = app.discord_messages(1).await;
    assert!(
        hello[0].contains(&format!("[Thursday raiders](<{PUBLIC_URL}/s/{id}>)")),
        "{hello:?}"
    );
    {
        let posts = app.fake.discord.lock().unwrap();
        let (path, body) = &posts[0];
        assert_eq!(
            path,
            &format!("/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}?wait=true")
        );
        assert_eq!(body["allowed_mentions"]["parse"], serde_json::json!([]));
    }
    // The page says it's on but never shows the token.
    let (_, page) = app.get(&settings).await;
    assert!(
        page.contains("Posting to Discord") && page.contains("…5678"),
        "{page}"
    );
    assert!(!page.contains(WEBHOOK_TOKEN), "{page}");

    // A character joining, then going up a level on a later refresh.
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    // The join waits for the first fetch, so it can show who joined.
    assert_eq!(app.discord_messages(2).await[1], "Aldric Thornwood joined");
    let card = app.fake.discord_embed(1);
    assert_eq!(
        card["description"],
        "Level 26 Night Elf Rogue\n\\<Order of the Lantern\\>"
    );
    // In the corner, the render cropped to the character, uploaded with the message.
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(card.get("image"), None, "{card}");
    assert_eq!(app.fake.discord_picture(1), Some(cropped_render()));
    // Going up a level with new gear and a talent point is a card.
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.fake.talents.store(1, Ordering::SeqCst);
    app.fake.renders_down.store(true, Ordering::SeqCst);
    let member = member_id(&page, 0);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    let messages = app.discord_messages(3).await;
    assert_eq!(messages[2], "Aldric Thornwood reached level 27");
    let card = app.fake.discord_embed(2);
    // The title opens the character's page, the squad its own.
    let roster = app.get(&squad).await.1;
    assert_eq!(
        card["url"],
        format!("{PUBLIC_URL}{}", character_page(&roster, 0))
    );
    assert_eq!(card["author"]["name"], "Thursday raiders");
    assert_eq!(card["author"]["url"], format!("{PUBLIC_URL}/s/{id}"));
    assert_eq!(card["color"], 0x00ff_f468, "a rogue's yellow");
    // The new render couldn't be had, so the last one kept is shown.
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(app.fake.discord_picture(2), Some(cropped_render()));
    assert_eq!(
        card["fields"][0]["value"],
        "🟦 [Gloves of the Quiet Lantern](<https://www.wowhead.com/forever/item=9001>) · Hands"
    );
    assert_eq!(card["fields"][1]["value"], "+1 Combat");
    assert!(
        card["footer"]["text"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );

    // The same level again says nothing.
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_messages().len(), 3);

    // Stopping.
    let r = app.post(&format!("{squad}/discord/delete"), &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert!(app.get(&settings).await.1.contains("Post to Discord"));
    app.add(&squad, "Brena-Ashvale", "").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.fake.discord_messages().len(), 3);
}

#[tokio::test]
async fn a_level_up_is_posted_after_the_armory_lost_a_character_for_a_while() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let refresh = format!("{squad}/characters/{}/refresh", member_id(&page, 0));
    app.discord_messages(2).await;

    app.fake.gone.store(true, Ordering::SeqCst);
    app.post(&refresh, &[]).await;
    app.wait_for(&squad, "Not on the Armory").await;
    app.fake.gone.store(false, Ordering::SeqCst);
    app.fake.level.store(27, Ordering::SeqCst);
    app.post(&refresh, &[]).await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 27"
    );
}

#[tokio::test]
async fn a_join_is_posted_as_text_when_battle_net_keeps_asking_to_wait() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.fake.limited.store(true, Ordering::SeqCst);
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.lookups(1).await;
    // A quarter of an hour later it still hasn't been looked up. Opening a guild wakes the sync.
    sqlx::query("UPDATE characters SET added_at = added_at - 1000")
        .execute(&app.db().await)
        .await
        .unwrap();
    app.get(&format!("/g/eu/{GUILD}")).await;
    let messages = app.discord_messages(2).await;
    assert!(
        messages[1].starts_with("**Aldric Thornwood** joined"),
        "{messages:?}"
    );
}

impl App {
    /// A squad posting to Discord with the known character, whose join is posted. Gives back
    /// where the character's refresh button posts to.
    async fn squad_on_discord(&self) -> String {
        let squad = self.squad("Raiders").await;
        let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
        self.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
            .await;
        self.add(&squad, "Aldric-Thornwood", "").await;
        let page = self.wait_for(&squad, "Level 26").await;
        self.discord_messages(2).await;
        format!("{squad}/characters/{}/refresh", member_id(&page, 0))
    }

    /// Waits until the sync has stored that the known character is at `level`.
    async fn level_stored(&self, level: i64) {
        let db = self.db().await;
        for _ in 0..100 {
            let stored: i64 = sqlx::query_scalar(
                "SELECT json_extract(body, '$.level') FROM armory_documents
                 WHERE endpoint = 'summary'",
            )
            .fetch_one(&db)
            .await
            .unwrap();
            if stored == level {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("level {level} was never stored");
    }

    /// Waits until the server takes no more connections: it's stopping.
    async fn refuses_connections(&self) {
        let address = self.base.trim_start_matches("http://");
        while tokio::net::TcpStream::connect(address).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// Reaches level 27 with new gear, so there's news and a render to fetch, and stops the server
/// while `gate` holds up one of the two. Gives back what was posted since the join.
async fn level_up_during_a_stop(gate: impl Fn(&Fake) -> &tokio::sync::RwLock<()>) -> Vec<String> {
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone().notified_owned();
    let (app, mut server) = app_until(stopped, true, None, false, false, |_| {}).await;
    let refresh = app.squad_on_discord().await;
    app.fake.level.store(27, Ordering::SeqCst);
    let gloves = equipped(9001, "Gloves of the Quiet Lantern", "Hands", "rare");
    app.fake.gear.lock().unwrap().push(gloves);
    let held = gate(&app.fake).write().await;
    app.post(&refresh, &[]).await;
    app.level_stored(27).await;
    stop.notify_one();
    app.refuses_connections().await;
    // The program would exit here, and the post with it.
    let ended = tokio::time::timeout(Duration::from_millis(200), &mut server).await;
    assert!(ended.is_err(), "stopped with news still to post");
    drop(held);
    server.await.unwrap().unwrap();
    app.fake.discord_messages()[2..].to_vec()
}

#[tokio::test]
async fn a_level_up_is_posted_when_the_server_stops_before_the_render_came() {
    let posted = level_up_during_a_stop(|fake| &fake.render_gate).await;
    assert_eq!(posted, ["Aldric Thornwood reached level 27"]);
}

#[tokio::test]
async fn a_level_up_is_posted_when_the_server_stops_before_discord_took_it() {
    let posted = level_up_during_a_stop(|fake| &fake.discord_gate).await;
    assert_eq!(posted, ["Aldric Thornwood reached level 27"]);
}

#[tokio::test]
async fn a_level_up_is_posted_when_the_render_cant_be_kept() {
    let app = app(true).await;
    let refresh = app.squad_on_discord().await;
    sqlx::raw_sql(
        "CREATE TRIGGER full BEFORE INSERT ON armory_renders
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    )
    .execute(&app.db().await)
    .await
    .unwrap();
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.level.store(27, Ordering::SeqCst);
    let gloves = equipped(9001, "Gloves of the Quiet Lantern", "Hands", "rare");
    app.fake.gear.lock().unwrap().push(gloves);
    app.post(&refresh, &[]).await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 27"
    );
}

impl App {
    /// Waits until the fake Armory was asked for characters `n` times.
    async fn lookups(&self, n: usize) {
        for _ in 0..100 {
            if self.fake.lookups.load(Ordering::SeqCst) >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("fewer than {n} character lookups");
    }

    /// Refreshes a character and waits until its lookups are done and anything they'd post
    /// would have been posted.
    async fn refresh_quietly(&self, squad: &str, member: &str) {
        let lookups = self.fake.lookups.load(Ordering::SeqCst);
        self.post(&format!("{squad}/characters/{member}/refresh"), &[])
            .await;
        for _ in 0..100 {
            if self.fake.lookups.load(Ordering::SeqCst) >= lookups + 5 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[tokio::test]
async fn every_version_of_a_characters_documents_is_kept() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.talents.store(1, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    app.wait_for(&squad, "Level 27").await;
    // The same documents again add nothing.
    app.refresh_quietly(&squad, &member).await;

    let db = app.db().await;
    let count = || async {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT endpoint, count(*) FROM armory_snapshots WHERE char_key = ?
             GROUP BY endpoint ORDER BY endpoint",
        )
        .bind(KNOWN)
        .fetch_all(&db)
        .await
        .unwrap();
        rows
    };
    let expected = [
        ("equipment".to_owned(), 1),
        ("media".to_owned(), 1),
        ("professions".to_owned(), 1),
        ("specializations".to_owned(), 2),
        ("summary".to_owned(), 2),
    ];
    assert_eq!(count().await, expected);
    // They outlive the character.
    let r = app
        .post(&format!("{squad}/characters/{member}/delete"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(count().await, expected);
}

#[tokio::test]
async fn gear_has_tooltips_like_the_game() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let (status, page) = app.get(&character_page(&page, 0)).await;
    assert_eq!(status, StatusCode::OK);
    let tip = |id: &str| {
        let start = page
            .find(&format!(
                "<div class=\"tip tip-gear\" id=\"{id}\" popover=\"manual\" role=\"tooltip\">"
            ))
            .unwrap_or_else(|| panic!("no tooltip {id} in {page}"));
        // The tip's own closing tag starts a line; the set's is indented.
        let len = page[start..].find("\n</div>").unwrap();
        page[start..start + len].to_owned()
    };
    // The slot is the trigger, and the script that shows it comes once.
    assert!(
        page.contains("<li class=\"slot q-uncommon\" data-tip=\"tip-gear-chest\">"),
        "{page}"
    );
    assert_eq!(page.matches("/tooltip.js\" defer></script>").count(), 1);

    let chest = tip("tip-gear-chest");
    for shown in [
        "<p class=\"tip-title q-uncommon\">Tanned Leather Jerkin</p>",
        "<p>Binds when picked up</p>",
        "<p>Unique-Equipped</p>",
        "<p class=\"tip-gear-pair\"><span>Chest</span><span>Leather</span></p>",
        "<p>70 Armor</p>",
        "<p>+3 Stamina</p>",
        // The enchant, green as in the game.
        "<p class=\"tip-green tip-gear-enchant\">Enchanted: Stamina +2 and Armor +16</p>",
        "<p>Requires Level 15</p>",
        "<p class=\"tip-green\">+6 Attack Power</p>",
        "<p class=\"tip-green\">Use: Light a small lantern, revealing nearby footprints. (10 Min Cooldown)</p>",
        "<p class=\"tip-gear-set-name\">Lanternkeeper&#39;s Garb (2/3)</p>",
        "<li class=\"tip-muted\">Lanternkeeper&#39;s Boots</li>",
        "<p class=\"tip-green\">(2) Set: +10 Armor.</p>",
        "<p class=\"tip-muted\">(3) Set: +5 Stamina.</p>",
        "Smells faintly of lamp oil.",
    ] {
        assert!(chest.contains(shown), "missing {shown:?} in {chest}");
    }
    // Not durability, sell price or transmog.
    for hidden in ["Durability", "Sell Price", "Borrowed Finery"] {
        assert!(!page.contains(hidden), "{hidden:?} in {page}");
    }

    let cudgel = tip("tip-gear-main-hand");
    for shown in [
        "<p class=\"tip-title q-common\">Driftwood Cudgel</p>",
        "<p class=\"tip-gear-pair\"><span>Two-Hand</span><span>Mace</span></p>",
        "<p class=\"tip-gear-pair\"><span>21 - 33 Damage</span><span>Speed 3.00</span></p>",
        "<p>(9.0 damage per second)</p>",
    ] {
        assert!(cudgel.contains(shown), "missing {shown:?} in {cudgel}");
    }
    // An empty slot has no tooltip.
    assert!(!page.contains("tip-gear-shirt"), "{page}");

    let script = page
        .split("<script src=\"")
        .filter_map(|s| s.split('"').next())
        .find(|s| s.ends_with("/tooltip.js"))
        .unwrap();
    let r = app.get_with(script, "").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r.text().await.unwrap().contains("showPopover"));
}

#[tokio::test]
async fn a_character_has_a_page() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    // The roster links to it, by an id that isn't the character's number.
    let path = character_page(&page, 0);
    let page_id = path.rsplit('/').next().unwrap();
    assert_eq!(page_id.len(), 16, "{path}");
    assert_ne!(page_id, member);

    // The render is kept a moment after the level is stored.
    app.wait_for(&path, "/looks/").await;
    let (status, page) = app.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    for shown in [
        "<title>Aldric Thornwood · zesquad</title>",
        ">Raiders</a> › Aldric Thornwood",
        "Night Elf",
        // The character sheet, with links to Wowhead and the empty slots.
        "<a href=\"https://www.wowhead.com/forever/item=7997\" target=\"_blank\" rel=\"external noopener\" title=\"On Wowhead\">Red Defias Mask</a>",
        "<span class=\"s\">Ring 1</span>",
        // Skinning 158 of 225: Expert.
        "Skinning <span><span class=\"rank\">Expert</span> · 158 / 225</span>",
        "Combat <span>17</span>",
        "Added to Raiders at level 26",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    // No item levels, the character's or its gear's: they're stale where the Armory has them.
    assert!(!page.contains("item level"), "{page}");
    assert!(!page.contains("Head · "), "{page}");
    // The newest kept render is the big picture.
    let look = page
        .split(&format!("src=\"{path}/looks/"))
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned();
    let r = app
        .http
        .get(format!("{}{path}/looks/{look}", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(r.bytes().await.unwrap(), cropped_render());

    // What happens shows up in its history.
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    app.wait_for(&squad, "Level 27").await;
    let (_, page) = app.get(&path).await;
    for shown in [
        "Reached level 27",
        "Put on <span class=\"q-rare\"><a href=\"https://www.wowhead.com/forever/item=9001\" target=\"_blank\" rel=\"external noopener\">Gloves of the Quiet Lantern</a></span>",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }

    // Only the squad's own characters and their renders.
    let other = app.squad("Others").await;
    for path in [
        format!("{other}/c/{page_id}"),
        format!("{other}/c/{page_id}/looks/{look}"),
        format!("{squad}/c/{member}"),
        format!("{squad}/c/0000000000000000"),
        format!("{path}/looks/999999.png"),
        format!("{path}/looks/x"),
    ] {
        assert_eq!(app.get(&path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_characters_page_opens_on_what_changed() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    let page = app.wait_for(&squad, "Level 27").await;

    // Worn items are queued for the item sync, which finds their icons.
    let db = app.db().await;
    let queued: Vec<i64> = sqlx::query_scalar("SELECT id FROM items ORDER BY id")
        .fetch_all(&db)
        .await
        .unwrap();
    assert!(
        queued.contains(&7997) && queued.contains(&9001),
        "{queued:?}"
    );
    sqlx::query("UPDATE items SET icon = 135000 WHERE id = 9001")
        .execute(&db)
        .await
        .unwrap();

    let (_, character) = app.get(&character_page(&page, 0)).await;
    for shown in [
        // The squad row's signals come along.
        ">+1 level this week</span>",
        &format!("<a href=\"{squad}?tag=raid\" class=\"chip\" style=\"\">raid</a>"),
        // How fresh it is, and what changed since the squad added it.
        "updated just now",
        "<p class=\"since-label\">Since Raiders added Aldric, <span class=\"nowrap\">today</span></p>",
        "<p class=\"since-figures\">Level 26 → 27 · 1 new item</p>",
        "From when Raiders added Aldric: Battle.net keeps no history, so zesquad does.",
        // The new gloves: their icon, and marked new.
        "src=\"https://render.worldofwarcraft.com/forever-eu/icons/36/135000.jpg\"",
        ">Gloves of the Quiet Lantern</a> <span class=\"new-mark\"",
        // Talents out of a whole tree, not the biggest one.
        "<p class=\"hint\">Out of 51 points a tree.</p>",
        // The empty slots, for phones, and the page's link to copy.
        "<p class=\"empty-slots\">Empty: Neck, Shoulders,",
        "class=\"quiet copy-link\" data-copy-text=\"http://",
        "Combat <span>17</span></div><div class=\"track\"><i class=\"fill\" style=\"width: 33%\">",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
    assert!(
        !character.contains(">Red Defias Mask</a> <span class=\"new-mark\""),
        "worn since before isn't new: {character}"
    );
}

#[tokio::test]
async fn a_characters_page_lists_the_talents_it_took() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let (_, character) = app.get(&character_page(&page, 0)).await;
    for shown in [
        // Under the tree's bar, each talent and its rank, a button that opens its tooltip.
        "<button type=\"button\" class=\"talent-chip\" data-tip=\"tip-talent-0-1\" \
         aria-describedby=\"tip-talent-0-1\">Riposte <span class=\"talent-rank\">1</span></button>",
        ">Precision <span class=\"talent-rank\">5</span></button>",
        ">Malice <span class=\"talent-rank\">5</span></button>",
        // The tooltip, hidden until asked for: the spell's cost, range, cast and cooldown.
        "<div class=\"tip\" id=\"tip-talent-0-1\" popover=\"manual\" role=\"tooltip\">",
        "<div class=\"tip-title\">Riposte</div>",
        "<div class=\"tip-muted\">Rank 1</div>",
        "<div class=\"talent-spell\"><span>10 Energy</span><span>Melee Range</span></div>",
        "<div class=\"talent-spell\"><span>Instant</span><span>6 sec cooldown</span></div>",
        "It deals 150% weapon damage and disarms the target for 6 sec.</p>",
        // A passive talent says so, and has no cost or range.
        "<div class=\"talent-spell\"><span>Passive</span><span></span></div>\n        \
         <p class=\"talent-desc\">Increases your chance to hit with melee weapons by 5%.</p>",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
    // Talents come in the tree they were taken in: Malice is Assassination's, the second.
    let assassination = character.find(">Assassination <span>").unwrap();
    assert!(character.find(">Malice <").unwrap() > assassination);
    assert!(character.find(">Riposte <").unwrap() < assassination);
}

#[tokio::test]
async fn a_character_the_armory_does_not_know_says_so_on_its_page() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Nobody-Atall", "").await;
    let page = app.wait_for(&squad, "Not on the Armory").await;
    let (_, character) = app.get(&character_page(&page, 0)).await;
    assert!(
        character.contains("Not on the Armory: check the spelling")
            && character.contains(&format!("removed on <a href=\"{squad}\">Raiders</a>")),
        "{character}"
    );
    assert!(
        !character.contains("since-figures"),
        "nothing to sum up: {character}"
    );
}

#[tokio::test]
async fn a_hunters_page_shows_its_pets() {
    let app = app(true).await;
    app.fake.hunter.store(true, Ordering::SeqCst);
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Hunter").await;
    let (_, character) = app.get(&character_page(&page, 0)).await;
    assert!(character.contains("<h2>Pets</h2>"), "{character}");
    assert!(
        character.contains("Biscuit (Plainstrider), level 24 · active"),
        "{character}"
    );
}

#[tokio::test]
async fn looks_are_links_a_script_opens_bigger() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let path = character_page(&page, 0);
    // The render is kept a moment after the level is stored; it mustn't change before that.
    let one = app.wait_for(&path, "/looks/").await;
    assert!(
        !one.contains("lightbox.js"),
        "one look is the big picture, no strip: {one}"
    );

    // New gear is what makes the sync fetch the render again.
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    // Again only a moment after the level: wait for the strip itself.
    let two = app.wait_for(&path, ">Looks<").await;
    // Without script, each look is a link to its picture; the script reads the same link.
    let strip = two
        .split(">Looks<")
        .nth(1)
        .and_then(|s| s.split("</section>").next())
        .unwrap();
    let links: Vec<&str> = strip
        .split("<a href=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap())
        .collect();
    assert_eq!(links.len(), 2, "{strip}");
    for link in &links {
        assert!(link.starts_with(&format!("{path}/looks/")), "{link}");
        assert_eq!(app.get(link).await.0, StatusCode::OK, "{link}");
    }
    assert!(
        strip.contains("title=\"Full size\" data-look data-caption=\"Level 27 · today\">"),
        "{strip}"
    );
    let script = strip
        .split("<script src=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap();
    assert!(script.ends_with("/lightbox.js"), "{script}");
    let r = app.get_with(script, "").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(
        r.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
}

#[tokio::test]
async fn a_squad_sees_nothing_from_before_it_added_a_character() {
    let app = app(true).await;
    // One squad has had the character for a while: levelled, new gear, a new look.
    let first = app.squad("First").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&first, "Level 26").await;
    let member = member_id(&page, 0);
    // The render is kept a moment after the level is stored; it mustn't change before that.
    app.wait_for(&character_page(&page, 0), "/looks/").await;
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{first}/characters/{member}/refresh"), &[])
        .await;
    let page = app.wait_for(&first, "Level 27").await;
    let first_page = app.wait_for(&character_page(&page, 0), ">Looks<").await;
    assert!(first_page.contains("Reached level 27"), "{first_page}");
    assert!(first_page.contains(">Looks<"), "{first_page}");
    // Newest first, like the history: the oldest look comes last in the strip.
    let old_look = first_page
        .split(">Looks<")
        .nth(1)
        .unwrap()
        .split("/looks/")
        .last()
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned();

    // Times are in seconds: the next squad adds it a second later.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let second = app.squad("Second").await;
    app.add(&second, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&second, "Level 27").await;
    let path = character_page(&page, 0);
    let (_, second_page) = app.get(&path).await;
    // It starts where the squad came in, and only the current look is shown.
    assert!(
        second_page.contains("Added to Second at level 27"),
        "{second_page}"
    );
    for hidden in ["Reached level 27", "Put on", "First", ">Looks<"] {
        assert!(!second_page.contains(hidden), "{hidden:?} in {second_page}");
    }
    let id = |page: &str| {
        page.split("/looks/")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap()
            .to_owned()
    };
    let now = id(&second_page);
    assert_ne!(now, old_look);
    assert_eq!(
        app.get(&format!("{path}/looks/{now}")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        app.get(&format!("{path}/looks/{old_look}")).await.0,
        StatusCode::NOT_FOUND
    );
}

/// A character some squad had at level 26, last looked up four weeks ago, and dropped. Returns
/// the page of another squad, with a Discord channel, that can add it again.
async fn a_character_dropped_weeks_ago(app: &App) -> String {
    let first = app.squad("First").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&first, "Level 26").await;
    // The render is kept a moment after the level is stored.
    app.wait_for(&character_page(&page, 0), "/looks/").await;
    app.post(
        &format!("{first}/characters/{}/delete", member_id(&page, 0)),
        &[],
    )
    .await;
    sqlx::query(
        "UPDATE armory SET fetched_at = fetched_at - 2419200, answered_at = answered_at - 2419200;
         UPDATE armory_snapshots SET fetched_at = fetched_at - 2419200;
         UPDATE armory_renders SET fetched_at = fetched_at - 2419200;",
    )
    .execute(&app.db().await)
    .await
    .unwrap();
    let second = app.squad("Second").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{second}/discord"), &[("webhook", url.as_str())])
        .await;
    app.discord_messages(1).await;
    second
}

/// The character reaches `level` and puts on another piece of gear.
fn progress(app: &App, level: u64, gear: (u64, &str)) {
    app.fake.level.store(level, Ordering::SeqCst);
    app.fake
        .gear
        .lock()
        .unwrap()
        .push(equipped(gear.0, gear.1, "Hands", "rare"));
}

#[tokio::test]
async fn a_character_added_again_starts_from_where_it_is_now() {
    let app = app(true).await;
    let second = a_character_dropped_weeks_ago(&app).await;
    progress(&app, 40, (9001, "Gloves of the Quiet Lantern"));
    app.add(&second, "Aldric-Thornwood", "").await;
    let roster = app.wait_for(&second, "Level 40").await;
    let path = character_page(&roster, 0);
    let (_, page) = app.get(&path).await;
    assert!(page.contains("Added to Second at level 40"), "{page}");
    assert!(page.contains(">Nothing new yet</p>"), "{page}");
    for hidden in ["this week", "Reached level", "Put on", "level 26"] {
        assert!(!roster.contains(hidden), "{hidden:?} in {roster}");
        assert!(!page.contains(hidden), "{hidden:?} in {page}");
    }

    // What happens from then on is told, on the page and on Discord, where the weeks before
    // weren't.
    progress(&app, 41, (9002, "Mittens of the Loud Lantern"));
    let refresh = format!("{second}/characters/{}/refresh", member_id(&roster, 0));
    app.discord_messages(2).await;
    app.post(&refresh, &[]).await;
    app.wait_for(&second, ">+1 level this week</span>").await;
    let (_, page) = app.get(&path).await;
    assert!(page.contains("Level 40 → 41 · 1 new item"), "{page}");
    assert_eq!(
        app.discord_messages(3).await[1..],
        [
            "Aldric Thornwood joined",
            "Aldric Thornwood reached level 41"
        ]
    );
}

#[tokio::test]
async fn a_character_added_again_unchanged_still_has_a_start() {
    let app = app(true).await;
    let second = a_character_dropped_weeks_ago(&app).await;
    // It didn't play in those weeks: the Armory says exactly what it said then.
    app.add(&second, "Aldric-Thornwood", "").await;
    let roster = app.wait_for(&second, "Level 26").await;
    progress(&app, 27, (9001, "Gloves of the Quiet Lantern"));
    let refresh = format!("{second}/characters/{}/refresh", member_id(&roster, 0));
    app.post(&refresh, &[]).await;
    let roster = app.wait_for(&second, ">+1 level this week</span>").await;
    let (_, page) = app.get(&character_page(&roster, 0)).await;
    for shown in [
        "Added to Second at level 26",
        "Reached level 27",
        "Level 26 → 27 · 1 new item",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
}

#[tokio::test]
async fn squads_adding_a_character_again_together_both_start_from_now() {
    let app = app(true).await;
    let second = a_character_dropped_weeks_ago(&app).await;
    let third = app.squad("Third").await;
    progress(&app, 40, (9001, "Gloves of the Quiet Lantern"));
    // The third adds it before the second's lookup is back.
    let held = app.fake.gate.write().await;
    app.add(&second, "Aldric-Thornwood", "").await;
    app.add(&third, "Aldric-Thornwood", "").await;
    drop(held);
    for (squad, name) in [(&second, "Second"), (&third, "Third")] {
        let roster = app.wait_for(squad, "Level 40").await;
        let (_, page) = app.get(&character_page(&roster, 0)).await;
        assert!(
            page.contains(&format!("Added to {name} at level 40")),
            "{page}"
        );
        assert!(!page.contains("Reached level"), "{page}");
    }
}

#[tokio::test]
async fn a_name_fixed_to_a_character_known_long_ago_starts_from_where_it_is_now() {
    let app = app(true).await;
    let second = a_character_dropped_weeks_ago(&app).await;
    app.add(&second, "Aldric-Thornwod", "").await;
    let roster = app.wait_for(&second, "Not on the Armory").await;
    // Its join is posted as text, so there's no card to come.
    app.discord_messages(2).await;
    let character = format!("{second}/characters/{}", member_id(&roster, 0));

    progress(&app, 40, (9001, "Gloves of the Quiet Lantern"));
    app.post(
        &format!("{character}/name"),
        &[("character", "Aldric-Thornwood")],
    )
    .await;
    let roster = app.wait_for(&second, "Level 40").await;
    assert!(!roster.contains("this week"), "{roster}");
    let (_, page) = app.get(&character_page(&roster, 0)).await;
    assert!(page.contains("Added to Second at level 40"), "{page}");
    assert!(!page.contains("Reached level"), "{page}");

    progress(&app, 41, (9002, "Mittens of the Loud Lantern"));
    app.post(&format!("{character}/refresh"), &[]).await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 41"
    );
}

#[tokio::test]
async fn characters_from_before_keep_their_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zesquad.db");
    // As it was before migration 0028 kept where a character's history starts.
    let old = database_before(28, &path).await;
    sqlx::query(
        "INSERT INTO squads (id, name, created_at, region) VALUES ('s', 'Raiders', 0, 'eu');
         INSERT INTO characters (squad_id, region, name, surname, char_key, added_at)
         VALUES ('s', 'eu', 'Aldric', 'Thornwood', 'aldric-thornwood', 200);
         INSERT INTO armory_snapshots (region, char_key, endpoint, fetched_at, body) VALUES
             ('eu', 'aldric-thornwood', 'summary', 100, '{\"level\":26}'),
             ('eu', 'aldric-thornwood', 'summary', 300, '{\"level\":27}');",
    )
    .execute(&old)
    .await
    .unwrap();
    old.close().await;
    // The level it was last seen at before it was added.
    let db = zesquad::db::open(&path, Region::Eu).await.unwrap();
    let levels = zesquad::db::levels_since(&db, "s", 0).await.unwrap();
    assert_eq!(levels.into_values().collect::<Vec<_>>(), [26]);
}

#[tokio::test]
async fn cards_get_the_new_look_once_blizzard_draws_it() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;
    // The fixture character logged in at 1794955893.
    let login = 1_794_955_893;

    // Level and gear show up, but the render is still the one drawn before this session.
    app.fake.render_drawn.store(login - 3600, Ordering::SeqCst);
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 27"
    );
    // The card shows the last look kept, and the old render isn't kept as a new look.
    assert_eq!(app.fake.discord_picture(2), Some(cropped_render()));
    let looks = || async {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM armory_renders")
            .fetch_one(&app.db().await)
            .await
            .unwrap();
        n
    };
    assert_eq!(looks().await, 1);

    // Still the old one on the next refresh: nothing to edit.
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_edits.lock().unwrap().len(), 0);

    // Blizzard draws the new one: it's kept, and the card is edited to show it.
    app.fake.render_drawn.store(login + 600, Ordering::SeqCst);
    app.refresh_quietly(&squad, &member).await;
    for _ in 0..100 {
        if !app.fake.discord_edits.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let edits = app.fake.discord_edits.lock().unwrap().clone();
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(looks().await, 2);
    let (message, body, picture) = &edits[0];
    assert_eq!(message, "100000000000000003", "the level card");
    assert_eq!(
        body["embeds"][0]["title"],
        "Aldric Thornwood reached level 27"
    );
    assert_eq!(
        body["embeds"][0]["thumbnail"]["url"],
        "attachment://render.png"
    );
    let new_look = zesquad_core::render::crop(
        &std::fs::read(format!(
            "{}/../zesquad-core/fixtures/render-2.png",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    );
    assert_eq!(picture, &new_look);

    // Once is enough.
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_edits.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn cards_are_forgotten_once_nothing_will_edit_them() {
    let app = app(true).await;
    // Without a render, every card waits for one.
    app.fake.renders_down.store(true, Ordering::SeqCst);
    let db = app.db().await;
    let mut squads = Vec::new();
    for (name, id) in [("Raiders", WEBHOOK_ID), ("Others", "223456789012344321")] {
        let squad = app.squad(name).await;
        let url = format!("https://discord.com/api/webhooks/{id}/{WEBHOOK_TOKEN}");
        app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
            .await;
        app.add(&squad, "Aldric-Thornwood", "").await;
        squads.push(squad);
    }
    let kept = async |webhooks: &[&str]| {
        let mut rows: Vec<String> = Vec::new();
        for _ in 0..100 {
            rows = sqlx::query_scalar("SELECT webhook FROM stale_cards ORDER BY webhook")
                .fetch_all(&db)
                .await
                .unwrap();
            if rows == webhooks {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("cards kept for {rows:?}, not {webhooks:?}");
    };
    let [first, second] =
        [WEBHOOK_ID, "223456789012344321"].map(|id| format!("/api/webhooks/{id}/{WEBHOOK_TOKEN}"));
    kept(&[&first, &second]).await;
    let aldric = member_id(&app.get(&squads[1]).await.1, 0);

    // A deleted squad's go in the next round of the sync, which adding someone starts.
    let id = squads[0].strip_prefix("/s/").unwrap();
    zesquad::db::delete_squad(&db, id).await.unwrap();
    app.add(&squads[1], "Brena-Ashvale", "").await;
    kept(&[&second]).await;

    // So do those of a character no squad has any more, when its two days are over.
    app.post(&format!("{}/characters/{aldric}/delete", squads[1]), &[])
        .await;
    sqlx::query("UPDATE render_waits SET until = 0")
        .execute(&db)
        .await
        .unwrap();
    app.add(&squads[1], "Corin-Ashvale", "").await;
    kept(&[]).await;
}

#[tokio::test]
async fn cards_wait_two_days_at_most_for_a_look_that_never_comes() {
    let app = app(true).await;
    app.fake.renders_down.store(true, Ordering::SeqCst);
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;
    let db = app.db().await;
    let waiting = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM stale_cards")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    // Refreshed and a level up each day, with the same gear.
    for level in [27, 28] {
        app.fake.level.store(level, Ordering::SeqCst);
        app.refresh_quietly(&squad, &member).await;
        sqlx::query("UPDATE render_waits SET until = until - 86401")
            .execute(&db)
            .await
            .unwrap();
    }
    assert_eq!(waiting().await, 3, "the join and two levels");
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(waiting().await, 0);
}

#[tokio::test]
async fn every_new_look_is_kept() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    let path = character_page(&page, 0);
    // The render is kept a moment after the level is stored.
    app.wait_for(&path, "/looks/").await;
    let db = app.db().await;
    let kept = || async {
        let rows: Vec<(Option<i64>, Vec<u8>)> =
            sqlx::query_as("SELECT level, png FROM armory_renders WHERE char_key = ? ORDER BY id")
                .bind(KNOWN)
                .fetch_all(&db)
                .await
                .unwrap();
        rows
    };
    // The first fetch keeps the render, cropped.
    assert_eq!(kept().await, [(Some(26), cropped_render())]);

    // Without new gear the render isn't fetched again, even if it changed.
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(kept().await.len(), 1);

    // New gear fetches it, and a new look is kept.
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh_quietly(&squad, &member).await;
    app.wait_for(&path, ">Looks<").await;
    let looks = kept().await;
    assert_eq!(looks.len(), 2);
    assert_eq!(looks[1].0, Some(27));
    assert_ne!(looks[1].1, looks[0].1);

    // Other gear with the same look keeps nothing more.
    app.fake.gear.lock().unwrap().clear();
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(kept().await.len(), 2);
}

#[tokio::test]
async fn joins_are_posted_once_the_armory_answered() {
    let app = app(true).await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    let first = app.squad("Raiders").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    app.wait_for(&first, "Level 26").await;
    let second = app.squad("Thursday raiders").await;
    app.post(&format!("{second}/discord"), &[("webhook", url.as_str())])
        .await;
    app.discord_messages(1).await;

    // A character the Armory doesn't know is the line of text.
    app.add(&second, "Brena-Ashvale", "").await;
    let messages = app.discord_messages(2).await;
    assert!(
        messages[1].starts_with("**Brena Ashvale** joined [Thursday raiders]")
            && messages[1].contains(").\n-# "),
        "{messages:?}"
    );
    // One already fetched for another squad is a card straight away.
    app.add(&second, "Aldric-Thornwood", "").await;
    assert_eq!(app.discord_messages(3).await[2], "Aldric Thornwood joined");
    // Each join is posted once.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.fake.discord_messages().len(), 3);
}

#[tokio::test]
async fn a_level_up_found_while_a_join_waits_is_not_posted_too() {
    let app = app(true).await;
    let first = app.squad("Raiders").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&first, "Level 26").await;
    let refresh = format!("{first}/characters/{}/refresh", member_id(&page, 0));
    let second = app.squad("Thursday raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{second}/discord"), &[("webhook", url.as_str())])
        .await;

    // The second squad adds it while the refresh that finds level 27 is under way.
    app.fake.level.store(27, Ordering::SeqCst);
    let held = app.fake.gate.write().await;
    app.post(&refresh, &[]).await;
    app.wait_for(&first, "Updating from the Armory").await;
    app.add(&second, "Aldric-Thornwood", "").await;
    drop(held);
    app.wait_for(&first, "Level 27").await;
    app.discord_messages(2).await;
    app.fake.level.store(28, Ordering::SeqCst);
    app.post(&refresh, &[]).await;
    assert_eq!(
        app.discord_messages(3).await[1..],
        [
            "Aldric Thornwood joined",
            "Aldric Thornwood reached level 28"
        ]
    );
    assert!(
        app.fake.discord_embed(1)["description"]
            .as_str()
            .unwrap()
            .starts_with("Level 27"),
        "the join says it"
    );
}

#[tokio::test]
async fn at_max_level_only_new_good_gear_is_posted() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;

    app.fake.level.store(60, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 60"
    );
    assert_eq!(app.fake.discord_picture(2), Some(cropped_render()));

    // A new epic is news.
    let helm = equipped(9100, "Helm of the Lantern Watch", "Head", "epic");
    app.fake.gear.lock().unwrap().push(helm.clone());
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(4).await[3],
        "Aldric Thornwood has new gear"
    );
    let card = app.fake.discord_embed(3);
    assert_eq!(
        card["fields"][0]["value"],
        "🟪 [Helm of the Lantern Watch](<https://www.wowhead.com/forever/item=9100>) · Head"
    );
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(app.fake.discord_picture(3), Some(cropped_render()));

    // Taking it off for another set and putting it back on isn't, and neither is a green.
    app.fake.gear.lock().unwrap().clear();
    app.refresh_quietly(&squad, &member).await;
    app.fake.gear.lock().unwrap().push(helm);
    app.refresh_quietly(&squad, &member).await;
    app.fake.gear.lock().unwrap().push(equipped(
        9200,
        "Belt of Mild Interest",
        "Waist",
        "uncommon",
    ));
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(
        app.fake.discord_messages().len(),
        4,
        "{:?}",
        app.fake.discord_messages()
    );
}

#[tokio::test]
async fn profession_ranks_are_posted() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;
    // No render was ever had for this one.
    sqlx::query("DELETE FROM armory_renders")
        .execute(&app.db().await)
        .await
        .unwrap();
    app.fake.renders_down.store(true, Ordering::SeqCst);
    let set = |name: &str, skill, max| {
        app.fake
            .professions
            .lock()
            .unwrap()
            .insert(name.to_owned(), (skill, max));
    };

    // Skill points alone aren't news.
    set("Skinning", 170, 225);
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_messages().len(), 2);

    // Training the next rank is, at any level.
    set("Skinning", 225, 300);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood is now an Artisan in Skinning"
    );
    // Without a render, the avatar, with the fetch time so Discord doesn't show one it
    // cached earlier.
    let card = app.fake.discord_embed(2);
    let avatar = card["thumbnail"]["url"].as_str().unwrap();
    assert!(
        avatar
            .starts_with("https://render.worldofwarcraft.com/forever-eu/character/1-avatar.jpg?v="),
        "{card}"
    );
    assert_eq!(app.fake.discord_picture(2), None);

    // Together with a level-up it goes on the level card, secondaries too.
    set("Cooking", 75, 150);
    app.fake.level.store(27, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(4).await[3],
        "Aldric Thornwood reached level 27"
    );
    let card = app.fake.discord_embed(3);
    assert_eq!(card["fields"][0]["name"], "Professions");
    assert_eq!(card["fields"][0]["value"], "🍳 Journeyman Cooking");

    // And so is reaching 300.
    set("Skinning", 300, 300);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(5).await[4],
        "Aldric Thornwood mastered Skinning"
    );
}

#[tokio::test]
async fn a_webhook_deleted_in_discord_is_dropped() {
    let app = app(false).await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    let first = app.squad("Raiders").await;
    let second = app.squad("Thursday raiders").await;
    for squad in [&first, &second] {
        app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
            .await;
    }

    // Someone deletes it in Discord. While a post to it is on its way, the first squad gets
    // another webhook.
    app.fake
        .discord_error
        .store(UNKNOWN_WEBHOOK, Ordering::SeqCst);
    let on_its_way = app.fake.discord_gate.write().await;
    app.add(&first, "Brena-Ashvale", "").await;
    let other = zesquad_core::discord::Webhook::parse(
        "https://discord.com/api/webhooks/223456789012344321/other-Token_abc",
    )
    .unwrap();
    let id = first.strip_prefix("/s/").unwrap();
    zesquad::db::set_webhook(&app.db().await, id, Some(&other))
        .await
        .unwrap();
    drop(on_its_way);

    // Whoever still posts to the deleted one is told, and can set up a new one; the new one
    // stays.
    let gone = "the webhook was deleted";
    let page = app.wait_for(&format!("{second}/settings"), gone).await;
    assert!(
        page.contains("Post to Discord") && !page.contains("Posting to Discord"),
        "{page}"
    );
    let (_, page) = app.get(&second).await;
    assert!(page.contains(gone), "{page}");
    let (_, page) = app.get(&format!("{first}/settings")).await;
    assert!(
        page.contains("Posting to Discord") && page.contains("…4321"),
        "{page}"
    );
    let (_, page) = app.get(&first).await;
    assert!(!page.contains(gone), "{page}");

    // It's said until someone sets up another webhook, or doesn't want one.
    let says_so = async |squad: &str| {
        let (_, page) = app.get(squad).await;
        let (_, settings) = app.get(&format!("{squad}/settings")).await;
        assert_eq!(page.contains(gone), settings.contains(gone));
        page.contains(gone)
    };
    app.fake.discord_error.store(0, Ordering::SeqCst);
    app.post(&format!("{second}/discord"), &[("webhook", url.as_str())])
        .await;
    assert!(!says_so(&second).await);
    let hook = zesquad_core::discord::Webhook::parse(&url).unwrap();
    zesquad::db::forget_webhook(&app.db().await, &hook)
        .await
        .unwrap();
    assert!(says_so(&second).await);
    app.post(&format!("{second}/discord/delete"), &[]).await;
    assert!(!says_so(&second).await);
}

#[tokio::test]
async fn only_who_can_fix_it_hears_that_the_webhook_was_deleted() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let settings = format!("{squad}/settings");
    let invite = invite_path(&app.page_as(&owner, &settings).await.1);
    app.post_as(&friend, &invite, &[]).await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    let form = [("webhook", url.as_str())];
    app.post_as(&owner, &format!("{squad}/discord"), &form)
        .await;
    let hook = zesquad_core::discord::Webhook::parse(&url).unwrap();
    zesquad::db::forget_webhook(&app.db().await, &hook)
        .await
        .unwrap();

    let gone = "the webhook was deleted";
    for page in [&squad, &settings] {
        assert!(app.page_as(&owner, page).await.1.contains(gone));
        assert!(!app.page_as(&friend, page).await.1.contains(gone));
    }
    assert!(!app.get(&squad).await.1.contains(gone));
}

#[tokio::test]
async fn a_thread_deleted_in_discord_leaves_the_webhook() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let url = format!(
        "https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}?thread_id={WEBHOOK_ID}"
    );
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.fake
        .discord_error
        .store(UNKNOWN_CHANNEL, Ordering::SeqCst);
    app.add(&squad, "Brena-Ashvale", "").await;
    for _ in 0..100 {
        if app.fake.discord_refused.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(app.fake.discord_refused.load(Ordering::SeqCst), 1);
    // The next post is tried again.
    app.fake.discord_error.store(0, Ordering::SeqCst);
    app.add(&squad, "Corin-Ashvale", "").await;
    assert!(app.discord_messages(2).await[1].contains("Corin Ashvale"));
    let (_, page) = app.get(&format!("{squad}/settings")).await;
    assert!(page.contains("Posting to Discord"), "{page}");
}

#[tokio::test]
async fn only_working_discord_webhooks_are_kept() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    for (url, says) in [
        (
            "https://evil.example/api/webhooks/1/x",
            "isn&#39;t a Discord webhook URL",
        ),
        ("not a url", "isn&#39;t a Discord webhook URL"),
        (
            &*format!("https://discord.com/api/webhooks/{DELETED_WEBHOOK}/{WEBHOOK_TOKEN}"),
            "Discord didn&#39;t take a message",
        ),
    ] {
        let r = app
            .post(&format!("{squad}/discord"), &[("webhook", url)])
            .await;
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "{url}");
        let page = r.text().await.unwrap();
        assert!(page.contains(says), "{url}: {page}");
        assert!(page.contains("Post to Discord"), "{page}");
        // The browser goes to the field, with the error under it; the URL may be a secret.
        let field = page.split("<input name=\"webhook\"").nth(1).unwrap();
        let field = field.split('>').next().unwrap();
        assert!(field.ends_with(" autofocus"), "{field}");
        assert!(
            field.contains("aria-describedby=\"discord-error\""),
            "{field}"
        );
        assert!(page.contains("id=\"discord-error\""), "{page}");
        assert!(!page.contains(url), "{page}");
    }
    assert_eq!(app.fake.discord_messages(), Vec::<String>::new());
    let (_, page) = app.get(&format!("{squad}/settings")).await;
    assert!(!page.contains(" autofocus"), "only after an error: {page}");
}

#[tokio::test]
async fn polling_leaves_the_box_for_adding_alone() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let held = app.fake.gate.write().await;
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "Aldric-Thornwood"), ("tags", "")],
        )
        .await;
    assert!(roster.contains("Looking up on the Armory"), "{roster}");
    // Only the list asks for itself and is swapped, so the poll can't take what someone is
    // typing above it. What's in the list doesn't inherit the poll's `hx-select`: the forms'
    // answers replace the whole roster.
    let (above, list) = roster.split_once("<div id=\"roster-list\"").unwrap();
    assert!(above.contains("placeholder=\"Name-Surname\""), "{above}");
    assert!(!above.contains("hx-get="), "{above}");
    let (attributes, rows) = list.split_once('>').unwrap();
    for attribute in [
        &*format!("hx-get=\"{squad}/roster\""),
        "hx-select=\"#roster-list\"",
        "hx-trigger=\"every 3s\"",
        "hx-disinherit=\"hx-select\"",
    ] {
        assert!(attributes.contains(attribute), "{attribute}: {attributes}");
    }
    assert!(rows.contains("hx-target=\"#roster\""), "{rows}");
    // The scripts that keep polls and forms out of each other's way, and the keyboard where it
    // was, are on the page.
    let (_, page) = app.get(&squad).await;
    assert!(page.contains("/roster.js\""), "{page}");
    assert!(page.contains("/keyboard.js\""), "{page}");
    let (_, polled) = app.get(&format!("{squad}/roster")).await;
    assert!(polled.contains("<div id=\"roster-list\""), "{polled}");

    // Nothing pending, nothing to ask for.
    drop(held);
    let page = app.wait_for(&squad, "Level 26").await;
    assert!(page.contains("<div id=\"roster-list\">"), "{page}");
}

#[tokio::test]
async fn armory_details_stay_while_refreshing_and_after_a_failure() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let refresh = format!("{squad}/characters/{}/refresh", member_id(&page, 0));

    let held = app.fake.gate.write().await;
    app.post(&refresh, &[]).await;
    let (_, page) = app.get(&squad).await;
    assert!(
        page.contains("Updating from the Armory") && page.contains("Level 26"),
        "{page}"
    );
    app.fake.down.store(true, Ordering::SeqCst);
    drop(held);

    let page = app.wait_for(&squad, "what it said before").await;
    assert!(page.contains("Couldn't reach the Armory"), "{page}");
    for shown in ["Level 26", "Rogue", "Order of the Lantern"] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    let (_, character) = app.get(&character_page(&page, 0)).await;
    for shown in [
        "Couldn't reach the Armory",
        "what it said before",
        "Red Defias Mask",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
}

#[tokio::test]
async fn updated_says_when_the_details_came_not_when_they_were_last_asked_for() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let refresh = format!("{squad}/characters/{}/refresh", member_id(&page, 0));
    let path = character_page(&page, 0);
    three_days_pass(&app.db().await).await;

    // An outage, then a 404: asked just now, but what's shown is as old as before.
    for (fails, says) in [
        (&app.fake.down, "Couldn't reach the Armory (just now)"),
        (
            &app.fake.gone,
            "Not on the Armory right now (checked just now)",
        ),
    ] {
        fails.store(true, Ordering::SeqCst);
        app.post(&refresh, &[]).await;
        let page = app.wait_for(&squad, says).await;
        assert!(page.contains(">updated 3 days ago</span>"), "{page}");
        let (_, character) = app.get(&path).await;
        assert!(character.contains("updated 3 days ago"), "{character}");
        fails.store(false, Ordering::SeqCst);
    }

    // The next answer is a new one.
    app.post(&refresh, &[]).await;
    app.wait_for(&squad, ">updated just now</span>").await;
}

#[tokio::test]
async fn the_age_of_details_from_before_is_known_only_where_the_last_try_worked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zesquad.db");
    // As it was before migration 0027 kept when the Armory last answered.
    let old = database_before(27, &path).await;
    sqlx::query(
        "INSERT INTO armory (region, char_key, status, fetched_at) VALUES
             ('eu', 'aldric-thornwood', 'found', 100), ('eu', 'brena-ashvale', 'failed', 100),
             ('eu', 'corin-ashvale', 'not_found', 100), ('eu', 'dorin-ashvale', 'pending', NULL)",
    )
    .execute(&old)
    .await
    .unwrap();
    old.close().await;
    let db = zesquad::db::open(&path, Region::Eu).await.unwrap();
    let known: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT char_key, answered_at FROM armory ORDER BY char_key")
            .fetch_all(&db)
            .await
            .unwrap();
    let known: Vec<Option<i64>> = known.into_iter().map(|(_, at)| at).collect();
    assert_eq!(known, [Some(100), None, None, None]);
}

/// Everything asked of the Armory so far was three days ago.
async fn three_days_pass(db: &sqlx::SqlitePool) {
    sqlx::query(
        "UPDATE armory SET fetched_at = fetched_at - 259200, answered_at = answered_at - 259200",
    )
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn armory_details_stay_when_the_armory_no_longer_finds_a_character() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    // One it never knew, for the order: without details, those go last.
    app.add(&squad, "Abel-Unknown", "").await;
    app.wait_for(&squad, "check the spelling").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    let path = character_page(&page, 0);
    // The card shows the render, which is kept a moment after the level is stored.
    let character = app.wait_for(&path, "/looks/").await;
    let card = og_image(&character);
    three_days_pass(&app.db().await).await;

    app.fake.gone.store(true, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    app.wait_for(&squad, "Not on the Armory right now").await;
    let (_, page) = app.get(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Abel"], "{page}");
    let row = page.split("id=\"member-").nth(1).unwrap();
    for shown in [
        "Level 26",
        "Rogue",
        "Order of the Lantern",
        "what it said before",
        ">updated 3 days ago</span>",
        // It may have another name now.
        &format!("action=\"{squad}/characters/{member}/name\""),
    ] {
        assert!(row.contains(shown), "missing {shown:?} in {row}");
    }
    for hidden in [
        "check the spelling",
        // Blizzard's own page has nothing to show either.
        "/armory/character/",
    ] {
        assert!(!row.contains(hidden), "{hidden:?} in {row}");
    }
    // Its automatic tags still filter the roster.
    let (_, rogues) = app.get(&format!("{squad}?tag=rogue")).await;
    assert_eq!(member_names(&rogues), ["Aldric"], "{rogues}");

    let (_, character) = app.get(&path).await;
    for shown in [
        "Not on the Armory right now",
        "what it said before",
        "Red Defias Mask",
        "Added to Raiders at level 26",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
    assert_eq!(og_image(&character), card, "the same preview card");
}

#[tokio::test]
async fn a_429_leaves_characters_for_a_later_round() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.fake.limited.store(true, Ordering::SeqCst);
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.lookups(1).await;
    app.fake.limited.store(false, Ordering::SeqCst);

    // Nothing was refused but the time: it's still being looked up, and once the second asked
    // for has passed the next round has it. Refreshing another character starts a round.
    app.add(&squad, "Brena-Ashvale", "").await;
    let (_, page) = app.get(&squad).await;
    let other = member_id(&page, 1);
    for _ in 0..100 {
        let (_, page) = app.get(&squad).await;
        assert!(!page.contains("Couldn't reach the Armory"), "{page}");
        if page.contains("Level 26") {
            return;
        }
        app.post(&format!("{squad}/characters/{other}/refresh"), &[])
            .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never looked up again");
}

/// Everything the Armory said so far was 31 days ago.
async fn a_month_passes(db: &sqlx::SqlitePool) {
    sqlx::raw_sql(
        "UPDATE armory SET fetched_at = fetched_at - 2678400, answered_at = answered_at - 2678400;
         UPDATE armory_snapshots SET fetched_at = fetched_at - 2678400;
         UPDATE armory_renders SET fetched_at = fetched_at - 2678400;
         UPDATE guilds SET fetched_at = fetched_at - 2678400;
         UPDATE characters SET added_at = added_at - 2678400, history_from = history_from - 2678400;",
    )
    .execute(db)
    .await
    .unwrap();
}

/// How many documents, snapshots and looks are stored, of every character.
async fn armory_rows(db: &sqlx::SqlitePool) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM armory_documents), (SELECT COUNT(*) FROM armory_snapshots),
                (SELECT COUNT(*) FROM armory_renders)",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn armory_data_is_deleted_a_month_after_the_last_answer() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "tank").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let refresh = format!("{squad}/characters/{}/refresh", member_id(&page, 0));
    let path = character_page(&page, 0);
    app.wait_for(&path, "/looks/").await;
    app.discord_messages(2).await;
    let db = app.db().await;

    // The Armory stops finding it: everything stays for now.
    app.fake.gone.store(true, Ordering::SeqCst);
    app.post(&refresh, &[]).await;
    app.wait_for(&squad, "Not on the Armory right now").await;
    let (documents, snapshots, renders) = armory_rows(&db).await;
    assert!(documents > 0 && snapshots > 0 && renders > 0);

    // Still nothing a month later. The page was just shown, so what it keeps in memory has to
    // go too; the name and the tag are the squad's own.
    a_month_passes(&db).await;
    app.post(&refresh, &[]).await;
    let page = app.wait_for(&squad, "check the spelling").await;
    assert!(page.contains("Aldric") && page.contains("tank"), "{page}");
    assert!(!page.contains("Level 26"), "{page}");
    let (_, character) = app.get(&path).await;
    assert!(!character.contains("/looks/"), "{character}");
    assert!(!character.contains("Red Defias Mask"), "{character}");
    assert_eq!(armory_rows(&db).await, (0, 0, 0));

    // Back again, it starts over: what happened meanwhile isn't news.
    app.fake.gone.store(false, Ordering::SeqCst);
    app.fake.level.store(40, Ordering::SeqCst);
    app.post(&refresh, &[]).await;
    let page = app.wait_for(&squad, "Level 40").await;
    assert!(!page.contains("this week"), "{page}");
    app.wait_for(&path, "/looks/").await;
    app.fake.level.store(41, Ordering::SeqCst);
    app.post(&refresh, &[]).await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 41"
    );
}

#[tokio::test]
async fn armory_data_of_a_character_no_squad_has_is_deleted_after_a_month() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    app.wait_for(&character_page(&page, 0), "/looks/").await;
    app.post(
        &format!("{squad}/characters/{}/delete", member_id(&page, 0)),
        &[],
    )
    .await;
    let db = app.db().await;
    assert!(armory_rows(&db).await.0 > 0, "kept for now");
    a_month_passes(&db).await;
    // Adding someone else starts a round.
    app.add(&squad, "Brena-Ashvale", "").await;
    for _ in 0..100 {
        if armory_rows(&db).await == (0, 0, 0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(armory_rows(&db).await, (0, 0, 0));
    let left: Vec<String> = sqlx::query_scalar("SELECT char_key FROM armory")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(left, ["brena-ashvale"], "not even its name stays");
}

#[tokio::test]
async fn a_character_that_still_answers_after_a_month_keeps_its_history() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let path = character_page(&page, 0);
    app.wait_for(&path, "/looks/").await;
    let db = app.db().await;
    // Guilds come last in a round, so once one is there, the round is past its deleting.
    let guild = format!("/g/eu/{GUILD}");
    app.get(&guild).await;
    app.wait_for(&guild, "Brannoc").await;
    let before = armory_rows(&db).await;
    let guild_lookups = app.fake.guild_lookups.load(Ordering::SeqCst);
    // As if the server had been off for a month: it asks again before it deletes.
    a_month_passes(&db).await;
    app.fake.level.store(27, Ordering::SeqCst);
    app.add(&squad, "Brena-Ashvale", "").await;
    app.wait_for(&squad, "Level 27").await;
    let page = app.wait_for(&path, "Reached level 27").await;
    assert!(page.contains("Added to Raiders at level 26"), "{page}");
    for _ in 0..100 {
        if app.fake.guild_lookups.load(Ordering::SeqCst) > guild_lookups {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(app.fake.guild_lookups.load(Ordering::SeqCst) > guild_lookups);
    let after = armory_rows(&db).await;
    assert_eq!((after.0, after.2), (before.0, before.2));
    assert!(after.1 > before.1, "{after:?}");
}

#[tokio::test]
async fn armory_data_without_a_last_answer_goes_by_its_newest_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let db = zesquad::db::open(&dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO armory (region, char_key, status, fetched_at, answered_at) VALUES
             ('eu', 'old-snapshot', 'failed', 500, NULL),
             ('eu', 'new-snapshot', 'failed', 500, NULL),
             ('eu', 'old-answer', 'not_found', 500, 99),
             ('eu', 'new-answer', 'found', 100, 100),
             ('eu', 'never-answered', 'not_found', 50, NULL);
         INSERT INTO armory_snapshots (region, char_key, endpoint, fetched_at, body) VALUES
             ('eu', 'old-snapshot', 'summary', 50, '{}'), ('eu', 'old-snapshot', 'summary', 99, '{}'),
             ('eu', 'new-snapshot', 'summary', 50, '{}'), ('eu', 'new-snapshot', 'summary', 100, '{}'),
             ('eu', 'old-answer', 'summary', 50, '{}'), ('eu', 'new-answer', 'summary', 50, '{}');",
    )
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(zesquad::db::expire_armory(&db, 100).await.unwrap(), 2);
    assert_eq!(zesquad::db::expire_armory(&db, 100).await.unwrap(), 0);
    let kept: Vec<(String, i64)> = sqlx::query_as(
        "SELECT char_key, (SELECT COUNT(*) FROM armory_snapshots s WHERE s.char_key = a.char_key)
         FROM armory a ORDER BY char_key",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    let kept: Vec<(&str, i64)> = kept.iter().map(|(k, n)| (k.as_str(), *n)).collect();
    assert_eq!(
        kept,
        [
            ("never-answered", 0),
            ("new-answer", 1),
            ("new-snapshot", 2)
        ]
    );
}

#[tokio::test]
async fn a_form_post_returns_to_the_same_filter() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let r = app
        .post(
            &format!("{squad}/characters"),
            &[
                ("character", "Aldric-Thornwood"),
                ("tags", "Main tank"),
                ("filter", "Main TANK"),
            ],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("{squad}?tag=main%20tank")
    );
}

/// The members' names on a page, in order.
fn member_names(page: &str) -> Vec<&str> {
    page.split("<h2 class=\"name\">")
        .skip(1)
        .filter_map(|s| s.split('>').nth(1)?.split(' ').next())
        .collect()
}

#[tokio::test]
async fn the_roster_sorts_and_sums_up() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Zora-Unknown", "raid").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.add(&squad, "Bryn-Unknown", "").await;
    app.wait_for(&squad, "Night Elf").await;
    app.wait_for(&squad, "Not on the Armory").await;

    // By level unless asked otherwise; characters the Armory doesn't know go last, whatever
    // the sort, and among them the same order.
    let (_, page) = app.get(&squad).await;
    assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"], "{page}");
    assert!(
        page.contains("class=\"segment on\" aria-current=\"true\">Level<"),
        "{page}"
    );
    assert!(!page.contains(">added<"), "{page}");
    assert!(
        page.contains("3 characters · 1 at level 26 · 1 Alliance"),
        "{page}"
    );
    let (_, page) = app.get(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"]);
    let (_, page) = app.get(&format!("{squad}?sort=last-played")).await;
    assert!(
        page.contains("aria-current=\"true\">Last played<"),
        "{page}"
    );
    // An unknown sort, or the one there used to be, is the default rather than an error.
    assert!(!page.contains(">item level<"), "{page}");
    for old in ["nonsense", "added", "item-level"] {
        let (status, page) = app.get(&format!("{squad}?sort={old}")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"]);
    }

    // Filter and sort together: the summary counts what's shown, links keep both.
    let (_, page) = app.get(&format!("{squad}?tag=raid&sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Zora"]);
    assert!(page.contains("2 of 3 characters"), "{page}");
    assert!(
        page.contains(&format!("href=\"{squad}?sort=name\"")),
        "{page}"
    );
    assert!(
        page.contains(&format!("href=\"{squad}?tag=raid\"")),
        "{page}"
    );

    // A form posted from that view comes back to it, on its own and through htmx.
    let id = member_id(&page, 0);
    let view = [("filter", "raid"), ("sort", "name")];
    let r = app
        .post(&format!("{squad}/characters/{id}/refresh"), &view)
        .await;
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("{squad}?tag=raid&sort=name")
    );
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/tags"),
            &[("tags", "alt"), view[0], view[1]],
        )
        .await;
    assert_eq!(member_names(&roster), ["Aldric", "Zora"]);
    assert!(roster.contains("name=\"sort\" value=\"name\""), "{roster}");
}

#[tokio::test]
async fn characters_the_armory_does_not_know_go_last() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Abel-Unknown", "").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.wait_for(&squad, "Night Elf").await;
    app.wait_for(&squad, "Not on the Armory").await;
    // Even sorted by name, where Abel would come first.
    let (_, page) = app.get(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Abel"], "{page}");
}

#[tokio::test]
async fn an_empty_squad_has_no_summary() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("Sort by"), "{page}");
}

#[tokio::test]
async fn bad_input_is_explained_and_kept() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;

    let (status, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "Aldric"), ("tags", "raid")],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "htmx only swaps 2xx responses");
    assert!(roster.starts_with("<section id=\"roster\""), "{roster}");
    assert!(
        roster.contains("id=\"add-error\">Check “Aldric”: enter the character as Name-Surname.<"),
        "{roster}"
    );
    assert!(
        roster.contains("value=\"Aldric\" placeholder=\"Name-Surname\" required autocomplete=\"off\" aria-invalid=\"true\" aria-describedby=\"add-error\""),
        "keeps what was typed, marked for screen readers: {roster}"
    );
    // While it sends, its button is off.
    assert!(
        roster.contains("hx-disabled-elt=\"find button\""),
        "{roster}"
    );
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "Aldric-Thornwood"), ("tags", &"x".repeat(33))],
        )
        .await;
    assert!(
        roster.contains("Check the tags: tags are at most 32 characters."),
        "{roster}"
    );
    assert!(
        roster
            .contains("autocomplete=\"off\" aria-invalid=\"true\" aria-describedby=\"add-error\">"),
        "the tags field this time: {roster}"
    );

    let r = app.add(&squad, "A-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.text().await.unwrap().contains("2 to 24 letters"));

    app.add(&squad, "Aldric-Thornwood", "").await;
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "aldric thornwood")],
        )
        .await;
    assert!(
        roster.contains("Aldric-Thornwood is already in this squad"),
        "{roster}"
    );
}

#[tokio::test]
async fn tags_filter_the_roster() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "Raid, Main tank").await;
    app.add(&squad, "Bryn-Ashvale", "alts").await;

    let (_, all) = app.get(&squad).await;
    assert!(all.contains("Aldric") && all.contains("Bryn"));
    let (_, raid) = app.get(&format!("{squad}?tag=RAID")).await;
    assert!(raid.contains("Aldric") && !raid.contains("Bryn"), "{raid}");
    let (_, tank) = app.get(&format!("{squad}?tag=main%20tank")).await;
    assert!(tank.contains("Aldric") && !tank.contains("Bryn"));
    let (_, none) = app.get(&format!("{squad}?tag=healer")).await;
    assert!(none.contains("No one has that tag"));
}

#[tokio::test]
async fn tagging_and_untagging() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);

    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/tags"),
            &[("tags", "Healer, raid")],
        )
        .await;
    assert!(
        roster.contains(">Healer<") && roster.contains(">raid<"),
        "{roster}"
    );

    let (_, roster) = app
        .htmx(&format!("{squad}/characters/{id}/tags/healer/delete"), &[])
        .await;
    assert!(
        !roster.contains(">Healer<") && roster.contains(">raid<"),
        "{roster}"
    );
}

/// The members part of a page, below the tag filter and colours.
fn members(page: &str) -> &str {
    page.split_once("<ul class=\"members\">")
        .map_or("", |(_, m)| m)
}

/// The chip for a tag on the first character that has it, from its opening tag to the end of
/// its link.
fn chip<'a>(page: &'a str, label: &str) -> Option<&'a str> {
    let page = members(page);
    let end = page.find(&format!(">{label}</a>"))?;
    let start = page[..end].rfind("class=\"chip tag")?;
    Some(&page[start..end])
}

/// The filter's part for the Armory's tags, folded away under the squad's own.
fn armory_filters(page: &str) -> &str {
    page.split_once("<details class=\"more-filters\"")
        .and_then(|(_, rest)| rest.split_once("</details>"))
        .map_or("", |(filters, _)| filters)
}

#[tokio::test]
async fn armory_data_tags_characters_automatically() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid, rogue").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    let page = app.wait_for(&squad, "Night Elf").await;

    // The Armory's tags filter the roster, grouped by what they say, apart from typed ones.
    let filters = armory_filters(&page);
    for (group, label, key) in [
        ("Class", "Rogue", "rogue"),
        ("Spec", "Combat", "combat"),
        ("Race", "Night Elf", "night%20elf"),
        ("Faction", "Alliance", "alliance"),
        ("Profession", "Skinning", "skinning"),
        ("Profession", "Cooking", "cooking"),
    ] {
        assert!(filters.contains(&format!("<dt>{group}</dt>")), "{filters}");
        assert!(
            filters.contains(&format!("href=\"{squad}?tag={key}\"")),
            "{label} in {filters}"
        );
    }
    assert!(
        filters.contains("style=\"--tag: #fff569; --tag-text: #000000\">Rogue<"),
        "class tags start in the class colour: {filters}"
    );
    assert!(
        page.contains(
            "<summary>From the Armory: class, spec, race, faction and profession</summary>"
        ),
        "{page}"
    );
    assert!(
        !filters.contains(">raid<"),
        "typed tags stay in the first row: {filters}"
    );

    // On the character, the line already says them: its words filter, and they aren't chips.
    let members = members(&page);
    assert!(
        members.contains(&format!(
            "<a href=\"{squad}?tag=rogue\" class=\"word class\">Rogue</a>"
        )),
        "{members}"
    );
    assert!(
        members.contains(&format!(
            "<a href=\"{squad}?tag=night%20elf\" class=\"word\">Night Elf</a>"
        )),
        "{members}"
    );
    assert!(
        chip(&page, "Rogue").is_none(),
        "typed and automatic shown once, as the line"
    );
    assert!(chip(&page, "Combat").is_none(), "{members}");
    assert!(
        !page.contains("/tags/rogue/delete"),
        "automatic tags can't be removed"
    );
    assert!(page.contains("/tags/raid/delete"), "typed ones can");

    let (_, filtered) = app.get(&format!("{squad}?tag=Skinning")).await;
    assert!(
        filtered.contains("Aldric") && !filtered.contains("Bryn"),
        "{filtered}"
    );
    assert!(
        filtered.contains("<details class=\"more-filters\" open>"),
        "filtering by one opens them: {filtered}"
    );
}

#[tokio::test]
async fn a_tag_keeps_its_first_spelling_across_the_squad() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let other = app.squad("Others").await;
    app.add(&squad, "Aldric-Thornwood", "Main Tank").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    app.add(&other, "Cora-Vale", "MAIN TANK").await;
    let (_, page) = app.get(&squad).await;
    let bryn = member_id(&page, 1);
    app.post(
        &format!("{squad}/characters/{bryn}/tags"),
        &[("tags", "main TANK")],
    )
    .await;

    let (_, page) = app.get(&squad).await;
    assert_eq!(
        members(&page).matches(">Main Tank</a>").count(),
        2,
        "both spelled the first way: {page}"
    );
    assert!(!page.contains("main TANK"), "{page}");
    assert!(
        app.get(&other).await.1.contains(">MAIN TANK</a>"),
        "other squads keep their own"
    );
}

#[tokio::test]
async fn the_roster_shows_levels_gained_this_week() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Night Elf").await;
    assert!(
        !page.contains("class=\"gain\""),
        "nothing gained yet: {page}"
    );

    app.fake.level.store(29, Ordering::SeqCst);
    let id = member_id(&page, 0);
    app.post(&format!("{squad}/characters/{id}/refresh"), &[])
        .await;
    let page = app.wait_for(&squad, "Level 29").await;
    assert!(
        page.contains(">+3 levels this week</span>"),
        "counted from when the squad added it: {page}"
    );
}

#[tokio::test]
async fn adding_a_character_says_so_by_the_form() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "aldric-thornwood"), ("tags", "")],
        )
        .await;
    assert!(
        roster.contains(
            "<p class=\"notice\" role=\"status\">Added Aldric Thornwood. Looking them up"
        ),
        "{roster}"
    );
    let (_, page) = app.get(&squad).await;
    assert!(
        !page.contains("class=\"notice\""),
        "only right after: {page}"
    );
}

/// The tag colours part of a squad's settings page.
fn colours(page: &str) -> &str {
    page.split_once("<div id=\"tag-colours\"")
        .and_then(|(_, rest)| {
            rest.split_once("<h2>Invite link</h2>")
                .map(|(c, _)| c)
                .or(Some(rest))
        })
        .unwrap_or("")
}

#[tokio::test]
async fn picking_and_resetting_tag_colours() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let other = app.squad("Others").await;
    app.add(&squad, "Aldric-Thornwood", "Raid, Mage").await;
    app.add(&other, "Aldric-Thornwood", "raid").await;
    let settings = format!("{squad}/settings");

    // Colours are picked on the settings page; the roster links there.
    let (_, page) = app.get(&squad).await;
    assert!(
        page.contains(&format!(
            "<a href=\"{settings}#tag-colours\" class=\"colours-link\">"
        )),
        "{page}"
    );
    assert!(
        !page.contains("type=\"color\""),
        "not on the roster: {page}"
    );
    let (_, page) = app.get(&settings).await;
    assert!(colours(&page).contains("<h3>Your tags</h3>"), "{page}");
    assert!(colours(&page).contains(">Set colour<"), "{page}");

    // Without htmx: a plain post and a redirect back to them.
    let r = app
        .post(
            &format!("{squad}/tags/raid/colour"),
            &[("colour", "#3FC7EB")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("{settings}#tag-colours")
    );
    let (_, page) = app.get(&squad).await;
    let raid = chip(&page, "Raid").unwrap();
    assert!(
        raid.contains("coloured") && raid.contains("--tag: #3fc7eb; --tag-text: #000000"),
        "{raid}"
    );
    let (_, page) = app.get(&settings).await;
    assert!(
        colours(&page).contains("type=\"color\" name=\"colour\" value=\"#3fc7eb\""),
        "{page}"
    );
    assert!(
        colours(&page).contains(">Reset<"),
        "a picked colour can be reset: {page}"
    );
    // keyboard.js finds the row again by its id once the colours are swapped in.
    assert!(colours(&page).contains("<li id=\"colour-raid\">"), "{page}");
    assert!(page.contains("/keyboard.js\""), "{page}");
    assert!(
        !app.get(&other).await.1.contains("#3fc7eb"),
        "colours are per squad"
    );

    // A class tag starts in its class colour, can be changed and goes back on reset.
    let mage = "--tag: #69ccf0";
    assert!(
        chip(&app.get(&squad).await.1, "Mage")
            .unwrap()
            .contains(mage)
    );
    app.post(
        &format!("{squad}/tags/mage/colour"),
        &[("colour", "#000000")],
    )
    .await;
    assert!(
        chip(&app.get(&squad).await.1, "Mage")
            .unwrap()
            .contains("--tag: #000000; --tag-text: #ffffff")
    );
    app.post(
        &format!("{squad}/tags/mage/colour"),
        &[("colour", "#000000"), ("reset", "1")],
    )
    .await;
    assert!(
        chip(&app.get(&squad).await.1, "Mage")
            .unwrap()
            .contains(mage)
    );

    // Resetting a tag that isn't a class leaves it uncoloured.
    app.post(&format!("{squad}/tags/raid/colour"), &[("reset", "1")])
        .await;
    assert!(
        !chip(&app.get(&squad).await.1, "Raid")
            .unwrap()
            .contains("coloured")
    );
}

#[tokio::test]
async fn a_bad_tag_colour_is_explained() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;

    // A bad colour is explained on the settings page; through htmx, with a 200 to be swapped in.
    let r = app
        .post(&format!("{squad}/tags/raid/colour"), &[("colour", "red")])
        .await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let (status, page) = app
        .htmx(&format!("{squad}/tags/raid/colour"), &[("colour", "red")])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        colours(&page).contains("pick a colour like #3fc7eb"),
        "{page}"
    );
    for colour in ["red", "#000000"] {
        let r = app
            .post(&format!("{squad}/tags/%20/colour"), &[("colour", colour)])
            .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "blank tag with {colour}");
    }
}

#[tokio::test]
async fn a_bad_tag_is_explained_on_its_row_and_the_good_ones_kept() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);
    let long = "x".repeat(33);
    let (status, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/tags"),
            &[("tags", &format!("raid, {long}"))],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        chip(&roster, "raid").is_some(),
        "the good one is added: {roster}"
    );
    let row = roster.split(&format!("id=\"member-{id}\"")).nth(1).unwrap();
    for shown in [
        "<details class=\"more\" open>",
        &format!("value=\"{long}\" aria-invalid=\"true\" aria-describedby=\"tags-error-{id}\""),
        "Not added: tags are at most 32 characters. The others were.",
    ] {
        assert!(row.contains(shown), "missing {shown:?} in {row}");
    }
    assert!(
        !roster
            .split("<ul class=\"members\">")
            .next()
            .unwrap()
            .contains("role=\"alert\""),
        "not above the roster: {roster}"
    );
    // Without htmx, the page comes back with the same.
    let r = app
        .post(&format!("{squad}/characters/{id}/tags"), &[("tags", &long)])
        .await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

/// `n` made-up tags as someone would type them: `<prefix>1, <prefix>2, …`.
fn many_tags(prefix: &str, n: usize) -> String {
    let tags: Vec<String> = (1..=n).map(|i| format!("{prefix}{i}")).collect();
    tags.join(", ")
}

/// How many typed tags the first character on a page shows, each with its button to remove it.
fn shown_tags(page: &str) -> usize {
    let first = members(page).split("</li>").next().unwrap();
    first.matches("aria-label=\"Remove tag ").count()
}

#[tokio::test]
async fn a_character_gets_at_most_30_tags() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;

    // Adding someone with too many adds nobody and keeps what was typed.
    let typed = many_tags("t", 31);
    let r = app.add(&squad, "Aldric-Thornwood", &typed).await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = r.text().await.unwrap();
    for shown in [
        "Check the tags: a character has at most 30 tags.",
        "value=\"Aldric-Thornwood\"",
        &format!("name=\"tags\" value=\"{typed}\""),
        "No characters yet",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }

    // Repeats and blanks don't count.
    let typed = format!("{}, , T1", many_tags("t", 28));
    let r = app.add(&squad, "Aldric-Thornwood", &typed).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (_, page) = app.get(&squad).await;
    assert_eq!(shown_tags(&page), 28, "{page}");

    // The same on its row, for too many in one go or together with those it has.
    let id = member_id(&page, 0);
    let tags = format!("{squad}/characters/{id}/tags");
    for typed in ["a, b, c", &many_tags("u", 31)] {
        let (status, roster) = app.htmx(&tags, &[("tags", typed)]).await;
        assert_eq!(status, StatusCode::OK, "htmx only swaps 2xx responses");
        let row = roster.split(&format!("id=\"member-{id}\"")).nth(1).unwrap();
        for shown in [
            "<details class=\"more\" open>",
            &format!("value=\"{typed}\" aria-invalid=\"true\""),
            "Not added: a character has at most 30 tags.<",
        ] {
            assert!(row.contains(shown), "missing {shown:?} in {row}");
        }
        assert_eq!(shown_tags(&roster), 28, "none of them added: {roster}");
        // Without htmx, the page comes back with the same.
        let r = app.post(&tags, &[("tags", typed)]).await;
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let page = r.text().await.unwrap();
        assert!(page.contains(&format!("value=\"{typed}\"")), "{page}");
    }

    // Up to the limit is fine, and so is a tag it already has.
    let (_, roster) = app.htmx(&tags, &[("tags", "a, b")]).await;
    assert_eq!(shown_tags(&roster), 30, "{roster}");
    let (_, roster) = app.htmx(&tags, &[("tags", "T1, a")]).await;
    assert!(!roster.contains("role=\"alert\""), "{roster}");
}

#[tokio::test]
async fn tags_added_at_the_same_time_stay_within_the_limit() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);
    let path = format!("{squad}/characters/{id}/tags");
    let (one, two) = (many_tags("a", 20), many_tags("b", 20));
    let (one, two) = ([("tags", one.as_str())], [("tags", two.as_str())]);
    let (one, two) = tokio::join!(app.post(&path, &one), app.post(&path, &two));
    let mut statuses = [one.status(), two.status()];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::SEE_OTHER, StatusCode::UNPROCESSABLE_ENTITY]
    );
    assert_eq!(shown_tags(&app.get(&squad).await.1), 20);
}

#[tokio::test]
async fn a_character_with_more_tags_than_the_limit_keeps_them() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);
    // Tagged before there was a limit.
    let db = app.db().await;
    for i in 1..=40 {
        sqlx::query("INSERT INTO character_tags (character_id, tag_key, label) VALUES (?, ?, ?)")
            .bind(id.parse::<i64>().unwrap())
            .bind(format!("t{i}"))
            .bind(format!("T{i}"))
            .execute(&db)
            .await
            .unwrap();
    }
    assert_eq!(shown_tags(&app.get(&squad).await.1), 40);

    let path = format!("{squad}/characters/{id}/tags");
    let (_, roster) = app.htmx(&path, &[("tags", "raid")]).await;
    assert!(
        roster.contains("Not added: a character has at most 30 tags."),
        "{roster}"
    );
    assert_eq!(shown_tags(&roster), 40, "none lost: {roster}");
    let (_, roster) = app.htmx(&path, &[("tags", "t1")]).await;
    assert!(!roster.contains("role=\"alert\""), "has it: {roster}");
    let (_, roster) = app.htmx(&format!("{path}/t1/delete"), &[]).await;
    assert_eq!(shown_tags(&roster), 39, "{roster}");
}

#[tokio::test]
async fn a_misspelled_name_is_fixed_and_keeps_its_tags() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    app.add(&squad, "Aldric-Thornwod", "raid, tank").await;
    let page = app.wait_for(&squad, "Not on the Armory").await;
    // Its Details offers to fix the name.
    let n = member_names(&page)
        .iter()
        .position(|name| *name == "Aldric")
        .unwrap();
    let id = member_id(&page, n);
    let link = character_page(&page, n);
    assert!(
        page.contains(&format!("action=\"{squad}/characters/{id}/name\"")),
        "{page}"
    );
    assert!(page.contains("value=\"Aldric-Thornwod\""), "{page}");

    // A name that isn't one, or one the squad has, is explained by the form, as typed.
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/name"),
            &[("character", "Aldric")],
        )
        .await;
    assert!(
        roster.contains("aria-describedby=\"name-error-"),
        "{roster}"
    );
    assert!(roster.contains("value=\"Aldric\""), "{roster}");
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/name"),
            &[("character", "bryn-ashvale")],
        )
        .await;
    assert!(
        roster.contains("Bryn-Ashvale is already in this squad"),
        "{roster}"
    );

    let r = app
        .post(
            &format!("{squad}/characters/{id}/name"),
            &[("character", "aldric-thornwood")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let page = app.wait_for(&squad, "Night Elf").await;
    assert_eq!(
        character_page(&page, 0),
        link,
        "same page, now first by level"
    );
    let (_, character) = app.get(&link).await;
    assert!(
        character.contains("Aldric <span class=\"surname\">Thornwood</span>"),
        "{character}"
    );
    for tag in ["raid", "tank"] {
        assert!(chip(&page, tag).is_some(), "{tag} kept: {page}");
    }
}

#[tokio::test]
async fn removing_a_character() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);
    let r = app
        .post(&format!("{squad}/characters/{id}/delete"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert!(app.get(&squad).await.1.contains("No characters yet"));
}

#[tokio::test]
async fn squads_dont_touch_each_others_characters() {
    let app = app(false).await;
    let ours = app.squad("Ours").await;
    let theirs = app.squad("Theirs").await;
    app.add(&theirs, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&theirs).await.1, 0);
    app.post(&format!("{ours}/characters/{id}/delete"), &[])
        .await;
    app.post(
        &format!("{ours}/characters/{id}/tags"),
        &[("tags", "hacked")],
    )
    .await;
    let (_, page) = app.get(&theirs).await;
    assert!(page.contains("Aldric") && !page.contains("hacked"));
}

#[tokio::test]
async fn without_credentials_names_and_tags_still_work() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let (_, page) = app.get(&squad).await;
    assert!(page.contains("Armory lookups are off"));
    assert!(page.contains("Aldric") && page.contains(">raid<"));
    assert!(!page.contains("hx-trigger=\"every"), "nothing to poll for");
}

// ---- password ----

const PASSWORD: &str = "correct horse";

/// Logs in and returns the session cookie (`name=value`).
async fn log_in(app: &App, password: &str, next: &str) -> reqwest::Response {
    app.post("/login", &[("password", password), ("next", next)])
        .await
}

fn session(r: &reqwest::Response) -> String {
    r.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn with_a_password_everything_but_health_and_static_needs_a_login() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = app
        .http
        .get(format!("{}/s/abc?tag=raid", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        r.headers()[header::LOCATION],
        "/login?next=%2Fs%2Fabc%3Ftag%3Draid"
    );
    assert_eq!(
        app.post("/squads", &[("name", "x")]).await.status(),
        StatusCode::SEE_OTHER
    );
    // Unknown paths too, so they don't reveal what exists.
    for path in ["/nope", "/loginx"] {
        let r = app
            .http
            .get(format!("{}{path}", app.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::SEE_OTHER, "{path}");
    }

    assert_eq!(app.get("/healthz").await.0, StatusCode::OK);
    assert_eq!(app.get("/version").await.0, StatusCode::OK);
    let (status, login) = app.get("/login?next=/s/abc").await;
    assert_eq!(status, StatusCode::OK);
    assert!(login.contains("type=\"password\"") && login.contains("value=\"/s/abc\""));
    let css = login
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.ends_with("style.css")))
        .unwrap();
    assert_eq!(app.get(css).await.0, StatusCode::OK);
}

#[tokio::test]
async fn the_right_password_logs_in_and_back_to_where_you_were() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = log_in(&app, PASSWORD, "/?from=login").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/?from=login");
    let set_cookie = r.headers()[header::SET_COOKIE].to_str().unwrap().to_owned();
    assert!(
        set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Lax"),
        "{set_cookie}"
    );
    let cookie = session(&r);

    let page = app
        .http
        .get(format!("{}/", app.base))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.text().await.unwrap().contains("Log out"));

    let created = app
        .http
        .post(format!("{}/squads", app.base))
        .header(header::COOKIE, &cookie)
        .form(&[("name", "Raiders")])
        .send()
        .await
        .unwrap();
    assert!(
        created.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/s/")
    );
}

#[tokio::test]
async fn a_wrong_password_or_cookie_gets_nowhere() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = log_in(&app, "Correct horse", "/").await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    assert!(r.headers().get(header::SET_COOKIE).is_none());
    assert!(r.text().await.unwrap().contains("not the password"));

    let forged = app
        .http
        .get(format!("{}/", app.base))
        .header(header::COOKIE, "zesquad_session=00ff")
        .send()
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn login_only_redirects_within_the_site() {
    let app = app_with(false, Some(PASSWORD)).await;
    // Browsers drop the tab and newline, which would leave //evil.example.
    for next in [
        "https://evil.example/",
        "/\t/evil.example",
        "/\n/evil.example",
    ] {
        let r = log_in(&app, PASSWORD, next).await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER, "{next:?}");
        assert_eq!(r.headers()[header::LOCATION], "/", "{next:?}");
    }
}

#[tokio::test]
async fn without_a_password_login_still_only_redirects_within_the_site() {
    let app = app(false).await;
    for next in ["/%09/evil.example", "/%0A/evil.example", "/%5Cevil.example"] {
        let r = app
            .http
            .get(format!("{}/login?next={next}", app.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::SEE_OTHER, "{next}");
        assert_eq!(r.headers()[header::LOCATION], "/", "{next}");
    }
}

#[tokio::test]
async fn htmx_requests_without_a_session_are_sent_to_the_login_page() {
    let app = app_with(false, Some(PASSWORD)).await;
    // Back to the page htmx was on, not the form's endpoint or the polled fragment.
    let r = app
        .http
        .post(format!("{}/s/abc/characters", app.base))
        .header("HX-Request", "true")
        .header("HX-Current-URL", format!("{}/s/abc?tag=raid", app.base))
        .form(&[("character", "Aldric-Thornwood")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.headers()["hx-redirect"],
        "/login?next=%2Fs%2Fabc%3Ftag%3Draid"
    );
    let r = app
        .http
        .get(format!("{}/s/abc/roster", app.base))
        .header("HX-Request", "true")
        .header("HX-Current-URL", format!("{}/s/abc", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-redirect"], "/login?next=%2Fs%2Fabc");

    // Without the header, the front page: the endpoint itself isn't a page.
    let r = app
        .http
        .post(format!("{}/s/abc/characters", app.base))
        .header("HX-Request", "true")
        .form(&[("character", "Aldric-Thornwood")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["hx-redirect"], "/login?next=%2F");
}

#[tokio::test]
async fn a_form_post_without_a_session_returns_to_the_page_it_came_from() {
    let app = app_with(false, Some(PASSWORD)).await;
    let post = |referer: Option<String>| {
        let mut r = app
            .http
            .post(format!("{}/s/abc/characters", app.base))
            .form(&[("character", "Aldric-Thornwood")]);
        if let Some(referer) = referer {
            r = r.header(header::REFERER, referer);
        }
        r.send()
    };
    let r = post(Some(format!("{}/s/abc", app.base))).await.unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2Fs%2Fabc");
    let r = post(None).await.unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2F");
    // Only the path of a Referer counts, and it must pass the same-site check.
    let r = post(Some("https://evil.example/%09/x".into()))
        .await
        .unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/login?next=%2F%2509%2Fx");
}

#[tokio::test]
async fn logging_out_clears_the_session() {
    let app = app_with(false, Some(PASSWORD)).await;
    let r = app.post("/logout", &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert!(
        r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
}

#[tokio::test]
async fn without_a_password_there_is_no_login() {
    let app = app(false).await;
    assert_eq!(app.get("/").await.0, StatusCode::OK);
    assert!(!app.get("/").await.1.contains("Log out"));
    let r = app
        .http
        .get(format!("{}/login?next=/s/x", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/s/x");
}

// ---- auction prices ----

// ---- logging in with Battle.net ----

/// The cookie named `name` that a response sets, as `name=value`.
fn set_cookie(r: &reqwest::Response, name: &str) -> Option<String> {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with(&format!("{name}=")))
        .map(|v| v.split(';').next().unwrap().to_owned())
}

/// A started login: the login cookie and the `state` sent to Battle.net.
async fn start_login(app: &App, next: &str) -> (String, String) {
    let r = app
        .get_with(&format!("/auth/login?next={}", urlencode(next)), "")
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let to = reqwest::Url::parse(r.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    let query: std::collections::HashMap<_, _> = to.query_pairs().into_owned().collect();
    assert!(to.path().ends_with("/authorize"), "{to}");
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], CLIENT_ID);
    // Nothing but who you are.
    assert_eq!(query["scope"], "openid");
    assert_eq!(query["redirect_uri"], format!("{PUBLIC_URL}/auth/callback"));
    let set = r
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|v| v.starts_with("zesquad_login="))
        .unwrap();
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("; Secure"),
        "{set}"
    );
    (
        set_cookie(&r, "zesquad_login").unwrap(),
        query["state"].clone(),
    )
}

fn urlencode(s: &str) -> String {
    reqwest::Url::parse_with_params("http://x/", &[("v", s)])
        .unwrap()
        .query()
        .unwrap()
        .trim_start_matches("v=")
        .to_owned()
}

/// Logs in through the fake Battle.net and returns the session cookie.
async fn log_in_bnet(app: &App, next: &str) -> String {
    log_in_as(app, GOOD_CODE, next).await
}

/// Logs in as whoever `code` belongs to (`GOOD_CODE`, `FRIEND_CODE`, `STRANGER_CODE`).
async fn log_in_as(app: &App, code: &str, next: &str) -> String {
    let (cookie, state) = start_login(app, next).await;
    let r = app
        .get_with(
            &format!("/auth/callback?code={code}&state={state}"),
            &cookie,
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], next);
    // The login cookie is cleared.
    assert_eq!(set_cookie(&r, "zesquad_login").unwrap(), "zesquad_login=");
    set_cookie(&r, "zesquad_user").unwrap()
}

#[tokio::test]
async fn logging_in_with_battle_net() {
    let app = app_with_login(None).await;
    let (_, page) = app.get("/auctions?x=1").await;
    assert!(
        page.contains("href=\"/auth/login?next=%2Fauctions%3Fx%3D1\""),
        "{page}"
    );
    let (_, front) = app.get("/").await;
    assert!(front.contains("Log in with Battle.net") && !front.contains("Log out"));

    let session = log_in_bnet(&app, "/auctions?x=1").await;
    let page = app.get_with("/", &session).await.text().await.unwrap();
    assert!(
        page.contains("Testhero#1234") && page.contains("Log out"),
        "{page}"
    );
    assert!(!page.contains("Log in with Battle.net"), "{page}");

    // The database keeps the account and a hash of the session, never the token itself.
    let db = zesquad::db::open(&app.dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let token = session.strip_prefix("zesquad_user=").unwrap();
    let (users, stored): (i64, String) =
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM users), (SELECT token_hash FROM sessions)")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(users, 1);
    assert_ne!(stored, token);
    assert_eq!(stored, zesquad::login::hash(token));

    // Logging in again is the same account.
    log_in_bnet(&app, "/").await;
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(users, 1);

    // Logging out ends the session for good.
    let r = app
        .http
        .post(format!("{}/logout", app.base))
        .header(header::COOKIE, &session)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/");
    assert_eq!(set_cookie(&r, "zesquad_user").unwrap(), "zesquad_user=");
    let page = app.get_with("/", &session).await.text().await.unwrap();
    assert!(!page.contains("Testhero#1234"), "{page}");
}

#[tokio::test]
async fn sessions_last_a_month_and_are_extended_when_used() {
    let app = app_with_login(None).await;
    let session = log_in_bnet(&app, "/").await;
    let db = zesquad::db::open(&app.dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let expires = || async {
        sqlx::query_scalar::<_, i64>("SELECT expires_at FROM sessions")
            .fetch_one(&db)
            .await
            .unwrap()
            - zesquad::db::now()
    };
    let month = 30 * 86_400;
    assert!((month - 60..=month).contains(&expires().await));
    // Fresh sessions aren't touched on every request.
    let r = app.get_with("/", &session).await;
    assert!(set_cookie(&r, "zesquad_user").is_none());

    // In its second half, using it starts another month.
    sqlx::query("UPDATE sessions SET expires_at = ?")
        .bind(zesquad::db::now() + 86_400)
        .execute(&db)
        .await
        .unwrap();
    let r = app.get_with("/", &session).await;
    assert_eq!(set_cookie(&r, "zesquad_user").unwrap(), session);
    assert!(expires().await > month - 60);

    // An expired one is nobody.
    sqlx::query("UPDATE sessions SET expires_at = ?")
        .bind(zesquad::db::now() - 1)
        .execute(&db)
        .await
        .unwrap();
    let page = app.get_with("/", &session).await.text().await.unwrap();
    assert!(!page.contains("Testhero#1234"), "{page}");
}

/// Puts every session in its second half, so its next use renews it.
async fn age_sessions(app: &App) {
    sqlx::query("UPDATE sessions SET expires_at = ?")
        .bind(zesquad::db::now() + 86_400)
        .execute(&app.db().await)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_card_anyone_may_keep_never_carries_a_session() {
    let app = app_with_login(None).await;
    let me = log_in_bnet(&app, "/").await;
    let card = app.moved("/card.png").await;
    age_sessions(&app).await;
    let r = app.get_with(&card, &me).await;
    assert_eq!(r.status(), StatusCode::OK);
    let cache = r.headers()[header::CACHE_CONTROL].to_str().unwrap();
    assert!(cache.starts_with("public"), "{cache}");
    assert!(!r.headers().contains_key(header::SET_COOKIE));
    // The next page renews it instead.
    let r = app.get_with("/", &me).await;
    assert_eq!(set_cookie(&r, "zesquad_user").unwrap(), me);
}

#[tokio::test]
async fn logging_in_as_someone_else_replaces_an_old_session() {
    let app = app_with_login(None).await;
    let old = log_in_bnet(&app, "/").await;
    // The old session gets to its second half while they're away at Battle.net.
    let (login, state) = start_login(&app, "/").await;
    age_sessions(&app).await;
    let r = app
        .get_with(
            &format!("/auth/callback?code={FRIEND_CODE}&state={state}"),
            &format!("{login}; {old}"),
        )
        .await;
    // Of two cookies with one name, a browser keeps the last.
    let set: Vec<&str> = r
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next())
        .filter(|v| v.starts_with("zesquad_user="))
        .collect();
    assert_eq!(set.len(), 1, "{set:?}");
    let (_, page) = app.page_as(set[0], "/").await;
    assert!(page.contains("Friendly#5678"), "{page}");
}

impl App {
    /// POSTs `path` with `cookie` and no form.
    async fn post_with(&self, path: &str, cookie: &str) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn your_account_shows_what_is_kept_and_can_go() {
    let app = app_with_login(None).await;
    // Not logged in: log in first, then come back.
    let r = app.get_with("/account", "").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/auth/login?next=%2Faccount");

    let phone = log_in_bnet(&app, "/").await;
    let laptop = log_in_bnet(&app, "/").await;
    let page = app.get_with("/account", &phone).await.text().await.unwrap();
    assert!(
        page.contains("<strong>Testhero#1234</strong>, since just now"),
        "{page}"
    );
    assert!(page.contains("href=\"/account\""), "{page}");

    // Log out everywhere ends both sessions, keeps the account.
    let r = app.post_with("/account/sessions/delete", &phone).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    for session in [&phone, &laptop] {
        let page = app.get_with("/", session).await.text().await.unwrap();
        assert!(!page.contains("Testhero#1234"));
    }
    let db = zesquad::db::open(&app.dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let count = |sql: &'static str| {
        let db = db.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    assert_eq!(count("SELECT COUNT(*) FROM users").await, 1);
    assert_eq!(count("SELECT COUNT(*) FROM sessions").await, 0);

    // Deleting the account leaves nothing about you.
    let session = log_in_bnet(&app, "/").await;
    let r = app.post_with("/account/delete", &session).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(set_cookie(&r, "zesquad_user").unwrap(), "zesquad_user=");
    assert_eq!(count("SELECT COUNT(*) FROM users").await, 0);
    assert_eq!(count("SELECT COUNT(*) FROM sessions").await, 0);
    // Without a session, the account actions only send you to log in, and back to the page:
    // the forms' own addresses aren't pages.
    for form in ["/account/delete", "/account/sessions/delete"] {
        let r = app.post_with(form, "").await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER, "{form}");
        assert_eq!(r.headers()[header::LOCATION], "/auth/login?next=%2Faccount");
    }
}

#[tokio::test]
async fn every_page_links_the_privacy_page() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(front.contains("href=\"/privacy\""), "{front}");
    let (status, privacy) = app.get("/privacy").await;
    assert_eq!(status, StatusCode::OK);
    assert!(privacy.contains("account id"));
    for cookie in ["user", "login", "recent", "theme", "house", "tz"] {
        assert!(privacy.contains(&format!("zesquad_{cookie}<")), "{cookie}");
    }
    assert!(!privacy.contains("zesquad_session"), "{privacy}");
    // Without logging in there's no account to see.
    assert_eq!(app.get("/account").await.0, StatusCode::NOT_FOUND);

    // Only a site with a shared password has a cookie for it.
    let app = app_with(false, Some(PASSWORD)).await;
    let cookie = session(&log_in(&app, PASSWORD, "/").await);
    let r = app.get_with("/privacy", &cookie).await;
    assert!(r.text().await.unwrap().contains("zesquad_session"));
}

#[tokio::test]
async fn a_login_must_come_back_to_where_it_started() {
    let app = app_with_login(None).await;
    let (cookie, state) = start_login(&app, "/").await;
    let callback = |q: String, cookie: String| {
        let app = &app;
        async move { app.get_with(&format!("/auth/callback?{q}"), &cookie).await }
    };
    // Another state, no state, no login cookie: refused, nobody logged in.
    for (q, c) in [
        (format!("code={GOOD_CODE}&state=other"), cookie.clone()),
        (format!("code={GOOD_CODE}"), cookie.clone()),
        (format!("code={GOOD_CODE}&state={state}"), String::new()),
    ] {
        let r = callback(q.clone(), c).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{q}");
        assert!(set_cookie(&r, "zesquad_user").is_none(), "{q}");
        assert!(r.text().await.unwrap().contains("Log in again"));
    }
    // Declining on Battle.net's page.
    let r = callback(format!("error=access_denied&state={state}"), cookie.clone()).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert!(r.text().await.unwrap().contains("nothing was shared"));
    // A code Battle.net doesn't accept.
    let r = callback(format!("code=bad&state={state}"), cookie.clone()).await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    assert!(set_cookie(&r, "zesquad_user").is_none());
    // A made-up session cookie is nobody.
    let page = app
        .get_with("/", "zesquad_user=0123456789abcdef")
        .await
        .text()
        .await
        .unwrap();
    assert!(page.contains("Log in with Battle.net"), "{page}");
    // Somewhere else to return to is the front page.
    let session_cookie = {
        let (cookie, state) = start_login(&app, "//evil.example").await;
        let r = app
            .get_with(
                &format!("/auth/callback?code={GOOD_CODE}&state={state}"),
                &cookie,
            )
            .await;
        assert_eq!(r.headers()[header::LOCATION], "/");
        set_cookie(&r, "zesquad_user")
    };
    assert!(session_cookie.is_some());
}

#[tokio::test]
async fn another_websites_form_changes_nothing() {
    let app = app_tweaked(true, None, false, true, tight_limits).await;
    let post = |path: &str, site: Option<&str>| {
        let mut r = app
            .http
            .post(format!("{}{path}", app.base))
            .form(&[("theme", "dark")]);
        if let Some(site) = site {
            r = r.header("sec-fetch-site", site);
        }
        async move { r.send().await.unwrap() }
    };
    // These need no cookie, which SameSite=Lax would keep back; their answers set some, which
    // the browser would take.
    for path in ["/logout", "/recent/x/forget", "/theme"] {
        for site in ["cross-site", "same-site"] {
            let r = post(path, Some(site)).await;
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path} {site}");
            assert!(!r.headers().contains_key(header::SET_COOKIE), "{path}");
            assert!(r.text().await.unwrap().contains("another website"));
        }
    }
    // The site's own forms work, and so do clients that don't say where they come from. The
    // refused ones didn't count towards the visitor's changes.
    for site in [Some("same-origin"), Some("none"), None] {
        let r = post("/theme", site).await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER, "{site:?}");
        assert!(set_cookie(&r, "zesquad_theme").is_some(), "{site:?}");
    }
    // Links from anywhere open.
    let r = app
        .http
        .get(format!("{}/squads", app.base))
        .header("sec-fetch-site", "cross-site")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_a_public_url_there_is_no_battle_net_login() {
    let app = app(true).await;
    let (_, page) = app.get("/").await;
    assert!(!page.contains("Log in with Battle.net"), "{page}");
    assert_eq!(app.get("/auth/login").await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        app.get("/auth/callback?code=x&state=y").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn logging_out_ends_both_the_password_and_the_battle_net_session() {
    let app = app_with_login(Some(PASSWORD)).await;
    let password = session(&log_in(&app, PASSWORD, "/").await);
    let bnet = {
        let r = app.get_with("/auth/login?next=/", &password).await;
        let to = reqwest::Url::parse(r.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let state = to
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let login = set_cookie(&r, "zesquad_login").unwrap();
        let r = app
            .get_with(
                &format!("/auth/callback?code={GOOD_CODE}&state={state}"),
                &format!("{password}; {login}"),
            )
            .await;
        set_cookie(&r, "zesquad_user").unwrap()
    };
    let both = format!("{password}; {bnet}");
    let page = app.get_with("/", &both).await.text().await.unwrap();
    assert!(page.contains("Testhero#1234"), "{page}");
    let r = app
        .http
        .post(format!("{}/logout", app.base))
        .header(header::COOKIE, &both)
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()[header::LOCATION], "/login");
    assert_eq!(set_cookie(&r, "zesquad_user").unwrap(), "zesquad_user=");
    assert_eq!(
        set_cookie(&r, "zesquad_session").unwrap(),
        "zesquad_session="
    );
}

#[tokio::test]
async fn auction_prices_are_followed_in_eu_and_us() {
    use zesquad::db;
    use zesquad_core::auctions::ItemPrices;

    let app = app_with_auctions(true, None, true).await;
    let db = db::open(&app.dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let followed = [110, 111, 113, 114];
    let mut checked = false;
    for _ in 0..100 {
        let mut all = true;
        for region in [Region::Eu, Region::Us] {
            for house in followed {
                all &= db::auctions_checked_at(&db, region, house)
                    .await
                    .unwrap()
                    .is_some();
            }
        }
        if all {
            checked = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(checked, "every followed house gets checked");

    // Items and commodities make one snapshot of the house.
    for region in [Region::Eu, Region::Us] {
        let (_, prices) = db::latest_auctions(&db, region, 110)
            .await
            .unwrap()
            .unwrap();
        let ids: Vec<u32> = prices.iter().map(|p| p.item).collect();
        assert_eq!(ids, [2318, 2589, 2592, 4306, 11208, 19019], "{region}");
        assert_eq!(
            prices[1],
            ItemPrices {
                item: 2589,
                min_price: 10,
                median_price: 10,
                quantity: 26,
                auctions: 3
            }
        );
    }
    // Empty houses have nothing to show; a house that's down doesn't stop the others.
    assert_eq!(
        db::latest_auctions(&db, Region::Eu, 114).await.unwrap(),
        None
    );
    assert_eq!(
        db::latest_auctions(&db, Region::Us, 111).await.unwrap(),
        None
    );

    let mut requests = app.fake.auction_requests.lock().unwrap().clone();
    requests.sort();
    assert!(requests.contains(&"us/114/commodities".to_owned()));
    assert!(
        !requests.contains(&"us/111/commodities".to_owned()),
        "stops at the failure"
    );
    assert!(
        requests.iter().all(|r| !r.starts_with("tw/")),
        "Taiwan isn't followed"
    );
    assert!(
        requests
            .iter()
            .all(|r| ["110", "111", "113", "114"].contains(&&r[3..6])),
        "only the followed houses: {requests:?}"
    );
    assert_eq!(
        requests.len(),
        15,
        "both dumps of each house, once: {requests:?}"
    );

    // The page shows the collecting, and a search the prices.
    let (status, page) = app.get("/auctions").await;
    assert_eq!(status, StatusCode::OK);
    for shown in ["house 110", "503 Service Unavailable"] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    let page = app.wait_for("/auctions?q=light", "Light Leather").await;
    for shown in [
        "Europe",
        "Americas",
        "Alliance PvP",
        "Horde PvE",
        // 45 copper, shown with a coin.
        "<span class=\"coin copper\">45<span class=\"visually-hidden\">c</span></span>",
        "7 days: average 45c, lowest 45c, highest 45c, 1 snapshots",
        "no data",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    assert!(!page.contains("collection is off"));
    // One snapshot so far: no line to draw, no range to give.
    assert!(!page.contains("<svg class=\"spark\""));
    assert!(!page.contains(r#"class="sub range""#));

    // How collecting goes is folded away, but says when a house is failing (US 111 is down).
    assert!(
        page.contains(r#"<details class="collecting">"#),
        "closed by default"
    );
    assert!(page.contains(r#"<span class="error">· 1 house failing</span></summary>"#));
}

#[tokio::test]
async fn items_seen_at_auction_get_their_details() {
    use zesquad::db;

    let app = app_with_auctions(true, None, true).await;
    let summary = "Item details: 5 of 6 known (4 from Forever's item data, 1 from Classic's), 1 in neither, 5 with icons.";
    app.wait_for("/auctions", summary).await;

    let db = app.db().await;
    assert_eq!(
        db::item_name(&db, 2318).await.unwrap().as_deref(),
        Some("Light Leather")
    );
    assert_eq!(
        db::item_name(&db, 2589).await.unwrap().as_deref(),
        Some("Made-up Item 2589"),
        "from Classic's item data"
    );
    assert_eq!(db::item_name(&db, 19019).await.unwrap(), None);

    // Classic's is only asked when Forever's doesn't have it, and each item only once.
    let mut requests = app.fake.item_requests.lock().unwrap().clone();
    requests.sort();
    assert_eq!(
        requests,
        [
            "static-classic1x-eu/19019",
            "static-classic1x-eu/2589",
            "static-forever-eu/11208",
            "static-forever-eu/19019",
            "static-forever-eu/2318",
            "static-forever-eu/2589",
            "static-forever-eu/2592",
            "static-forever-eu/4306",
        ]
    );
}

#[tokio::test]
async fn searches_at_the_same_time_wait_their_turn() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let paths = [
        "/auctions?q=made-up",
        "/auctions/items/2589?region=eu&house=110&q=made-up",
    ];
    let searches = (0..20).map(|i| app.get(paths[i % 2]));
    for (status, page) in futures_util::future::join_all(searches).await {
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Made-up Item 11208"), "{page}");
    }
}

#[tokio::test]
async fn items_can_be_searched_by_name_on_the_auction_page() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    // The rows' item headers, and each one's name: the text after the icon.
    let rows = |page: &str| -> Vec<String> {
        page.split(r#"<th scope="row""#)
            .skip(1)
            .map(|r| r[..r.find("</th>").unwrap()].to_owned())
            .collect()
    };
    let row_names = |page: &str| -> Vec<String> {
        rows(page)
            .iter()
            .map(|cell| {
                // The name links to the item's page; small print follows it.
                let name = &cell[cell.find(r#"class="item-text">"#).unwrap() + 18..];
                text(&name[..name.find(r#"<span class="sub""#).unwrap_or(name.len())])
            })
            .collect()
    };

    // Without a search the overview shows; the box is there to search with.
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains("<h2>Market overview</h2>"));
    assert!(page.contains(r#"name="q" value="""#));

    // Any case, anywhere in the name; names starting with it first, then shorter ones. Each
    // region has a table.
    let (status, page) = app.get("/auctions?q=%20%20ITEM%20").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Items matching “ITEM”"), "{page}");
    assert!(page.contains(r#"name="q" value="ITEM""#));
    let found = [
        "Made-up Item 2589",
        "Made-up Item 2592",
        "Made-up Item 4306",
        "Made-up Item 11208",
    ];
    assert_eq!(row_names(&page), [found, found].concat());
    // Under each name what a vendor pays: the tooltip's price (4g 20s 88c, though the top-level
    // price is 0), and nothing for an item that can't be sold.
    let vendor: Vec<String> = rows(&page)[..4]
        .iter()
        .map(|cell| {
            cell.find("vendor ")
                .map_or_else(String::new, |i| text(&cell[i..]))
        })
        .collect();
    assert_eq!(
        vendor,
        ["vendor 3c", "vendor 4g 20s 88c", "", "vendor 2g 3c"]
    );
    // Each with its icon, or the game's question mark when it has none.
    for icon in [134_400, 1001, 1002, 1003] {
        let url = format!("forever-eu/icons/36/{icon}.jpg");
        assert!(page.contains(&url), "{url}");
    }

    // Prices and quality show like the leathers'.
    let (_, page) = app.get("/auctions?q=light").await;
    assert_eq!(row_names(&page), ["Light Leather", "Light Leather"]);
    assert!(page.contains(
        r#"<th scope="row" class="q-common"><span class="item"><img class="item-icon" src="https://render.worldofwarcraft.com/forever-eu/icons/36/134252.jpg" width="18" height="18" alt="" loading="lazy"><span class="item-text"><a href="/auctions/items/2318?region=eu">Light Leather</a><span class="sub">vendor <span class="money"><span class="coin copper">15<span class="visually-hidden">c</span></span></span></span></span></span></th>"#
    ));
    assert!(page.contains(r#"<span class="coin copper">45<span"#));

    // htmx gets the page and swaps in the prices.
    let page = app
        .http
        .get(format!("{}/auctions?q=light", app.base))
        .header("HX-Request", "true")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"<section id="prices">"#));

    // Nothing found, wildcards taken literally, and an empty search is no search.
    for q in ["zzz", "%25", "_"] {
        let (_, page) = app.get(&format!("/auctions?q={q}")).await;
        assert!(page.contains("No item seen at the auction houses"), "{q}");
        assert!(row_names(&page).is_empty(), "{q}");
    }
    let (_, page) = app.get("/auctions?q=%20").await;
    assert!(page.contains("<h2>Market overview</h2>"));
}

#[tokio::test]
async fn a_search_that_finds_nothing_offers_a_way_on() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    // Nothing found offers a part of the name that finds something, and the way back to the
    // overview as it was filtered, which a search from it carries along.
    let (_, page) = app.get("/auctions?region=eu&faction=horde").await;
    assert!(
        page.contains(
            r#"<input type="hidden" form="auction-search" name="faction" value="horde">"#
        )
    );
    assert!(page.contains(r#"<form id="auction-search" method="get" action="/auctions""#));
    let (_, page) = app
        .get("/auctions?q=Light+Lether&region=eu&faction=horde")
        .await;
    assert!(
        page.contains("No item seen at the auction houses has “Light Lether” in its name."),
        "{page}"
    );
    assert!(
        page.contains(
            r#"such as <a href="/auctions?q=Light&#38;region=eu&#38;faction=horde">“Light”</a>"#
        ),
        "{page}"
    );
    assert!(page.contains(
        r#"<p class="back"><a href="/auctions?region=eu&#38;faction=horde">← Market overview</a></p>"#
    ));
    // Searched again from there, the filters still ride along.
    assert!(
        page.contains(
            r#"<input type="hidden" form="auction-search" name="faction" value="horde">"#
        )
    );
    let (_, page) = app.get("/auctions?q=zzz").await;
    assert!(!page.contains("such as"), "nothing shorter finds anything");
    assert!(page.contains(r#"<a href="/auctions?region=eu">← Market overview</a>"#));
}

/// The houses heading a search's price tables, region by region, a `*` marking those that
/// lead.
fn search_houses(page: &str) -> Vec<Vec<String>> {
    page.split(r#"<table class="data prices">"#)
        .skip(1)
        .map(|t| {
            let head = &t[..t.find("</thead>").unwrap()];
            head.split(r#"<th class="num faction-"#)
                .skip(1)
                .map(|th| {
                    let (class, rest) = th.split_once('"').unwrap();
                    let label = &rest[1..rest.find("</th>").unwrap()];
                    let lead = if class.ends_with(" lead") { "*" } else { "" };
                    format!("{label}{lead}")
                })
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn a_search_leads_with_the_houses_filtered_or_looked_at() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;

    // Unfiltered, every house as followed, none marked, the overview's region first.
    let (_, page) = app.get("/auctions?q=light").await;
    let all = ["Alliance PvP", "Alliance PvE", "Horde PvP", "Horde PvE"];
    assert_eq!(search_houses(&page), [all, all]);
    assert!(!page.contains(" first, as"));
    assert!(page.contains(r#"<h3 class="region">Europe</h3>"#));
    let (_, page) = app.get("/auctions?q=light&region=us").await;
    assert!(
        page.find(r#"<h3 class="region">Americas</h3>"#).unwrap()
            < page.find(r#"<h3 class="region">Europe</h3>"#).unwrap()
    );

    // Filtered, the overview's houses lead its region's table, marked, and the hint says why;
    // the way back keeps the filter.
    let (_, page) = app.get("/auctions?q=light&region=eu&faction=horde").await;
    assert_eq!(
        search_houses(&page)[0],
        ["Horde PvP*", "Horde PvE*", "Alliance PvP", "Alliance PvE"]
    );
    assert_eq!(search_houses(&page)[1], all, "the other region as it was");
    assert!(page.contains("Both Horde houses first, as the overview is filtered."));
    assert!(page.contains(
        r#"<p class="back"><a href="/auctions?region=eu&#38;faction=horde">← Market overview</a></p>"#
    ));

    // From an item's page, the house it was on.
    let (_, page) = app
        .get("/auctions/items/2318?region=us&house=114&q=light")
        .await;
    assert_eq!(
        search_houses(&page)[0],
        ["Horde PvE*", "Alliance PvP", "Alliance PvE", "Horde PvP"]
    );
    assert!(page.contains("The Horde PvE house first, as you were looking at it."));
    assert!(
        page.find(r#"<h2 class="region">Americas</h2>"#).unwrap()
            < page.find(r#"<h2 class="region">Europe</h2>"#).unwrap()
    );

    // "/" jumps to the box: a script of its own, which the pages load and the box names.
    for path in ["/auctions", "/auctions/items/2318?region=us"] {
        let (_, page) = app.get(path).await;
        assert!(page.contains(r#"aria-keyshortcuts="/""#), "{path}");
        let script = page
            .split(r#"<script src=""#)
            .find_map(|s| {
                s.split('"')
                    .next()
                    .filter(|h| h.ends_with("/search-key.js"))
            })
            .unwrap_or_else(|| panic!("no search-key.js: {path}"));
        let (status, js) = app.get(script).await;
        assert_eq!(status, StatusCode::OK);
        assert!(js.contains(r#"event.key === "/""#));
    }
}

#[tokio::test]
async fn the_overview_says_how_fresh_it_is_and_shows_more_when_asked() {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot, day_label};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    seed_overview(&db).await;
    // A dozen more deep markets in EU Alliance PvP's latest snapshot, for a long list.
    let now = zesquad::db::now();
    let snapshot = Snapshot {
        items: (0..12)
            .map(|i| ItemPrices {
                item: 800_000 + i,
                min_price: 100,
                median_price: 100 + u64::from(i),
                quantity: 50,
                auctions: 6,
            })
            .collect(),
        fingerprint: 7,
    };
    zesquad::db::store_auctions(&db, Region::Eu, 110, now + 120, &snapshot)
        .await
        .unwrap();

    // Under the heading: when the latest snapshot of its houses was taken, and the days
    // rising and falling compare.
    let (_, page) = app.get("/auctions").await;
    let fresh = &page[page
        .find(r#"<p class="hint fresh">"#)
        .expect("a freshness line")..];
    let fresh = text(&fresh[..fresh.find("</p>").unwrap()]);
    let day = now.div_euclid(DAY) - 1;
    assert!(fresh.starts_with("Latest snapshot "), "{fresh}");
    assert!(fresh.contains(" UTC)."), "{fresh}");
    assert!(
        fresh.ends_with(&format!(
            "Rising and falling compare {} with {}, UTC days.",
            day_label(day),
            day_label(day - 1)
        )),
        "{fresh}"
    );
    // The vendor list says its listings are the latest snapshot's.
    assert!(page.contains("Listings in the latest snapshot that cost less than a vendor pays"));

    // A list shows 8 and links to the rest, reloading at the list without script and
    // swapping just the list with htmx; filters ride along.
    let biggest = |page: &str| -> (usize, String) {
        let s = &page[page
            .find(r#"<section class="overview-list" id="list-biggest">"#)
            .unwrap()..];
        let s = &s[..s.find("</section>").unwrap()];
        let rows = s.matches(r#"<th scope="row""#).count();
        let toggle = s
            .find(r#"<p class="toggle">"#)
            .map_or_else(String::new, |i| s[i..].to_owned());
        (rows, toggle)
    };
    let (rows, toggle) = biggest(&page);
    assert_eq!(rows, 8);
    assert!(
        toggle.contains(r#"href="/auctions?region=eu&#38;more=biggest#list-biggest""#),
        "{toggle}"
    );
    assert!(toggle.contains(r#"hx-get="/auctions?region=eu&#38;more=biggest""#));
    assert!(toggle.contains(r##"hx-select="#list-biggest""##));
    assert!(toggle.contains(">Show all 14</a>"), "{toggle}");
    let (_, page) = app.get("/auctions?region=eu&more=biggest").await;
    let (rows, toggle) = biggest(&page);
    assert_eq!(rows, 14);
    assert!(toggle.contains(">Show the top 8</a>"), "{toggle}");
    assert!(
        toggle.contains(r#"href="/auctions?region=eu#list-biggest""#),
        "{toggle}"
    );
    // Only the list asked for; a short list has no link.
    assert!(!page.contains(r#"id="toggle-rising""#));
    let (_, page) = app
        .get("/auctions?region=eu&faction=alliance&more=biggest")
        .await;
    let (rows, toggle) = biggest(&page);
    assert!(rows > 8);
    assert!(toggle.contains(r#"href="/auctions?region=eu&#38;faction=alliance#list-biggest""#));

    // Narrowed to houses without any snapshot, there's no freshness to tell.
    sqlx::query("DELETE FROM auction_snapshot_times WHERE region = 'eu' AND house IN (111, 113)")
        .execute(&db)
        .await
        .unwrap();
    let (_, page) = app
        .get("/auctions?region=eu&ruleset=pve&faction=alliance")
        .await;
    assert!(!page.contains(r#"<p class="hint fresh">"#), "{page}");
}

#[tokio::test]
async fn items_can_be_searched_from_an_item_page() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions/items/2318?region=eu", "Light Leather")
        .await;
    let item = "/auctions/items/2318?region=us&house=114&res=day";

    // The item's page has the box, searching from the page, with its choices along (outside
    // the form, in the part a search swaps, so they follow the house picked).
    let (_, page) = app.get(item).await;
    assert!(page.contains(r#"<form id="item-search" method="get" action="/auctions/items/2318""#));
    assert!(page.contains(r#"name="q" value="""#));
    for (name, value) in [("region", "us"), ("house", "114"), ("res", "day")] {
        let field =
            format!(r#"<input type="hidden" form="item-search" name="{name}" value="{value}">"#);
        assert!(page.contains(&field), "{field}");
    }
    assert!(page.contains("Typical price"));
    // The box comes first, then the item, its head in the part a search swaps.
    let view = &page[page.find(r#"<div id="item-view">"#).unwrap()..];
    assert!(
        page.find(r#"id="item-search""#).unwrap() < page.find(r#"<div id="item-view">"#).unwrap()
    );
    assert!(view.contains(r#"<section class="item-head">"#));

    // The crumbs say it's the item, and a search swaps them along with the view.
    assert!(page.contains(r#"<p class="crumbs" id="item-crumbs">"#));
    assert!(page.contains("› Light Leather</p>"));
    assert!(page.contains(r##"hx-select-oob="#item-crumbs""##));

    // A search shows what it found in place of the item, its head too, right under the box,
    // headed by what was searched for (the page's one h1), with the way back to the item;
    // the crumbs say it's a search from it. Still on its house, and the auction page's results.
    let (status, page) = app.get(&format!("{item}&q=ITEM")).await;
    assert_eq!(status, StatusCode::OK);
    let view = &page[page.find(r#"<div id="item-view">"#).unwrap()..];
    let back = "/auctions/items/2318?region=us&#38;house=114&#38;res=day";
    let crumbs = format!(
        r#"<a href="/auctions?region=us">Auction house</a> › <a href="{back}">Light Leather</a> › Search</p>"#
    );
    assert!(page.contains(&crumbs), "{page}");
    assert_eq!(page.matches("<h1").count(), 1, "{page}");
    assert!(view.contains("<h1>Items matching “ITEM”</h1>"), "{view}");
    // Each region's results a level under it, as on the overview they're under its h2.
    assert!(view.contains(r#"<h2 class="region">"#), "{view}");
    assert!(!view.contains("<h3"), "{view}");
    assert!(view.contains(&format!(r#"<a href="{back}">← Back to Light Leather</a>"#)));
    assert!(page.find(r#"id="item-search""#).unwrap() < page.find("Items matching").unwrap());
    assert!(page.contains(r#"name="q" value="ITEM""#));
    assert!(view.contains("Made-up Item 2589"));
    assert!(!view.contains("<dt>Typical price</dt>"));
    assert!(view.contains(r#"name="house" value="114""#));

    // Emptying it brings the item back.
    let (_, page) = app.get(&format!("{item}&q=")).await;
    assert!(page.contains("Typical price"));
    assert!(!page.contains("Items matching"));

    // Nothing found offers a part of the name, searched from the item as it was.
    let (_, page) = app.get(&format!("{item}&q=Lether+Light")).await;
    assert!(
        page.contains(
            r#"such as <a href="/auctions/items/2318?region=us&#38;house=114&#38;res=day&#38;q=Light">“Light”</a>"#
        ),
        "{page}"
    );
    assert!(page.contains(r#"<a href="/auctions?region=us">← Market overview</a>"#));
}

#[tokio::test]
async fn the_auction_overview_shows_moves_gaps_bargains_and_big_markets() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;

    let (status, page) = app.get("/auctions").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<h2>Market overview</h2>"));
    assert_eq!(
        picked(&page),
        ["Europe", "Both", "All"],
        "all of Europe by default"
    );
    let eu = overview_lists(&page);
    let titles: Vec<&str> = eu.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Rising",
            "Falling",
            "Faction gaps",
            "Under the vendor price",
            "Biggest markets",
            "Most sold",
            "Cooldown crafts"
        ]
    );
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let rows: Vec<String> = eu.iter().map(|(_, rows)| squash(rows)).collect();
    // Each change also says what it was from, under it, for phones that leave out the
    // column of the day before.
    assert_eq!(
        rows[0], "Made-up Item 2589Horde PvP 1s 4s 50c +350% from 1s",
        "rising"
    );
    assert_eq!(
        rows[1], "Light LeatherHorde PvP 50c 25c −50% from 50c",
        "falling"
    );
    assert!(page.contains(r#"<span class="sub was">from "#));
    assert_eq!(
        rows[2], "Made-up Item 2589PvE houses 10c 50c Alliance by 80%",
        "faction gaps"
    );
    // 2592 is listed at 40c and a vendor pays 4g 20s 88c for it (its tooltip's price); 11208
    // at 14s 1c, and a vendor pays 2g 3c.
    assert_eq!(
        rows[3],
        "Made-up Item 2592Alliance PvP 40c 4g 20s 88c 4g 20s 48c \
         Made-up Item 11208Alliance PvP 14s 1c 2g 3c 1g 86s 2c",
        "under the vendor price"
    );
    // 19019 has the most worth on sale, 2 at 400g, but in too few auctions to be a market.
    assert!(
        rows[4].starts_with("Made-up Item 2589 176"),
        "biggest: {}",
        rows[4]
    );
    assert!(!rows[4].contains("19019"), "biggest: {}", rows[4]);
    // Names link to the item's page, opening on what the row is about: the house it names,
    // a gap's ruleset, or for the biggest markets every house (the one with most on sale).
    let links = overview_links(&page);
    assert_eq!(links[0], ["/auctions/items/2589?region=eu&house=113"]);
    assert_eq!(links[2], ["/auctions/items/2589?region=eu&ruleset=pve"]);
    assert_eq!(links[3][0], "/auctions/items/2592?region=eu&house=110");
    assert_eq!(links[4][0], "/auctions/items/2589?region=eu");

    // Filtered, the rows not about one house carry the filters along.
    let (_, page) = app.get("/auctions?faction=alliance").await;
    let links = overview_links(&page);
    assert_eq!(
        links[2],
        ["/auctions/items/2589?region=eu&faction=alliance&ruleset=pve"]
    );
    assert!(
        links[4].contains(&"/auctions/items/2589?region=eu&faction=alliance".to_owned()),
        "{links:?}"
    );
    // The item page then opens on that faction's house with the most on sale, and its crumbs
    // lead back to the overview as it was.
    let (_, page) = app
        .get("/auctions/items/2589?region=eu&faction=alliance")
        .await;
    assert_eq!(picked(&page)[1], "Alliance PvE");
    assert!(
        page.contains(r#"<a href="/auctions?region=eu&#38;faction=alliance">Auction house</a>"#),
        "{page}"
    );
    let (_, page) = app.get("/auctions/items/2589?region=eu").await;
    assert_eq!(picked(&page)[1], "Horde PvE", "the most on sale of all");
    assert!(page.contains(r#"<a href="/auctions?region=eu">Auction house</a>"#));

    // Americas has no whole days yet, but has bargains of its own.
    let (_, page) = app.get("/auctions?region=us").await;
    assert_eq!(picked(&page), ["Americas", "Both", "All"]);
    let us = overview_lists(&page);
    assert!(page.contains("Nothing yet: this needs two whole days of prices."));
    assert!(page.contains(r#"<p class="hint fresh">Latest snapshot "#));
    assert!(!page.contains("Rising and falling compare"), "no day named");
    assert!(us[0].1.is_empty() && us[1].1.is_empty());
    assert!(squash(&us[3].1).starts_with("Made-up Item 2592Alliance PvP"));

    // An unknown region is the default one.
    let (status, page) = app.get("/auctions?region=kr").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked(&page)[0], "Europe");
}

/// The path of a page's link-preview card (`og:image`, a full URL).
fn og_image(page: &str) -> String {
    let tag = r#"<meta property="og:image" content=""#;
    let url = &page[page.find(tag).unwrap_or_else(|| panic!("no card: {page}")) + tag.len()..];
    let url = url[..url.find('"').unwrap()].replace("&#38;", "&");
    let path = &url[url.find("://").unwrap() + 3..];
    path[path.find('/').unwrap()..].to_owned()
}

impl App {
    /// A card's PNG, checked to be one kept for good.
    async fn card(&self, path: &str) -> Vec<u8> {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{path}");
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            r.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        let png = r.bytes().await.unwrap().to_vec();
        assert!(png.starts_with(b"\x89PNG"), "{path}");
        png
    }

    /// Where asking for `path` redirects to.
    async fn moved(&self, path: &str) -> String {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FOUND, "{path}");
        r.headers()[header::LOCATION].to_str().unwrap().to_owned()
    }
}

#[tokio::test]
async fn a_card_without_its_icon_is_not_kept_for_good() {
    let app = app_tweaked(true, None, true, false, |s| s.card_icons = true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    let card = og_image(&page);

    app.fake.icons_down.store(true, Ordering::SeqCst);
    let get = || app.http.get(format!("{}{card}", app.base)).send();
    let r = get().await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "public, max-age=60");
    let without = r.bytes().await.unwrap();
    assert!(without.starts_with(b"\x89PNG"));

    // Asked again right away, the server doesn't bother Blizzard again.
    app.fake.icons_down.store(false, Ordering::SeqCst);
    let r = get().await.unwrap();
    assert_eq!(r.headers()[header::CACHE_CONTROL], "public, max-age=60");
    assert_eq!(r.bytes().await.unwrap(), without);
    assert_eq!(app.fake.icon_requests.load(Ordering::SeqCst), 1);

    // A card with its icon is kept.
    let (_, page) = app.get("/auctions/items/2592?region=eu&house=113").await;
    app.card(&og_image(&page)).await;
    assert_eq!(app.fake.icon_requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn pages_have_link_preview_cards() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;

    // Every page has the site's card, big on X too.
    let (_, page) = app.get("/").await;
    let site = og_image(&page);
    assert!(site.starts_with("/card.png?v="), "{site}");
    assert!(page.contains(r#"<meta name="twitter:card" content="summary_large_image">"#));
    assert!(page.contains(r#"<meta property="og:image:width" content="1200">"#));
    app.card(&site).await;
    // A card asked for by another version's URL is the current one's.
    assert_eq!(app.moved("/card.png?v=old").await, site);

    // An item's: its price and how it moved, said in the preview too, with a card named by the
    // snapshot it shows.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert!(
        page.contains(r#"<meta property="og:description" content="4s 50c in Horde PvP (Europe), +350% in 24 hours."#),
        "{page}"
    );
    assert!(page.contains(r#"<meta property="og:title" content="Made-up Item 2589">"#));
    let item = og_image(&page);
    assert!(
        item.starts_with("/auctions/items/2589/card.png?region=eu&house=113&at="),
        "{item}"
    );
    let png = app.card(&item).await;
    // Drawn once, then kept.
    assert_eq!(app.card(&item).await, png);
    // Another snapshot's URL, or none, leads to this one; houses not followed have none.
    assert_eq!(
        app.moved("/auctions/items/2589/card.png?region=eu&house=113&at=1")
            .await,
        item
    );
    assert_eq!(
        app.moved("/auctions/items/2589/card.png?region=eu&house=113")
            .await,
        item
    );
    let (status, _) = app
        .get("/auctions/items/2589/card.png?region=eu&house=999&at=0")
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Each house has its own.
    let (_, page) = app.get("/auctions/items/2589?region=us&house=110").await;
    assert!(
        page.contains(r#"content="10c in Alliance PvP (Americas)."#),
        "{page}"
    );
    app.card(&og_image(&page)).await;

    // A squad's: named by what it shows, so a change makes another.
    let squad = app.squad("Raiders").await;
    let (_, page) = app.get(&squad).await;
    let before = og_image(&page);
    assert!(
        before.starts_with(&format!("{squad}/card.png?v=")),
        "{before}"
    );
    app.card(&before).await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.wait_for(&squad, "Level 26").await;
    let (_, page) = app.get(&squad).await;
    let after = og_image(&page);
    assert_ne!(after, before);
    assert!(
        page.contains("og:image:alt\" content=\"Raiders: 1 character · 1 at level 26"),
        "{page}"
    );
    assert_eq!(app.moved(&before).await, after);
    app.card(&after).await;

    // A character's: what it is beside its render, said in the preview too.
    let (_, page) = app.get(&squad).await;
    let path = character_page(&page, 0);
    // The render is kept a moment after the level is stored, and makes it another card.
    let page = app.wait_for(&path, "/looks/").await;
    let card = og_image(&page);
    assert!(card.starts_with(&format!("{path}/card.png?v=")), "{card}");
    assert!(
        page.contains(r#"<meta property="og:description" content="Aldric: Level 26 Night Elf"#),
        "{page}"
    );
    assert!(page.contains(", in Raiders.\">"), "{page}");
    app.card(&card).await;
    assert_eq!(app.moved(&format!("{path}/card.png?v=old")).await, card);
    // A private squad's character has no card of its own.
    sqlx::query("UPDATE squads SET visibility = 'private'")
        .execute(&app.db().await)
        .await
        .unwrap();
    assert_eq!(app.get(&card).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_squad_with_an_odd_character_in_its_name_has_a_card() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    // XML, and so the card's SVG, doesn't allow these two; older squads can have them.
    sqlx::query("UPDATE squads SET name = ?")
        .bind("Raid\u{FFFE}\u{FFFF}ers")
        .execute(&app.db().await)
        .await
        .unwrap();
    let (_, page) = app.get(&squad).await;
    app.card(&og_image(&page)).await;
}

#[tokio::test]
async fn an_item_has_a_page_with_its_price_as_candles() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    seed_overview(&db).await;
    // Only these sales in Horde PvP: an hour into yesterday, 7 of 2589.
    for delete in [
        "DELETE FROM auction_sales WHERE house = 113",
        "DELETE FROM auction_daily_sales WHERE house = 113",
    ] {
        sqlx::query(delete).execute(&db).await.unwrap();
    }
    let yesterday = zesquad::db::now().div_euclid(DAY) * DAY - DAY;
    sqlx::query(
        "INSERT INTO auction_sales (region, house, at, item, sold, value)
         VALUES ('eu', 113, ?, 2589, 7, 3150)",
    )
    .bind(yesterday + 3_600)
    .execute(&db)
    .await
    .unwrap();
    let candles = |page: &str| -> Vec<String> {
        page.split("<g class=\"bar ")
            .skip(1)
            .map(|g| {
                let t = &g[g.find("<title>").unwrap() + 7..];
                t[..t.find("</title>").unwrap()].to_owned()
            })
            .collect()
    };

    // The overview and a search link to it, in their region.
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains(r#"<a href="/auctions/items/2589?region=eu">Made-up Item 2589</a>"#));
    let (_, page) = app.get("/auctions?q=light").await;
    assert!(page.contains(r#"<a href="/auctions/items/2318?region=us">Light Leather</a>"#));

    // Hourly by default: a candle per snapshot over the week, each opening at the close before.
    let (status, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains(r#"<h1 class="q-common">Made-up Item 2589</h1>"#),
        "{page}"
    );
    assert_eq!(picked(&page), ["Europe", "Horde PvP", "Hourly", "CET"]);
    // Two half days can't be measured against the 24 hours around them, and nothing was
    // compared.
    assert!(page.contains("Not enough snapshots of this item in this house yet"));
    let hourly = candles(&page);
    // Units on sale have a pane of their own, up to the most at one candle.
    assert!(page.contains(">30 on sale</text>"), "{page}");
    // The first time along the bottom starts at the chart's edge rather than sticking out.
    let chart = &page[page.find(r#"<svg class="candle-chart""#).unwrap()..];
    let first_time = &chart[chart.find(r#"dy="16" text-anchor=""#).unwrap()..];
    assert!(
        first_time.starts_with(r#"dy="16" text-anchor="start""#),
        "{chart}"
    );
    assert_eq!(hourly.len(), 24);
    assert!(
        hourly[12].contains("open 1s · high 4s 50c · low 1s · close 4s 50c"),
        "{}",
        hourly[12]
    );
    assert!(hourly[13].contains("7 sold"), "{}", hourly[13]);
    // 4s 50c now, against 1s a day before.
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        squash(&text(&page)).contains("24 hours+350%"),
        "{}",
        text(&page)
    );

    // Daily, the first day comes from its condensed prices once its snapshots are gone.
    sqlx::query(
        "DELETE FROM auction_snapshot_times WHERE region = 'eu' AND house = 113 AND at < ?",
    )
    .bind(yesterday)
    .execute(&db)
    .await
    .unwrap();
    // Its median went as low as 80c and as high as 1s 30c in between.
    sqlx::query(
        "UPDATE auction_daily SET low_price = 80, max_price = 130
         WHERE region = 'eu' AND house = 113 AND day = ? AND item = 2589",
    )
    .bind(yesterday.div_euclid(DAY) - 1)
    .execute(&db)
    .await
    .unwrap();
    let (_, page) = app
        .get("/auctions/items/2589?region=eu&house=113&res=day")
        .await;
    assert_eq!(picked(&page), ["Europe", "Horde PvP", "Daily", "CET"]);
    let daily = candles(&page);
    assert_eq!(daily.len(), 2, "{daily:?}");
    assert!(
        daily[0].contains("open 1s · high 1s 30c · low 80c · close 1s"),
        "{}",
        daily[0]
    );
    assert!(
        daily[1].contains("open 1s · high 4s 50c · low 1s · close 4s 50c"),
        "{}",
        daily[1]
    );
    assert!(daily[1].contains("7 sold"), "{}", daily[1]);

    // Without a house, the region's with the most on sale; every house is listed with its
    // price now and links to its chart.
    let (_, page) = app.get("/auctions/items/2589?res=week").await;
    assert_eq!(picked(&page)[2], "Weekly");
    assert!(page.contains(r#"href="/auctions/items/2589?region=us&#38;house=110&#38;res=week""#));

    // An item never seen isn't there.
    let (status, _) = app.get("/auctions/items/999999").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_items_chart_counts_the_sale_that_sold_it_out() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Two days ago: on sale at 10:00, all 10 of it bought by 11:00.
    let day = (zesquad::db::now().div_euclid(DAY) - 2) * DAY;
    seed_house_at(&db, 113, day + 36_000, &[(424_250, 100), (1, 100)]).await;
    seed_house_at(&db, 113, day + 39_600, &[(1, 100)]).await;
    sold(&db, 113, day + 39_600, 424_250, 10).await;

    for res in ["day", "week"] {
        let path = format!("/auctions/items/424250?region=eu&house=113&res={res}");
        let (_, page) = app.get(&path).await;
        let bars = titles(&page, r#"<g class="bar "#);
        assert_eq!(bars.len(), 1, "{bars:?}");
        assert!(bars[0].ends_with("· 10 sold"), "{res}: {bars:?}");
    }

    // It reads the same once the day is condensed and its snapshots are gone.
    zesquad::db::condense_auctions(&db, Region::Eu, 113, day + 20 * DAY, 14)
        .await
        .unwrap();
    let (_, page) = app
        .get("/auctions/items/424250?region=eu&house=113&res=day")
        .await;
    let bars = titles(&page, r#"<g class="bar "#);
    assert_eq!(bars.len(), 1, "{bars:?}");
    assert!(bars[0].ends_with("· 10 sold"), "{bars:?}");
}

#[tokio::test]
async fn an_items_page_draws_its_charts_again_for_a_phone() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let today = zesquad::db::now().div_euclid(DAY) * DAY;
    seed_hours(&db, today).await;
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;

    // Each chart twice: the wide one with its hover figures, then a narrower plot for a
    // phone, whose labels come out larger once it's scaled to the screen.
    let svg = |class: &str| {
        let at = page.find(&format!(r#"<svg class="{class}""#)).unwrap();
        let svg = &page[at..];
        svg[..svg.find("</svg>").unwrap()].to_owned()
    };
    for chart in ["candle-chart", "hours-chart", "heatmap"] {
        let (wide, narrow) = (svg(chart), svg(&format!("{chart} narrow")));
        assert!(wide.contains("<title>"), "{wide}");
        // The figures are in the tables under the charts; touch can't hover them anyway.
        assert!(!narrow.contains("<title>"), "{narrow}");
        let width = |svg: &str| -> f64 {
            let v = &svg[svg.find("viewBox=\"0 0 ").unwrap() + 13..];
            v[..v.find(' ').unwrap()].parse().unwrap()
        };
        assert!(width(&narrow) < width(&wide) * 0.6, "{chart}");
    }
    // The panes' tops, short and the same in both: at most 30 on sale, 3 sold an hour and
    // the whole house 100.
    for (chart, label) in [
        ("candle-chart", ">30 on sale</text>"),
        ("hours-chart", ">3 sold/h</text>"),
        ("hours-chart", ">house 100/h</text>"),
    ] {
        assert!(svg(chart).contains(label), "{chart} {label}");
        assert!(
            svg(&format!("{chart} narrow")).contains(label),
            "{chart} {label}"
        );
    }
    // Each heatmap cell's strength as a property too, which the dark theme lifts along a curve.
    assert!(svg("heatmap").contains(r#"fill-opacity="1" style="--s: 1""#));
    assert!(svg("heatmap narrow").contains(r#"fill-opacity="1" style="--s: 1""#));
    // Fewer times along a phone's candles, so they don't run into each other.
    let times = |svg: &str| svg.matches("text-anchor=").count();
    assert!(times(&svg("candle-chart narrow")) < times(&svg("candle-chart")));
}

#[tokio::test]
async fn an_items_page_shows_its_hours_of_the_day() {
    use zesquad_core::auctions::DAY;
    use zesquad_core::time_of_day::Zone;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let today = zesquad::db::now().div_euclid(DAY) * DAY;
    seed_hours(&db, today).await;

    // In realm time by default: 04:00 reads 20% under the 24 hours around it every day, the
    // other hours at it; the sales show in the hour before the snapshot that found them.
    let (status, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked(&page), ["Europe", "Horde PvP", "Hourly", "CET"]);
    assert!(page.contains("Each hour of the day in Central European time"));
    // A guess: the page's script reloads it once it has told the browser's clock.
    assert!(page.contains("data-tz-guessed"));
    let hours = titles(&page, r#"<g class="hour">"#);
    assert_eq!(hours.len(), 24);
    // CET, or CEST in summer.
    let cet = Zone::get("cet").unwrap().abbrev(zesquad::db::now());
    assert!(
        hours[4].starts_with(&format!(
            "04:00–04:59 {cet}\nlowest listing −20% (middle half −20% to −20%,"
        )),
        "{}",
        hours[4]
    );
    assert!(hours[4].contains("median −20%"), "{}", hours[4]);
    assert!(
        hours[4].contains("30 on sale · 3.0 sold an hour · house 100 an hour"),
        "{}",
        hours[4]
    );
    assert!(hours[10].contains("lowest listing 0% ("), "{}", hours[10]);
    assert!(
        hours[10].contains("1.0 sold an hour · house 40 an hour"),
        "{}",
        hours[10]
    );
    // The heatmap: a cell per hour measured, the 04:00s cheaper.
    let cells = titles(&page, r#"<g class="cell "#);
    let fours: Vec<&String> = cells.iter().filter(|c| c.contains(" 04:00 CE")).collect();
    assert!(fours.len() >= 4, "{cells:?}");
    assert!(
        fours
            .iter()
            .all(|c| c.contains("lowest listing 80c, −20% against the 24 hours around it")),
        "{fours:?}"
    );
    assert!(page.contains(r#"<g class="cell cheap">"#));
    // Nine in ten cells are at 0%, so the scale is the least it goes, 10%: a copper either
    // way doesn't read as a pattern.
    assert!(page.contains("full colour at ±10% or more"));
    // Each chart says how to read it, and folds how it's worked out with the doc on it.
    let folds = method_folds(&page);
    let docs: Vec<&str> = folds.iter().map(|(_, doc)| doc.as_str()).collect();
    assert_eq!(
        docs,
        [
            "architecture.md#an-items-page",
            "time-of-day.md",
            "time-of-day.md"
        ],
        "candles, time of day, heatmap"
    );
    assert!(
        folds[0]
            .0
            .contains("Each candle opens where the one before closed")
    );
    assert!(
        folds[1]
            .0
            .contains("measured against the median of the 24 hours around it")
    );
    assert!(
        folds[2]
            .0
            .contains("within nine hours of the first or last snapshot kept")
    );

    // Read in US Eastern time, Light Leather's dip is at 22:00, and the links keep the clock.
    let (_, page) = app
        .get("/auctions/items/2318?region=eu&house=113&tz=et")
        .await;
    assert_eq!(picked(&page)[3], "ET");
    let hours = titles(&page, r#"<g class="hour">"#);
    assert!(hours[22].contains("lowest listing −20%"), "{}", hours[22]);
    assert!(hours[4].contains("lowest listing 0%"), "{}", hours[4]);
    let (_, page) = app
        .get("/auctions/items/2589?region=eu&house=113&tz=et")
        .await;
    assert!(
        page.contains(
            r#"href="/auctions/items/2589?region=eu&#38;house=113&#38;res=day&#38;tz=et""#
        )
    );
    // Picking realm time again drops it from the link.
    assert!(page.contains(r#"href="/auctions/items/2589?region=eu&#38;house=113&#38;res=hour""#));
}

#[tokio::test]
async fn an_items_chart_figures_are_tables_too() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = zesquad::db::now().div_euclid(DAY) * DAY;
    seed_hours(&app.db().await, today).await;
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;

    // What the tooltips say, in a table under each chart, for keyboards, touch and screen
    // readers; the hints say how to get them, and the candles' that they're on UTC.
    assert!(page.contains("a candle an hour, times in UTC:"));
    assert!(page.contains("Hover a candle for its figures, or show them as a table"));
    assert!(page.contains("Hover an hour for its figures, or show them as a table"));
    let tables = figure_tables(&page);
    assert_eq!(tables.len(), 3, "candles, hours, heatmap");

    // The candles: the last day's, newest first, as the tooltips have them.
    let (caption, rows) = &tables[0];
    assert!(caption.starts_with("The last 24 of "), "{caption}");
    assert!(caption.ends_with(" candles, newest first"), "{caption}");
    assert_eq!(rows.len(), 24);
    let candles = titles(&page, "<g class=\"bar ");
    let newest = candles.last().unwrap();
    assert!(newest.starts_with(&rows[0][0]), "{newest} {:?}", rows[0]);
    assert_eq!(rows[0].len(), 8);
    assert!(page.contains("<th>Candle (UTC)</th>"));

    // The hours on the page's clock, and the heatmap a row a day.
    let (caption, hours) = &tables[1];
    assert!(caption.starts_with("Each hour of the day in Central European time"));
    assert_eq!(hours.len(), 24);
    assert_eq!(hours[4][0], "04:00");
    assert!(
        hours[4][1].starts_with("−20%−20% to −20%"),
        "{:?}",
        hours[4]
    );
    assert_eq!(hours[4][3..], ["30", "3.0", "100"]);
    let (_, days) = &tables[2];
    assert_eq!(days[0].len(), 25, "a day and its 24 hours");
    let fours: Vec<&str> = days.iter().map(|d| d[5].as_str()).collect();
    assert!(
        fours.iter().filter(|p| **p == "−20%").count() >= 4,
        "{fours:?}"
    );
    assert!(
        days.iter().all(|d| d[11].is_empty() || d[11] == "0%"),
        "{days:?}"
    );
}

/// Each chart's figures table on an item's page: its caption, and each row's cells' text.
fn figure_tables(page: &str) -> Vec<(String, Vec<Vec<String>>)> {
    page.split(r#"<details class="figures">"#)
        .skip(1)
        .map(|d| {
            let d = &d[..d.find("</details>").unwrap()];
            assert!(d.contains("<summary>Show the figures</summary>"), "{d}");
            let caption = &d[d.find("<caption>").unwrap() + 9..d.find("</caption>").unwrap()];
            let body = &d[d.find("<tbody>").unwrap()..d.find("</tbody>").unwrap()];
            let rows = body
                .split("<tr>")
                .skip(1)
                .map(|r| {
                    r.split("</t")
                        .filter_map(|c| c.rfind("<t").map(|_| c))
                        .map(|c| {
                            let c = &c[c.find("<t").unwrap()..];
                            text(&c[c.find('>').unwrap() + 1..])
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .collect()
                })
                .collect();
            (caption.to_owned(), rows)
        })
        .collect()
}

/// The `<title>` of each SVG group starting with `group`, in order.
fn titles(page: &str, group: &str) -> Vec<String> {
    page.split(group)
        .skip(1)
        .map(|g| {
            let t = &g[g.find("<title>").unwrap() + 7..];
            t[..t.find("</title>").unwrap()].to_owned()
        })
        .collect()
}

#[tokio::test]
async fn a_thin_market_is_drawn_without_confidence() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let today = zesquad::db::now().div_euclid(DAY) * DAY;
    seed_hours(&db, today).await;
    let tiles = |page: &str| {
        let stats = &page[page.find(r#"<dl class="stats">"#).unwrap()..];
        stats[..stats.find("</dl>").unwrap()].to_owned()
    };

    // A deep enough market: its moves coloured, its hours drawn.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    assert!(!tiles(&page).contains("thin market"), "{}", tiles(&page));
    assert!(page.contains(r#"<svg class="heatmap""#));

    // Only the 3 sold in the hour to 05:00 CET a day: too few buyers for its hours or its
    // moves to mean much. The moves are muted and say so; the hours aren't drawn.
    sqlx::query("DELETE FROM auction_sales WHERE item = 2589 AND sold = 1")
        .execute(&db)
        .await
        .unwrap();
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=113").await;
    let stats = tiles(&page);
    assert!(
        stats.contains(r#"<dt>24 hours</dt><dd class="thin">"#),
        "{stats}"
    );
    assert!(
        stats.contains(r#"<dd class="note"><span>thin market</span></dd>"#),
        "{stats}"
    );
    assert!(!stats.contains(r#"class="up""#) && !stats.contains(r#"class="down""#));
    assert!(page.contains("Not enough trade in this item in this house to read the time of day"));
    assert!(!page.contains(r#"<svg class="heatmap""#));
    assert!(!page.contains(r#"<svg class="hours-chart""#));
    // Nor is a thin move put in the link preview.
    let description = &page[page.find(r#"<meta name="description" content=""#).unwrap()..];
    let description = &description[..description.find('>').unwrap()];
    assert!(!description.contains("in 24 hours"), "{description}");
}

#[tokio::test]
async fn an_items_hours_are_read_on_the_visitors_clock() {
    use zesquad_core::auctions::DAY;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let today = zesquad::db::now().div_euclid(DAY) * DAY;
    seed_hours(&app.db().await, today).await;

    // With the browser's clock known (Toronto keeps US Eastern time), that's the default and
    // the first choice, and the page isn't a guess.
    let browser = "zesquad_tz=America/Toronto";
    let page = app
        .get_with("/auctions/items/2318?region=eu&house=113", browser)
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page)[3], "Toronto (yours)");
    assert!(page.contains("Each hour of the day in Toronto time"));
    assert!(!page.contains("data-tz-guessed"));
    let hours = titles(&page, r#"<g class="hour">"#);
    assert!(hours[22].contains("lowest listing −20%"), "{}", hours[22]);
    // Realm time is now a pick like the others, kept in the links.
    assert!(page.contains(
        r#"href="/auctions/items/2318?region=eu&#38;house=113&#38;res=hour&#38;tz=cet""#
    ));
    // A picked clock beats the browser's; a zone that isn't one is ignored.
    let page = app
        .get_with("/auctions/items/2318?region=eu&house=113&tz=cet", browser)
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page)[3], "CET");
    let page = app
        .get_with(
            "/auctions/items/2318?region=eu&house=113",
            "zesquad_tz=Mars/Base",
        )
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page)[3], "CET");
    // Any zone can be shared in a link: it's offered beside the presets.
    let (_, page) = app
        .get("/auctions/items/2318?region=eu&house=113&tz=Asia%2FKolkata")
        .await;
    assert_eq!(picked(&page)[3], "Kolkata");
    assert!(page.contains("Each hour of the day in Kolkata time"));
    assert!(page.contains("&#38;res=day&#38;tz=Asia%2FKolkata"));
}

#[tokio::test]
async fn the_auction_overview_narrows_to_a_faction_and_a_ruleset() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let lists = |page: &str| -> Vec<String> {
        overview_lists(page)
            .iter()
            .map(|(_, rows)| squash(rows))
            .collect()
    };

    // Horde PvP alone: its moves, no Alliance bargains, its own markets.
    let (_, page) = app
        .get("/auctions?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(picked(&page), ["Europe", "Horde", "PvP"]);
    let rows = lists(&page);
    assert_eq!(
        rows[0], "Made-up Item 2589Horde PvP 1s 4s 50c +350% from 1s",
        "rising"
    );
    assert_eq!(rows[3], "", "the bargains are on Alliance PvP");
    assert!(page.contains("on sale now in the Horde PvP house,"));
    // Faction gaps compare both factions, so only the ruleset narrows them: PvE's gap is out.
    assert!(!rows[2].contains("PvE houses"), "{}", rows[2]);

    // Each choice keeps the other filters.
    for link in [
        "/auctions?region=us&#38;faction=horde&#38;ruleset=pvp",
        "/auctions?region=eu&#38;ruleset=pvp",
        "/auctions?region=eu&#38;faction=horde",
        "/auctions?region=eu&#38;faction=alliance&#38;ruleset=pvp",
    ] {
        assert!(
            page.contains(&format!(r#"href="{link}""#)),
            "missing {link}"
        );
    }

    // PvE: its gap, but not PvP's moves or bargains.
    let (_, page) = app.get("/auctions?ruleset=pve").await;
    assert_eq!(picked(&page), ["Europe", "Both", "PvE"]);
    let rows = lists(&page);
    assert_eq!((rows[0].as_str(), rows[3].as_str()), ("", ""));
    assert_eq!(
        rows[2],
        "Made-up Item 2589PvE houses 10c 50c Alliance by 80%"
    );
    assert!(page.contains("on sale now in both PvE houses,"));

    // Alliance: the bargains, and gaps still.
    let (_, page) = app.get("/auctions?faction=alliance").await;
    let rows = lists(&page);
    assert!(rows[3].starts_with("Made-up Item 2592Alliance PvP"));
    assert!(rows[2].contains("PvE houses"));
    assert!(page.contains("on sale now in both Alliance houses,"));

    // Unknown choices are all.
    let (status, page) = app.get("/auctions?faction=goblin&ruleset=rp").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked(&page), ["Europe", "Both", "All"]);
}

#[tokio::test]
async fn the_auction_overview_says_what_cooldown_crafts_make() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Mooncloth (14342) from two Felcloth (14256): 85s profit on Horde PvP after the 5% cut,
    // 45c on Alliance PvP. Legionite (251290 from 251291 and 248819) loses 50s. Arcanite's crystal isn't on
    // sale, so it isn't shown.
    for (house, items) in [
        (113, vec![(14256, 10_000), (14342, 30_000)]),
        (
            110,
            vec![
                (14256, 10_000),
                (14342, 21_100),
                (251_291, 10_000),
                (248_819, 14_000),
                (251_290, 20_000),
                (12359, 5_000),
                (12360, 400_000),
            ],
        ),
    ] {
        seed_house(&db, house, &items).await;
    }

    let crafts = |page: String| {
        let lists = overview_lists(&page);
        let (_, rows) = lists.iter().find(|(t, _)| t == "Cooldown crafts").unwrap();
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    };

    // Nothing picked yet: the first house, Alliance PvP, and a way to pick on the cooldowns page.
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains(r#"<meta property="og:title" content="Auction house">"#));
    assert!(
        page.contains("in Alliance PvP: the first of these houses until you pick one"),
        "{page}"
    );
    assert!(page.contains(
        r#"<a href="/auctions/cooldowns?region=eu&#38;faction=alliance&#38;ruleset=pvp">"#
    ));
    assert_eq!(
        crafts(page),
        "Item 14342from 2 × Item 14256 2g 2g 11s 45c \
         Item 251290from Item 251291, Item 248819 2g 40s 2g −50s"
    );

    // The house picked last on an auction page: Horde PvP, where Legionite isn't on sale.
    let app = &app;
    let with_house = |path: &'static str| async move {
        let r = app.get_with(path, "zesquad_house=eu-113").await;
        r.text().await.unwrap()
    };
    let page = with_house("/auctions").await;
    assert!(page.contains("in Horde PvP: the house you picked last."));
    assert_eq!(crafts(page), "Item 14342from 2 × Item 14256 2g 3g 85s");

    // Unless the overview is filtered to other houses: then the first of those.
    let page = with_house("/auctions?faction=alliance").await;
    assert!(crafts(page).starts_with("Item 14342from 2 × Item 14256 2g 2g 11s 45c"));
}

/// Stores a snapshot of EU `house` now with each item's lowest and median price at `price`.
async fn seed_house(db: &sqlx::SqlitePool, house: u32, prices: &[(u32, u64)]) {
    seed_house_at(db, house, zesquad::db::now(), prices).await;
}

/// [`seed_house`], taken at `at`.
async fn seed_house_at(db: &sqlx::SqlitePool, house: u32, at: i64, prices: &[(u32, u64)]) {
    use zesquad::db;
    use zesquad_core::auctions::{ItemPrices, Snapshot};
    let snapshot = Snapshot {
        items: prices
            .iter()
            .map(|&(item, price)| ItemPrices {
                item,
                min_price: price,
                median_price: price,
                quantity: 10,
                auctions: 3,
            })
            .collect(),
        // Another time's is another snapshot, not a repeat of the last.
        fingerprint: u64::try_from(at).unwrap() + u64::from(house),
    };
    db::store_auctions(db, Region::Eu, house, at, &snapshot)
        .await
        .unwrap();
    let listings: Vec<_> = prices
        .iter()
        .map(|&(item, price)| (item, price, 10))
        .collect();
    seed_listings(db, house, at, &listings).await;
}

/// Adds listings, `(item, copper each, units)`, to EU `house`'s last dumps, made at `taken`:
/// what crafts are priced from.
async fn seed_listings(db: &sqlx::SqlitePool, house: u32, taken: i64, offers: &[(u32, u64, u64)]) {
    use zesquad_core::sales::{self, Listing, TimeLeft};
    let mut listings = match zesquad::db::last_listings(db, Region::Eu, house)
        .await
        .unwrap()
    {
        Some((_, packed)) => {
            sales::decode(&zstd::stream::decode_all(packed.as_slice()).unwrap()).unwrap()
        }
        None => Vec::new(),
    };
    let next = listings.iter().map(|l| l.id).max().unwrap_or(0);
    listings.extend(
        offers
            .iter()
            .zip(1..)
            .map(|(&(item, price, quantity), n)| Listing {
                id: next + n,
                item,
                quantity,
                unit_price: Some(price),
                time_left: TimeLeft::default(),
                commodity: true,
            }),
    );
    let packed = zstd::bulk::compress(&sales::encode(&listings), 3).unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
         VALUES ('eu', ?, ?, ?)",
    )
    .bind(house)
    .bind(taken)
    .bind(packed)
    .execute(db)
    .await
    .unwrap();
}

/// Stores item details: id, name, trade goods subclass (if any) and the rest of the document.
async fn seed_items(db: &sqlx::SqlitePool, items: &[(u32, &str, Option<u32>, serde_json::Value)]) {
    for (id, name, subclass, json) in items {
        sqlx::query(
            "INSERT INTO items (id, fetched_at, source, name, quality, class_id, subclass_id, json)
             VALUES (?, ?, 'forever', ?, 'COMMON', ?, ?, ?)",
        )
        .bind(id)
        .bind(zesquad::db::now())
        .bind(name)
        .bind(subclass.map(|_| 7))
        .bind(subclass)
        .bind(json.to_string())
        .execute(db)
        .await
        .unwrap();
    }
}

/// The text from `start` to the end of its section, words squashed.
fn section_text(page: &str, start: &str) -> String {
    let at = page.find(start).unwrap_or_else(|| panic!("no {start}"));
    let section = &page[at..];
    let section = &section[..section.find("</section>").unwrap()];
    text_of(section)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn the_waylaid_page_prices_a_favor_from_each_crate() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Horde PvP: an empty Apprentice Herbs crate at 10s, and 10 Earthroot at 2s each fill it
    // (Peacebloom is cheaper, but 10 aren't the 20 it takes). 10 Bronze Bars at 3s fill an
    // Apprentice Ingots crate, which isn't on sale.
    seed_house(
        &db,
        113,
        &[(248_682, 1_000), (2449, 200), (2447, 100), (2841, 300)],
    )
    .await;

    let (status, page) = app
        .get("/auctions/waylaid?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Waylaid crates"]);
    let rows: Vec<String> = page
        .split("<tbody>")
        .nth(1)
        .unwrap()
        .split("<tr>")
        .skip(1)
        .map(|r| text_of(r).split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(rows.len(), 30);
    // Buying the crate too: 30s for 5 Favor is 6s each, less the 50c each pays back.
    assert_eq!(
        rows[0],
        "Waylaid Crate: Apprentice Herbs Level 10 · fill with 20 Peacebloom or 20 Silverleaf \
         or 10 Earthroot or 10 Mageroyal or 10 Briarthorn 5 10 s 20 s 10 Earthroot 3 s 50 c \
         5 s 50 c"
    );
    // No crate on sale: after those that have one.
    assert!(
        rows[1].ends_with("10 not on sale 30 s 10 Bronze Bar 2 s 50 c —"),
        "{}",
        rows[1]
    );
    assert!(
        rows[29].contains("not on sale not on sale — —"),
        "{}",
        rows[29]
    );
    assert!(
        page.contains(r#"<meta property="og:title" content="Waylaid crates: Horde PvP, Europe">"#)
    );
    // Sorted by a header: the bundle alone puts Herbs (20s) before Ingots (30s); a Favor in a
    // crate found puts Ingots (2s 50c) before Herbs (3s 50c); the crate, Apprentice first and
    // by name. The house links keep the sort.
    let names = |page: &str| -> Vec<String> {
        page.split("<tbody>")
            .nth(1)
            .unwrap()
            .split("<tr>")
            .skip(1)
            .map(|r| {
                let r = &r[r.find("Waylaid Crate: ").unwrap() + 15..];
                r[..r.find('<').unwrap()].to_owned()
            })
            .collect()
    };
    let sorted = |by: &'static str| {
        let app = &app;
        async move {
            let (_, page) = app
                .get(&format!(
                    "/auctions/waylaid?region=eu&faction=horde&ruleset=pvp&sort={by}"
                ))
                .await;
            page
        }
    };
    let page = sorted("bundle").await;
    assert_eq!(names(&page)[..2], ["Apprentice Herbs", "Apprentice Ingots"]);
    assert!(page.contains(r#"<th class="num" aria-sort="ascending"><a href="/auctions/waylaid?region=eu&#38;faction=horde&#38;ruleset=pvp&#38;sort=bundle">"#));
    assert!(page.contains(
        r#"href="/auctions/waylaid?region=eu&#38;faction=alliance&#38;ruleset=pvp&#38;sort=bundle""#
    ));
    let page = sorted("found").await;
    assert_eq!(names(&page)[..2], ["Apprentice Ingots", "Apprentice Herbs"]);
    let page = sorted("crate").await;
    assert_eq!(
        names(&page)[..3],
        [
            "Apprentice Curiosities",
            "Apprentice Fabrics",
            "Apprentice Herbs"
        ]
    );
    assert_eq!(names(&page)[29], "Flowering Artisan Herbs");
}

#[tokio::test]
async fn a_favor_paying_back_more_than_it_costs_shows_the_silver_left_over() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Horde PvP: 2 Large Glimmering Shards at 1c fill an Apprentice Curiosities crate for 1c a
    // Favor, 49c less than each pays back; 10 Earthroot at 2s fill an Apprentice Herbs crate
    // for 3s 50c a Favor.
    seed_house(&db, 113, &[(11084, 1), (2449, 200)]).await;

    for sort in ["", "&sort=found", "&sort=bundle"] {
        let (status, page) = app
            .get(&format!(
                "/auctions/waylaid?region=eu&faction=horde&ruleset=pvp{sort}"
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
        let rows: Vec<String> = page
            .split("<tbody>")
            .nth(1)
            .unwrap()
            .split("<tr>")
            .skip(1)
            .map(|r| text_of(r).split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        // The gain sorts before any cost.
        assert!(
            rows[0].ends_with("5 not on sale 2 c 2 Large Glimmering Shard + 49 c back —"),
            "{sort}: {}",
            rows[0]
        );
        assert!(rows[1].contains("Apprentice Herbs"), "{sort}: {}", rows[1]);
        assert!(page.contains(r#"<td class="num up">+<span class="money">"#));
    }
}

#[tokio::test]
async fn the_potions_page_prices_each_brew_in_its_section() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (13463, "Dreamfoil", None, serde_json::json!({})),
            (13467, "Icecap", None, serde_json::json!({})),
            (
                8925,
                "Crystal Vial",
                None,
                serde_json::json!({"purchase_price": 400}),
            ),
            (
                3371,
                "Empty Vial",
                None,
                serde_json::json!({"purchase_price": 4}),
            ),
        ],
    )
    .await;
    // Horde PvP: a Major Mana Potion from 3 Dreamfoil at 20s, 2 Icecap at 30s and a vendor's
    // 4s Crystal Vial sells at 2g. A Minor Mana Potion's Mageroyal and Peacebloom are on sale
    // but not the potion. A Flask of the Titans is, but not 30 Gromsblood or a Black Lotus.
    seed_house(
        &db,
        113,
        &[
            (13463, 2_000),
            (13467, 3_000),
            (13444, 20_000),
            (785, 100),
            (2447, 50),
            (13510, 500_000),
            (8846, 100),
        ],
    )
    .await;

    let (status, page) = app
        .get("/auctions/potions?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Potions"]);
    assert!(page.contains(r#"<meta property="og:title" content="Potions: Horde PvP, Europe">"#));
    // The Major Mana Potion costs 1g 24s and sells for 1g 90s after the cut: 66s buying the
    // herbs, 72s over selling them (each would have left 95% of its price). The Minor Mana
    // Potion and Minor Rejuvenation Potion can be made but not sold here: after, cheapest
    // first.
    let recovery = section_text(&page, r#"<section class="overview-list" id="recovery">"#);
    assert!(
        recovery.contains(
            "Bought Major Mana Potion from 3 × Dreamfoil, 2 × Icecap, Crystal Vial (vendor) · \
             Alchemy 1 g 24 s 2 g 72 s 66 s Minor Mana Potion"
        ),
        "{recovery}"
    );
    assert!(
        recovery.contains(
            "Minor Mana Potion from Item 785, Item 2447, Empty Vial (vendor) · \
             Alchemy 1 s 54 c not on sale — — Minor Rejuvenation Potion"
        ),
        "{recovery}"
    );
    assert!(
        recovery.ends_with("8 more have neither their reagents nor their result on sale here."),
        "{recovery}"
    );
    // A flask on sale whose reagents aren't: its price, but no cost.
    let flasks = section_text(&page, r#"<section class="overview-list" id="flasks">"#);
    assert!(
        flasks.contains(
            "Flask of the Titans from 30 × Item 8846, 10 × Item 13423, Item 13468, \
             Crystal Vial (vendor) · Alchemy not on sale 50 g — —"
        ),
        "{flasks}"
    );
    assert!(page.contains(r##"<a class="segment" href="#flasks">Flasks</a>"##));
}

#[tokio::test]
async fn the_cooldowns_page_prices_each_craft_in_the_house_picked() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (14342, "Mooncloth", None, serde_json::json!({})),
            (14256, "Felcloth", None, serde_json::json!({})),
        ],
    )
    .await;
    // Mooncloth from two Felcloth at 1g: 3g on Horde PvP. Arcanite's bar and crystal are on
    // sale there too, but not the bar it makes.
    seed_house(
        &db,
        113,
        &[
            (14256, 10_000),
            (14342, 30_000),
            (12359, 5_000),
            (12363, 600_000),
        ],
    )
    .await;
    // Horde PvE's last snapshot is eight days old: not a price now.
    let old = zesquad::db::now() - 8 * 24 * 3_600;
    seed_house_at(&db, 114, old, &[(14256, 10_000), (14342, 30_000)]).await;

    // Nothing picked yet: the region's first house, Alliance PvP, never collected here, and
    // the page asks for the visitor's house.
    let (status, page) = app.get("/auctions/cooldowns").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Cooldowns"]);
    assert_eq!(picked(&page), ["Europe", "Alliance PvP"]);
    assert!(page.contains("Pick the house you trade in"));
    assert!(page.contains("No prices from the Alliance PvP house in the last 7 days"));
    // A link to it previews as the page and its house, not as the site.
    assert!(
        page.contains(r#"<meta property="og:title" content="Cooldowns: Alliance PvP, Europe">"#)
    );
    assert!(page.contains(
        "<meta property=\"og:description\" content=\"What each cooldown craft makes in \
         Alliance PvP, Europe, buying"
    ));

    // Horde PvP, picked in the link: remembered.
    let response = app
        .http
        .get(format!(
            "{}/auctions/cooldowns?region=eu&faction=horde&ruleset=pvp",
            app.base
        ))
        .send()
        .await
        .unwrap();
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(cookie.starts_with("zesquad_house=eu-113;"), "{cookie}");
    let page = response.text().await.unwrap();
    assert_eq!(picked(&page), ["Europe", "Horde PvP"]);
    assert!(!page.contains("Pick the house you trade in"));
    let table = {
        let at = page.find(r#"<table class="data market decide">"#).unwrap();
        let table = &page[at..at + page[at..].find("</table>").unwrap()];
        text_of(table)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Mooncloth first, as it pays: 3g less the 5% cut is 2g 85s. Your own Felcloth would
    // have left 95s each: 95s, 24s a day over 95 hours. Bought at 1g each: 85s, 21s 47c.
    // Arcanite's bar isn't on sale, so it can't be priced and goes last.
    assert!(
        table.starts_with(
            "Craft Reagents Sells for Profit over selling your reagents Vs selling Profit, buying them Bought \
             Mooncloth Tailoring 250 · from 2 × Felcloth, every 95 hours 2 g 3 g \
             95 s 24 s a day 85 s 21 s 47 c a day"
        ),
        "{table}"
    );
    assert!(
        table.contains("every 47 hours, shared with Transmute: Legionite"),
        "{table}"
    );
    let arcanite = table.find("Transmute: Arcanite").unwrap();
    assert!(
        table[arcanite..].contains("60 g 50 s not on sale — —"),
        "{table}"
    );
    // An item opens on the house shown.
    assert!(page.contains(r#"href="/auctions/items/14342?region=eu&#38;house=113""#));
    // The links to the other pages keep it.
    assert!(
        page.contains(r#"href="/auctions/processing?region=eu&#38;faction=horde&#38;ruleset=pvp""#)
    );

    // Remembered from the cookie.
    let page = app
        .get_with("/auctions/cooldowns", "zesquad_house=eu-113")
        .await
        .text()
        .await
        .unwrap();
    assert_eq!(picked(&page), ["Europe", "Horde PvP"]);
    // An old snapshot isn't now.
    let (_, page) = app
        .get("/auctions/cooldowns?region=eu&faction=horde&ruleset=pve")
        .await;
    assert!(page.contains("No prices from the Horde PvE house in the last 7 days"));
    // From the overview.
    let (_, page) = app.get("/auctions").await;
    assert_eq!(picked_pages(&page), ["Overview"]);
    assert!(page.contains(r#"href="/auctions/cooldowns?region=eu""#));
}

#[tokio::test]
async fn a_craft_costs_the_same_on_its_item_page_and_the_cooldowns_page() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Arcane Crystals: 37 at 15g and ten at 25g, so the median says 25g, but a transmute
    // needs only one and can have it for 15g. A Thorium Bar at 1g, the Arcanite Bar at 32g.
    let now = zesquad::db::now();
    seed_house(
        &db,
        111,
        &[(12359, 10_000), (12363, 250_000), (12360, 320_000)],
    )
    .await;
    seed_listings(&db, 111, now, &[(12363, 150_000, 37)]).await;

    // 32g less the 5% cut is 30g 40s, 14g 40s more than the 16g of reagents.
    let profit = "14 g 40 s";
    let (_, page) = app
        .get("/auctions/cooldowns?region=eu&faction=alliance&ruleset=pve")
        .await;
    let row = {
        let at = page.find("Transmute: Arcanite</a>").expect("arcanite");
        let row = &page[at..at + page[at..].find("</tr>").unwrap()];
        text_of(row)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(row.contains("16 g 32 g"), "{row}");
    assert!(row.contains(profit), "{row}");
    let page = app.get("/auctions/items/12360?region=eu&house=111").await.1;
    let panel = &page[page.find(r#"<section class="panel crafting">"#).unwrap()..];
    let panel = text_of(&panel[..panel.find("</section>").unwrap()])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        panel.contains(&format!("Profit buying the reagents {profit}")),
        "{panel}"
    );
}

/// The text of the craft table's row for `craft`, words squashed.
fn craft_row(page: &str, craft: &str) -> String {
    let at = page.find(&format!("{craft}</a>")).expect(craft);
    let row = &page[at..at + page[at..].find("</tr>").unwrap()];
    text_of(row)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn a_craft_sells_for_the_price_its_profit_comes_from() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Mooncloth typically costs 5g and a day ago 4g, but one is up at 3g now; two Felcloth
    // cost 2g. A Major Mana Potion is typically 2g, one is up at 1g 50s.
    let now = zesquad::db::now();
    seed_house_at(&db, 113, now - 86_400, &[(14342, 40_000)]).await;
    seed_house(
        &db,
        113,
        &[(14256, 10_000), (14342, 50_000), (13444, 20_000)],
    )
    .await;
    seed_listings(&db, 113, now, &[(14342, 30_000, 1), (13444, 15_000, 1)]).await;

    // 3g less the 5% cut is 2g 85s: 85s more than the Felcloth. The range stays the typical
    // price's, and the tooltip says so.
    let (_, page) = app
        .get("/auctions/cooldowns?region=eu&faction=horde&ruleset=pvp")
        .await;
    let row = craft_row(&page, "Mooncloth");
    assert!(row.contains("2 g 3 g 4 g – 5 g 95 s"), "{row}");
    assert!(row.contains("85 s"), "{row}");
    assert!(
        page.contains(r#"title="Typical price over 7 days: average 4g 50s, lowest 4g"#),
        "{page}"
    );
    let (_, page) = app
        .get("/auctions/potions?region=eu&faction=horde&ruleset=pvp")
        .await;
    let row = craft_row(&page, "Major Mana Potion");
    assert!(row.contains("not on sale 1 g 50 s — —"), "{row}");
}

#[tokio::test]
async fn a_craft_that_sold_out_is_not_on_sale() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Mooncloth and a Major Mana Potion were last on sale five days ago; Felcloth is now.
    let now = zesquad::db::now();
    let before = [(14256, 10_000), (14342, 40_000), (13444, 20_000)];
    seed_house_at(&db, 113, now - 5 * 86_400, &before).await;
    sqlx::query("DELETE FROM auction_listings")
        .execute(&db)
        .await
        .unwrap();
    seed_house_at(&db, 113, now, &[(14256, 10_000), (785, 100), (2447, 50)]).await;

    let (_, page) = app
        .get("/auctions/cooldowns?region=eu&faction=horde&ruleset=pvp")
        .await;
    let row = craft_row(&page, "Mooncloth");
    assert!(row.contains("2 g not on sale — —"), "{row}");
    // Neither its herbs nor the potion: counted with the others, not listed.
    let (_, page) = app
        .get("/auctions/potions?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert!(!page.contains("Major Mana Potion</a>"), "{page}");
}

#[tokio::test]
async fn the_processing_page_says_whether_processing_pays() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (2589, "Linen Cloth", Some(5), serde_json::json!({})),
            (2996, "Bolt of Linen Cloth", Some(5), serde_json::json!({})),
            (783, "Light Hide", Some(6), serde_json::json!({})),
            (4231, "Cured Light Hide", Some(6), serde_json::json!({})),
            (
                4289,
                "Salt",
                None,
                serde_json::json!({"purchase_price": 50}),
            ),
        ],
    )
    .await;
    seed_house(
        &db,
        110,
        &[(2589, 100), (2996, 300), (783, 1_000), (4231, 500)],
    )
    .await;

    let (status, page) = app.get("/auctions/processing").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Processing"]);
    // A bolt sells for 3s, 2s 85c after the cut; two Linen Cloth would have left 1s 90c:
    // 95c more, or 85c buying them at 2s.
    let cloth = section_text(&page, r#"id="cloth""#);
    assert!(
        cloth.contains("Bolt of Linen Cloth from 2 × Linen Cloth · Tailoring 3 s 2 s 95 c 85 c"),
        "{cloth}"
    );
    // Curing a hide loses both ways (4s 75c after the cut against 9s 50c for the hide and
    // 50c of salt), so it's folded away.
    let leather = section_text(&page, r#"id="leather""#);
    assert!(
        leather
            .contains("Nothing here pays in this house right now. 1 that loses either way Makes"),
        "{leather}"
    );
    assert!(
        leather.contains(
            "Cured Light Hide from Light Hide, Salt (vendor) · Leatherworking 5 s 10 s 50 c \
             − 5 s 25 c − 5 s 75 c"
        ),
        "{leather}"
    );
    assert!(page.contains(r##"<a class="segment" href="#cloth">Bolts of cloth</a>"##));
    // Leaded Vials were never seen, so nothing knows their price yet: they're queued to be
    // looked up with the items seen at houses.
    let queued: Option<(i64,)> = sqlx::query_as("SELECT id FROM items WHERE id = 3372")
        .fetch_optional(&db)
        .await
        .unwrap();
    assert_eq!(queued, Some((3372,)));
    // Only what can be priced here: no essences are on sale.
    assert!(!page.contains("Medium Leather") && !page.contains("Item 2319"));
    assert!(!page.contains("<h3>Enchanting essences</h3>"));
}

#[tokio::test]
async fn a_materials_page_shows_that_kind_on_sale() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_items(
        &db,
        &[
            (14256, "Felcloth", Some(5), serde_json::json!({"level": 50})),
            (
                2589,
                "Linen Cloth",
                Some(5),
                serde_json::json!({"level": 5}),
            ),
            (
                14047,
                "Runecloth",
                Some(5),
                serde_json::json!({"level": 50}),
            ),
            (
                2770,
                "Copper Ore",
                Some(7),
                serde_json::json!({"level": 10}),
            ),
            (
                2320,
                "Coarse Thread",
                Some(5),
                serde_json::json!({"level": 5}),
            ),
            (
                2996,
                "Bolt of Linen Cloth",
                Some(5),
                serde_json::json!({"level": 10}),
            ),
        ],
    )
    .await;
    seed_house(
        &db,
        110,
        &[
            (14256, 30_000),
            (2589, 60),
            (2770, 25),
            (2320, 10),
            (2996, 200),
        ],
    )
    .await;

    let (status, page) = app.get("/auctions/materials/cloth").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(picked_pages(&page), ["Cloth"]);
    assert!(
        page.contains("<h2>Cloth <span class=\"house-name\">· Alliance PvP, Europe</span></h2>")
    );
    // Lowest level first; Runecloth isn't on sale, the ore isn't cloth.
    let linen = page.find(">Linen Cloth</a>").expect("linen");
    let felcloth = page.find(">Felcloth</a>").expect("felcloth");
    assert!(linen < felcloth);
    assert!(!page.contains("Runecloth") && !page.contains("Copper Ore"));
    // By where it comes from: cloth, then bolts made from it, then thread from vendors.
    let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("no {text}"));
    assert!(at("<h3>From humanoids</h3>") < linen && felcloth < at("<h3>Made from them</h3>"));
    assert!(at("<h3>Made from them</h3>") < at(">Bolt of Linen Cloth</a>"));
    assert!(at("<h3>From vendors</h3>") < at(">Coarse Thread</a>"));
    assert!(!page.contains("<h3>Not sorted yet</h3>"));
    assert_eq!(picked(&page), ["Europe", "Alliance PvP", "Level"]);

    // Dearest first, and the house links keep it.
    let (_, page) = app.get("/auctions/materials/cloth?sort=price").await;
    assert_eq!(picked(&page), ["Europe", "Alliance PvP", "Price"]);
    assert!(page.find(">Felcloth</a>").unwrap() < page.find(">Linen Cloth</a>").unwrap());
    assert!(page.contains(
        r#"href="/auctions/materials/cloth?region=eu&#38;faction=horde&#38;ruleset=pvp&#38;sort=price""#
    ));
    // One house, so no region heading over its table.
    assert!(!page.contains(r#"<h3 class="region">"#));
    // An item's page opens on the house shown.
    assert!(page.contains(r#"href="/auctions/items/2589?region=eu&#38;house=110""#));

    // Another house has none.
    let (_, page) = app
        .get("/auctions/materials/cloth?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert!(page.contains("No prices from the Horde PvP house"));

    let (_, page) = app.get("/auctions/materials/ore").await;
    assert_eq!(picked_pages(&page), ["Metal &#38; stone"]);
    assert!(page.contains(">Copper Ore</a>"));
    let (status, _) = app.get("/auctions/materials/silk").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The overview's picked filter choices, in order, leaving out which auction page it is (see
/// [`picked_pages`]).
fn picked(page: &str) -> Vec<String> {
    match auction_pages(page) {
        Some(links) => all_picked(&page.replace(links, "")),
        None => all_picked(page),
    }
}

/// Which auction page is picked in the links between them.
fn picked_pages(page: &str) -> Vec<String> {
    auction_pages(page).map_or_else(Vec::new, all_picked)
}

/// The links between the auction pages, if the page has them.
fn auction_pages(page: &str) -> Option<&str> {
    let at = page.find(r#"class="overview-filters auction-pages""#)?;
    let len = page[at..].find("</div>")?;
    Some(&page[at..at + len])
}

/// Every choice picked in `page`, in order.
fn all_picked(page: &str) -> Vec<String> {
    page.split(r#"class="segment on""#)
        .skip(1)
        .map(|s| {
            let s = &s[s.find('>').unwrap() + 1..];
            s[..s.find("</a>").unwrap()].to_owned()
        })
        .collect()
}

#[tokio::test]
async fn the_auction_overview_is_ranked_once_until_its_data_changes() {
    use zesquad::{db, ranking};
    use zesquad_core::auctions::{ItemPrices, Snapshot};

    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    seed_overview(&db).await;
    let stored = async || db::ranking(&db, Region::Eu).await.unwrap();
    assert_eq!(stored().await, None);

    // The first visit ranks and stores it; the sync then finds nothing to do.
    let (_, page) = app.get("/auctions").await;
    let first = stored().await.expect("stored by the visit");
    assert_eq!(first.version, ranking::VERSION);
    let gaps = |page: &str| {
        let rows = overview_lists(page)[2].1.clone();
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert!(gaps(&page).contains("PvE houses 10c 50c"));
    let now = db::now();
    assert!(!ranking::refresh(&db, Region::Eu, now).await.unwrap());

    // What's stored is what's shown: a ranking that only changed in the database shows as is.
    let changed = first.ranked.replace("\"horde\":50", "\"horde\":70");
    assert_ne!(changed, first.ranked);
    let edited = db::StoredRanking {
        ranked: changed,
        ..first.clone()
    };
    db::store_ranking(&db, Region::Eu, &edited, now)
        .await
        .unwrap();
    let (_, page) = app.get("/auctions").await;
    assert!(
        gaps(&page).contains("PvE houses 10c 70c"),
        "read, not ranked"
    );

    // A new snapshot makes it stale: the sync ranks it again.
    let snapshot = Snapshot {
        items: vec![ItemPrices {
            item: 2589,
            min_price: 90,
            median_price: 90,
            quantity: 60,
            auctions: 6,
        }],
        fingerprint: 1,
    };
    db::store_auctions(&db, Region::Eu, 114, now + 120, &snapshot)
        .await
        .unwrap();
    assert!(ranking::refresh(&db, Region::Eu, now).await.unwrap());
    assert_ne!(stored().await.unwrap().source, first.source);
    let (_, page) = app.get("/auctions").await;
    assert!(gaps(&page).contains("PvE houses 10c 90c"));

    // So does a new version of the rules, or a ranking that can't be read.
    for broken in [
        db::StoredRanking {
            version: ranking::VERSION - 1,
            ..stored().await.unwrap()
        },
        db::StoredRanking {
            ranked: "{}".into(),
            ..stored().await.unwrap()
        },
    ] {
        db::store_ranking(&db, Region::Eu, &broken, now)
            .await
            .unwrap();
        assert!(ranking::refresh(&db, Region::Eu, now).await.unwrap());
    }
}

/// Stores what Battle.net said about an item at `at`: its vendor price, if it has one.
async fn learn_item(db: &sqlx::SqlitePool, id: u32, at: i64, sell_price: Option<u64>) {
    use zesquad::db::{ItemFetch, store_item};
    let json = serde_json::json!({
        "id": id, "name": format!("Made-up Item {id}"), "sell_price": sell_price.unwrap_or(0)
    })
    .to_string();
    let found = ItemFetch::Found {
        item: &zesquad_core::items::parse(&json).unwrap(),
        source: zesquad_core::items::Source::Forever,
        json: &json,
    };
    store_item(db, id, at, found).await.unwrap();
}

#[tokio::test]
async fn new_vendor_prices_and_nothing_else_about_items_rank_the_overview_again() {
    use zesquad::{db, ranking};

    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    let now = db::now();
    seed_house(&db, 113, &[(700_001, 10), (700_002, 10)]).await;
    let bargains = async || {
        let (_, page) = app.get("/auctions").await;
        text_of(&overview_lists(&page)[3].1).trim().to_owned()
    };
    let refresh = async || ranking::refresh(&db, Region::Eu, now).await.unwrap();

    // Someone opens the overview in the middle of a round of lookups, all stored at one time.
    learn_item(&db, 700_001, now, Some(500)).await;
    let rows = bargains().await;
    assert!(
        rows.contains("Item 700001") && !rows.contains("700002"),
        "{rows}"
    );
    learn_item(&db, 700_002, now, Some(500)).await;
    assert!(refresh().await, "the rest of the round is ranked too");
    assert!(bargains().await.contains("Item 700002"));

    // A lookup that brings no vendor price changes nothing the overview is ranked by.
    learn_item(&db, 700_003, now + 60, None).await;
    db::store_item(&db, 700_004, now + 120, db::ItemFetch::Missing)
        .await
        .unwrap();
    db::store_item(&db, 700_005, now + 180, db::ItemFetch::Failed("503"))
        .await
        .unwrap();
    assert!(!refresh().await);
}

#[tokio::test]
async fn the_auction_sync_leaves_the_overview_ranked_after_its_lookups() {
    use zesquad::{db, ranking};

    let app = app_with_auctions(true, None, true).await;
    let db = app.db().await;
    // Icons come after the items in a round.
    for _ in 0..200 {
        if db::item_counts(&db).await.unwrap().icons == 5 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(db::item_counts(&db).await.unwrap().icons, 5);
    let ranked = ranking::refresh(&db, Region::Eu, db::now()).await.unwrap();
    assert!(!ranked, "nothing left for the next visitor to rank");
}

#[tokio::test]
async fn the_auction_overview_leaves_out_a_house_days_behind() {
    use zesquad::db;

    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    let now = db::now();
    learn_item(&db, 700_001, now, Some(500)).await;
    // Horde PvE was last collected a day ago, with an item under the vendor's price and
    // Mooncloth (14342) to make from Felcloth (14256); Horde PvP just now, without either.
    let items = [(700_001, 10), (14256, 10_000), (14342, 30_000)];
    seed_house_at(&db, 114, now - 86_400, &items).await;
    seed_house(&db, 113, &[(700_001, 900)]).await;
    let offers = async || {
        let page = app.get_with("/auctions", "zesquad_house=eu-114").await;
        let lists = overview_lists(&page.text().await.unwrap());
        let rows = |i: usize| text_of(&lists[i].1).trim().to_owned();
        (rows(3), rows(6))
    };
    let (bargains, crafts) = offers().await;
    assert!(bargains.contains("Item 700001"), "{bargains}");
    assert!(crafts.contains("Item 14342"), "{crafts}");

    // Three days ago, it isn't what's on sale now.
    for (table, column) in [
        ("auction_snapshots", "at"),
        ("auction_snapshot_times", "at"),
        ("auction_listings", "taken"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET {column} = {column} - 2 * 86400 WHERE house = 114"
        )))
        .execute(&db)
        .await
        .unwrap();
    }
    assert_eq!(offers().await, (String::new(), String::new()));
    let left_out = "Horde PvE is left out: its latest snapshot is from 3 days ago.";
    let (_, page) = app.get("/auctions").await;
    assert!(page.contains(left_out), "{page}");
    // Nothing to leave out among the houses filtered by.
    let (_, page) = app.get("/auctions?ruleset=pvp").await;
    assert!(!page.contains("left out"), "{page}");
}

/// Six days of hourly snapshots in EU Horde `PvP` up to `today`, on the hour: 2589's lowest
/// listing is 1s, but 80c at 04:00 CET; Light Leather's (2318) is 10s, but 8s at 22:00 US
/// Eastern, so each zone has a dip of its own whatever the daylight saving in the week. Each
/// hour compared with the one before: 1 of 2589 sold an hour (enough not to be a thin market),
/// 3 in the hour to 05:00 CET, and the house selling 40 an hour, 100 in that one.
async fn seed_hours(db: &sqlx::SqlitePool, today: i64) {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};
    use zesquad_core::time_of_day::Zone;
    let prices = |item, lowest| ItemPrices {
        item,
        min_price: lowest,
        median_price: 2 * lowest,
        quantity: 30,
        auctions: 6,
    };
    let (cet, et) = (Zone::get("cet").unwrap(), Zone::get("et").unwrap());
    for hour in 0..6 * 24 {
        let at = today - 6 * DAY + hour * 3_600;
        let cet = cet.day_hour(at).1;
        let et = et.day_hour(at).1;
        let snapshot = Snapshot {
            items: vec![
                prices(2318, if et == 22 { 800 } else { 1_000 }),
                prices(2589, if cet == 4 { 80 } else { 100 }),
            ],
            fingerprint: u64::try_from(at).unwrap(),
        };
        zesquad::db::store_auctions(db, Region::Eu, 113, at, &snapshot)
            .await
            .unwrap();
        let (item, house) = if cet == 5 { (3, 97) } else { (1, 39) };
        for (id, sold) in [(2589, item), (2318, house)] {
            sqlx::query(
                "INSERT INTO auction_sales (region, house, at, item, sold, value)
                 VALUES ('eu', 113, ?, ?, ?, 1)",
            )
            .bind(at)
            .bind(id)
            .bind(sold)
            .execute(db)
            .await
            .unwrap();
        }
        sqlx::query(
            "UPDATE auction_snapshot_times SET compared = 3600, sold = ?
             WHERE region = 'eu' AND house = 113 AND at = ?",
        )
        .bind(item + house)
        .bind(at)
        .execute(db)
        .await
        .unwrap();
    }
}

// For the overview: two whole days of hourly snapshots of EU Horde PvP, condensed as the sync
// does (2589 goes from 1s to 4s 50c, Light Leather halves, 4306 jumps ninetyfold but its 30
// on sale are in two auctions, one seller's whim, so it doesn't count), and EU's PvE houses now, with 2589 five times dearer on the Horde side.
async fn seed_overview(db: &sqlx::SqlitePool) {
    use zesquad::db;
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};

    let price = |item, median, quantity, auctions| ItemPrices {
        item,
        min_price: median,
        median_price: median,
        quantity,
        auctions,
    };
    let now = zesquad::db::now();
    let today = now.div_euclid(DAY) * DAY;
    for (day, prices) in [
        (
            today - 2 * DAY,
            [
                price(2589, 100, 30, 6),
                price(2318, 50, 40, 5),
                price(4306, 10, 30, 2),
            ],
        ),
        (
            today - DAY,
            [
                price(2589, 450, 30, 6),
                price(2318, 25, 40, 5),
                price(4306, 900, 30, 2),
            ],
        ),
    ] {
        for hour in 0..12 {
            let at = day + hour * 3_600;
            let snapshot = Snapshot {
                items: prices.to_vec(),
                fingerprint: u64::try_from(at).unwrap(),
            };
            db::store_auctions(db, Region::Eu, 113, at, &snapshot)
                .await
                .unwrap();
            // A sale an hour of each: a dozen a day, enough to be a market.
            for item in [2589, 2318, 4306] {
                sold(db, 113, at, item, 1).await;
            }
        }
    }
    db::condense_auctions(db, Region::Eu, 113, now, 7)
        .await
        .unwrap();
    // EU Alliance PvE is a day behind: 4306 moved a lot there, but on an older day, so it
    // mustn't show among the last day's moves.
    let behind = today.div_euclid(DAY) - 2;
    for (day, median) in [(behind - 1, 10), (behind, 9_000)] {
        sqlx::query(
            "INSERT OR REPLACE INTO auction_daily
             (region, house, day, item, min_price, median_price, max_price, quantity, snapshots)
             VALUES ('eu', 111, ?, 4306, ?, ?, ?, 50, 24)",
        )
        .bind(day)
        .bind(median)
        .bind(median)
        .bind(median)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::query(
        "UPDATE auction_houses SET condensed_through = ? WHERE region = 'eu' AND house = 111",
    )
    .bind(behind)
    .execute(db)
    .await
    .unwrap();
    for (house, median) in [(111, 10), (114, 50)] {
        let snapshot = Snapshot {
            items: vec![price(2589, median, 60, 6)],
            fingerprint: u64::from(house),
        };
        db::store_auctions(db, Region::Eu, house, now + 60, &snapshot)
            .await
            .unwrap();
        // Six hours compared before it, 2589 selling 2 an hour on both sides: 48 a day.
        for hour in 1..=6 {
            let at = now - hour * 3_600;
            sqlx::query(
                "INSERT INTO auction_snapshot_times (region, house, at, items, compared)
                 VALUES ('eu', ?, ?, 1, 3600)",
            )
            .bind(house)
            .bind(at)
            .execute(db)
            .await
            .unwrap();
            sold(db, house, at, 2589, 2).await;
        }
    }
}

/// Records `n` of `item` sold in EU `house` in the comparison ending at `at`.
async fn sold(db: &sqlx::SqlitePool, house: u32, at: i64, item: u32, n: u64) {
    sqlx::query(
        "INSERT INTO auction_sales (region, house, at, item, sold, value)
         VALUES ('eu', ?, ?, ?, ?, ?)",
    )
    .bind(house)
    .bind(at)
    .bind(item)
    .bind(i64::try_from(n).unwrap())
    .bind(i64::try_from(n * 10).unwrap())
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn rising_and_falling_share_one_hint() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;
    let (_, page) = app.get("/auctions").await;

    // Rising and falling are read the same way: one hint, above both, said once.
    let pair = &page[page.find(r#"<div class="overview-pair">"#).unwrap()..];
    assert!(
        pair.starts_with(
            r#"<div class="overview-pair">
  <p class="hint shared">The typical price over a whole day"#
        ),
        "{pair}"
    );
    assert_eq!(
        page.matches("The typical price over a whole day").count(),
        1
    );
}

#[tokio::test]
async fn the_overview_folds_how_its_lists_are_worked_out() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    seed_overview(&app.db().await).await;
    let (_, page) = app.get("/auctions").await;

    // Each long hint says how to read its list; the thresholds wait in a fold, with the doc
    // that explains them in full. Short ones stay as they are.
    let overview = &page[page.find(r#"<div class="overview-grid">"#).unwrap()..];
    let folds =
        method_folds(&overview[..overview.find(r#"<details class="collecting">"#).unwrap()]);
    let docs: Vec<&str> = folds.iter().map(|(_, doc)| doc.as_str()).collect();
    assert_eq!(
        docs,
        [
            "architecture.md#auction-prices",
            "architecture.md#auction-prices",
            "architecture.md#sales",
            "crafting.md",
        ]
    );
    assert!(
        folds[0]
            .0
            .contains("Only items with 20 units in 5 auctions up and 10 sold on both days"),
        "{}",
        folds[0].0
    );
    assert!(
        folds[1]
            .0
            .contains("Only items with 5 auctions up and 10 sold a day on each side"),
        "{}",
        folds[1].0
    );
    assert!(
        folds[2].0.contains("ones bought within the hour"),
        "{}",
        folds[2].0
    );
    assert!(folds[3].0.contains("5% cut"), "{}", folds[3].0);

    // How prices are collected links its docs too.
    let collecting = &page[page.find(r#"<details class="collecting">"#).unwrap()..];
    for doc in [
        "architecture.md#auction-prices",
        "architecture.md#sales",
        "battlenet-api.md#auction-houses",
    ] {
        assert!(
            collecting.contains(&format!(
                r#"href="https://github.com/tinnet/zesquad/blob/main/docs/{doc}""#
            )),
            "{doc}"
        );
    }
}

#[tokio::test]
async fn the_auction_pages_get_a_wider_column() {
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions/items/2318?region=eu", "Light Leather")
        .await;
    // The auction pages are tables and charts, so they get the room; the rest keep theirs.
    for path in [
        "/auctions",
        "/auctions/items/2318?region=eu",
        "/auctions/items/2318?region=eu&q=ITEM",
    ] {
        let (_, page) = app.get(path).await;
        assert!(page.contains(r#"<body class="wide">"#), "{path}");
    }
    let (_, squads) = app.get("/squads").await;
    assert!(squads.contains("<body>"));
}

/// An item page's tiles, in parts that a narrow tile breaks between rather than inside: the
/// latest price's time (the clock time, then how long ago), and what's on sale (the units as
/// the figure, the auctions they're in under it).
fn assert_item_tiles(page: &str) {
    let tile = &page[page
        .find("<dt>Typical price</dt>")
        .expect("a typical price")..];
    let note = &tile[tile.find(r#"<dd class="note">"#).expect("its time")..];
    let note = &note[r#"<dd class="note">"#.len()..note.find("</dd>").unwrap()];
    let (clock_time, ago) = note
        .strip_prefix("<span>")
        .and_then(|n| n.strip_suffix("</span>"))
        .and_then(|n| n.split_once(",</span> <span>"))
        .expect("a time and how long ago");
    let (clock, zone) = clock_time.split_once(' ').unwrap();
    assert!(
        clock.len() == 5 && clock.as_bytes()[2] == b':' && !zone.is_empty(),
        "{note}"
    );
    assert!(ago.ends_with("ago") || ago == "just now", "{note}");

    let on_sale = &page[page.find("<dt>On sale</dt>").expect("what's on sale")..];
    let on_sale = &on_sale[..on_sale.find("</div>").unwrap()];
    let (units, auctions) = on_sale["<dt>On sale</dt><dd>".len()..]
        .split_once(r#"</dd><dd class="note"><span>in "#)
        .expect("units, then the auctions under them");
    assert!(units.parse::<u64>().is_ok(), "{on_sale}");
    assert!(auctions.contains(" auction"), "{on_sale}");
}

/// Each overview list on a page, as its title and the text of its rows.
fn overview_lists(page: &str) -> Vec<(String, String)> {
    page.split(r#"<section class="overview-list""#)
        .skip(1)
        .map(|s| {
            let s = &s[..s.find("</section>").unwrap()];
            let title = &s[s.find("<h3>").unwrap() + 4..s.find("</h3>").unwrap()];
            let rows = s
                .find("<tbody>")
                .map_or("", |i| &s[i..i + s[i..].find("</tbody>").unwrap()]);
            (title.to_owned(), text(rows))
        })
        .collect()
}

/// The method folds in a part of a page: each one's text and the doc it links to, on GitHub.
fn method_folds(part: &str) -> Vec<(String, String)> {
    const DOCS: &str = "https://github.com/tinnet/zesquad/blob/main/docs/";
    part.split(r#"<details class="method"#)
        .skip(1)
        .map(|d| {
            let d = &d[..d.find("</details>").unwrap()];
            assert!(d.contains("<summary>How it's worked out</summary>"), "{d}");
            let href = d
                .split(r#"<a href=""#)
                .nth(1)
                .map_or("", |a| &a[..a.find('"').unwrap()]);
            assert!(href.starts_with(DOCS), "{d}");
            (text_of(d), href[DOCS.len()..].to_owned())
        })
        .collect()
}

/// Where each overview list's rows link, in order (not its hint's doc link).
fn overview_links(page: &str) -> Vec<Vec<String>> {
    page.split(r#"<section class="overview-list""#)
        .skip(1)
        .map(|s| {
            let s = &s[..s.find("</section>").unwrap()];
            let s = &s[..s.find("</tbody>").unwrap_or(s.len())];
            s[s.find("<tbody>").unwrap_or(s.len())..]
                .split(r#"<a href=""#)
                .skip(1)
                .map(|a| a[..a.find('"').unwrap()].replace("&#38;", "&"))
                .collect()
        })
        .collect()
}

/// The text of some HTML, without its tags.
fn text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

#[tokio::test]
async fn battle_net_is_left_alone_for_as_long_as_a_429_asks() {
    use zesquad::auctions::AuctionSync;
    use zesquad::db;
    use zesquad_core::auctions::followed;

    let (fake_url, fake) = start_fake().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db::open(&dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let config = zesquad::armory::Config::new(
        CLIENT_ID.into(),
        CLIENT_SECRET.into(),
        Some(&fake_url),
        &format!("{fake_url}/token"),
    )
    .unwrap();
    let sync = AuctionSync {
        db: db.clone(),
        client: Arc::new(zesquad::armory::Client::new(config).unwrap()),
        archive: None,
    };
    let eu = |id| {
        followed()
            .find(|h| h.region == Region::Eu && h.id == id)
            .unwrap()
    };
    sync.update(eu(110), 1_000).await.unwrap();
    let item_requests = || fake.item_requests.lock().unwrap().len();
    let dump_requests = || fake.auction_requests.lock().unwrap().len();
    let media_requests = || fake.media_requests.load(Ordering::SeqCst);

    // A 429 ends the round after one request, and the item isn't marked as failed.
    fake.items_limited.store(true, Ordering::SeqCst);
    sync.learn_items().await.unwrap();
    sync.learn_icons().await.unwrap();
    assert_eq!(item_requests(), 1);
    assert_eq!(media_requests(), 0, "icons wait too");
    assert_eq!(db::item_counts(&db).await.unwrap().failed, 0);

    // Until the Retry-After has passed nothing at all is sent, dumps included.
    fake.items_limited.store(false, Ordering::SeqCst);
    sync.learn_items().await.unwrap();
    sync.learn_icons().await.unwrap();
    assert_eq!(item_requests(), 1, "no item lookups while paused");
    assert_eq!(media_requests(), 0, "no icon lookups while paused");
    let dumps = dump_requests();
    sync.update(eu(113), 2_000).await.unwrap();
    assert_eq!(dump_requests(), dumps, "no dumps while paused");
    let status = db::house_status(&db, Region::Eu, 113).await.unwrap();
    assert!(status.error.unwrap().contains("429"));
    assert_eq!(db::item_counts(&db).await.unwrap().forever, 0);

    // Then lookups carry on where they stopped.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    sync.learn_items().await.unwrap();
    sync.learn_icons().await.unwrap();
    let counts = db::item_counts(&db).await.unwrap();
    assert_eq!((counts.forever, counts.classic, counts.missing), (4, 1, 1));
    assert_eq!(media_requests(), 6, "each item's icon, once");
    assert_eq!(counts.icons, 5);
}

#[tokio::test]
async fn a_token_battle_net_no_longer_takes_is_replaced() {
    // Hands out the tokens 1, 2, 3, … and takes only those from `good` on.
    let (issued, good) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(1)));
    let (counter, oldest) = (issued.clone(), good.clone());
    let token = move || async move {
        let token = counter.fetch_add(1, Ordering::SeqCst) + 1;
        axum::Json(serde_json::json!({
            "access_token": token.to_string(), "token_type": "bearer", "expires_in": 86399
        }))
    };
    let api = move |headers: HeaderMap| async move {
        let sent = headers[header::AUTHORIZATION].to_str().unwrap();
        let token: u64 = sent.strip_prefix("Bearer ").unwrap().parse().unwrap();
        if token >= oldest.load(Ordering::SeqCst) {
            StatusCode::OK
        } else {
            StatusCode::UNAUTHORIZED
        }
    };
    let battle_net = Router::new()
        .route("/token", post(token))
        .route("/data/{*path}", get(api));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, battle_net).await });
    let config = zesquad::armory::Config::new(
        CLIENT_ID.into(),
        CLIENT_SECRET.into(),
        Some(&url),
        &format!("{url}/token"),
    )
    .unwrap();
    let client = zesquad::armory::Client::new(config).unwrap();
    let ask = || client.raw(Region::Eu, "/data/wow/region/index", "dynamic-forever-eu");

    // One token does for many requests.
    assert_eq!(ask().await.unwrap().0, StatusCode::OK);
    assert_eq!(ask().await.unwrap().0, StatusCode::OK);
    assert_eq!(issued.load(Ordering::SeqCst), 1);

    // Revoked long before it expires: the same request goes through with a new one.
    good.store(2, Ordering::SeqCst);
    assert_eq!(ask().await.unwrap().0, StatusCode::OK);
    assert_eq!(issued.load(Ordering::SeqCst), 2);

    // When a fresh one isn't taken either, it gives up after that one.
    good.store(u64::MAX, Ordering::SeqCst);
    let error = ask().await.unwrap_err().to_string();
    assert!(error.contains("rejected a fresh token"), "{error}");
    assert_eq!(issued.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn followed_auction_dumps_are_archived() {
    let app = app_with_auctions(true, None, true).await;
    // Every dump fetched is uploaded after the round; US 111 is down.
    let mut archived = Vec::new();
    for _ in 0..100 {
        archived = app.fake.archived.lock().unwrap().keys().cloned().collect();
        if archived.len() >= 14 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(archived.len(), 14, "{archived:?}");
    assert!(
        archived.contains(&"zesquad/us/110/2026-11-20/20261120T202348Z-items.json.zst".to_owned()),
        "{archived:?}"
    );
    assert!(!archived.iter().any(|k| k.starts_with("zesquad/us/111/")));
}

#[tokio::test]
async fn new_auction_dumps_are_archived_until_uploaded() {
    use zesquad::archive::Archive;
    use zesquad::auctions::AuctionSync;
    use zesquad::db;
    use zesquad_core::auctions::followed;

    let (fake_url, fake) = start_fake().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db::open(&dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let config = zesquad::armory::Config::new(
        CLIENT_ID.into(),
        CLIENT_SECRET.into(),
        Some(&fake_url),
        &format!("{fake_url}/token"),
    )
    .unwrap();
    let spool = dir.path().join("archive");
    let archive = Arc::new(Archive::new(archive_config(&fake_url, &spool)).unwrap());
    let sync = AuctionSync {
        db: db.clone(),
        client: Arc::new(zesquad::armory::Client::new(config).unwrap()),
        archive: Some(archive.clone()),
    };
    let eu = |id| {
        followed()
            .find(|h| h.region == Region::Eu && h.id == id)
            .unwrap()
    };
    let waiting = |key: &str| spool.join(key);

    // Each new dump is kept as sent, named by its Last-Modified, until it's uploaded.
    fake.archive_down.store(true, Ordering::SeqCst);
    sync.update(eu(110), 1_000).await.unwrap();
    let items = "eu/110/2026-11-20/20261120T202348Z-items.json.zst";
    let commodities = "eu/110/2026-11-20/20261120T202348Z-commodities.json.zst";
    assert_eq!(
        unzstd(&std::fs::read(waiting(items)).unwrap()),
        fixture("auctions")
    );
    assert_eq!(
        unzstd(&std::fs::read(waiting(commodities)).unwrap()),
        fixture("commodities")
    );

    // While the bucket is down, they wait.
    assert!(archive.upload().await.is_err());
    assert!(waiting(items).exists());
    assert!(fake.archived.lock().unwrap().is_empty());

    // Then they're uploaded and removed, day folder and all.
    fake.archive_down.store(false, Ordering::SeqCst);
    assert_eq!(archive.upload().await.unwrap(), 2);
    assert!(!waiting(items).exists() && !waiting(commodities).exists());
    assert!(!spool.join("eu/110/2026-11-20").exists());
    {
        let archived = fake.archived.lock().unwrap();
        assert_eq!(
            unzstd(&archived[&format!("zesquad/{items}")]),
            fixture("auctions")
        );
        assert_eq!(archived.len(), 2);
    }

    // A dump that hasn't changed isn't kept again.
    sync.update(eu(110), 2_000).await.unwrap();
    assert_eq!(archive.upload().await.unwrap(), 0);

    // Nor one only fetched again to complete a snapshot: when only EU 113's commodities
    // changed, only they are new.
    sync.update(eu(113), 1_000).await.unwrap();
    assert_eq!(archive.upload().await.unwrap(), 2);
    sync.update(eu(113), 2_000).await.unwrap();
    assert!(waiting("eu/113/2026-11-20/20261120T212348Z-commodities.json.zst").exists());
    assert!(!waiting("eu/113/2026-11-20/20261120T202348Z-items.json.zst").exists());
    assert_eq!(archive.upload().await.unwrap(), 1);
    let archived: Vec<String> = fake.archived.lock().unwrap().keys().cloned().collect();
    assert_eq!(
        archived,
        [
            "zesquad/eu/110/2026-11-20/20261120T202348Z-commodities.json.zst",
            "zesquad/eu/110/2026-11-20/20261120T202348Z-items.json.zst",
            "zesquad/eu/113/2026-11-20/20261120T202348Z-items.json.zst",
            "zesquad/eu/113/2026-11-20/20261120T212348Z-commodities.json.zst",
        ]
    );
    assert_eq!(archive.upload().await.unwrap(), 0, "nothing left");
}

#[tokio::test]
async fn unchanged_auction_dumps_are_not_downloaded_again() {
    use zesquad::auctions::AuctionSync;
    use zesquad::db;
    use zesquad_core::auctions::followed;

    let (fake_url, fake) = start_fake().await;
    let dir = tempfile::tempdir().unwrap();
    let db = db::open(&dir.path().join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let config = zesquad::armory::Config::new(
        CLIENT_ID.into(),
        CLIENT_SECRET.into(),
        Some(&fake_url),
        &format!("{fake_url}/token"),
    )
    .unwrap();
    let sync = AuctionSync {
        db: db.clone(),
        client: Arc::new(zesquad::armory::Client::new(config).unwrap()),
        archive: None,
    };
    let eu = |id| {
        followed()
            .find(|h| h.region == Region::Eu && h.id == id)
            .unwrap()
    };
    let requests = || std::mem::take(&mut *fake.auction_requests.lock().unwrap());

    // The first time, both dumps are fetched plainly and their Last-Modified kept.
    sync.update(eu(110), 1_000).await.unwrap();
    assert_eq!(requests(), ["eu/110", "eu/110/commodities"]);
    assert_eq!(
        db::auctions_modified(&db, Region::Eu, 110).await.unwrap(),
        db::DumpsModified {
            items: Some(DUMPS_MODIFIED.into()),
            commodities: Some(DUMPS_MODIFIED.into()),
        }
    );

    // Then Battle.net is asked whether they changed; they haven't, so nothing new is stored.
    sync.update(eu(110), 2_000).await.unwrap();
    assert_eq!(
        requests(),
        [
            "eu/110 if-modified-since",
            "eu/110/commodities if-modified-since"
        ]
    );
    let status = db::house_status(&db, Region::Eu, 110).await.unwrap();
    assert_eq!((status.snapshots, status.checked_at), (1, Some(2_000)));
    assert_eq!(status.error, None);

    // When only one dump changed, the other is fetched again to make a whole snapshot.
    sync.update(eu(113), 1_000).await.unwrap();
    requests();
    sync.update(eu(113), 2_000).await.unwrap();
    assert_eq!(
        requests(),
        [
            "eu/113 if-modified-since",
            "eu/113/commodities if-modified-since",
            "eu/113"
        ]
    );
    assert_eq!(
        db::house_status(&db, Region::Eu, 113)
            .await
            .unwrap()
            .checked_at,
        Some(2_000)
    );
}

/// An auction sync against the fake with a database of its own, keeping raw dumps in the folder's
/// `archive`.
async fn auction_sync(
    fake_url: &str,
    dir: &std::path::Path,
) -> (sqlx::SqlitePool, zesquad::auctions::AuctionSync) {
    let db = zesquad::db::open(&dir.join("zesquad.db"), Region::Eu)
        .await
        .unwrap();
    let config = zesquad::armory::Config::new(
        CLIENT_ID.into(),
        CLIENT_SECRET.into(),
        Some(fake_url),
        &format!("{fake_url}/token"),
    )
    .unwrap();
    let archive = zesquad::archive::Archive::new(archive_config(fake_url, &dir.join("archive")));
    let sync = zesquad::auctions::AuctionSync {
        db: db.clone(),
        client: Arc::new(zesquad::armory::Client::new(config).unwrap()),
        archive: Some(Arc::new(archive.unwrap())),
    };
    (db, sync)
}

#[tokio::test]
async fn an_auction_dump_published_between_two_requests_is_archived_and_compared() {
    use zesquad::db;
    use zesquad_core::auctions::followed;

    let (fake_url, fake) = start_fake().await;
    let dir = tempfile::tempdir().unwrap();
    let (db, sync) = auction_sync(&fake_url, dir.path()).await;
    let eu110 = followed()
        .find(|h| h.region == Region::Eu && h.id == 110)
        .unwrap();
    sync.update(eu110, 1_000).await.unwrap();
    fake.auction_requests.lock().unwrap().clear();

    // The items dump hasn't changed yet, the commodities have: asked again, so has the other.
    fake.dumps_due.store(true, Ordering::SeqCst);
    sync.update(eu110, 4_600).await.unwrap();
    assert_eq!(
        *fake.auction_requests.lock().unwrap(),
        [
            "eu/110 if-modified-since",
            "eu/110/commodities if-modified-since",
            "eu/110"
        ]
    );
    for (kind, commodities) in [("items", false), ("commodities", true)] {
        let kept = dir.path().join(format!(
            "archive/eu/110/2026-11-20/20261120T212348Z-{kind}.json.zst"
        ));
        assert!(kept.exists(), "the new {kind} dump is kept");
        assert_eq!(
            unzstd(&std::fs::read(kept).unwrap()),
            next_dump(commodities)
        );
    }
    let sales = db::sales_since(&db, Region::Eu, 110, None, 0)
        .await
        .unwrap();
    assert_eq!((sales.seconds, sales.items.len()), (3_600, 2));
}

#[tokio::test]
async fn a_dump_without_auctions_is_not_a_house_selling_out() {
    use zesquad::db;
    use zesquad_core::auctions::followed;

    let (fake_url, fake) = start_fake().await;
    let dir = tempfile::tempdir().unwrap();
    let (db, sync) = auction_sync(&fake_url, dir.path()).await;
    let eu110 = followed()
        .find(|h| h.region == Region::Eu && h.id == 110)
        .unwrap();
    sync.update(eu110, 1_000).await.unwrap();
    let sales = || db::sales_since(&db, Region::Eu, 110, None, 0);
    let status = || db::house_status(&db, Region::Eu, 110);

    // An hour later the items dump is there but empty: nothing is stored, and the house says so.
    fake.next_dumps.store(true, Ordering::SeqCst);
    fake.empty_items.store(true, Ordering::SeqCst);
    sync.update(eu110, 4_600).await.unwrap();
    assert_eq!(sales().await.unwrap().items, []);
    let failed = status().await.unwrap();
    assert_eq!(failed.snapshots, 1);
    assert!(failed.error.unwrap().contains("without auctions"));

    // Once it's whole again, it's compared with the last whole one.
    fake.empty_items.store(false, Ordering::SeqCst);
    sync.update(eu110, 5_500).await.unwrap();
    let sales = sales().await.unwrap();
    assert_eq!((sales.seconds, sales.items.len()), (3_600, 2));
    let status = status().await.unwrap();
    assert_eq!((status.snapshots, status.error), (2, None));
}

/// `html`'s text, each tag a space.
fn text_of(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                out.push(' ');
            }
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

#[tokio::test]
async fn sales_are_estimated_from_auctions_gone_by_the_next_dump() {
    use zesquad::auctions::AuctionSync;
    use zesquad::db;
    use zesquad_core::auctions::followed;
    use zesquad_core::sales::ItemSales;

    let app = app_with_auctions(true, None, true).await;
    let page = app
        .wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    assert!(page.contains("Nothing yet: this needs a few hours of hourly dumps to compare."));
    let db = app.db().await;
    let config = zesquad::armory::Config::new(
        CLIENT_ID.into(),
        CLIENT_SECRET.into(),
        Some(&app.fake_url),
        &format!("{}/token", app.fake_url),
    )
    .unwrap();
    let sync = AuctionSync {
        db: db.clone(),
        client: Arc::new(zesquad::armory::Client::new(config).unwrap()),
        archive: None,
    };
    let eu110 = followed()
        .find(|h| h.region == Region::Eu && h.id == 110)
        .unwrap();

    // The first dumps were stored with nothing to compare them with.
    let week = db::now() - 7 * 86_400;
    let sales = db::sales_since(&db, Region::Eu, 110, None, week)
        .await
        .unwrap();
    assert_eq!((sales.seconds, sales.items.len()), (0, 0));

    // An hour on (by Last-Modified), what's gone with hours left, or shrank, sold; 1002 had
    // under half an hour left and may have expired, so it doesn't count. 2004 (3 of 2592 at
    // 60c) is gone too, but 2005 (at 40c) stayed untouched: commodities sell cheapest first,
    // so 2004 was cancelled.
    app.fake.next_dumps.store(true, Ordering::SeqCst);
    sync.update(eu110, db::now() + 1).await.unwrap();
    let sales = db::sales_since(&db, Region::Eu, 110, None, week)
        .await
        .unwrap();
    let sold = |item, sold, value| ItemSales {
        item,
        sold,
        value,
        high: 0,
    };
    assert_eq!(sales.seconds, 3_600);
    assert_eq!(sales.items, [sold(2589, 8, 80), sold(11208, 1, 1_600)]);

    // An hour compared is too little to show a rate; five more hours without sales make six.
    let (_, page) = app.get("/auctions?q=made-up").await;
    assert!(!page.contains("sold a day"), "{page}");
    for hour in 1..=5 {
        sqlx::query(
            "INSERT INTO auction_snapshot_times (region, house, at, items, compared)
             VALUES ('eu', 110, ?, 0, 3600)",
        )
        .bind(db::now() - hour * 3_600)
        .execute(&db)
        .await
        .unwrap();
    }

    // A search says about how many sell a day: 8 in 6 hours is 32.
    let (_, page) = app.get("/auctions?q=made-up%20item%202589").await;
    assert!(
        page.contains(r#"<span class="sub sold">≈32 sold a day</span>"#),
        "{page}"
    );
    assert!(page.contains("2 snapshots, about 32 sold a day"), "{page}");

    // The overview ranks what sold for the most a day, at the typical price now rather than
    // what the gone auctions asked (a cancelled one may have asked anything): 4 of 11208,
    // sold at 16s but 15s now, is 60s.
    let (_, page) = app.get("/auctions").await;
    let lists = overview_lists(&page);
    let (_, rows) = lists.iter().find(|(t, _)| t == "Most sold").unwrap();
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(
        squash(rows),
        "Made-up Item 11208 4 60s Made-up Item 2589 32 3s 20c"
    );

    // What to list 2589 at: 12 at 10c, 5 at 11c (new), 5 at 12c and 1 at 50c are up; buyers
    // took 8 in six hours and went no dearer than 10c, so only matching that is offered.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=110").await;
    // The latest price says when its snapshot was taken, on the page's clock (realm time
    // here), and each house's row how long ago its was.
    assert_item_tiles(&page);
    // A phone folds that column under the house, so the table fits without scrolling.
    assert!(
        page.contains(r#"<th class="col-wide">Snapshot</th>"#),
        "{page}"
    );
    let houses = &page[page.find(r#"<table class="data houses-now">"#).unwrap()..];
    assert!(
        houses.contains(r#"</a><span class="sub col-phone">"#),
        "{houses}"
    );
    let panel = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let panel = squash(&text_of(&panel[..panel.find("</section>").unwrap()]));
    assert!(
        panel.contains("Fast 10 c Matches the cheapest listing, 10c: first in line."),
        "{panel}"
    );
    assert!(!panel.contains("Typical"), "{panel}");
    assert!(panel.contains("about 32 a day here"), "{panel}");
    assert!(
        panel.contains(
            "10 c 12 0 first in line ← Fast ← Fast 11 c 5 12 about 9 hours of buying 12 c 5 17 about 13 hours of buying 50 c 1 22 about 16 hours of buying"
        ),
        "{panel}"
    );
    // Not on sale: nothing to price against.
    let (_, page) = app.get("/auctions/items/11208?region=eu&house=113").await;
    assert!(page.contains("Not on sale in this house now"));
}

/// Puts `item` (named `name`) on sale in EU house 110 as `listings`, with six hours compared in
/// which buyers took two an hour, none dearer than `high`.
async fn list_for_selling(
    db: &sqlx::SqlitePool,
    item: u32,
    name: &str,
    listings: &[zesquad_core::sales::Listing],
    high: u64,
) {
    use zesquad::db;
    sqlx::query(
        "INSERT INTO items (id, fetched_at, source, name, quality, json)
         VALUES (?, ?, 'forever', ?, 'COMMON', '{}')",
    )
    .bind(item)
    .bind(db::now())
    .bind(name)
    .execute(db)
    .await
    .unwrap();
    let packed =
        zstd::stream::encode_all(zesquad_core::sales::encode(listings).as_slice(), 0).unwrap();
    sqlx::query(
        "INSERT OR REPLACE INTO auction_listings (region, house, taken, listings)
         VALUES ('eu', 110, ?, ?)",
    )
    .bind(db::now())
    .bind(packed)
    .execute(db)
    .await
    .unwrap();
    for hour in 1..=6 {
        let at = db::now() - hour * 3_600;
        sqlx::query(
            "INSERT OR IGNORE INTO auction_snapshot_times (region, house, at, items, compared, sold)
             VALUES ('eu', 110, ?, 1, 3600, 2)",
        )
        .bind(at)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO auction_sales (region, house, at, item, sold, value, high)
             VALUES ('eu', 110, ?, ?, 2, ?, ?)",
        )
        .bind(at)
        .bind(item)
        .bind(i64::try_from(2 * high).unwrap())
        .bind(i64::try_from(high).unwrap())
        .execute(db)
        .await
        .unwrap();
    }
}

/// The text of an item page's selling panel, its whitespace squashed.
fn selling_panel(page: &str) -> String {
    let panel = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let panel = text_of(&panel[..panel.find("</section>").unwrap()]);
    panel.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[tokio::test]
async fn the_selling_ladder_skips_to_picks_far_up_it() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_242;
    // One unit at each of 40 prices, 1s to 1s 39c; two sold an hour, none dearer than 1s 35c.
    let listings: Vec<Listing> = (0..40)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(100 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Ladder Item", &listings, 135).await;

    // Fast waits behind up to 2 units, typical 16, patient 48 but no dearer than 1s 35c: the
    // first ten steps, then a gap to typical's, another to patient's, and the rest after.
    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let table = &page[page.find(r#"<table class="data ladder">"#).unwrap()..];
    let table = &table[..table.find("</table>").unwrap()];
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = squash(&text_of(table));
    assert!(
        text.contains("1 s 9 c 1 9 about 4 hours of buying … 6 more, 1 s 10 c to 1 s 15 c 1 s 16 c 1 16 about 8 hours of buying ← Typical ← Typical"),
        "{text}"
    );
    assert!(
        text.contains("… 18 more, 1 s 17 c to 1 s 34 c 1 s 35 c 1 35 about 18 hours of buying ← Patient ← Patient and 4 more, dearer"),
        "{text}"
    );
    assert_eq!(table.matches("<tr").count(), 1 + 10 + 4 + 1, "{table}");
    // How to read the ladder, then how the waits are worked out, folded, with the doc.
    let selling = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let selling = &selling[..selling.find("</section>").unwrap()];
    assert!(selling.contains("match a price rather than undercut it. The waits are a best case."));
    let folds = method_folds(selling);
    assert_eq!(folds.len(), 1);
    assert_eq!(folds[0].1, "selling.md");
    assert!(
        folds[0]
            .0
            .contains("A listing sells once the units under it are bought"),
        "{}",
        folds[0].0
    );

    // What to list it at comes first, under the figures; then the charts it's read from,
    // then the other houses.
    let at = |heading: &str| page.find(heading).unwrap_or_else(|| panic!("{heading}"));
    let order = [
        r#"<dl class="stats">"#,
        "<h2>Listing it</h2>",
        "<h2>Typical price, units on sale and units sold</h2>",
        "<h2>Time of day</h2>",
        "In every house</h2>",
    ]
    .map(at);
    assert!(order.is_sorted(), "{order:?}");
}

#[tokio::test]
async fn nothing_is_suggested_when_everything_on_sale_is_dearer_than_buyers_pay() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_243;
    // On sale from 3g; buyers went no dearer than 1g.
    let listings: Vec<Listing> = (0..3)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(30_000 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Overpriced Item", &listings, 10_000).await;

    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let panel = selling_panel(&page);
    assert!(
        panel.contains("Everything on sale is dearer than buyers have paid in most hours, so there's no price to suggest."),
        "{panel}"
    );
    assert!(!page.contains(r#"class="pick""#), "{page}");
    // The ladder still shows what's on sale.
    assert!(panel.contains("3 g 1 0 first in line"), "{panel}");
}

#[tokio::test]
async fn the_ladder_of_an_item_nobody_bought_gives_no_waits() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // Ten at 1g and five at 1g 20s, and none sold in the six hours compared.
    let now = zesquad::db::now();
    seed_house(&db, 113, &[(14256, 10_000)]).await;
    seed_listings(&db, 113, now, &[(14256, 12_000, 5)]).await;
    compared(&db, 113, 6).await;

    let (_, page) = app.get("/auctions/items/14256?region=eu&house=113").await;
    let panel = selling_panel(&page);
    assert!(
        panel.contains("1 g 10 0 first in line ← Fast ← Fast 1 g 20 s 5 10 no telling: none sold"),
        "{panel}"
    );
}

/// Records the last `hours` hourly snapshots of EU `house` as compared, with nothing sold.
async fn compared(db: &sqlx::SqlitePool, house: u32, hours: i64) {
    for hour in 1..=hours {
        sqlx::query(
            "INSERT INTO auction_snapshot_times (region, house, at, items, compared, sold)
             VALUES ('eu', ?, ?, 1, 3600, 0)",
        )
        .bind(house)
        .bind(zesquad::db::now() - hour * 3_600)
        .execute(db)
        .await
        .unwrap();
    }
}

/// Gold is grouped in thousands wherever an amount is shown, so a dear listing reads at a
/// glance: the fixture's 15,000g auction on the item page, and a listing dearer still.
#[tokio::test]
async fn gold_is_grouped_in_thousands() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let gold = |n: &str| {
        format!(r#"<span class="coin gold">{n}<span class="visually-hidden">g</span></span>"#)
    };

    let (_, page) = app.get("/auctions/items/19019?region=eu&house=110").await;
    assert!(page.contains(&gold("15,000")), "{page}");

    let db = app.db().await;
    let item = 424_244;
    let listings: Vec<Listing> = (0..3)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(12_345_670_000 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Dear Item", &listings, 10_000).await;
    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    assert!(page.contains(&gold("1,234,567")), "{page}");
    assert!(!page.contains(&gold("1234567")), "{page}");
}

/// The typical price tile says what it is, and a change tile with no price that long before
/// says so. The 7 days change is there on the hourly chart too, though its snapshot from a
/// week before the last is older than the chart's first candle.
#[tokio::test]
async fn an_items_tiles_say_what_they_are_and_why_one_is_missing() {
    use zesquad_core::auctions::{DAY, ItemPrices, Snapshot};
    let app = app_with_auctions(true, None, false).await;
    let db = app.db().await;
    let prices = |item, median| ItemPrices {
        item,
        min_price: median / 2,
        median_price: median,
        quantity: 30,
        auctions: 6,
    };
    // The last snapshot ten minutes before the hour: a week before it is before the hour
    // the chart starts at.
    let hour = zesquad::db::now().div_euclid(3_600) * 3_600;
    let last = hour - 600;
    // 424 250 on sale all week, 424 251 only for the last day.
    for (at, items) in [
        (last - 7 * DAY, vec![prices(424_250, 100)]),
        (last - DAY, vec![prices(424_250, 120), prices(424_251, 200)]),
        (last, vec![prices(424_250, 150), prices(424_251, 100)]),
    ] {
        let snapshot = Snapshot {
            items,
            fingerprint: u64::try_from(at).unwrap(),
        };
        zesquad::db::store_auctions(&db, Region::Eu, 113, at, &snapshot)
            .await
            .unwrap();
    }
    let tiles = |page: &str| {
        let stats = &page[page.find(r#"<dl class="stats">"#).unwrap()..];
        let stats = &stats[..stats.find("</dl>").unwrap()];
        text_of(stats)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let (_, page) = app
        .get("/auctions/items/424250?region=eu&house=113&res=hour")
        .await;
    let stats = tiles(&page);
    assert!(
        stats.starts_with("Typical price 1 s 50 c half on sale cost less"),
        "{stats}"
    );
    assert!(stats.contains("24 hours +25% 7 days +50%"), "{stats}");

    let (_, page) = app
        .get("/auctions/items/424251?region=eu&house=113&res=hour")
        .await;
    let stats = tiles(&page);
    assert!(
        stats.contains("24 hours −50% 7 days – no price from 7 days before"),
        "{stats}"
    );
}

/// The 24 hours and 7 days tiles of item 424 250 in EU house 113, on the hourly, daily and
/// weekly charts: the same on each.
async fn change_tiles(app: &App) -> String {
    let mut seen = Vec::new();
    for res in ["hour", "day", "week"] {
        let (_, page) = app
            .get(&format!(
                "/auctions/items/424250?region=eu&house=113&res={res}"
            ))
            .await;
        let changes = &page[page.find("<dt>24 hours</dt>").unwrap()..];
        let changes = &changes[..changes.find("<dt>Sold a day</dt>").unwrap()];
        let text = text_of(changes);
        seen.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    assert!(seen.iter().all(|s| *s == seen[0]), "{seen:?}");
    seen.remove(0)
}

#[tokio::test]
async fn a_change_never_starts_from_a_price_long_before() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // On sale at 1s 40 days ago (a condensed day by now), then not until six days ago.
    let now = zesquad::db::now();
    let day = now.div_euclid(86_400) - 40;
    sqlx::query(
        "INSERT INTO auction_daily (region, house, day, item, min_price, median_price, max_price, quantity, snapshots)
         VALUES ('eu', 113, ?, 424250, 100, 100, 100, 50, 24)",
    )
    .bind(day)
    .execute(&db)
    .await
    .unwrap();
    seed_house_at(&db, 113, now - 6 * 86_400, &[(424_250, 200)]).await;
    sqlx::query("UPDATE auction_houses SET condensed_through = ? WHERE house = 113")
        .bind(day)
        .execute(&db)
        .await
        .unwrap();

    // Back now at 5s: neither of those is the price a day or a week before.
    seed_house_at(&db, 113, now - 600, &[(424_250, 500)]).await;
    assert_eq!(
        change_tiles(&app).await,
        "24 hours – no price from 24 hours before 7 days – no price from 7 days before"
    );

    // Gone again: nothing to compare.
    seed_house_at(&db, 113, now, &[(1, 500)]).await;
    assert_eq!(change_tiles(&app).await, "24 hours – 7 days –");
}

#[tokio::test]
async fn a_change_is_there_when_collecting_is_behind() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // The last snapshot is three hours old. One was missed a day before it.
    let last = zesquad::db::now() - 3 * 3_600;
    for (before, price) in [(7 * 86_400, 100), (86_400 + 3_600, 120), (0, 150)] {
        seed_house_at(&db, 113, last - before, &[(424_250, price)]).await;
    }
    assert_eq!(
        change_tiles(&app).await,
        "24 hours +25% thin market 7 days +50% thin market"
    );
}

#[tokio::test]
async fn less_than_one_sold_a_day_is_not_about_less_than_one() {
    let app = app_with_auctions(false, None, false).await;
    let db = app.db().await;
    // One sold in two days of hourly comparisons.
    seed_house(&db, 113, &[(424_250, 100)]).await;
    compared(&db, 113, 48).await;
    let hour_ago = zesquad::db::now() - 3_600;
    sold(&db, 113, hour_ago, 424_250, 1).await;

    let (_, page) = app.get("/auctions/items/424250?region=eu&house=113").await;
    assert!(
        page.contains("<dt>Sold a day</dt><dd>&#60;1</dd>"),
        "{page}"
    );
    // In a link's preview too.
    let description = &page[page
        .find(r#"<meta property="og:description" content=""#)
        .unwrap()..];
    let description = &description[..description.find("\">").unwrap()];
    assert!(
        description.ends_with(", &#60;1 sold a day."),
        "{description}"
    );
}

#[tokio::test]
async fn a_price_left_out_of_listing_it_says_why() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_245;
    // 5 at 1s, 200 at 1s 10c, 3 at 5g; two sold an hour, none dearer than 1s 10c. Patient
    // would wait at 1s 10c too, as nobody pays 5g.
    let listing = |id, quantity, price| Listing {
        id,
        item,
        quantity,
        unit_price: Some(price),
        time_left: TimeLeft::Long,
        commodity: true,
    };
    let listings = [
        listing(1, 5, 100),
        listing(2, 200, 110),
        listing(3, 3, 50_000),
    ];
    list_for_selling(&db, item, "Made-up Steady Item", &listings, 110).await;

    let (_, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let panel = selling_panel(&page);
    assert_eq!(page.matches(r#"<div class="pick">"#).count(), 2, "{panel}");
    assert!(
        panel.contains(
            "No patient price: it would be the same as the typical one, as the next listing \
             up, at 5g, is dearer than buyers have paid in most hours."
        ),
        "{panel}"
    );
}

#[tokio::test]
async fn gear_says_why_it_has_no_price_to_list_at() {
    use zesquad_core::sales::{Listing, TimeLeft};
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    let item = 424_244;
    // Seven of it in the items dump, one bid-only: buyers pick those by their stats, not
    // cheapest first. Six hours had one gone, at 50s.
    let listings: Vec<Listing> = (0..7)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: (i < 6).then_some(5_000 + i * 100),
            time_left: TimeLeft::Long,
            commodity: false,
        })
        .collect();
    list_for_selling(&db, item, "Made-up Gear Item", &listings, 5_000).await;

    let (status, page) = app
        .get(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<h2>Time of day</h2>"), "{page}");
    let panel = selling_panel(&page);
    assert!(
        panel.contains("No price to suggest for gear: buyers pick each piece for its stats"),
        "{panel}"
    );
    // The five cheapest buyouts, then the rest, the bid-only one included.
    assert!(
        panel.contains("50 s , 51 s , 52 s , 53 s , 54 s , and 2 more."),
        "{panel}"
    );
    assert!(
        panel.contains(
            "Auctions gone over the last two weeks asked mostly 50 s . Some may have been"
        ),
        "{panel}"
    );
    assert!(!page.contains(r#"class="pick""#), "{page}");
    assert!(!page.contains(r#"class="data ladder""#), "{page}");
}

#[tokio::test]
async fn a_crafted_items_page_prices_its_reagents() {
    use zesquad::db;
    let app = app_with_auctions(true, None, true).await;
    app.wait_for("/auctions", "1 in neither, 5 with icons.")
        .await;
    let db = app.db().await;
    // Cerulean Dye (2 Frilled Lichen and an Empty Vial) and Mooncloth (2 Felcloth), with the
    // dye and lichen on sale in EU house 110 and the vial's vendor price in its item data.
    for (id, name, json) in [
        (249_409, "Cerulean Dye", serde_json::json!({})),
        (249_399, "Frilled Lichen", serde_json::json!({})),
        (
            3371,
            "Empty Vial",
            serde_json::json!({"purchase_price": 20, "purchase_quantity": 5}),
        ),
        (14342, "Mooncloth", serde_json::json!({})),
    ] {
        sqlx::query(
            "INSERT INTO items (id, fetched_at, source, name, quality, json)
             VALUES (?, ?, 'forever', ?, 'COMMON', ?)",
        )
        .bind(id)
        .bind(db::now())
        .bind(name)
        .bind(json.to_string())
        .execute(&db)
        .await
        .unwrap();
    }
    let at = db::latest_snapshot_at(&db, Region::Eu, 110)
        .await
        .unwrap()
        .unwrap();
    seed_listings(
        &db,
        110,
        at,
        &[
            (249_409, 9_378, 10),
            (249_399, 4_200, 10),
            (14342, 100_000, 10),
        ],
    )
    .await;
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let panel = |page: &str| {
        let start = page.find(r#"<section class="panel crafting">"#)?;
        let panel = &page[start..];
        Some(squash(&text_of(
            &panel[..panel.find("</section>").unwrap()],
        )))
    };

    // The lichen at 42s, two of them; the vial 4c (20c for 5). 84s 4c in all, against 93s 78c
    // for the dye: 89s 10c after the 5% cut, 5s 6c more. From your own lichen, which would
    // have fetched 39s 90c each after the cut, it's 9s 26c more than selling them.
    let (_, page) = app.get("/auctions/items/249409?region=eu&house=110").await;
    let text = panel(&page).expect("a crafting panel");
    assert!(text.starts_with("Crafting it Alchemy 40 "), "{text}");
    assert!(
        text.contains("Frilled Lichen cheapest on sale 2 42 s 84 s Empty Vial vendor 1 4 c 4 c"),
        "{text}"
    );
    assert!(text.contains("Reagents 84 s 4 c"), "{text}");
    assert!(
        text.contains("Sells for (cheapest listing) 93 s 78 c"),
        "{text}"
    );
    assert!(
        text.contains("Profit buying the reagents 5 s 6 c"),
        "{text}"
    );
    assert!(
        text.contains("Gain over selling your own reagents 9 s 26 c"),
        "{text}"
    );
    assert!(
        page.contains(r#"href="/auctions/items/249399?region=eu&#38;house=110&#38;res=hour""#),
        "{page}"
    );
    assert!(
        text.contains(
            "How it's worked out Reagents cost what buying them takes from the cheapest listing up;"
        ),
        "{text}"
    );
    let crafting = &page[page.find(r#"<section class="panel crafting">"#).unwrap()..];
    let folds = method_folds(&crafting[..crafting.find("</section>").unwrap()]);
    assert_eq!(folds.len(), 1);
    assert_eq!(folds[0].1, "crafting.md");

    // Felcloth isn't on sale: no profit to work out.
    let (_, page) = app.get("/auctions/items/14342?region=eu&house=110").await;
    let text = panel(&page).expect("a crafting panel");
    assert!(text.contains("Tailoring 250"), "{text}");
    assert!(
        text.contains("Item 14256 cheapest on sale 2 not on sale"),
        "{text}"
    );
    assert!(
        text.contains("Profit buying the reagents unknown"),
        "{text}"
    );

    // An item without a recipe priced has no panel.
    let (_, page) = app.get("/auctions/items/2589?region=eu&house=110").await;
    assert_eq!(panel(&page), None);
}

#[tokio::test]
async fn the_auction_page_is_linked_and_says_when_collecting_is_off() {
    let app = app(false).await;
    let (_, home) = app.get("/").await;
    assert!(home.contains("href=\"/auctions\""));
    let (status, page) = app.get("/auctions").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Price collection is off"), "{page}");
    assert!(page.contains("never"), "nothing checked yet: {page}");
}

#[tokio::test]
async fn auction_prices_are_off_unless_asked_for() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "aldric-thornwood", "").await;
    app.wait_for(&squad, "Night Elf").await;
    assert_eq!(
        *app.fake.auction_requests.lock().unwrap(),
        Vec::<String>::new()
    );
}

// ---- owners, members and visibility ----

impl App {
    /// The app's database, opened next to it.
    async fn db(&self) -> sqlx::SqlitePool {
        zesquad::db::open(&self.dir.path().join("zesquad.db"), Region::Eu)
            .await
            .unwrap()
    }

    /// POSTs a form with `cookie`.
    async fn post_as(&self, cookie: &str, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .form(form)
            .send()
            .await
            .unwrap()
    }

    /// Posts like htmx does, with `cookie`.
    async fn htmx_as(&self, cookie: &str, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
        self.http
            .post(format!("{}{path}", self.base))
            .header(header::COOKIE, cookie)
            .header("HX-Request", "true")
            .form(form)
            .send()
            .await
            .unwrap()
    }

    /// GETs a page with `cookie`: its status and text.
    async fn page_as(&self, cookie: &str, path: &str) -> (StatusCode, String) {
        let r = self.get_with(path, cookie).await;
        (r.status(), r.text().await.unwrap())
    }

    /// Creates a squad as whoever `cookie` logs in, and returns its path.
    async fn squad_as(&self, cookie: &str, name: &str) -> String {
        let r = self.post_as(cookie, "/squads", &[("name", name)]).await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
        r.headers()[header::LOCATION].to_str().unwrap().to_owned()
    }
}

#[tokio::test]
async fn starting_a_squad_takes_a_login_and_makes_you_its_owner() {
    let app = app_with_login(None).await;
    let (_, front) = app.get("/squads").await;
    assert!(
        front.contains("Log in with Battle.net to start a squad"),
        "{front}"
    );
    assert!(
        !front.contains("method=\"post\" action=\"/squads\""),
        "{front}"
    );
    let r = app.post("/squads", &[("name", "Sneaky")]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/auth/login?next=%2Fsquads");
    let db = app.db().await;
    let squads: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM squads")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(squads, 0);

    let me = log_in_bnet(&app, "/").await;
    let (_, front) = app.page_as(&me, "/squads").await;
    assert!(
        front.contains("method=\"post\" action=\"/squads\""),
        "{front}"
    );
    let squad = app.squad_as(&me, "Thursday raiders").await;
    let id = squad.strip_prefix("/s/").unwrap();
    let (visibility, token): (String, String) =
        sqlx::query_as("SELECT visibility, invite_token FROM squads WHERE id = ?")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(visibility, "unlisted");
    assert_eq!(token.len(), 64);
    let members: Vec<(String, String)> = sqlx::query_as(
        "SELECT u.battletag, m.role FROM squad_members m JOIN users u ON u.id = m.user_id
         WHERE m.squad_id = ?",
    )
    .bind(id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(members, [("Testhero#1234".to_owned(), "owner".to_owned())]);
}

#[tokio::test]
async fn without_accounts_squads_are_open_and_nobodys() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(!front.contains("to start a squad"), "{front}");
    let squad = app.squad("Thursday raiders").await;
    let db = app.db().await;
    let (visibility, token): (String, Option<String>) =
        sqlx::query_as("SELECT visibility, invite_token FROM squads WHERE id = ?")
            .bind(squad.strip_prefix("/s/").unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((visibility.as_str(), token), ("open", None));
    let members: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM squad_members")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(members, 0);
}

/// Every form a squad page can post, below the squad's path, for character `id` tagged `raid`.
fn squad_posts(id: &str) -> Vec<(String, Vec<(&'static str, &'static str)>)> {
    vec![
        ("/name".into(), vec![("name", "Renamed")]),
        (
            "/discord".into(),
            vec![("webhook", "https://discord.com/api/webhooks/1/x")],
        ),
        ("/discord/delete".into(), vec![]),
        ("/characters".into(), vec![("character", "Bryn-Ashvale")]),
        (format!("/characters/{id}/tags"), vec![("tags", "tank")]),
        (format!("/characters/{id}/tags/raid/delete"), vec![]),
        ("/tags/raid/colour".into(), vec![("colour", "#ff0000")]),
        (format!("/characters/{id}/refresh"), vec![]),
        (format!("/characters/{id}/delete"), vec![]),
    ]
}

/// What a squad looks like in the database: its name and characters with their tags.
async fn squad_state(db: &sqlx::SqlitePool, squad: &str) -> String {
    let id = squad.strip_prefix("/s/").unwrap();
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT s.name || ' ' || COALESCE(s.discord_webhook, ''), COALESCE(c.char_key, ''),
                (SELECT group_concat(tag_key) FROM character_tags t WHERE t.character_id = c.id)
         FROM squads s LEFT JOIN characters c ON c.squad_id = s.id WHERE s.id = ? ORDER BY c.id",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .unwrap();
    let colours: Vec<String> =
        sqlx::query_scalar("SELECT tag_key || colour FROM tag_colours WHERE squad_id = ?")
            .bind(id)
            .fetch_all(db)
            .await
            .unwrap();
    format!("{rows:?} {colours:?}")
}

#[tokio::test]
async fn only_members_change_a_squad() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let r = app
        .post_as(
            &owner,
            &format!("{squad}/characters"),
            &[("character", "Aldric-Thornwood"), ("tags", "raid")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (_, page) = app.page_as(&owner, &squad).await;
    let id = member_id(&page, 0);
    assert!(
        page.contains("action=\"/s/") && page.contains("/characters\""),
        "{page}"
    );
    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&owner, &settings).await;
    assert!(page.contains("Rename"), "{page}");
    assert!(page.contains("<h2>Tag colours</h2>"), "{page}");
    let db = app.db().await;
    let before = squad_state(&db, &squad).await;

    // Logged out or not in the squad: the roster, read-only, and every change refused.
    for who in ["", stranger.as_str()] {
        let (status, page) = app.page_as(who, &squad).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("Thursday raiders") && page.contains("Aldric"),
            "{page}"
        );
        assert!(!page.contains("method=\"post\" action=\"/s/"), "{page}");
        assert!(
            page.contains("Ask a member for the invite link to edit"),
            "{page}"
        );
        assert!(!page.contains("/settings\""), "{page}");
        assert_eq!(app.page_as(who, &settings).await.0, StatusCode::FORBIDDEN);
        let (status, partial) = app.page_as(who, &format!("{squad}/roster")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!partial.contains("method=\"post\""), "{partial}");
        for (path, form) in squad_posts(&id) {
            let r = app.post_as(who, &format!("{squad}{path}"), &form).await;
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path}");
            assert!(r.text().await.unwrap().contains("invite link"), "{path}");
            // htmx can't swap a 403, so it's told to reload, which shows the read-only page.
            let r = app.htmx_as(who, &format!("{squad}{path}"), &form).await;
            assert_eq!(r.status(), StatusCode::OK, "{path}");
            assert_eq!(r.headers()["hx-refresh"], "true", "{path}");
        }
    }
    assert_eq!(squad_state(&db, &squad).await, before);

    // A member edits the roster, but renaming and Discord are the owner's.
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    sqlx::query(
        "INSERT INTO squad_members (squad_id, user_id, role, joined_at)
         SELECT ?, id, 'member', 0 FROM users WHERE battletag = 'Friendly#5678'",
    )
    .bind(squad.strip_prefix("/s/").unwrap())
    .execute(&db)
    .await
    .unwrap();
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(page.contains("/characters\""), "{page}");
    assert!(!page.contains("Ask a member"), "{page}");
    let (status, page) = app.page_as(&friend, &settings).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !page.contains("Rename") && !page.contains("Discord"),
        "{page}"
    );
    for (path, form) in squad_posts(&id) {
        let r = app.post_as(&friend, &format!("{squad}{path}"), &form).await;
        let expected = if path.starts_with("/name") || path.starts_with("/discord") {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::SEE_OTHER
        };
        assert_eq!(r.status(), expected, "{path}");
    }
    let r = app
        .post_as(&owner, &format!("{squad}/name"), &[("name", "Renamed")])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (_, page) = app.page_as("", &squad).await;
    assert!(page.contains("Renamed"), "{page}");
}

#[tokio::test]
async fn a_private_squad_is_not_there_for_anyone_else() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let squad = app.squad_as(&owner, "Secret raiders").await;
    let db = app.db().await;
    sqlx::query("UPDATE squads SET visibility = 'private'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(app.page_as(&owner, &squad).await.0, StatusCode::OK);
    for who in ["", stranger.as_str()] {
        let (status, page) = app.page_as(who, &squad).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!page.contains("Secret raiders"), "{page}");
        assert_eq!(
            app.page_as(who, &format!("{squad}/roster")).await.0,
            StatusCode::NOT_FOUND
        );
        for (path, form) in squad_posts("1") {
            let r = app.post_as(who, &format!("{squad}{path}"), &form).await;
            assert_eq!(r.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}

#[tokio::test]
async fn a_private_squad_answers_exactly_like_one_that_does_not_exist() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let private = app.squad_as(&owner, "Secret raiders").await;
    sqlx::query("UPDATE squads SET visibility = 'private'")
        .execute(&app.db().await)
        .await
        .unwrap();
    // As long as a real one, so the pages can be compared letter by letter.
    let none = format!("/s/{}", "0".repeat(private.len() - "/s/".len()));
    // Everything in an answer but when it was sent, with the squad's address taken out.
    let answer = |squad: String, below: &'static str, who: String, post: bool, htmx: bool| {
        let url = format!("{}{squad}{below}", app.base);
        let mut r = if post {
            app.http.post(&url).form(&[("name", "Renamed")])
        } else {
            app.http.get(&url)
        };
        r = r
            .header(header::COOKIE, format!("{who}; zesquad_theme=dark"))
            .header(header::REFERER, format!("{}{squad}/settings", app.base));
        if htmx {
            r = r
                .header("HX-Request", "true")
                .header("HX-Current-URL", format!("{}{squad}", app.base));
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            let mut headers = r.headers().clone();
            headers.remove(header::DATE);
            let id = squad.strip_prefix("/s/").unwrap();
            let page = r.text().await.unwrap().replace(id, "ID");
            (status, format!("{headers:?}").replace(id, "ID"), page)
        }
    };
    for who in ["", stranger.as_str()] {
        for (below, post) in [
            ("", false),
            ("/settings", false),
            ("/card.png", false),
            ("/name", true),
            ("/characters", true),
        ] {
            for htmx in [false, true] {
                let ask = |squad: &str| answer(squad.to_owned(), below, who.to_owned(), post, htmx);
                let there = ask(&private).await;
                assert_eq!(there, ask(&none).await, "{who:?} {below} htmx: {htmx}");
                assert_eq!(there.0, StatusCode::NOT_FOUND);
                // Whoever isn't logged in gets the same way to log in for both.
                let hint = there.2.contains("</a> to see a private squad");
                assert_eq!(hint, who.is_empty(), "{}", there.2);
            }
        }
    }
}

#[tokio::test]
async fn error_pages_know_the_login_the_page_and_the_theme() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let settings = format!("{squad}/settings");
    let login_link = |next: &str| format!("href=\"/auth/login?next={}\"", urlencode(next));

    // Logged out: a way to log in and come back, in the theme picked.
    let r = app.get_with("/s/nope?tag=raid", "zesquad_theme=dark").await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    // One person's page, which nothing on the way may keep.
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
    let page = r.text().await.unwrap();
    assert!(page.contains(r#"data-theme="dark""#), "{page}");
    // In the header and in the text.
    let link = login_link("/s/nope?tag=raid");
    assert_eq!(page.matches(&link).count(), 2, "{page}");

    // Logged in: who you are, and nothing about logging in.
    let (_, page) = app.page_as(&owner, "/s/nope").await;
    assert!(page.contains("Testhero#1234"), "{page}");
    assert!(!page.contains("/auth/login"), "{page}");

    // A form after the session ended: back to the page it was on, as its own address isn't one.
    let rename = |on: Option<&str>| {
        let mut r = app
            .http
            .post(format!("{}{squad}/name", app.base))
            .form(&[("name", "Renamed")]);
        if let Some(on) = on {
            r = r.header(header::REFERER, format!("{}{on}", app.base));
        }
        async move {
            let r = r.send().await.unwrap();
            assert_eq!(r.status(), StatusCode::FORBIDDEN);
            r.text().await.unwrap()
        }
    };
    let page = rename(Some(&settings)).await;
    assert!(page.contains("in it already."), "{page}");
    assert_eq!(page.matches(&login_link(&settings)).count(), 2, "{page}");
    let page = rename(None).await;
    assert!(page.contains(&login_link("/")), "{page}");

    // A login that went wrong: another try leads where the first one was going.
    let (login, _) = start_login(&app, &settings).await;
    let r = app
        .get_with("/auth/callback?error=access_denied", &login)
        .await;
    assert_eq!(set_cookie(&r, "zesquad_login").unwrap(), "zesquad_login=");
    let page = r.text().await.unwrap();
    assert!(page.contains(&login_link(&settings)), "{page}");
    let (_, page) = app.get("/auth/callback?code=x&state=y").await;
    assert!(page.contains(&login_link("/")), "{page}");
}

#[tokio::test]
async fn error_pages_offer_no_login_that_would_not_work() {
    // Accounts off.
    let app = app(false).await;
    let (status, page) = app.get("/s/nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!page.contains("Log in"), "{page}");

    // A shared password not given yet: only the theme, and back to the password page.
    let app = app_tweaked(false, Some(PASSWORD), false, true, tight_limits).await;
    let guess = || {
        app.http
            .post(format!("{}/login", app.base))
            .header(
                header::REFERER,
                format!("{}/login?next=%2Fsquads", app.base),
            )
            .header(header::COOKIE, "zesquad_theme=dark")
            .form(&[("password", PASSWORD)])
            .send()
    };
    let password = session(&guess().await.unwrap());
    guess().await.unwrap();
    let r = guess().await.unwrap();
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    let page = r.text().await.unwrap();
    assert!(page.contains(r#"data-theme="dark""#), "{page}");
    assert!(
        page.contains(r#"name="next" value="/login?next=%2Fsquads""#),
        "{page}"
    );
    assert!(
        !page.contains("Battle.net") && !page.contains("Log out"),
        "{page}"
    );
    // Past it, there is.
    let (_, page) = app.page_as(&password, "/s/nope").await;
    assert!(
        page.contains("/auth/login?next=%2Fs%2Fnope") && page.contains("Log out"),
        "{page}"
    );
}

#[tokio::test]
async fn open_squads_stay_editable_by_anyone_with_the_link() {
    let app = app_with_login(None).await;
    let db = app.db().await;
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at) VALUES ('oldsquad', 'Old raiders', 'eu', 0)",
    )
    .execute(&db)
    .await
    .unwrap();
    let r = app.add("/s/oldsquad", "Aldric-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let r = app
        .post("/s/oldsquad/name", &[("name", "Older raiders")])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (_, page) = app.get("/s/oldsquad").await;
    assert!(
        page.contains("Older raiders") && page.contains("see and edit"),
        "{page}"
    );
}

#[tokio::test]
async fn with_accounts_off_only_open_squads_change_and_private_ones_stay_hidden() {
    let app = app(false).await;
    let open = app.squad("Thursday raiders").await;
    let private = app.squad("Secret raiders").await;
    let unlisted = app.squad("Quiet raiders").await;
    let db = app.db().await;
    // As if made while accounts were on, which are now off.
    for (squad, visibility) in [(&private, "private"), (&unlisted, "unlisted")] {
        sqlx::query("UPDATE squads SET visibility = ? WHERE id = ?")
            .bind(visibility)
            .bind(squad.strip_prefix("/s/").unwrap())
            .execute(&db)
            .await
            .unwrap();
    }
    let r = app.add(&open, "Aldric-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (_, page) = app.get(&format!("{open}/settings")).await;
    assert!(
        page.contains("Rename") && page.contains("Discord"),
        "{page}"
    );
    // Nobody's a member, so there's no invite link or members list.
    assert!(
        !page.contains("Invite link") && !page.contains("Members ("),
        "{page}"
    );

    let (status, page) = app.get(&private).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!page.contains("Secret raiders"), "{page}");
    assert_eq!(
        app.add(&private, "Aldric-Thornwood", "").await.status(),
        StatusCode::NOT_FOUND
    );

    let (status, page) = app.get(&unlisted).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !page.contains("/settings\"") && page.contains("Quiet raiders"),
        "{page}"
    );
    assert_eq!(
        app.get(&format!("{unlisted}/settings")).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.add(&unlisted, "Aldric-Thornwood", "").await.status(),
        StatusCode::FORBIDDEN
    );

    // Nor does the squads page list the private one from the browser's history.
    let ids = [&private, &unlisted]
        .map(|p| p.strip_prefix("/s/").unwrap().to_owned())
        .join(".");
    let (_, front) = app
        .page_as(&format!("zesquad_recent={ids}"), "/squads")
        .await;
    assert!(
        front.contains("Quiet raiders") && !front.contains("Secret raiders"),
        "{front}"
    );
}

/// The invite link on a squad's settings page, as a path: `/join/<token>`.
fn invite_path(page: &str) -> String {
    let link = page
        .split("id=\"invite-link\" value=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap();
    format!("/join/{}", link.rsplit_once("/join/").unwrap().1)
}

#[tokio::test]
async fn friends_join_with_the_invite_link() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&owner, &squad).await;
    assert!(page.contains("Anyone with this link can look"), "{page}");
    assert!(!page.contains("/join/"), "{page}");
    let (_, page) = app.page_as(&owner, &settings).await;
    assert!(
        page.contains("Anyone with this link can join and edit"),
        "{page}"
    );
    let invite = invite_path(&page);
    assert_eq!(invite.len(), "/join/".len() + 64, "{invite}");
    // Outsiders don't see it.
    let (_, outside) = app.page_as("", &squad).await;
    assert!(!outside.contains("/join/"), "{outside}");

    // Logged out: log in first, then back to the invite.
    let r = app.get_with(&invite, "").await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("/auth/login?next={}", urlencode(&invite))
    );
    let friend = log_in_as(&app, FRIEND_CODE, &invite).await;
    // Opening it only asks; it never joins by itself.
    let (status, page) = app.page_as(&friend, &invite).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("Join <em>Thursday raiders</em>?") && page.contains("Friendly#5678"),
        "{page}"
    );
    let r = app
        .post_as(
            &friend,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = app.post_as(&friend, &invite, &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], squad.as_str());
    let r = app
        .post_as(
            &friend,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    // Members pass the link on too, but can't reset it.
    let (_, page) = app.page_as(&friend, &settings).await;
    assert_eq!(invite_path(&page), invite);
    assert!(!page.contains("/invite/reset"), "{page}");
    // Already in: the invite goes straight to the squad, and joining again changes nothing.
    let r = app.get_with(&invite, &friend).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], squad.as_str());
    app.post_as(&owner, &invite, &[]).await;
    let db = app.db().await;
    let roles: Vec<String> =
        sqlx::query_scalar("SELECT role FROM squad_members ORDER BY joined_at, role DESC")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(roles, ["owner", "member"]);

    // A made-up token is nothing.
    assert_eq!(
        app.page_as(&friend, "/join/nope").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_owner_can_reset_the_invite_link() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let old = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    app.post_as(&friend, &old, &[]).await;
    let r = app
        .post_as(&friend, &format!("{squad}/invite/reset"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = app
        .post_as(&owner, &format!("{squad}/invite/reset"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let new = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    assert_ne!(new, old);
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    assert_eq!(app.page_as(&stranger, &old).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        app.post_as(&stranger, &old, &[]).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(app.page_as(&stranger, &new).await.0, StatusCode::OK);
    // Whoever joined stays.
    let r = app
        .post_as(
            &friend,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn an_invite_reset_while_someone_joins_keeps_them_out() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    // The reset has the database while the friend, whose link still works, is let in.
    let db = app.db().await;
    let mut reset = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("UPDATE squads SET invite_token = 'new'")
        .execute(&mut *reset)
        .await
        .unwrap();
    tokio::join!(app.post_as(&friend, &invite, &[]), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        reset.commit().await.unwrap();
    });
    // They can look, like anyone with the squad's link, and no more.
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(page.contains("Ask a member for the invite link"), "{page}");
}

#[tokio::test]
async fn without_accounts_there_are_no_invites() {
    let app = app(false).await;
    let squad = app.squad("Thursday raiders").await;
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("/join/"), "{page}");
    assert_eq!(app.get("/join/anything").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn squads_from_before_accounts_go_to_whoever_opens_them_first() {
    let app = app_with_login(None).await;
    let db = app.db().await;
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at) VALUES ('oldsquad', 'Old raiders', 'eu', 0)",
    )
    .execute(&db)
    .await
    .unwrap();
    // Logged out, it stays as it was.
    let (_, page) = app.get("/s/oldsquad").await;
    assert!(
        page.contains("see and edit") && !page.contains("/join/"),
        "{page}"
    );
    let me = log_in_as(&app, GOOD_CODE, "/").await;
    let (_, page) = app.page_as(&me, "/s/oldsquad/settings").await;
    assert!(
        page.contains("Anyone with this link can join and edit"),
        "{page}"
    );
    assert!(page.contains("/invite/reset"), "{page}");
    let (visibility, role): (String, String) = sqlx::query_as(
        "SELECT s.visibility, m.role FROM squads s JOIN squad_members m ON m.squad_id = s.id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((visibility.as_str(), role.as_str()), ("unlisted", "owner"));
    // The next one is too late: they can look, not edit.
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let (_, page) = app.page_as(&friend, "/s/oldsquad").await;
    assert!(page.contains("Ask a member for the invite link"), "{page}");
    let r = app.add("/s/oldsquad", "Aldric-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_owner_chooses_who_can_see_a_squad() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let squad = app.squad_as(&owner, "Secret raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    app.post_as(&friend, &invite, &[]).await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;

    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&owner, &settings).await;
    assert!(page.contains("Who can see it"), "{page}");
    assert!(
        page.contains("value=\"unlisted\" checked") && page.contains("value=\"private\""),
        "{page}"
    );
    // Only the owner chooses.
    let (_, page) = app.page_as(&friend, &settings).await;
    assert!(!page.contains("Who can see it"), "{page}");
    let to = |v: &'static str| [("visibility", v)];
    let r = app
        .post_as(&friend, &format!("{squad}/visibility"), &to("private"))
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    let r = app
        .post_as(&owner, &format!("{squad}/visibility"), &to("private"))
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], settings.as_str());
    for who in ["", stranger.as_str()] {
        for path in [&squad, &settings] {
            let (status, page) = app.page_as(who, path).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(!page.contains("Secret raiders"), "{page}");
        }
    }
    // Members still see it; previews never name it, and there's no view link to pass on.
    let (status, page) = app.page_as(&friend, &squad).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("<meta property=\"og:title\" content=\"zesquad\">"),
        "{page}"
    );
    assert!(page.contains("<title>zesquad</title>"), "{page}");
    assert!(!page.contains("data-copy-text"), "{page}");
    let (_, page) = app.page_as(&friend, &settings).await;
    assert!(page.contains("<title>zesquad</title>"), "{page}");
    assert!(page.contains("id=\"invite-link\""), "{page}");

    // Back to old squads' "open" isn't a choice, nor is anything made up.
    for bad in ["open", "everyone", ""] {
        let r = app
            .post_as(&owner, &format!("{squad}/visibility"), &to(bad))
            .await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            app.page_as("", &squad).await.0,
            StatusCode::NOT_FOUND,
            "{bad}"
        );
    }
    let r = app
        .post_as(&owner, &format!("{squad}/visibility"), &to("public"))
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (status, page) = app.page_as(&stranger, &squad).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("og:title\" content=\"Secret raiders\""),
        "{page}"
    );
}

#[tokio::test]
async fn the_squads_page_lists_your_squads_first() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let raiders = app.squad_as(&owner, "Thursday raiders").await;
    let alts = app.squad_as(&friend, "Friendly alts").await;
    let secret = app.squad_as(&friend, "Friendly secrets").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{raiders}/settings")).await.1);
    app.post_as(&friend, &invite, &[]).await;

    // The friend is in two squads, one theirs, and their squads page says so.
    let (_, front) = app.page_as(&friend, "/squads").await;
    let section = front.split("<section class=\"intro\">").next().unwrap();
    assert!(section.contains("Thursday raiders"), "{section}");
    assert!(section.contains("yours · 0 characters"), "{section}");
    assert!(!section.contains("Forget"), "{section}");

    // The owner opened the friend's squads in this browser; only the one they can still see
    // stays, after their own.
    app.post_as(
        &friend,
        &format!("{secret}/visibility"),
        &[("visibility", "private")],
    )
    .await;
    let ids = |paths: &[&String]| {
        paths
            .iter()
            .map(|p| p.strip_prefix("/s/").unwrap())
            .collect::<Vec<_>>()
            .join(".")
    };
    let cookie = format!(
        "{owner}; zesquad_recent={}",
        ids(&[&secret, &alts, &raiders])
    );
    let (_, front) = app.page_as(&cookie, "/squads").await;
    let section = front.split("<section class=\"intro\">").next().unwrap();
    let raiders_at = section.find("Thursday raiders").unwrap();
    let alts_at = section.find("Friendly alts").unwrap();
    assert!(raiders_at < alts_at, "{section}");
    assert!(section.contains("Also opened in this browser"), "{section}");
    assert!(!section.contains("Friendly secrets"), "{section}");
    // Logged out, the same browser sees only what anyone with the links may.
    let (_, front) = app
        .page_as(
            &format!("zesquad_recent={}", ids(&[&secret, &alts, &raiders])),
            "/squads",
        )
        .await;
    let section = front.split("<section class=\"intro\">").next().unwrap();
    assert!(
        section.contains("Friendly alts") && section.contains("Thursday raiders"),
        "{section}"
    );
    assert!(!section.contains("Friendly secrets"), "{section}");
}

/// The id of the user with this BattleTag.
async fn user_id(db: &sqlx::SqlitePool, battletag: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM users WHERE battletag = ?")
        .bind(battletag)
        .fetch_one(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn members_see_each_other_and_the_owner_manages_them() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    app.post_as(&friend, &invite, &[]).await;
    app.post_as(&stranger, &invite, &[]).await;
    let db = app.db().await;
    let friend_id = user_id(&db, "Friendly#5678").await;
    let owner_id = user_id(&db, "Testhero#1234").await;

    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(!page.contains("Members ("), "{page}");
    let (_, page) = app.page_as(&friend, &settings).await;
    assert!(page.contains("Members (3)"), "{page}");
    assert!(
        page.contains("<strong>Testhero#1234</strong> · owner"),
        "{page}"
    );
    assert!(
        page.contains("<strong>Friendly#5678</strong> · you"),
        "{page}"
    );
    assert!(
        page.contains("/leave") && !page.contains("/members/"),
        "{page}"
    );
    assert!(!page.contains("Delete squad"), "{page}");
    // Anyone else never sees BattleTags.
    let (_, page) = app.page_as("", &squad).await;
    assert!(
        !page.contains("Testhero#1234") && !page.contains("Members ("),
        "{page}"
    );

    // A member can't remove anyone; the owner can't be removed.
    let remove = |id: i64| format!("{squad}/members/{id}/delete");
    let r = app.post_as(&friend, &remove(owner_id), &[]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    app.post_as(&owner, &remove(owner_id), &[]).await;
    // The owner removes the friend, who can then only look, and can't come back with the
    // invite link they saw as a member: it changed.
    let r = app.post_as(&owner, &remove(friend_id), &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(page.contains("Ask a member for the invite link"), "{page}");
    assert_eq!(
        app.page_as(&friend, &settings).await.0,
        StatusCode::FORBIDDEN
    );
    let r = app.post_as(&friend, &invite, &[]).await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let (_, page) = app.page_as(&owner, &settings).await;
    assert_ne!(invite_path(&page), invite);
    assert!(
        page.contains("Members (2)") && !page.contains("Friendly#5678"),
        "{page}"
    );

    // The stranger leaves (the invite link stays as it is); the owner can't.
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    let r = app.post_as(&stranger, &format!("{squad}/leave"), &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1),
        invite
    );
    let r = app.post_as(&owner, &format!("{squad}/leave"), &[]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let roles: Vec<String> = sqlx::query_scalar("SELECT role FROM squad_members")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(roles, ["owner"]);
}

#[tokio::test]
async fn the_owner_can_delete_a_squad() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    app.post_as(&friend, &invite, &[]).await;
    app.post_as(
        &friend,
        &format!("{squad}/characters"),
        &[("character", "Bryn-Ashvale"), ("tags", "raid")],
    )
    .await;
    let r = app.post_as(&friend, &format!("{squad}/delete"), &[]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let (_, page) = app.page_as(&friend, &format!("{squad}/settings")).await;
    assert!(!page.contains("Delete squad"), "{page}");
    let (_, page) = app.page_as(&owner, &format!("{squad}/settings")).await;
    assert!(page.contains("Delete squad"), "{page}");
    let r = app.post_as(&owner, &format!("{squad}/delete"), &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(r.headers()[header::LOCATION], "/squads");
    assert_eq!(app.page_as(&owner, &squad).await.0, StatusCode::NOT_FOUND);
    let db = app.db().await;
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM characters) + (SELECT COUNT(*) FROM character_tags)
              + (SELECT COUNT(*) FROM squad_members) + (SELECT COUNT(*) FROM squads)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn deleting_your_account_hands_your_squads_on() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let shared = app.squad_as(&owner, "Thursday raiders").await;
    let alone = app.squad_as(&owner, "Solo alts").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{shared}/settings")).await.1);
    // The friend joined first, so the squad goes to them, not the stranger.
    app.post_as(&friend, &invite, &[]).await;
    app.post_as(&stranger, &invite, &[]).await;
    let db = app.db().await;
    sqlx::query("UPDATE squad_members SET joined_at = joined_at - 10 WHERE user_id = ?")
        .bind(user_id(&db, "Friendly#5678").await)
        .execute(&db)
        .await
        .unwrap();
    // The friend's own squad isn't touched.
    let theirs = app.squad_as(&friend, "Friendly alts").await;

    let (_, page) = app.page_as(&owner, "/account").await;
    assert!(
        page.contains("Thursday raiders</a>: goes to <strong>Friendly#5678</strong>"),
        "{page}"
    );
    assert!(
        page.contains("Solo alts</a>: <strong>deleted</strong>"),
        "{page}"
    );
    assert!(!page.contains("Friendly alts"), "{page}");

    let r = app.post_as(&owner, "/account/delete", &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(app.page_as(&friend, &alone).await.0, StatusCode::NOT_FOUND);
    let (_, page) = app.page_as(&friend, &format!("{shared}/settings")).await;
    assert!(
        page.contains("<strong>Friendly#5678</strong> · owner · you"),
        "{page}"
    );
    assert!(
        page.contains("Members (2)") && !page.contains("Testhero"),
        "{page}"
    );
    let (_, page) = app.page_as(&friend, &format!("{theirs}/settings")).await;
    assert!(page.contains("Members (1)"), "{page}");
}

#[tokio::test]
async fn public_squads_are_listed_for_everyone() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let (_, front) = app.get("/").await;
    assert!(front.contains("href=\"/squads\""), "{front}");
    let (status, page) = app.get("/squads").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("No public squads yet"), "{page}");

    let listed = app.squad_as(&owner, "zebra raiders").await;
    let unlisted = app.squad_as(&owner, "Quiet alts").await;
    let first = app.squad_as(&owner, "Alpha team").await;
    for squad in [&listed, &first] {
        app.post_as(
            &owner,
            &format!("{squad}/visibility"),
            &[("visibility", "public")],
        )
        .await;
    }
    app.post_as(
        &owner,
        &format!("{first}/characters"),
        &[("character", "Aldric-Thornwood")],
    )
    .await;
    let (_, page) = app.get("/squads").await;
    let alpha = page.find("Alpha team").unwrap();
    let zebra = page.find("zebra raiders").unwrap();
    assert!(alpha < zebra, "{page}");
    assert!(page.contains("1 character · Europe"), "{page}");
    assert!(page.contains(&format!("href=\"{listed}\"")), "{page}");
    assert!(
        !page.contains("Quiet alts") && !page.contains(&unlisted),
        "{page}"
    );
}

#[tokio::test]
async fn without_accounts_there_is_no_public_list() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(front.contains("href=\"/squads\""), "{front}");
    let (status, page) = app.get("/squads").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"method="post" action="/squads""#), "{page}");
    assert!(!page.contains("Public squads"), "{page}");
}

#[tokio::test]
async fn public_squads_can_be_searched_and_paged() {
    use zesquad::db;
    let app = app_with_login(None).await;
    let db = app.db().await;
    // 25 public squads, "Made-up squad 01" to 25, and one that isn't public.
    for n in 1..=25 {
        let name = zesquad_core::SquadName::new(&format!("Made-up squad {n:02}")).unwrap();
        let id = db::create_squad(&db, &name, Region::Eu, None)
            .await
            .unwrap();
        sqlx::query("UPDATE squads SET visibility = 'public' WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    let hidden = zesquad_core::SquadName::new("Made-up squad 99").unwrap();
    db::create_squad(&db, &hidden, Region::Eu, None)
        .await
        .unwrap();
    let names = |page: &str| -> Vec<String> {
        let list = &page[page.find(r#"<div id="public-list">"#).unwrap()..];
        list.split(r#"class="grow">"#)
            .skip(1)
            .map(|s| s[..s.find('<').unwrap()].to_owned())
            .collect()
    };

    // Twenty a page, by name, with the way to the next.
    let (_, page) = app.get("/squads").await;
    let first = names(&page);
    assert_eq!(first.len(), 20);
    assert_eq!(first[0], "Made-up squad 01");
    assert!(page.contains("Page 1 of 2"), "{page}");
    assert!(
        page.contains(r#"<a href="/squads?page=2" rel="next""#),
        "{page}"
    );
    assert!(page.contains("25 squads whose owners chose to list them"));
    assert!(!page.contains("rel=\"prev\""));
    let (_, page) = app.get("/squads?page=2").await;
    assert_eq!(
        names(&page),
        (21..=25)
            .map(|n| format!("Made-up squad {n}"))
            .collect::<Vec<_>>()
    );
    assert!(page.contains(r#"<a href="/squads" rel="prev""#), "{page}");
    // Past the last page is the last.
    let (_, past) = app.get("/squads?page=9").await;
    assert_eq!(names(&past), names(&page));

    // A search narrows it, any case, and the pages follow it; one that fits shows no pages.
    let (_, page) = app.get("/squads?q=SQUAD%202").await;
    assert_eq!(
        names(&page),
        (20..=25)
            .map(|n| format!("Made-up squad {n}"))
            .collect::<Vec<_>>()
    );
    assert!(page.contains(r#"name="q" value="SQUAD 2""#), "{page}");
    assert!(page.contains("6 matching “SQUAD 2”"), "{page}");
    assert!(!page.contains("class=\"pager\""), "{page}");
    let (_, page) = app.get("/squads?q=squad%2099").await;
    assert_eq!(names(&page), Vec::<String>::new());
    assert!(
        page.contains("No public squad has a name like “squad 99”"),
        "{page}"
    );
    let (_, page) = app.get("/squads?q=%25").await;
    assert_eq!(
        names(&page),
        Vec::<String>::new(),
        "wildcards are taken literally"
    );
}

#[tokio::test]
async fn your_squads_are_paged_when_there_are_many() {
    use zesquad::db;
    let app = app_with_login(None).await;
    let me = log_in_as(&app, GOOD_CODE, "/").await;
    let db = app.db().await;
    let my_id = user_id(&db, "Testhero#1234").await;
    let (_, page) = app.page_as(&me, "/squads").await;
    assert!(!page.contains("Your squads"), "{page}");

    // Ten fit on one page: no pages shown.
    for n in 1..=10 {
        let name = zesquad_core::SquadName::new(&format!("Made-up squad {n:02}")).unwrap();
        db::create_squad(&db, &name, Region::Eu, Some(my_id))
            .await
            .unwrap();
    }
    let (_, page) = app.page_as(&me, "/squads").await;
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 10, "{yours}");
    assert!(!yours.contains("class=\"pager\""), "{yours}");

    // One more makes two pages, the first squad joined last.
    let name = zesquad_core::SquadName::new("Made-up squad 11").unwrap();
    db::create_squad(&db, &name, Region::Eu, Some(my_id))
        .await
        .unwrap();
    let (_, page) = app.page_as(&me, "/squads").await;
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 10, "{yours}");
    assert!(yours.contains("Page 1 of 2"), "{yours}");
    assert!(
        yours.contains(r#"<a href="/squads?mine=2" rel="next""#),
        "{yours}"
    );
    let (_, page) = app.page_as(&me, "/squads?mine=2").await;
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 1, "{yours}");
    // Paging yours keeps the public squads' page and search, and the other way round.
    let (_, page) = app.page_as(&me, "/squads?mine=2&q=raid").await;
    assert!(
        page.contains(r#"<a href="/squads?q=raid" rel="prev""#),
        "{page}"
    );
    assert!(
        page.contains(r#"<input type="hidden" name="mine" value="2">"#),
        "{page}"
    );
}

/// Logins, new squads and changes allowed per client in tests of the limits.
fn tight_limits(settings: &mut Settings) {
    let rule = |max| zesquad_core::limit::Rule { max, window: 3600 };
    settings.limits = zesquad::limits::Limits {
        login: zesquad_core::limit::Rule { max: 2, window: 60 },
        callback: zesquad_core::limit::Rule { max: 2, window: 60 },
        new_squad: rule(1),
        change: rule(3),
        new_guild: rule(2),
    };
}

#[tokio::test]
async fn repeated_logins_and_changes_are_slowed_down() {
    let app = app_tweaked(true, None, false, true, tight_limits).await;
    let me = log_in_bnet(&app, "/").await;
    // Logging in: the second start is the last.
    start_login(&app, "/").await;
    let r = app.get_with("/auth/login", "").await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(
        r.headers()[header::RETRY_AFTER]
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 0
    );
    assert!(r.text().await.unwrap().contains("Wait a minute,"));

    // One new squad, then no more.
    let squad = app.squad_as(&me, "Thursday raiders").await;
    let r = app.post_as(&me, "/squads", &[("name", "Another")]).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    // The wait is as long as the limit says.
    assert!(r.text().await.unwrap().contains("Wait an hour,"));

    // Changes: three, then refused, htmx included; looking is never limited.
    for tag in ["a", "b", "c"] {
        let r = app
            .post_as(
                &me,
                &format!("{squad}/characters"),
                &[("character", &format!("Aldric-Thorn{tag}"))],
            )
            .await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
    }
    let r = app
        .htmx_as(
            &me,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    for _ in 0..10 {
        assert_eq!(app.page_as(&me, &squad).await.0, StatusCode::OK);
    }
    // Logging out always works.
    let r = app.post_as(&me, "/logout", &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    // The page tells htmx users why nothing happened.
    let (_, page) = app.get("/").await;
    assert!(page.contains("/slow-down.js"), "{page}");
}

#[tokio::test]
async fn made_up_logins_are_not_all_passed_on_to_battle_net() {
    let app = app_tweaked(true, None, false, true, tight_limits).await;
    let (login, state) = start_login(&app, "/").await;
    let back = |code: &str| format!("/auth/callback?code={code}&state={state}");
    // Battle.net is asked about the first two and refuses their codes.
    for _ in 0..2 {
        let r = app.get_with(&back("made-up"), &login).await;
        assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    }
    let r = app.get_with(&back("made-up"), &login).await;
    assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(r.headers().contains_key(header::RETRY_AFTER));
    // It counts apart from starting a login, which had one left.
    start_login(&app, "/").await;
}

#[tokio::test]
async fn behind_a_trusted_proxy_each_client_has_its_own_limits() {
    use zesquad::limits::TrustProxy;
    /// Starts a squad with these headers; the status.
    async fn post(app: &App, headers: &[(&str, &str)]) -> StatusCode {
        let mut request = app
            .http
            .post(format!("{}/squads", app.base))
            .form(&[("name", "Raiders")]);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().await.unwrap().status()
    }
    let app_trusting = |trust| {
        app_tweaked(false, None, false, false, move |s| {
            tight_limits(s);
            s.trust_proxy = trust;
        })
    };
    let (ok, slow) = (StatusCode::SEE_OTHER, StatusCode::TOO_MANY_REQUESTS);

    let app = app_trusting(TrustProxy::Cloudflare).await;
    assert_eq!(post(&app, &[("cf-connecting-ip", "192.0.2.1")]).await, ok);
    assert_eq!(post(&app, &[("cf-connecting-ip", "192.0.2.1")]).await, slow);
    assert_eq!(post(&app, &[("cf-connecting-ip", "192.0.2.2")]).await, ok);
    // An X-Forwarded-For a client made up means nothing here.
    assert_eq!(
        post(
            &app,
            &[
                ("cf-connecting-ip", "192.0.2.2"),
                ("x-forwarded-for", "192.0.2.9")
            ]
        )
        .await,
        slow
    );

    // Behind Caddy or nginx, a made-up CF-Connecting-IP means nothing; nor does what the
    // client put in front of the proxy's X-Forwarded-For entry.
    let app = app_trusting(TrustProxy::ForwardedFor).await;
    assert_eq!(
        post(&app, &[("x-forwarded-for", "203.0.113.1, 192.0.2.1")]).await,
        ok
    );
    assert_eq!(
        post(
            &app,
            &[
                ("x-forwarded-for", "203.0.113.2, 192.0.2.1"),
                ("cf-connecting-ip", "192.0.2.3")
            ]
        )
        .await,
        slow
    );
    assert_eq!(post(&app, &[("x-forwarded-for", "192.0.2.2")]).await, ok);

    // Not trusted: every header is ignored, and everyone here is 127.0.0.1.
    let app = app_trusting(TrustProxy::None).await;
    assert_eq!(post(&app, &[("cf-connecting-ip", "192.0.2.1")]).await, ok);
    assert_eq!(post(&app, &[("cf-connecting-ip", "192.0.2.2")]).await, slow);
}

// ---- guilds ----

/// Rows in the guild page's roster table.
fn roster_rows(page: &str) -> usize {
    page.split("<tbody>").nth(1).map_or(0, |t| {
        t.split("</tbody>").next().unwrap().matches("<tr").count()
    })
}

#[tokio::test]
async fn a_guild_page_looks_the_guild_up_and_lists_its_members() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    let (status, first) = app.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    if !first.contains("Brannoc") {
        assert!(first.contains("Looking up the guild"), "{first}");
        assert!(first.contains("hx-trigger=\"every 3s\""), "{first}");
        // Until the Armory says, the name is a guess from the link, and says so.
        assert!(
            first.contains("<h1 class=\"squad-name\">Order of the Lantern</h1>\n  <p class=\"hint\">Named from the link until the Armory says · Europe</p>"),
            "{first}"
        );
    }
    let page = app.wait_for(&path, "Brannoc").await;
    assert!(
        page.contains("<h1 class=\"squad-name\">Order of the Lantern</h1>"),
        "{page}"
    );
    // The count once: in the summary over the roster, not under the heading too (the
    // preview's description still has it).
    assert!(
        page.contains("<meta name=\"description\" content=\"61 members · Alliance"),
        "{page}"
    );
    assert!(page.contains("<p class=\"hint\">Alliance · "), "{page}");
    assert!(
        page.contains(&format!(
            "<p class=\"summary grow\">61 members · <a href=\"{path}?level=60\">1 at level 60</a> · <a href=\"{path}?level=levelling\">60 levelling</a></p>"
        )),
        "{page}"
    );
    assert!(
        page.contains("<title>Order of the Lantern · zesquad</title>"),
        "{page}"
    );
    assert!(!page.contains("every 3s"), "stops polling: {page}");
    // Guild master first, with the roster's class and race names; 61 fit on a page.
    assert_eq!(roster_rows(&page), 61);
    assert!(!page.contains("aria-label=\"Pages\""), "{page}");
    let first_row = page.split("<tbody>").nth(1).unwrap();
    let first_row = first_row.split("</tr>").next().unwrap();
    assert!(first_row.contains("Aldric"), "{first_row}");
    assert!(first_row.contains("Guild Master"), "{first_row}");
    assert!(
        first_row.contains("Rogue") && first_row.contains("Night Elf"),
        "{first_row}"
    );
    // A phone folds the race and class under the name; the wide columns are marked to hide.
    assert!(
        first_row.contains(&format!(
            "<span class=\"sub col-phone\">Night Elf <span class=\"class\"><a href=\"{path}?class=rogue\" class=\"word\">Rogue</a></span></span></th>"
        )),
        "{first_row}"
    );
    assert!(
        page.contains("<th scope=\"col\" class=\"col-wide\">Class</th><th scope=\"col\" class=\"col-wide\">Race</th>"),
        "{page}"
    );
    // Opening it again reads what's stored: the guild and roster were asked for once.
    app.get(&path).await;
    assert_eq!(app.fake.guild_lookups.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_guild_roster_can_be_searched_filtered_and_sorted() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    app.wait_for(&path, "Brannoc").await;

    let (_, found) = app.get(&format!("{path}?q=BRANNOC")).await;
    assert_eq!(roster_rows(&found), 5, "{found}");
    assert!(found.contains("5 of 61 members"), "{found}");
    assert!(!found.contains("Elowen"), "{found}");
    assert!(
        found.contains("value=\"brannoc\""),
        "the search box keeps it: {found}"
    );
    assert!(!found.contains("aria-label=\"Pages\""), "{found}");

    let (_, surname) = app.get(&format!("{path}?q=brann%20ash")).await;
    assert_eq!(roster_rows(&surname), 1, "{surname}");

    let (_, rogues) = app.get(&format!("{path}?class=rogue")).await;
    assert!(
        rogues.contains("class=\"chip class-rogue coloured on\""),
        "{rogues}"
    );
    let rows = roster_rows(&rogues);
    assert!(rows > 0 && rows < 61, "{rows}");
    assert_eq!(
        rogues
            .matches("<td class=\"class col-wide\">Rogue</td>")
            .count(),
        rows,
        "the class chosen isn't a link: {rogues}"
    );
    // Sorting keeps the class; the search box carries both.
    assert!(
        rogues.contains("href=\"/g/eu/order-of-the-lantern?class=rogue&#38;sort=level\""),
        "{rogues}"
    );
    assert!(
        rogues.contains("name=\"class\" value=\"rogue\""),
        "{rogues}"
    );

    let (_, by_level) = app.get(&format!("{path}?sort=level")).await;
    let top = by_level.split("<tbody>").nth(1).unwrap();
    let top = top.split("</tr>").next().unwrap();
    assert!(top.contains("<td class=\"num\">60</td>"), "{top}");
    // The sort is the squad page's segmented control, with the current one marked.
    assert!(
        by_level.contains("<nav class=\"sorts segmented\" aria-label=\"Sort by\">"),
        "{by_level}"
    );
    assert!(
        by_level.contains(
            "<a href=\"/g/eu/order-of-the-lantern?sort=level\" class=\"segment on\" aria-current=\"true\">Level</a>"
        ),
        "{by_level}"
    );
    assert!(
        by_level.contains("<a href=\"/g/eu/order-of-the-lantern\" class=\"segment\">Rank</a>"),
        "{by_level}"
    );

    let (_, nobody) = app.get(&format!("{path}?q=zzz&page=4")).await;
    assert!(
        nobody.contains(&format!(
            "<p class=\"empty\">No one called “zzz”. <a href=\"{path}\">Clear search</a></p>"
        )),
        "{nobody}"
    );
    assert!(nobody.contains("0 of 61 members"), "{nobody}");
}

#[tokio::test]
async fn a_guild_search_that_finds_nobody_says_what_it_looked_for() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    app.wait_for(&path, "Brannoc").await;
    // Brannoc is a Warrior (see the fixture), so not among the Priests.
    let (_, page) = app
        .get(&format!("{path}?q=brannoc&class=priest&rank=0&sort=name"))
        .await;
    assert_eq!(roster_rows(&page), 0);
    let empty = page.split("<p class=\"empty\">").nth(1).unwrap();
    let empty = empty.split("</p>").next().unwrap();
    assert!(
        empty.starts_with("No one called “brannoc” among the Priests at rank 0."),
        "{empty}"
    );
    for (link, text) in [
        ("?q=brannoc&#38;rank=0&#38;sort=name", "Search all classes"),
        ("?class=priest&#38;rank=0&#38;sort=name", "Clear search"),
        ("?q=brannoc&#38;class=priest&#38;sort=name", "All ranks"),
        ("?sort=name", "Show everyone"),
    ] {
        assert!(
            empty.contains(&format!("<a href=\"{path}{link}\">{text}</a>")),
            "{text}: {empty}"
        );
    }
    // The class chosen keeps its colour, even with nobody in it.
    assert!(
        page.contains("class=\"chip class-priest coloured on\""),
        "{page}"
    );
    let (_, levelling) = app.get(&format!("{path}?q=zzz&level=levelling")).await;
    assert!(
        levelling.contains("No one called “zzz” still levelling."),
        "{levelling}"
    );

    // The class counts follow the search; "All classes" keeps it and says how many.
    let (_, found) = app.get(&format!("{path}?q=brannoc")).await;
    assert!(
        found.contains(&format!(
            "<a href=\"{path}?q=brannoc\" class=\"chip on\" aria-current=\"true\">All classes <span class=\"n\">5</span></a>"
        )),
        "{found}"
    );
    let chips = found
        .split("<nav class=\"filters class-filters\"")
        .nth(1)
        .unwrap()
        .split("</nav>")
        .next()
        .unwrap();
    let counts: usize = chips
        .split("</a>")
        .filter_map(|a| {
            a.strip_suffix("</span>")?
                .rsplit('>')
                .next()?
                .parse::<usize>()
                .ok()
        })
        .sum();
    assert_eq!(counts, 10, "All classes 5 and the classes' 5: {found}");
    // Quiet until chosen: each class a dot in its colour, none filled in it; a class the
    // search leaves nobody in is plainer still.
    assert!(
        chips.contains("class=\"chip class-rogue\"") && !chips.contains("coloured"),
        "{chips}"
    );
    assert!(chips.contains(" none\">"), "{chips}");
}

#[tokio::test]
async fn a_guild_roster_can_be_filtered_by_level_and_rank() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    let page = app.wait_for(&path, "Brannoc").await;
    // The ranks in the roster, all of them first, and what the numbers mean.
    assert!(
        page.contains("<nav class=\"segmented\" aria-label=\"Level\">"),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<a href=\"{path}?level=levelling\" class=\"segment\">Levelling</a>"
        )),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<a href=\"{path}?rank=0\" class=\"segment\" title=\"Guild Master\">0</a>"
        )),
        "{page}"
    );
    assert!(
        page.contains(&format!(
            "<a href=\"{path}?rank=6\" class=\"segment\">6</a>"
        )),
        "{page}"
    );
    assert!(
        !page.contains("rank=2\""),
        "no rank 2 in the roster: {page}"
    );
    assert!(page.contains("0 is the guild master"), "{page}");

    // The fixture has one member at 60 and sixty below it.
    let (_, top) = app.get(&format!("{path}?level=60")).await;
    assert_eq!(roster_rows(&top), 1, "{top}");
    assert!(top.contains("<td class=\"num\">60</td>"), "{top}");
    assert!(
        top.contains(&format!(
            "<a href=\"{path}?level=60\" class=\"segment on\" aria-current=\"true\">60</a>"
        )),
        "{top}"
    );
    let (_, levelling) = app.get(&format!("{path}?level=levelling")).await;
    assert_eq!(roster_rows(&levelling), 60, "{levelling}");
    assert!(
        !levelling.contains("<td class=\"num\">60</td>"),
        "{levelling}"
    );

    // The summary counts what's shown, and the band already chosen isn't a link.
    assert!(
        top.contains("<p class=\"summary grow\">1 of 61 members · 1 at level 60</p>"),
        "{top}"
    );
    let (_, gm) = app.get(&format!("{path}?rank=0")).await;
    assert_eq!(roster_rows(&gm), 1, "{gm}");
    assert!(gm.contains("Guild Master</td>"), "{gm}");

    // Every link keeps the others, and the search form carries them.
    let (_, both) = app
        .get(&format!(
            "{path}?q=a&class=rogue&level=levelling&rank=5&sort=name"
        ))
        .await;
    for kept in [
        "name=\"class\" value=\"rogue\"",
        "name=\"level\" value=\"levelling\"",
        "name=\"rank\" value=\"5\"",
        "name=\"sort\" value=\"name\"",
    ] {
        assert!(
            both.contains(&format!(
                "<input type=\"hidden\" form=\"guild-search\" {kept}>"
            )),
            "{kept}: {both}"
        );
    }
    assert!(
        both.contains(&format!(
            "href=\"{path}?q=a&#38;class=rogue&#38;level=levelling&#38;rank=5&#38;sort=level\""
        )),
        "sorting keeps the filters: {both}"
    );
    assert!(
        both.contains(&format!(
            "href=\"{path}?q=a&#38;class=rogue&#38;rank=5&#38;sort=name\" class=\"segment\">All</a>"
        )),
        "every level keeps the rest: {both}"
    );
    assert!(
        both.contains(&format!(
            "href=\"{path}?q=a&#38;level=levelling&#38;rank=5&#38;sort=name\""
        )),
        "every class keeps the rest: {both}"
    );
    // A member's class filters to it, keeping the rest.
    let (_, all) = app.get(&format!("{path}?level=levelling&sort=name")).await;
    assert!(
        all.contains(&format!(
            "<td class=\"class col-wide\"><a href=\"{path}?class=rogue&#38;level=levelling&#38;sort=name\" class=\"word\">Rogue</a></td>"
        )),
        "{all}"
    );

    // Odd values are ignored.
    let (status, odd) = app.get(&format!("{path}?level=70&rank=99")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(roster_rows(&odd), 61);
}

#[tokio::test]
async fn a_guild_roster_updates_in_place_and_dims_while_it_does() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    let page = app.wait_for(&path, "Brannoc").await;
    // The links in the roster stay plain links; htmx swaps the roster in from them, and the
    // search does the same.
    assert!(
        page.contains(
            "<section id=\"guild-roster\" hx-boost=\"true\" hx-select=\"#guild-roster\" hx-target=\"#guild-roster\""
        ),
        "{page}"
    );
    assert!(
        page.contains("id=\"guild-search\" role=\"search\"")
            && page.contains("hx-select=\"#guild-roster\" hx-target=\"#guild-roster\""),
        "{page}"
    );
    let css = page
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.ends_with("style.css")))
        .unwrap();
    let (_, css) = app.get(css).await;
    assert!(
        css.contains(
            "#guild-search.htmx-request ~ #guild-roster, #guild-roster:has(a.htmx-request) { opacity: .6; }"
        ),
        "{css}"
    );
    // The dimming fades in only for those who don't mind motion.
    let calm = css
        .split("@media (prefers-reduced-motion: no-preference)")
        .any(|block| block.split('}').next().unwrap().contains("#guild-roster"));
    assert!(calm);
}

#[tokio::test]
async fn a_big_guild_shows_a_hundred_a_page_and_jumps_between_pages() {
    let app = app(true).await;
    let path = format!("/g/eu/{BIG_GUILD}");
    let first = app.wait_for(&path, "Many000").await;
    assert!(first.contains("250 members · "), "{first}");
    assert_eq!(roster_rows(&first), 100);
    let pager = |page: &str| {
        page.split("aria-label=\"Pages\"")
            .nth(1)
            .unwrap()
            .split("</nav>")
            .next()
            .unwrap()
            .to_owned()
    };
    let p = pager(&first);
    assert!(!p.contains("rel=\"prev\""), "{p}");
    assert!(
        p.contains(&format!(
            "<a href=\"{path}?page=2\" rel=\"next\">Next →</a>"
        )),
        "{p}"
    );
    assert!(
        p.contains("<span class=\"page on\" aria-current=\"page\">1</span>"),
        "{p}"
    );
    assert!(
        p.contains(&format!("<a href=\"{path}?page=3\" class=\"page\">3</a>")),
        "{p}"
    );

    // Paging keeps the filters and sort; the last page has the rest.
    let (_, last) = app.get(&format!("{path}?sort=name&page=3")).await;
    assert_eq!(roster_rows(&last), 50);
    let p = pager(&last);
    assert!(
        p.contains(&format!(
            "<a href=\"{path}?sort=name&#38;page=2\" rel=\"prev\">← Previous</a>"
        )),
        "{p}"
    );
    assert!(
        p.contains(&format!(
            "<a href=\"{path}?sort=name\" class=\"page\">1</a>"
        )),
        "{p}"
    );
    assert!(!p.contains("rel=\"next\""), "{p}");

    // Every fifth member is 60: a filter that fits on one page has no pager.
    let (_, top) = app.get(&format!("{path}?level=60")).await;
    assert_eq!(roster_rows(&top), 50);
    assert!(top.contains("50 of 250 members · 50 at level 60"), "{top}");
    assert!(!top.contains("aria-label=\"Pages\""), "{top}");
    // All ten ranks.
    assert!(
        top.contains(&format!(
            "<a href=\"{path}?level=60&#38;rank=9\" class=\"segment\">9</a>"
        )),
        "{top}"
    );
}

#[tokio::test]
async fn a_guild_has_a_link_preview_card() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    let page = app.wait_for(&path, "Brannoc").await;
    // Named by what it shows, said for people who can't see it.
    let card = og_image(&page);
    assert!(card.starts_with(&format!("{path}/card.png?v=")), "{card}");
    assert!(
        page.contains(
            "og:image:alt\" content=\"Order of the Lantern: 61 members · 1 at 60 · 60 levelling\""
        ),
        "{page}"
    );
    let png = app.card(&card).await;
    // A whole 1200 by 630 picture (the PNG header's width and height), with things drawn on it.
    assert_eq!(&png[16..24], &[0, 0, 4, 176, 0, 0, 2, 118]);
    assert!(png.len() > 10_000, "{} bytes", png.len());
    assert_eq!(app.moved(&format!("{path}/card.png?v=old")).await, card);
    assert_eq!(app.moved(&format!("{path}/card.png")).await, card);

    // Asking for a card doesn't look a guild up; one nobody opened, or that isn't there, has
    // none, and its page has the site's.
    let lookups = app.fake.guild_lookups.load(Ordering::SeqCst);
    let (status, _) = app.get("/g/us/never-opened/card.png?v=x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(app.fake.guild_lookups.load(Ordering::SeqCst), lookups);
    let missing = app
        .wait_for("/g/eu/no-such-guild", "Not on the Armory")
        .await;
    assert!(og_image(&missing).starts_with("/card.png?v="), "{missing}");
    let (status, _) = app.get("/g/eu/no-such-guild/card.png?v=x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unknown_guilds_are_404() {
    let app = app(true).await;
    let path = "/g/eu/no-such-guild";
    let page = app.wait_for(path, "Not on the Armory").await;
    assert!(page.contains("Not on the Armory"), "{page}");
    // Titled with a guess from the link, said to be one, and the ways on: the other regions,
    // and back to the squads.
    assert!(
        page.contains("<h1 class=\"squad-name\">No Such Guild</h1>\n  <p class=\"hint\">Named from the link · Europe</p>"),
        "{page}"
    );
    assert!(
        page.contains("Look for it in <a href=\"/g/us/no-such-guild\">Americas</a> or <a href=\"/g/tw/no-such-guild\">Taiwan</a>,\n  or go back to <a href=\"/squads\">your squads</a>."),
        "{page}"
    );
    assert_eq!(app.get(path).await.0, StatusCode::NOT_FOUND);
    // The fake knows the guild in EU only.
    app.wait_for(&format!("/g/us/{GUILD}"), "Not on the Armory")
        .await;
    for bad in ["/g/xx/spark", "/g/eu/a--b", "/g/eu/a.b", "/g/eu/-x"] {
        assert_eq!(app.get(bad).await.0, StatusCode::NOT_FOUND, "{bad}");
    }
}

#[tokio::test]
async fn a_guild_the_armory_no_longer_finds_keeps_its_roster() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    let page = app.wait_for(&path, "Brannoc").await;
    let card = og_image(&page);

    // Two hours on, the Armory answers 404. Opening another guild wakes the sync.
    app.fake.gone.store(true, Ordering::SeqCst);
    sqlx::query("UPDATE guilds SET fetched_at = fetched_at - 7200")
        .execute(&app.db().await)
        .await
        .unwrap();
    app.get("/g/eu/no-such-guild").await;
    let page = app.wait_for(&path, "Not on the Armory right now").await;
    assert_eq!(app.get(&path).await.0, StatusCode::OK);
    assert_eq!(roster_rows(&page), 61);
    assert!(page.contains("what it said before"), "{page}");
    assert!(
        !page.contains("Look for it in"),
        "it was here, not in another region: {page}"
    );
    assert_eq!(og_image(&page), card, "the same preview card");
    app.card(&card).await;
}

#[tokio::test]
async fn a_429_leaves_guilds_for_a_later_round() {
    let app = app(true).await;
    let path = format!("/g/eu/{GUILD}");
    app.fake.limited.store(true, Ordering::SeqCst);
    app.get(&path).await;
    for _ in 0..100 {
        if app.fake.guild_lookups.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    app.fake.limited.store(false, Ordering::SeqCst);

    // Still being looked up until the second asked for has passed; a refresh starts a round.
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Brena-Ashvale", "").await;
    let member = member_id(&app.get(&squad).await.1, 0);
    for _ in 0..100 {
        let (_, page) = app.get(&path).await;
        assert!(!page.contains("Couldn't reach the Armory"), "{page}");
        if page.contains("Brannoc") {
            return;
        }
        app.post(&format!("{squad}/characters/{member}/refresh"), &[])
            .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never looked up again");
}

#[tokio::test]
async fn guild_pages_need_armory_lookups() {
    let app = app(false).await;
    assert_eq!(
        app.get(&format!("/g/eu/{GUILD}")).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn opening_many_new_guilds_is_slowed_down() {
    let app = app_tweaked(true, None, false, false, tight_limits).await;
    let known = format!("/g/eu/{GUILD}");
    assert_eq!(app.get(&known).await.0, StatusCode::OK);
    app.get("/g/eu/second-guild").await;
    let (status, body) = app.get("/g/eu/third-guild").await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    // Guilds already followed don't count.
    app.wait_for(&known, "Brannoc").await;
    assert_eq!(app.get(&known).await.0, StatusCode::OK);
}

#[tokio::test]
async fn character_cards_link_to_their_guild() {
    let app = app(true).await;
    let squad = app.squad("Lanterns").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Order of the Lantern").await;
    assert!(
        page.contains(&format!(
            "<a href=\"/g/eu/{GUILD}\" class=\"guild\" title=\"Order of the Lantern\">&lt;Order of the Lantern&gt;</a>"
        )),
        "{page}"
    );
    // The front page's made-up characters aren't linked anywhere.
    let (_, front) = app.get("/").await;
    assert!(front.contains("&lt;Lanterns of Ashwood&gt;"), "{front}");
    assert!(
        front.contains("<span class=\"guild\" title=\"Lanterns of Ashwood\">"),
        "on the row, unlinked: {front}"
    );
    assert!(!front.contains("href=\"/g/"), "{front}");
}

#[tokio::test]
async fn without_lookups_guilds_are_not_linked() {
    let app = app(false).await;
    let squad = app.squad("Lanterns").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("/g/eu/"), "{page}");
}
