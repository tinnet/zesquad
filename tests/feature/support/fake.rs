//! The services zesquad calls, played in the same process.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize};

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use zesquad_core::armory::Endpoint;

use super::*;

pub const CLIENT_ID: &str = "test-id";

pub const CLIENT_SECRET: &str = "test-secret";

pub const TOKEN: &str = "test-token";

/// The made-up character the fake Armory knows (see zesquad-core/fixtures).
pub const KNOWN: &str = "aldric-thornwood";

/// An edit of a posted Discord message: its id, the JSON and the picture.
pub type Edit = (String, serde_json::Value, Option<Vec<u8>>);

#[derive(Clone, Default)]
pub struct Fake {
    pub lookups: Arc<AtomicUsize>,
    /// Character lookups wait while a test holds this for writing.
    pub gate: Arc<tokio::sync::RwLock<()>>,
    /// Character lookups answer 503.
    pub down: Arc<AtomicBool>,
    /// Auction dumps asked for, as `region/house[/commodities]`, with ` if-modified-since`
    /// for conditional requests.
    pub auction_requests: Arc<std::sync::Mutex<Vec<String>>>,
    /// The fake bucket: what was uploaded, by path (bucket and key).
    pub archived: Arc<std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>>,
    /// Uploads answer 503.
    pub archive_down: Arc<AtomicBool>,
    /// The level the known character's summary says; 0 keeps the fixture's.
    pub level: Arc<AtomicU64>,
    /// Items the known character wears on top of the fixture's equipment.
    pub gear: Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    /// Talent points the known character spent in Combat on top of the fixture's.
    pub talents: Arc<AtomicU64>,
    /// Skill points and cap of the known character's professions, by name, instead of the
    /// fixture's.
    pub professions: Arc<std::sync::Mutex<std::collections::HashMap<String, (u64, u64)>>>,
    /// Messages posted to the fake Discord: the webhook path (with query) and the JSON body.
    pub discord: Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>,
    /// The picture uploaded with each of those messages, if any.
    pub discord_pictures: Arc<std::sync::Mutex<Vec<Option<Vec<u8>>>>>,
    /// The known character is a hunter, with the fixture's pets.
    pub hunter: Arc<AtomicBool>,
    /// Character renders answer 404.
    pub renders_down: Arc<AtomicBool>,
    /// The character render is another picture (`fixtures/render-2.png`).
    pub render_changed: Arc<AtomicBool>,
    /// When Blizzard drew the render (Unix seconds), sent as Last-Modified and compared with
    /// If-Modified-Since; 0 sends no Last-Modified.
    pub render_drawn: Arc<AtomicI64>,
    /// Edits of posted Discord messages: the message id, the JSON and the picture.
    pub discord_edits: Arc<std::sync::Mutex<Vec<Edit>>>,
    /// Guild and roster requests.
    pub guild_lookups: Arc<AtomicUsize>,
    /// Item lookups, as `namespace/id`.
    pub item_requests: Arc<std::sync::Mutex<Vec<String>>>,
    /// Item lookups answer 429 with `Retry-After: 1`.
    pub items_limited: Arc<AtomicBool>,
    /// Item media requests.
    pub media_requests: Arc<AtomicUsize>,
    /// House 110 serves its next dumps (see [`next_dump`]).
    pub next_dumps: Arc<AtomicBool>,
}

/// Whether a request to the fake Battle.net carries the app's token.
pub fn authorised(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(&format!("Bearer {TOKEN}"))
}

/// A webhook id the fake Discord says is gone (404), like a deleted webhook.
pub const DELETED_WEBHOOK: &str = "404404404404404404";

