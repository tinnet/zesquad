//! Posting a squad's news to a Discord channel through a webhook: reading the webhook URL people
//! paste, and writing the messages.
//!
//! Only Discord's own webhook URLs are accepted, so a squad can't make the server send requests
//! anywhere else. What's kept is the webhook's path (`/api/webhooks/<id>/<token>`, with an
//! optional `?thread_id=`), and messages go to Discord's API host, or a fake in tests.

use std::collections::HashSet;
use std::fmt;
use std::hash::BuildHasher;

use serde_json::{Value, json};

use crate::armory::{Craft, CraftStep, Item, Profile, craft_gains, new_items, talent_gains};

/// Hosts Discord serves webhooks on.
const HOSTS: [&str; 4] = [
    "discord.com",
    "discordapp.com",
    "canary.discord.com",
    "ptb.discord.com",
];

/// A Discord webhook: its id, its secret token, and optionally a thread to post in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Webhook {
    id: String,
    token: String,
    thread: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebhookError {
    #[error(
        "that isn't a Discord webhook URL: copy it from the channel's settings, Integrations, Webhooks"
    )]
    NotAWebhook,
}

impl Webhook {
    /// Reads a webhook URL as Discord shows it, e.g.
    /// `https://discord.com/api/webhooks/123456789012345678/AbC-dEf_...`, optionally with an API
    /// version (`/api/v10/webhooks/...`) or `?thread_id=<id>`.
    ///
    /// # Errors
    ///
    /// When it isn't an `https` URL on a Discord host with a webhook path.
    pub fn parse(url: &str) -> Result<Self, WebhookError> {
        let rest = url
            .trim()
            .strip_prefix("https://")
            .ok_or(WebhookError::NotAWebhook)?;
        let (host, path) = rest.split_once('/').ok_or(WebhookError::NotAWebhook)?;
        if !HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
            return Err(WebhookError::NotAWebhook);
        }
        Self::from_path(&format!("/{path}"))
    }

    /// Reads what [`Webhook::path`] wrote.
    ///
    /// # Errors
    ///
    /// When it isn't a webhook path.
    pub fn from_path(path: &str) -> Result<Self, WebhookError> {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let path = path
            .strip_prefix("/api/")
            .ok_or(WebhookError::NotAWebhook)?;
        // An optional API version, `v10/`.
        let path = match path.split_once('/') {
            Some((v, rest)) if v.len() > 1 && v.starts_with('v') && is_digits(&v[1..]) => rest,
            _ => path,
        };
        let mut parts = path
            .strip_prefix("webhooks/")
            .ok_or(WebhookError::NotAWebhook)?
            .trim_end_matches('/')
            .split('/');
        let (Some(id), Some(token), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(WebhookError::NotAWebhook);
        };
        let token_ok = (1..=200).contains(&token.len())
            && token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        if !is_snowflake(id) || !token_ok {
            return Err(WebhookError::NotAWebhook);
        }
        // Other query parameters (e.g. `wait`) are ours to choose, so they're dropped.
        let thread = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("thread_id="))
            .map(str::to_owned);
        if thread.as_deref().is_some_and(|t| !is_snowflake(t)) {
            return Err(WebhookError::NotAWebhook);
        }
        Ok(Self {
            id: id.to_owned(),
            token: token.to_owned(),
            thread,
        })
    }

    /// `/api/webhooks/<id>/<token>`, with `?thread_id=` for a thread: what's stored, and where
    /// messages are posted on Discord's host.
    #[must_use]
    pub fn path(&self) -> String {
        let thread = self
            .thread
            .as_deref()
            .map_or_else(String::new, |t| format!("?thread_id={t}"));
        format!("/api/webhooks/{}/{}{thread}", self.id, self.token)
    }

    /// Where one of the webhook's own messages is edited:
    /// `/api/webhooks/<id>/<token>/messages/<message>`, with the thread. Nothing for a message
    /// id that isn't one.
    #[must_use]
    pub fn message_path(&self, message_id: &str) -> Option<String> {
        if !is_snowflake(message_id) {
            return None;
        }
        let thread = self
            .thread
            .as_deref()
            .map_or_else(String::new, |t| format!("?thread_id={t}"));
        Some(format!(
            "/api/webhooks/{}/{}/messages/{message_id}{thread}",
            self.id, self.token
        ))
    }

    /// Enough to recognise the webhook without giving away its token: the end of its id.
    #[must_use]
    pub fn hint(&self) -> String {
        let start = self.id.len().saturating_sub(4);
        format!("…{}", &self.id[start..])
    }
}

/// Not `Display`ed by accident: the token is a secret, so only the hint shows.
impl fmt::Display for Webhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "webhook {}", self.hint())
    }
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

/// A Discord id: a number of up to 20 digits.
fn is_snowflake(s: &str) -> bool {
    is_digits(s) && s.len() <= 20
}

/// Text that Discord shows as typed: Markdown's special characters escaped. Mentions are
/// switched off when posting, so `@everyone` in a squad name can't ping anyone.
///
/// A `-` is escaped only where it starts a line, where it would make a list or `-#` subtext.
/// Elsewhere it means nothing to Discord, which then shows the backslash: `Ghamoo\-ra`.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut line_start = true;
    for c in text.chars() {
        if (c == '-' && line_start)
            || matches!(
                c,
                '\\' | '*' | '_' | '~' | '`' | '|' | '>' | '#' | '[' | ']' | '(' | ')' | '<' | ':'
            )
        {
            out.push('\\');
        }
        out.push(c);
        line_start = c == '\n' || (line_start && c.is_whitespace());
    }
    out
}

/// The squad's name, linked to its page when the server knows its own address. The `<>` stop
/// Discord from adding a preview of the page under every message.
fn squad(name: &str, link: Option<&str>) -> String {
    match link {
        Some(link) => format!("[{}](<{link}>)", escape(name)),
        None => escape(name),
    }
}

/// Posted when a squad starts using a webhook, so whoever set it up sees it works.
#[must_use]
pub fn hello(squad_name: &str, link: Option<&str>) -> String {
    format!(
        "zesquad will post here when someone joins {} or goes up a level.",
        squad(squad_name, link)
    )
}

/// `**Name** joined Squad.`, and a line of welcome under it.
#[must_use]
pub fn joined(character: &str, squad_name: &str, link: Option<&str>) -> String {
    let flavour = pick(JOINED, &[character]);
    format!(
        "**{}** joined {}.\n-# {flavour}",
        escape(character),
        squad(squad_name, link)
    )
}

/// The level cap on Forever. Gear is only news here: below it, a level-up tells it.
pub const MAX_LEVEL: u64 = 60;

/// Something worth telling a squad about a character, from comparing two fetches.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// Went up to `level`, with the gear (uncommon or better) it never wore before, the
    /// talent points spent and the profession ranks trained since.
    Levelled {
        level: u64,
        gear: Vec<Item>,
        talents: Vec<(String, u64)>,
        crafts: Vec<Craft>,
    },
    /// At the level cap, put on rare or better gear it never wore before, and maybe trained a
    /// profession too. Swapping between sets it had on before, like a healing set, isn't news.
    Geared { gear: Vec<Item>, crafts: Vec<Craft> },
    /// Trained a profession rank or mastered one, without levelling or new gear.
    Crafted { crafts: Vec<Craft> },
}

/// What's worth a post between the last fetch (`before`) and this one. `worn` holds the ids of
/// every item in the character's earlier equipment; when it's empty nothing is known about
/// earlier gear, so no gear counts as new.
#[must_use]
pub fn news<S: BuildHasher>(
    before: &Profile,
    after: &Profile,
    worn: &HashSet<u64, S>,
) -> Option<News> {
    let (Some(was), Some(level)) = (before.level, after.level) else {
        return None;
    };
    let new_gear = |min_quality| {
        if worn.is_empty() {
            Vec::new()
        } else {
            new_items(&after.gear, worn, min_quality)
        }
    };
    let crafts = craft_gains(&before.professions, &after.professions);
    if level > was {
        return Some(News::Levelled {
            level,
            gear: new_gear("uncommon"),
            talents: talent_gains(&before.talents, &after.talents),
            crafts,
        });
    }
    if was == MAX_LEVEL && level == MAX_LEVEL {
        let gear = new_gear("rare");
        if !gear.is_empty() {
            return Some(News::Geared { gear, crafts });
        }
    }
    (level == was && !crafts.is_empty()).then_some(News::Crafted { crafts })
}

/// A message to post: text, and optionally an embed (Discord's card with a coloured edge) and
/// a picture uploaded with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Message {
    pub content: String,
    pub embed: Option<Embed>,
    /// A PNG sent along as [`PICTURE`], which the embed shows in its corner.
    pub picture: Option<Vec<u8>>,
}

/// The file name a message's picture is uploaded as.
pub const PICTURE: &str = "render.png";

/// A card's JSON (as [`Message::json`] made it) changed to show a new [`PICTURE`] in its
/// corner, for editing the posted message: the attachments listed replace the old ones.
#[must_use]
pub fn with_new_picture(body: &Value) -> Value {
    let mut body = body.clone();
    if let Some(embed) = body["embeds"].get_mut(0) {
        embed["thumbnail"] = json!({ "url": format!("attachment://{PICTURE}") });
    }
    body["attachments"] = json!([{ "id": 0, "filename": PICTURE }]);
    body
}

impl From<String> for Message {
    fn from(content: String) -> Self {
        Self {
            content,
            ..Self::default()
        }
    }
}

/// The parts of a Discord embed zesquad uses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Embed {
    /// The line above the title: the squad, as plain text (Discord doesn't read Markdown there).
    pub author: String,
    pub author_url: Option<String>,
    pub title: String,
    /// Where the title links to.
    pub url: Option<String>,
    /// Markdown under the title.
    pub description: String,
    pub colour: Option<u32>,
    /// The small picture at the top right (at most 80px).
    pub thumbnail: Option<String>,
    /// Name and Markdown value, shown side by side.
    pub fields: Vec<(String, String)>,
    /// Small print at the bottom: the flavour.
    pub footer: String,
}

impl Message {
    /// The JSON Discord takes, without the poster's name or mention settings.
    #[must_use]
    pub fn json(&self) -> Value {
        let mut body = json!({});
        if !self.content.is_empty() {
            body["content"] = self.content.clone().into();
        }
        if let Some(e) = &self.embed {
            let mut embed = json!({
                "author": { "name": e.author },
                "title": e.title,
                "footer": { "text": e.footer },
            });
            if let Some(url) = &e.author_url {
                embed["author"]["url"] = url.clone().into();
            }
            if let Some(url) = &e.url {
                embed["url"] = url.clone().into();
            }
            if !e.description.is_empty() {
                embed["description"] = e.description.clone().into();
            }
            if let Some(colour) = e.colour {
                embed["color"] = colour.into();
            }
            if let Some(url) = &e.thumbnail {
                embed["thumbnail"] = json!({ "url": url });
            }
            if !e.fields.is_empty() {
                embed["fields"] = e
                    .fields
                    .iter()
                    .map(|(name, value)| json!({ "name": name, "value": value, "inline": true }))
                    .collect();
            }
            body["embeds"] = json!([embed]);
        }
        if self.picture.is_some() {
            body["attachments"] = json!([{ "id": 0, "filename": PICTURE }]);
        }
        body
    }
}

/// Who the news is about and where it goes.
pub struct Post<'a> {
    /// The character as the squad shows it, "Name Surname": letters only, so safe as a title.
    pub character: &'a str,
    pub squad_name: &'a str,
    pub link: Option<&'a str>,
    /// The character's page in the squad, linked from the card's title.
    pub page: Option<&'a str>,
    /// The character as just fetched, for its avatar and class.
    pub profile: &'a Profile,
    /// Its render cropped to the character (see [`crate::render::crop`]), uploaded with the
    /// message and shown in the corner. Without one the corner shows the avatar.
    pub render: Option<&'a [u8]>,
    /// When it was fetched (Unix seconds), added to the avatar's URL: Blizzard keeps a
    /// character's pictures at the same URL, and Discord would show the copy it cached earlier.
    pub version: i64,
}

impl Post<'_> {
    /// The corner picture: the cropped render, or else the avatar.
    fn thumbnail(&self) -> Option<String> {
        if self.render.is_some() {
            Some(format!("attachment://{PICTURE}"))
        } else {
            versioned(self.profile.avatar_url.as_deref(), self.version)
        }
    }

    fn picture(&self) -> Option<Vec<u8>> {
        self.render.map(<[u8]>::to_vec)
    }
}

/// How many new items a post lists before "and N more".
const GEAR_SHOWN: usize = 3;