/// Discord's webhook endpoint: takes JSON messages, or a picture and the JSON as multipart
/// form data, except on the deleted webhook.
pub async fn fake_discord(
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
    if id == DELETED_WEBHOOK {
        return (
            StatusCode::NOT_FOUND,
            r#"{"message":"Unknown Webhook","code":10015}"#,
        )
            .into_response();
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
pub async fn fake_discord_edit(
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
pub fn multipart(body: &[u8], boundary: &str) -> Vec<(String, Vec<u8>)> {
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

pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Blizzard's render host: the fixture render for the known character.
pub async fn fake_render(
    State(fake): State<Fake>,
    Path(file): Path<String>,
    headers: HeaderMap,
) -> Response {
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
        "{}/crates/zesquad-core/fixtures/{file}",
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
    pub fn discord_messages(&self) -> Vec<String> {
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
    pub fn discord_picture(&self, n: usize) -> Option<Vec<u8>> {
        self.discord_pictures.lock().unwrap()[n].clone()
    }

    /// The card of the `n`th message posted to Discord.
    pub fn discord_embed(&self, n: usize) -> serde_json::Value {
        self.discord.lock().unwrap()[n].1["embeds"][0].clone()
    }
}

/// The fixture render, cropped as zesquad sends it.
pub fn cropped_render() -> Vec<u8> {
    let render = std::fs::read(format!(
        "{}/crates/zesquad-core/fixtures/render.png",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    zesquad_core::render::crop(&render).unwrap()
}

/// An item as the equipment endpoint lists it.
pub fn equipped(id: u64, name: &str, slot: &str, quality: &str) -> serde_json::Value {
    serde_json::json!({
        "item": { "id": id },
        "slot": { "type": slot.to_uppercase(), "name": slot },
        "quality": { "type": quality.to_uppercase(), "name": quality },
        "name": name,
        "level": { "value": 30 },
    })
}

pub const ARCHIVE_KEY_ID: &str = "test-archive-key";

/// A bucket that takes signed PUTs: the signature itself is the AWS SDK's; here, that the
/// request carries one for our key and region, and no secret.
pub async fn fake_archive(
    State(fake): State<Fake>,
    Path(path): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let authorization = header("authorization").unwrap_or_default();
    let signature = authorization.rsplit_once("Signature=").map_or("", |s| s.1);
    let signed = authorization
        .starts_with(&format!("AWS4-HMAC-SHA256 Credential={ARCHIVE_KEY_ID}/"))
        && authorization.contains("/auto/s3/aws4_request,")
        && signature.len() == 64
        && !format!("{headers:?}").contains("test-archive-secret");
    if !signed {
        return StatusCode::FORBIDDEN.into_response();
    }
    if fake.archive_down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    fake.archived.lock().unwrap().insert(path, body.to_vec());
    StatusCode::OK.into_response()
}

/// A dump as archived: zstd-compressed JSON.
pub fn unzstd(bytes: &[u8]) -> String {
    String::from_utf8(zstd::decode_all(bytes).unwrap()).unwrap()
}

pub fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/crates/zesquad-core/fixtures/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// When the fake's auction dumps last changed.
pub const DUMPS_MODIFIED: &str = "Fri, 20 Nov 2026 20:23:48 GMT";

/// When house 110's next dumps were made, an hour later.
pub const NEXT_MODIFIED: &str = "Fri, 20 Nov 2026 21:23:48 GMT";

/// House 110's fixture dumps an hour on: 1001 (11208, 16s, long left) and 1002 (11208, short
/// left) are gone, so is 2004 (3 of 2592 at 60c, long left), 8 of 2001's 20 of 2589 (10c) were
/// bought, and 3000 is new.
pub fn next_dump(commodities: bool) -> String {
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
pub const USER_TOKEN: &str = "test-user-token";

pub const GOOD_CODE: &str = "good-code";

/// Another player, a friend, logs in with this code.
pub const FRIEND_CODE: &str = "friend-code";

pub const FRIEND_TOKEN: &str = "test-friend-token";

/// And a third, a stranger.
pub const STRANGER_CODE: &str = "stranger-code";

pub const STRANGER_TOKEN: &str = "test-stranger-token";

/// Where the test app says it lives; Battle.net must be told the same redirect.
pub const PUBLIC_URL: &str = "https://zesquad.test";

/// The fake's token endpoint: the app's own token, or (with `grant_type=authorization_code`)
/// a player's, for the one good code and the app's registered redirect.
pub async fn fake_token(
    headers: HeaderMap,
    axum::Form(form): axum::Form<std::collections::HashMap<String, String>>,
) -> Response {
    // base64("test-id:test-secret")
    let expected = "Basic dGVzdC1pZDp0ZXN0LXNlY3JldA==";
    // Laravel sends the client's credentials in the form when it swaps a login's code.
    let in_form = form.get("client_id").map(String::as_str) == Some(CLIENT_ID)
        && form.get("client_secret").map(String::as_str) == Some(CLIENT_SECRET);
    if !in_form
        && headers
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
pub async fn fake_userinfo(headers: HeaderMap) -> Response {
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

pub fn fake_character(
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
    if key != KNOWN || !in_eu {
        return not_found;
    }
    let path = format!(
        "{}/crates/zesquad-core/fixtures/{}.json",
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
pub async fn fake_auctions(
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
    // EU house 113's commodities changed later than the rest.
    let modified = if (region, house, commodities) == ("eu", "113", true) || next {
        NEXT_MODIFIED
    } else {
        DUMPS_MODIFIED
    };
    if since == Some(DUMPS_MODIFIED) && modified == DUMPS_MODIFIED {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let body = if next {
        next_dump(commodities)
    } else if house == "110" {
        let name = if commodities {
            "commodities"
        } else {
            "auctions"
        };
        std::fs::read_to_string(format!(
            "{}/crates/zesquad-core/fixtures/{name}.json",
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
pub async fn fake_item(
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
pub async fn fake_item_media(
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

pub async fn start_fake() -> (String, Fake) {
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
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}"), fake)
}

/// Splits the wildcard into segments for `fake_character`.
pub async fn fake_character_path(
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
pub const GUILD: &str = "order-of-the-lantern";

/// A made-up big guild the fake Armory makes up in EU: [`BIG_GUILD_MEMBERS`] members, every
/// fifth at 60, ranks 0 to 9.
pub const BIG_GUILD: &str = "hall-of-many";

pub const BIG_GUILD_MEMBERS: u64 = 250;

pub fn big_guild(roster: bool) -> String {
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
pub async fn fake_guild(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Path(rest): Path<String>,
) -> Response {
    fake.guild_lookups.fetch_add(1, Ordering::SeqCst);
    if !authorised(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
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
    if fixture_name.is_empty() || !in_eu {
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