/// A card for the news: the squad on top, what happened as the title, the character in the
/// corner, new gear and talent points side by side, and a line of flavour at the bottom.
#[must_use]
pub fn message(news: &News, post: &Post) -> Message {
    let profile = post.profile;
    let class = profile.class.as_deref();
    let (title, gear, talents, crafts, footer) = match news {
        News::Levelled {
            level,
            gear,
            talents,
            crafts,
        } => (
            format!("{} reached level {level}", post.character),
            gear.as_slice(),
            talents.as_slice(),
            crafts.as_slice(),
            level_flavour(post.character, *level, class),
        ),
        News::Crafted { crafts } => {
            let title = match crafts.as_slice() {
                [craft] => craft_title(post.character, craft),
                _ => format!("{} trained {} professions", post.character, crafts.len()),
            };
            // One craft is told by the title; several get the list.
            let listed = if crafts.len() > 1 {
                crafts.as_slice()
            } else {
                &[]
            };
            (
                title,
                &[][..],
                &[][..],
                listed,
                craft_flavour(post.character, crafts),
            )
        }
        News::Geared { gear, crafts } => {
            let ids: Vec<String> = gear
                .iter()
                .filter_map(|i| i.id)
                .map(|id| id.to_string())
                .collect();
            let mut seed = vec![post.character];
            seed.extend(ids.iter().map(String::as_str));
            (
                format!("{} has new gear", post.character),
                gear.as_slice(),
                &[][..],
                crafts.as_slice(),
                pick(GEARED, &seed),
            )
        }
    };
    let mut fields = Vec::new();
    if !gear.is_empty() {
        let mut lines: Vec<String> = gear.iter().take(GEAR_SHOWN).map(gear_line).collect();
        if gear.len() > GEAR_SHOWN {
            lines.push(format!("and {} more", gear.len() - GEAR_SHOWN));
        }
        fields.push(("New gear".to_owned(), lines.join("\n")));
    }
    if !talents.is_empty() {
        let gains: Vec<String> = talents
            .iter()
            .map(|(tree, points)| format!("+{points} {}", escape(tree)))
            .collect();
        fields.push(("Talents".to_owned(), gains.join("\n")));
    }
    if !crafts.is_empty() {
        let lines: Vec<String> = crafts.iter().map(craft_line).collect();
        fields.push(("Professions".to_owned(), lines.join("\n")));
    }
    Message {
        content: String::new(),
        embed: Some(Embed {
            author: post.squad_name.to_owned(),
            author_url: post.link.map(str::to_owned),
            title,
            url: post.page.map(str::to_owned),
            description: String::new(),
            colour: class.and_then(class_colour),
            thumbnail: post.thumbnail(),
            fields,
            footer: footer.to_owned(),
        }),
        picture: post.picture(),
    }
}

/// A card for a character joining, posted after its first Armory fetch: who it is ("Level 26
/// Night Elf Rogue", its guild), the character in the corner, and a welcome at the bottom.
/// [`joined`] is the text for one the Armory doesn't know.
#[must_use]
pub fn joined_card(post: &Post) -> Message {
    let profile = post.profile;
    let who: Vec<String> = [
        profile.level.map(|l| format!("Level {l}")),
        profile.race.clone(),
        profile.class.clone(),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut lines = vec![escape(&who.join(" "))];
    if let Some(guild) = &profile.guild {
        lines.push(format!("\\<{}\\>", escape(guild)));
    }
    let description = lines.join("\n");
    Message {
        content: String::new(),
        embed: Some(Embed {
            author: post.squad_name.to_owned(),
            author_url: post.link.map(str::to_owned),
            title: format!("{} joined", post.character),
            url: post.page.map(str::to_owned),
            description: description.trim().to_owned(),
            colour: profile.class.as_deref().and_then(class_colour),
            thumbnail: post.thumbnail(),
            fields: Vec::new(),
            footer: pick(JOINED, &[post.character]).to_owned(),
        }),
        picture: post.picture(),
    }
}

/// "Aldric Thornwood is now an Expert in Tailoring", or "… mastered Tailoring".
fn craft_title(character: &str, craft: &Craft) -> String {
    let profession = escape(&craft.profession);
    match craft.step {
        CraftStep::Mastered => format!("{character} mastered {profession}"),
        CraftStep::Rank(rank) => {
            let article = if rank.starts_with(['A', 'E', 'I', 'O', 'U']) {
                "an"
            } else {
                "a"
            };
            format!("{character} is now {article} {rank} in {profession}")
        }
    }
}

/// `✂️ Expert Tailoring` or `✂️ Mastered Tailoring`.
fn craft_line(craft: &Craft) -> String {
    let step = match craft.step {
        CraftStep::Mastered => "Mastered",
        CraftStep::Rank(rank) => rank,
    };
    format!(
        "{} {step} {}",
        profession_icon(&craft.profession),
        escape(&craft.profession)
    )
}

fn profession_icon(profession: &str) -> &'static str {
    match profession {
        "Alchemy" => "⚗️",
        "Blacksmithing" => "🔨",
        "Enchanting" => "✨",
        "Engineering" => "⚙️",
        "Herbalism" => "🌿",
        "Leatherworking" => "🥾",
        "Mining" => "⛏️",
        "Skinning" => "🔪",
        "Tailoring" => "✂️",
        "Cooking" => "🍳",
        "First Aid" => "🩹",
        "Fishing" => "🎣",
        _ => "📜",
    }
}

/// A line for the crafts: one about mastering when a profession was mastered, one about the
/// profession when it has its own lines, and a general one otherwise.
fn craft_flavour(character: &str, crafts: &[Craft]) -> &'static str {
    let mut seed = vec![character];
    for craft in crafts {
        seed.push(&craft.profession);
        seed.push(match craft.step {
            CraftStep::Mastered => "mastered",
            CraftStep::Rank(rank) => rank,
        });
    }
    if crafts.iter().any(|c| c.step == CraftStep::Mastered) {
        return pick(MASTERED, &seed);
    }
    if let [craft] = crafts
        && let Some(lines) = profession_lines(&craft.profession)
    {
        return pick(lines, &seed);
    }
    pick(CRAFTED, &seed)
}

const CRAFTED: &[&str] = &[
    "Back from the trainer, lighter in the purse and heavier in the head.",
    "A new rank, a new pile of recipes nobody has the mats for.",
    "The trainer nodded approvingly. Probably at the gold.",
    "Bank alt, take note: the orders are about to start.",
    "One step closer to that recipe everyone keeps asking about.",
    "More skill, more mats, more trips to the auction house.",
    "The grind continues. The bags continue to be full.",
    "Somewhere a stack of reagents just felt a chill.",
];

const MASTERED: &[&str] = &[
    "300 of 300. The trainer has nothing left to teach.",
    "Mastered! The guild bank is already drafting a list of requests.",
    "Maxed out. Every skill-up after this one is just bragging.",
    "The grind is over. The orders are just beginning.",
    "Three hundred. Somebody frame that skill bar.",
    "Peak craftsmanship reached. Tips are welcome, mats are required.",
];

fn profession_lines(profession: &str) -> Option<&'static [&'static str]> {
    Some(match profession {
        "Fishing" => &[
            "Still no Old Crafty. But closer.",
            "The fish of Azeroth have been warned.",
            "Hours of staring at a bobber, now with a certificate.",
        ],
        "Cooking" => &[
            "The campfire just got more popular.",
            "Fresh buff food for everyone. Well, for whoever brings the meat.",
            "Somewhere a boar is nervous.",
        ],
        "First Aid" => &[
            "Bandages for the whole party. Please stop standing in fire.",
            "Healer's mana bar sends its thanks.",
            "Linen, wool, silk: all of it turned into lives saved.",
        ],
        "Mining" | "Herbalism" | "Skinning" => &[
            "The nodes, herbs and hides of Azeroth are no longer safe.",
            "Gathering is its own reward. The auction house is a second one.",
            "Another rank, another reason to stray off the road.",
        ],
        _ => return None,
    })
}

/// `🟪 Nightblade Cowl · Head`, the square in the item's quality colour and the name linked
/// to Wowhead when the item's id is known. The `<>` keep Discord from previewing the page.
fn gear_line(item: &Item) -> String {
    let square = match item.quality.as_str() {
        "common" => "⬜",
        "uncommon" => "🟩",
        "rare" => "🟦",
        "epic" => "🟪",
        "legendary" | "artifact" | "heirloom" => "🟧",
        _ => "⬛",
    };
    let name = escape(&item.name);
    let name = match item.wowhead_url() {
        Some(url) => format!("[{name}](<{url}>)"),
        None => name,
    };
    format!("{square} {name} · {}", escape(&item.slot))
}

/// A picture's URL with `v=<version>` added, or nothing when it isn't `https`: Discord refuses
/// a whole message over one bad URL. Blizzard's render host ignores the extra parameter.
fn versioned(url: Option<&str>, version: i64) -> Option<String> {
    let url = url.filter(|u| u.starts_with("https://"))?;
    let sep = if url.contains('?') { '&' } else { '?' };
    Some(format!("{url}{sep}v={version}"))
}

/// The class colours the game uses for names, as on the squad page.
fn class_colour(class: &str) -> Option<u32> {
    Some(match class {
        "Warrior" => 0x00c6_9b6d,
        "Paladin" => 0x00f4_8cba,
        "Hunter" => 0x00aa_d372,
        "Rogue" => 0x00ff_f468,
        "Priest" => 0x00ff_ffff,
        "Shaman" => 0x003a_9bff,
        "Mage" => 0x003f_c7eb,
        "Warlock" => 0x0087_88ee,
        "Druid" => 0x00ff_7c0a,
        _ => return None,
    })
}

/// The same character reaching the same level always gets the same line, so a message is
/// reproducible, but different characters and levels get a mix.
fn level_flavour(character: &str, level: u64, class: Option<&str>) -> &'static str {
    let level_text = level.to_string();
    let seed = [character, level_text.as_str()];
    if let Some(lines) = class.and_then(|class| class_milestone(class, level)) {
        return pick(lines, &seed);
    }
    if let Some(lines) = milestone(level) {
        return pick(lines, &seed);
    }
    let class_lines = class.map_or(&[][..], class_lines);
    let pool: Vec<&'static str> = class_lines.iter().chain(LEVELLED).copied().collect();
    pick(&pool, &seed)
}

/// One of `lines`, chosen by hashing `seed` (FNV-1a), so no randomness is needed.
fn pick(lines: &[&'static str], seed: &[&str]) -> &'static str {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in seed {
        for byte in part.bytes().chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    let len = u64::try_from(lines.len()).unwrap_or(u64::MAX);
    lines[usize::try_from(hash % len).unwrap_or(0)]
}

const JOINED: &[&str] = &[
    "Fresh recruit spotted. Someone show them where the mailbox is.",
    "The squad grows. Group quests just got easier.",
    "Welcome aboard! Mind the murlocs.",
    "Another adventurer answers the call.",
    "LFM no more: one more joins the party.",
    "Grab a hearthstone and pull up a campfire.",
    "Rumour has it they brought snacks. And bandages.",
    "The inn has another regular.",
    "A new name on the roster. Try not to pull extra mobs on their first run.",
    "Welcome! Loot rules are need before greed, and no rolling on the bags.",
    "One more sword arm, staff, bow or wand for the cause.",
    "They've signed the charter. No refunds.",
    "Somebody fetch them a stack of linen bandages.",
    "The party is complete. Well, more complete.",
];

const GEARED: &[&str] = &[
    "Fresh loot, freshly equipped. The old piece is off to the vendor.",
    "Shiny! Someone check whether it was a need or a greed roll.",
    "New gear on. The repair bill just got more expensive.",
    "An upgrade at last. The bags are relieved.",
    "The loot council has spoken.",
    "Freshly geared. Somewhere a reserve list just got shorter.",
    "Gearscore went up. Nobody is allowed to ask about the gold spent.",
    "That's going straight into the screenshot folder.",
    "New gear, same hearthstone.",
    "The raid paid off. Or the auction house did.",
];

const LEVELLED: &[&str] = &[
    "Ding! Somewhere, a chat channel fills up with grats.",
    "The quest log is lighter. The bags are heavier.",
    "Rested XP, well spent.",
    "The class trainer will see you now. Bring gold.",
    "Grey mobs tremble. Green mobs nervously reconsider.",
    "Corpse runs survived: several. Levels gained: one more.",
    "Off to find out why that one quest is still red.",
    "One step closer to the next bag. Or the next mount.",
    "Nobody tell the flight master, but it was mostly walking.",
    "Somewhere a vendor is already eyeing the grey items.",
    "Ten more boar livers, and they'll be ready for the next one.",
    "The spirit healer is going to miss them.",
    "Another ding, another trip back to town to train.",
    "Experience bar reset. Morale restored.",
    "Kill ten rats? Done. Kill ten more? Also done.",
    "A little stronger, a little poorer, a lot further from home.",
    "The bag space problem remains unsolved.",
];

/// Lines for the levels everyone remembers.
fn milestone(level: u64) -> Option<&'static [&'static str]> {
    Some(match level {
        10 => &[
            "Talent points unlocked. Time to agonise over the first one.",
            "Double digits! The first talent point is burning a hole in the pocket.",
            "Level 10. The starting zone waves goodbye.",
            "No longer a total beginner. Just a mostly total beginner.",
        ],
        20 => &[
            "Level 20. Dungeons are calling, and so is the repair bill.",
            "Twenty levels in. The world map suddenly looks a lot bigger.",
            "Twenty! Old enough for the Barrens chat, wise enough to ignore it.",
            "A fifth of the way to sixty, if you count the easy part.",
        ],
        30 => &[
            "Halfway to the top. The hard part is the other half.",
            "Thirty! Scarlet Monastery has opened its doors. Mind the zealots.",
            "Level 30. Stranglethorn Vale awaits, and so does everyone else.",
            "Thirty levels. The hearthstone has seen things.",
        ],
        40 => &[
            "Level 40: mount time, if the gold is there. It never is.",
            "Forty! Riding lessons await, and so does a lighter purse.",
            "Forty. Time to start saving every last copper.",
            "Level 40. Somewhere, a riding trainer is rubbing their hands together.",
        ],
        50 => &[
            "Fifty. Blackrock Mountain is looming on the horizon.",
            "Ten more to go. The endgame can smell them coming.",
            "Level 50. The quests are getting longer and the gnolls are getting bigger.",
            "Fifty! Un'Goro's dinosaurs are not impressed.",
        ],
        60 => &[
            "Max level! Welcome to the endgame. Raid starts at eight, don't be late.",
            "Sixty! No more experience bars, only loot tables now.",
            "The journey is complete. Now the real grind begins.",
            "Level 60. Time to find out what a pre-raid best in slot list is.",
            "Sixty! The experience bar is gone. It will not be missed.",
        ],
        _ => return None,
    })
}

/// Milestones that only some classes get, from the trainers and class quests of the era.
fn class_milestone(class: &str, level: u64) -> Option<&'static [&'static str]> {
    Some(match (class, level) {
        ("Hunter", 10) => &[
            "A pet of their own at last. Go tame something with teeth.",
            "Pet unlocked. Naming it is the hardest decision of the game.",
            "Level 10. The hunter is now officially half of a team.",
        ],
        ("Warrior", 10) => &[
            "Defensive Stance is on the horizon. Shields up.",
            "Level 10. Time to learn which end of the shield goes forward.",
            "Taunt incoming. Everything will be looking at them now.",
        ],
        ("Warlock", 10) => &[
            "The Voidwalker answers. Someone else gets to take the hits now.",
            "A Voidwalker joins the party. It will not be doing the talking.",
            "Level 10. The imp has been demoted.",
        ],
        ("Druid", 10) => &[
            "Bear Form awakens. Hibernation is not an option.",
            "Level 10. Time to go grizzly.",
            "Bear Form! The party tank has never been fluffier.",
        ],
        ("Druid", 20) => &[
            "Cat Form unlocked. Prowl responsibly.",
            "Level 20. Now with whiskers.",
            "Cat Form. The mobs never saw it coming, mostly because it was stealthed.",
        ],
        ("Shaman", 20) => &[
            "Ghost Wolf! Walking is for other people now.",
            "Level 20. Four paws, no saddle, no problem.",
            "Ghost Wolf unlocked. The hunters are taking notes.",
        ],
        ("Warlock", 20) => &[
            "The Succubus has arrived. Nobody ask.",
            "Level 20. The demon roster grows, and so does the awkwardness.",
            "A Succubus joins the household. The Voidwalker is sulking.",
        ],
        ("Druid", 30) => &[
            "Travel Form. The road just got a lot shorter.",
            "Level 30. The flight master is going to miss the business.",
            "Travel Form unlocked. All cheetah, all speed.",
        ],
        ("Warrior", 30) => &[
            "Berserker Stance unlocked. Indoor voices no longer apply.",
            "Level 30. Three stances, zero patience.",
            "Berserker Stance. The healer has concerns.",
        ],
        ("Warlock", 30) => &[
            "A Felhunter joins the household. The mages are nervous.",
            "Level 30. The Felhunter has picked up the scent of magic.",
            "Felhunter unlocked. Casters, consider yourselves warned.",
        ],
        ("Paladin", 40) => &[
            "A Warhorse, summoned out of thin air. No stable fees.",
            "Level 40. The Light provides, and it provides a horse.",
            "Warhorse unlocked. The other classes are checking their purses.",
        ],
        ("Warlock", 40) => &[
            "Felsteed summoned. Walking is officially over.",
            "Level 40. A flaming horse, and not a single copper spent.",
            "Felsteed unlocked. The hooves are on fire. That's normal.",
        ],
        _ => return None,
    })
}

/// Lines any character of a class can get, at any level that isn't a milestone.
fn class_lines(class: &str) -> &'static [&'static str] {
    match class {
        "Warrior" => &[
            "Rage generated, enemies thoroughly charged.",
            "Still no healer, still standing.",
            "Bandages remain a warrior's best friend.",
            "Charge, hit things, eat bread, repeat.",
            "The repair bill grows with every level.",
            "Another level, another sword that's slightly bigger.",
        ],
        "Paladin" => &[
            "Seal, judge, repeat.",
            "Blessed be the level. Now buff everyone.",
            "No bubble-hearth was needed this time.",
            "The Light approves. The repair bill does not.",
            "Auras on, blessings up, onwards.",
            "Another level in the service of the Light. And of the party's mana.",
        ],
        "Hunter" => &[
            "The pet did most of the work. The hunter takes the credit.",
            "Arrows restocked? Arrows restocked.",
            "Feed the pet. Seriously, feed the pet.",
            "Need on everything with agility. Just kidding. Mostly.",
            "Aspect of the Cheetah, straight into a new level.",
            "Feign Death worked perfectly. Again.",
        ],
        "Rogue" => &[
            "Nobody saw it happen.",
            "Pockets were picked on the way up.",
            "Sap, sneak, ding.",
            "Vanished, reappeared a level higher.",
            "Poisons applied, coin purses emptied.",
            "Stabbed their way up another rung.",
        ],
        "Priest" => &[
            "Healed through it all, including the party's poor decisions.",
            "Power Word. Ding.",
            "The wand was doing a lot of the heavy lifting.",
            "Fortitude for everyone, a level for the priest.",
            "Shields up, mana down, level gained.",
            "Another level spent drinking between fights.",
        ],
        "Shaman" => &[
            "The totems are proud.",
            "The elements approve.",
            "Windfury would have been faster. It was.",
            "Totems dropped, totems forgotten, totems trained anew.",
            "Lightning Bolt, Lightning Bolt, ding.",
            "The spirits whisper congratulations.",
        ],
        "Mage" => &[
            "Conjured a whole level out of thin air.",
            "Free water for everyone. Form an orderly line.",
            "Frost Nova, step back, ding.",
            "Another level, another polymorph target.",
            "Blink, Fireball, profit.",
            "The sheep remain undefeated.",
        ],
        "Warlock" => &[
            "Soul shards in the bag, a new level in the pocket.",
            "The demon is unimpressed. The warlock is not.",
            "Life Tap, drink, repeat.",
            "Corruption ticks, levels tick.",
            "Another level, another bag full of soul shards.",
            "Fear sent them running. Experience did not.",
        ],
        "Druid" => &[
            "Bear, cat, or seal? Yes.",
            "Shapeshifted straight into a new level.",
            "Nature provides.",
            "Moonfire, Wrath, ding.",
            "Every form, one level up.",
            "Another level, and still no idea which form to stay in.",
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const ID: &str = "123456789012345678";
    const TOKEN: &str = "AbC-dEf_123";

    #[test]
    fn reads_webhook_urls() {
        let hook =
            Webhook::parse(&format!("https://discord.com/api/webhooks/{ID}/{TOKEN}")).unwrap();
        assert_eq!(hook.path(), format!("/api/webhooks/{ID}/{TOKEN}"));
        assert_eq!(hook.hint(), "…5678");
        assert!(!hook.to_string().contains(TOKEN));
        for url in [
            format!("  https://discordapp.com/api/webhooks/{ID}/{TOKEN}/ "),
            format!("https://canary.discord.com/api/v10/webhooks/{ID}/{TOKEN}"),
            format!("https://Discord.com/api/webhooks/{ID}/{TOKEN}?wait=true"),
        ] {
            assert_eq!(Webhook::parse(&url), Ok(hook.clone()), "{url}");
        }
        let thread = Webhook::parse(&format!(
            "https://discord.com/api/webhooks/{ID}/{TOKEN}?thread_id=42&wait=1"
        ))
        .unwrap();
        assert_eq!(
            thread.path(),
            format!("/api/webhooks/{ID}/{TOKEN}?thread_id=42")
        );
        assert_eq!(Webhook::from_path(&thread.path()), Ok(thread));
    }

    #[test]
    fn edits_go_to_the_message() {
        let hook = Webhook::parse(
            "https://discord.com/api/webhooks/123456789012345678/tok-en_1?thread_id=223456789012345678",
        )
        .unwrap();
        assert_eq!(
            hook.message_path("323456789012345678").as_deref(),
            Some(
                "/api/webhooks/123456789012345678/tok-en_1/messages/323456789012345678\
                 ?thread_id=223456789012345678"
            )
        );
        assert_eq!(hook.message_path("../x"), None);
        let body =
            json!({ "embeds": [{ "title": "t", "thumbnail": { "url": "https://a/b.jpg" } }] });
        assert_eq!(
            with_new_picture(&body),
            json!({
                "embeds": [{ "title": "t", "thumbnail": { "url": "attachment://render.png" } }],
                "attachments": [{ "id": 0, "filename": "render.png" }],
            })
        );
    }

    #[test]
    fn refuses_anything_else() {
        for url in [
            "",
            "discord.com/api/webhooks/1/x",
            "http://discord.com/api/webhooks/1/x",
            "https://evil.example/api/webhooks/1/x",
            "https://discord.com.evil.example/api/webhooks/1/x",
            "https://evil.example/https://discord.com/api/webhooks/1/x",
            "https://discord.com@evil.example/api/webhooks/1/x",
            "https://discord.com/api/webhooks/1",
            "https://discord.com/api/webhooks/1/x/extra",
            "https://discord.com/api/webhooks/abc/x",
            "https://discord.com/api/webhooks/1/x y",
            "https://discord.com/api/webhooks/1/../../users/@me",
            "https://discord.com/api/channels/1/messages",
            "https://discord.com/api/webhooks/1/x?thread_id=abc",
            "https://discord.com/api/webhooks/123456789012345678901/x",
        ] {
            assert_eq!(Webhook::parse(url), Err(WebhookError::NotAWebhook), "{url}");
        }
    }

    fn item(id: u64, name: &str, slot: &str, quality: &str) -> Item {
        Item {
            id: Some(id),
            slot: slot.into(),
            name: name.into(),
            quality: quality.into(),
            level: Some(20),
        }
    }

    fn profile(level: u64, gear: Vec<Item>, talents: &[(&str, u64)]) -> Profile {
        Profile {
            level: Some(level),
            class: Some("Rogue".into()),
            avatar_url: Some("https://render.example/1-avatar.jpg".into()),
            render_url: Some("https://render.example/1-main-raw.png".into()),
            gear,
            talents: talents.iter().map(|(t, p)| ((*t).to_owned(), *p)).collect(),
            ..Profile::default()
        }
    }

    #[test]
    fn levelling_up_is_news() {
        let worn: HashSet<u64> = [1].into();
        let before = profile(
            26,
            vec![item(1, "Old Hat", "Head", "uncommon")],
            &[("Combat", 17)],
        );
        let after = profile(
            27,
            vec![
                item(1, "Old Hat", "Head", "uncommon"),
                item(2, "Grey Rag", "Waist", "poor"),
                item(3, "Blue Boots", "Feet", "rare"),
            ],
            &[("Combat", 18)],
        );
        assert_eq!(
            news(&before, &after, &worn),
            Some(News::Levelled {
                level: 27,
                gear: vec![item(3, "Blue Boots", "Feet", "rare")],
                talents: vec![("Combat".into(), 1)],
                crafts: vec![],
            })
        );
        // Not knowing either level, or the same level below the cap, is nothing.
        assert_eq!(news(&Profile::default(), &after, &worn), None);
        assert_eq!(news(&after, &Profile::default(), &worn), None);
        assert_eq!(news(&after, &after, &[].into()), None);
        assert_eq!(news(&after, &before, &worn), None);
        // Without earlier equipment, nothing counts as new gear.
        let Some(News::Levelled { gear, .. }) = news(&before, &after, &HashSet::new()) else {
            panic!("no level-up");
        };
        assert_eq!(gear, []);
    }

    #[test]
    fn at_the_cap_only_new_good_gear_is_news() {
        let worn: HashSet<u64> = [1, 2].into();
        let before = profile(60, vec![item(1, "Tank Helm", "Head", "epic")], &[]);
        // Swapping into the healing set worn before is nothing.
        let swapped = profile(60, vec![item(2, "Healer Helm", "Head", "epic")], &[]);
        assert_eq!(news(&before, &swapped, &worn), None);
        // Nor is a green.
        let green = profile(60, vec![item(3, "Green Belt", "Waist", "uncommon")], &[]);
        assert_eq!(news(&before, &green, &worn), None);
        let epic = profile(60, vec![item(4, "Raid Gloves", "Hands", "epic")], &[]);
        assert_eq!(
            news(&before, &epic, &worn),
            Some(News::Geared {
                gear: vec![item(4, "Raid Gloves", "Hands", "epic")],
                crafts: vec![],
            })
        );
        // Without earlier equipment there's nothing to compare with.
        assert_eq!(news(&before, &epic, &HashSet::new()), None);
        // Reaching the cap is a level-up, not a gear post.
        let levelled = news(&profile(59, vec![], &[]), &epic, &worn);
        assert!(
            matches!(levelled, Some(News::Levelled { level: 60, .. })),
            "{levelled:?}"
        );
    }

    fn crafter(level: u64, professions: &[(&str, u64, u64)]) -> Profile {
        Profile {
            professions: professions
                .iter()
                .map(|(name, skill, max)| crate::armory::Profession {
                    name: (*name).into(),
                    skill: *skill,
                    max: *max,
                })
                .collect(),
            ..profile(level, vec![], &[])
        }
    }

    fn craft(profession: &str, step: CraftStep) -> Craft {
        Craft {
            profession: profession.into(),
            step,
        }
    }

    #[test]
    fn profession_ranks_are_news_at_any_level() {
        let before = crafter(30, &[("Tailoring", 150, 150), ("Fishing", 74, 75)]);
        let trained = crafter(30, &[("Tailoring", 150, 225), ("Fishing", 74, 75)]);
        let expert = vec![craft("Tailoring", CraftStep::Rank("Expert"))];
        assert_eq!(
            news(&before, &trained, &HashSet::new()),
            Some(News::Crafted {
                crafts: expert.clone()
            })
        );
        // With a level-up they go on the level card.
        let levelled = Profile {
            level: Some(31),
            ..crafter(30, &[("Tailoring", 150, 225), ("Fishing", 74, 75)])
        };
        let Some(News::Levelled { crafts, .. }) = news(&before, &levelled, &HashSet::new()) else {
            panic!("no level-up");
        };
        assert_eq!(crafts, expert);
        // Skill points alone aren't news, at the cap neither.
        let skilled = crafter(30, &[("Tailoring", 151, 150), ("Fishing", 75, 75)]);
        assert_eq!(news(&before, &skilled, &HashSet::new()), None);
        let capped = crafter(60, &[("Fishing", 1, 75)]);
        assert_eq!(news(&capped, &capped, &[1].into()), None);
        assert_eq!(
            news(&capped, &crafter(60, &[("Fishing", 1, 150)]), &[1].into()),
            Some(News::Crafted {
                crafts: vec![craft("Fishing", CraftStep::Rank("Journeyman"))]
            })
        );
    }

    #[test]
    fn profession_cards() {
        let after = profile(30, vec![], &[]);
        let card = |crafts: Vec<Craft>| {
            message(&News::Crafted { crafts }, &post(&after, None)).json()["embeds"][0].clone()
        };
        let one = card(vec![craft("Tailoring", CraftStep::Rank("Expert"))]);
        assert_eq!(
            one["title"],
            "Aldric Thornwood is now an Expert in Tailoring"
        );
        assert_eq!(one.get("fields"), None, "the title tells it");
        let one = card(vec![craft("Fishing", CraftStep::Rank("Journeyman"))]);
        assert_eq!(
            one["title"],
            "Aldric Thornwood is now a Journeyman in Fishing"
        );
        let mastered = card(vec![craft("Skinning", CraftStep::Mastered)]);
        assert_eq!(mastered["title"], "Aldric Thornwood mastered Skinning");
        assert!(MASTERED.contains(&mastered["footer"]["text"].as_str().unwrap()));
        let two = card(vec![
            craft("Tailoring", CraftStep::Rank("Artisan")),
            craft("First Aid", CraftStep::Mastered),
        ]);
        assert_eq!(two["title"], "Aldric Thornwood trained 2 professions");
        assert_eq!(two["fields"][0]["name"], "Professions");
        assert_eq!(
            two["fields"][0]["value"],
            "✂️ Artisan Tailoring\n🩹 Mastered First Aid"
        );
        // On a level card they're a field next to gear and talents.
        let news = News::Levelled {
            level: 31,
            gear: vec![],
            talents: vec![("Combat".into(), 1)],
            crafts: vec![craft("Cooking", CraftStep::Rank("Expert"))],
        };
        let card = message(&news, &post(&after, None)).json()["embeds"][0].clone();
        assert_eq!(card["fields"][1]["name"], "Professions");
        assert_eq!(card["fields"][1]["value"], "🍳 Expert Cooking");
    }

    fn post<'a>(profile: &'a Profile, link: Option<&'a str>) -> Post<'a> {
        Post {
            character: "Aldric Thornwood",
            squad_name: "Thursday *raiders*",
            link,
            page: link.map(|_| "https://zesquad.example/s/abc/c/7"),
            profile,
            render: None,
            version: 1_764_300_000,
        }
    }

    const RENDER: &[u8] = b"cropped png";

    #[test]
    fn text_messages() {
        let link = Some("https://zesquad.example/s/abc");
        let message = joined("Aldric Thornwood", "Thursday *raiders*", link);
        assert!(
            message.starts_with(
                "**Aldric Thornwood** joined [Thursday \\*raiders\\*](<https://zesquad.example/s/abc>).\n-# "
            ),
            "{message}"
        );
        assert!(hello("Raiders", None).contains("Raiders"));
        // A name can't close the link early or start a new one.
        assert_eq!(
            squad("a](<https://evil.example>) [b", link),
            "[a\\]\\(\\<https\\://evil.example\\>\\) \\[b](<https://zesquad.example/s/abc>)"
        );
        assert_eq!(
            Message::from("hi".to_owned()).json(),
            json!({ "content": "hi" })
        );
    }

    #[test]
    fn a_level_up_is_a_card() {
        let after = profile(27, vec![], &[]);
        let gear: Vec<Item> = (1..=5)
            .map(|id| item(id, &format!("Item_{id}"), "Hands", "rare"))
            .collect();
        let news = News::Levelled {
            level: 27,
            gear,
            talents: vec![("Combat".into(), 1)],
            crafts: vec![],
        };
        let body = message(&news, &post(&after, Some("https://zesquad.example/s/abc"))).json();
        assert_eq!(body.get("content"), None);
        let embed = &body["embeds"][0];
        // The squad name is plain text up there, so it isn't escaped.
        assert_eq!(embed["author"]["name"], "Thursday *raiders*");
        assert_eq!(embed["author"]["url"], "https://zesquad.example/s/abc");
        assert_eq!(embed["title"], "Aldric Thornwood reached level 27");
        assert_eq!(embed["url"], "https://zesquad.example/s/abc/c/7");
        assert_eq!(embed["color"], 0x00ff_f468);
        assert_eq!(
            embed["thumbnail"]["url"],
            "https://render.example/1-avatar.jpg?v=1764300000"
        );
        // Without a render, the avatar is in the corner and nothing is uploaded.
        assert_eq!(body.get("attachments"), None);
        assert_eq!(
            embed["fields"],
            json!([
                {
                    "name": "New gear",
                    "value": "🟦 [Item\\_1](<https://www.wowhead.com/forever/item=1>) · Hands\n\
                              🟦 [Item\\_2](<https://www.wowhead.com/forever/item=2>) · Hands\n\
                              🟦 [Item\\_3](<https://www.wowhead.com/forever/item=3>) · Hands\n\
                              and 2 more",
                    "inline": true,
                },
                { "name": "Talents", "value": "+1 Combat", "inline": true },
            ])
        );
        assert_eq!(
            embed["footer"]["text"],
            level_flavour("Aldric Thornwood", 27, Some("Rogue"))
        );

        // With the cropped render, it goes in the corner instead, uploaded with the message.
        let news = News::Levelled {
            level: 30,
            gear: vec![],
            talents: vec![],
            crafts: vec![],
        };
        let message = message(
            &news,
            &Post {
                render: Some(RENDER),
                ..post(&after, None)
            },
        );
        assert_eq!(message.picture.as_deref(), Some(RENDER));
        let body = message.json();
        let embed = &body["embeds"][0];
        assert_eq!(embed["thumbnail"]["url"], "attachment://render.png");
        assert_eq!(
            body["attachments"],
            json!([{ "id": 0, "filename": "render.png" }])
        );
        // No big picture, even at a milestone: the card stays small.
        assert_eq!(embed.get("image"), None);
        assert_eq!(embed.get("fields"), None);
        assert_eq!(embed["author"].get("url"), None);
    }

    #[test]
    fn new_gear_at_the_cap_is_a_card() {
        let after = profile(60, vec![], &[]);
        let news = News::Geared {
            gear: vec![item(4, "Raid Gloves", "Hands", "epic")],
            crafts: vec![],
        };
        let post = Post {
            render: Some(RENDER),
            ..post(&after, None)
        };
        let embed = &message(&news, &post).json()["embeds"][0];
        assert_eq!(embed["title"], "Aldric Thornwood has new gear");
        assert_eq!(embed["thumbnail"]["url"], "attachment://render.png");
        assert_eq!(
            embed["fields"][0]["value"],
            "🟪 [Raid Gloves](<https://www.wowhead.com/forever/item=4>) · Hands"
        );
        // Without an id, just the name.
        let unknown = Item {
            id: None,
            ..item(4, "Raid Gloves", "Hands", "epic")
        };
        assert_eq!(gear_line(&unknown), "🟪 Raid Gloves · Hands");
        assert!(GEARED.contains(&embed["footer"]["text"].as_str().unwrap()));
    }

    #[test]
    fn a_join_is_a_card() {
        let mut joined = profile(26, vec![], &[]);
        joined.race = Some("Night Elf".into());
        joined.guild = Some("Order of the <Lantern>".into());
        let with_render = Post {
            render: Some(RENDER),
            ..post(&joined, None)
        };
        let message = joined_card(&with_render);
        assert_eq!(message.picture.as_deref(), Some(RENDER));
        let embed = &message.json()["embeds"][0];
        assert_eq!(embed["title"], "Aldric Thornwood joined");
        assert_eq!(
            embed["description"],
            "Level 26 Night Elf Rogue\n\\<Order of the \\<Lantern\\>\\>"
        );
        assert_eq!(embed["color"], 0x00ff_f468);
        assert_eq!(embed["thumbnail"]["url"], "attachment://render.png");
        assert!(JOINED.contains(&embed["footer"]["text"].as_str().unwrap()));
        // Knowing nothing, it still says who joined.
        let embed = &joined_card(&post(&Profile::default(), None)).json()["embeds"][0];
        assert_eq!(embed["title"], "Aldric Thornwood joined");
        assert_eq!(embed.get("description"), None);
        assert_eq!(embed.get("thumbnail"), None);
    }

    #[test]
    fn only_https_pictures() {
        assert_eq!(versioned(Some("http://render.example/a.jpg"), 1), None);
        assert_eq!(versioned(Some("javascript:alert(1)"), 1), None);
        assert_eq!(versioned(None, 1), None);
        assert_eq!(
            versioned(Some("https://render.example/a.jpg?alt=/b.jpg"), 7).as_deref(),
            Some("https://render.example/a.jpg?alt=/b.jpg&v=7")
        );
        // An unknown class has no colour rather than a wrong one.
        let mut monk = profile(27, vec![], &[]);
        monk.class = Some("Monk".into());
        let news = News::Levelled {
            level: 27,
            gear: vec![],
            talents: vec![],
            crafts: vec![],
        };
        assert_eq!(
            message(&news, &post(&monk, None)).json()["embeds"][0].get("color"),
            None
        );
    }

    #[test]
    fn milestones_and_classes_get_their_own_lines() {
        let flavour = |level, class| level_flavour("Brena Ashvale", level, class);
        assert!(
            class_milestone("Hunter", 10)
                .unwrap()
                .contains(&flavour(10, Some("Hunter")))
        );
        // A class without a milestone at that level gets the general one.
        assert!(milestone(60).unwrap().contains(&flavour(60, Some("Rogue"))));
        // An unknown class, or none, still gets a line.
        for class in [None, Some("Monk")] {
            assert!(LEVELLED.contains(&flavour(27, class)));
        }
        // The same event always reads the same, but there's variety across characters.
        assert_eq!(flavour(27, Some("Mage")), flavour(27, Some("Mage")));
        let lines: HashSet<_> = (2..60).map(|level| flavour(level, Some("Mage"))).collect();
        assert!(lines.len() > 5, "{lines:?}");
        assert!(lines.iter().any(|line| class_lines("Mage").contains(line)));
    }

    #[test]
    fn flavour_is_plain_text() {
        let classes = [
            "Warrior", "Paladin", "Hunter", "Rogue", "Priest", "Shaman", "Mage", "Warlock", "Druid",
        ];
        let mut all: Vec<&str> = JOINED
            .iter()
            .chain(LEVELLED)
            .chain(GEARED)
            .copied()
            .collect();
        for level in 1..=60 {
            all.extend(milestone(level).unwrap_or_default());
            all.extend(
                classes
                    .iter()
                    .filter_map(|c| class_milestone(c, level))
                    .flatten(),
            );
        }
        all.extend(classes.iter().flat_map(|c| class_lines(c)));
        for class in classes {
            assert!(!class_lines(class).is_empty(), "{class}");
        }
        for line in all {
            assert!(!line.is_empty() && !line.contains('\n'), "{line:?}");
            assert!(
                !line.contains(['*', '_', '~', '`', '|', '>', '#', '[', ']', '<', '@', '\\']),
                "{line}"
            );
        }
    }

    #[test]
    fn escape_leaves_a_dash_alone_inside_a_line() {
        assert_eq!(escape("Ghamoo-ra's Bind"), "Ghamoo-ra's Bind");
        assert_eq!(escape("-# small"), "\\-\\# small");
        assert_eq!(escape("a\n  - b"), "a\n  \\- b");
    }

    proptest! {
        #[test]
        fn accepted_urls_keep_only_a_discord_path(url in ".{0,120}") {
            if let Ok(hook) = Webhook::parse(&url) {
                let path = hook.path();
                prop_assert!(path.starts_with("/api/webhooks/"));
                prop_assert!(!path.contains(".."));
                prop_assert_eq!(Webhook::from_path(&path), Ok(hook));
            }
        }

        #[test]
        fn real_looking_urls_read_back(id in "[0-9]{17,20}", token in "[A-Za-z0-9_-]{60,68}") {
            let hook = Webhook::parse(&format!("https://discord.com/api/webhooks/{id}/{token}")).unwrap();
            prop_assert_eq!(hook.path(), format!("/api/webhooks/{id}/{token}"));
        }

        #[test]
        fn escaped_text_leaves_no_line_starting_with_a_bare_dash(text in "[- a\n]{0,30}") {
            let escaped = escape(&text);
            for line in escaped.lines() {
                prop_assert!(!line.trim_start().starts_with('-'), "{escaped:?}");
            }
        }

        #[test]
        fn escaped_text_has_no_bare_markdown(text in ".{0,60}") {
            let escaped = escape(&text);
            let mut chars = escaped.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    prop_assert!(chars.next().is_some());
                } else {
                    prop_assert!(!"*_~`|>#[]()<:".contains(c), "{escaped}");
                }
            }
        }
    }
}
