# Battle.net API for WoW: Forever

What zesquad can learn about a character from Blizzard's API, where each fact comes from, and
how sure we are. Forever launched on 2026-11-04 and Blizzard hasn't documented its API: what's
here is the documented Classic API, community probing, and our own requests (see "Verified").
Update this file when something changes.

## Sources

| Source | What it is | Trust |
|--------|------------|-------|
| [Getting started][getting-started] | Clients, URIs, throttling | Official |
| [Using OAuth][oauth], [client credentials flow][oauth-cc], [authorization code flow][oauth-code] | Tokens and scopes | Official |
| [Regionality and APIs][regionality] | Hosts, regions, locales | Official |
| [WoW namespaces][namespaces] | `static` / `dynamic` / `profile` categories | Official (retail names only) |
| [WoW Classic Profile APIs][classic-profile] | Character and account endpoints for Classic | Official (lists `profile-classic-*` only) |
| [WoW Classic Game Data APIs][classic-data] | Realms, classes, races, items | Official |
| [Character renders][renders] | Avatar images and fallbacks | Official |
| [Forum: "World of Warcraft: Forever API Namespace?"][forum-forever] | Community probe of Forever namespaces, 2026-11-02 (pre-launch) | Unofficial, unconfirmed by Blizzard |
| [wowforevertierlist.com/armory][tierlist] | Third-party status page, as of 2026-10-18 | Unofficial |
| [Forum: "WoW: Forever API: what works so far"][forum-works] | Community notes on rulesets and auction houses, 2026-11-05/06 | Unofficial |
| [Goldbook issue #96][goldbook-houses] | Auction house ids probed in US; labels PvP/PvE houses, 2026-11-09 | Unofficial; the labels are the author's guess |
| [Phantom Armory update][phantom-armory] | Third-party tool's note on Forever Armory page URLs | Unofficial; checked against the site |

The developer portal renders its docs with JavaScript, so a plain fetch of the pages above returns
an empty shell. The content is served as JSON at
`https://community.developer.battle.net/api/pages/content/documentation/<page>.json` (for example
`.../world-of-warcraft-classic/profile-apis.json`): `.html` holds the prose, and `.resources` holds
the endpoint list with every path and parameter.

## Authentication

- **Client credentials** (the app's own token): `POST https://oauth.battle.net/token` with HTTP
  basic auth `client_id:client_secret` and form body `grant_type=client_credentials`. The response
  is `{"access_token", "token_type": "bearer", "expires_in": 86399, ...}`, so a token lasts about
  24 h; cache it and fetch a new one shortly before it expires. [oauth-cc]
- Send it as `Authorization: Bearer <token>`. [oauth-cc]
- **Authorization code** (a player's token): for logging in, and for `/profile/user/wow...`.
  Redirect to `https://oauth.battle.net/authorize` with `response_type=code`, `client_id`,
  `redirect_uri`, `state` and `scope` (space-separated). `redirect_uri` must be one registered
  with the client, or `https://localhost` for testing. Back at the redirect with `code` and
  `state`, swap the code at `POST https://oauth.battle.net/token` (basic auth as above,
  `grant_type=authorization_code`, `code`, the same `redirect_uri`); the token lasts 24 h
  (`expires_in: 86399`) and the answer lists the scopes granted. "The user may not grant access
  to any or all requested scopes", so the list may be shorter. [oauth], [oauth-code], [oauth-apis]
- **Scopes:** "Applications do not require any additional scopes to use Battle.net login.
  Without scopes, applications can only gain access to a user's account ID and BattleTag."
  `openid` is "access details about a currently logged in user using OpenID Connect", at
  `GET https://oauth.battle.net/userinfo`; `wow.profile` is "access to a user's World of
  Warcraft characters" (`/profile/user/wow`, protected characters, collections). Every endpoint
  a player's token opens is a GET: nothing can be changed on their behalf. [oauth], [oauth-code]
- **`/userinfo`** "returns a user's Account ID and BattleTag": `{"sub": "<id>", "id": <id>,
  "battletag": "Name#1234"}`. zesquad logs in with `scope=openid` and keeps those two only.
  [oauth-code]
- Checked against the docs on 2026-11-22. They render with JavaScript, so a plain fetch gets an
  empty page; a headless browser shows the text.
- The client needs a Battle.net account with an authenticator, and the API terms must be accepted.
  [getting-started]

## Hosts, regions, locales

- EU host: `https://eu.api.blizzard.com/`; locales `en_GB`, `de_DE`, `fr_FR`, `es_ES`, `it_IT`,
  `pt_PT`, `ru_RU`. Without `locale`, localised strings come back as an object with every
  locale; with `?locale=en_GB` they're plain strings. [regionality]
- Data is per region: an EU character only exists in EU. [regionality]

## Namespaces

Every WoW request needs a namespace, as the header `Battlenet-Namespace: <ns>` or `?namespace=<ns>`.
[namespaces]

| Game | Profile | Dynamic | Static | Source |
|------|---------|---------|--------|--------|
| Retail | `profile-eu` | `dynamic-eu` | `static-eu` | [namespaces] |
| Classic (progression) | `profile-classic-eu` | `dynamic-classic-eu` | `static-classic-eu` | [classic-profile], [classic-data] |
| Classic Era | `profile-classic1x-eu` | `dynamic-classic1x-eu` | `static-classic1x-eu` | Not in the official docs; [tierlist], community usage |
| **Forever** | `profile-forever-eu` | `dynamic-forever-eu` | `static-forever-eu` (resolves to e.g. `static-1.60.1_70399-forever-eu`) | [forum-forever]; verified below |

Forever specifics, from the forum probe (all unconfirmed):

- Before launch, plain `static-forever-eu` returned 403 and needed the build in it. Since launch it
  works and resolves to the versioned one (see "Verified").
- Works in US, EU, TW; KR returns 403.
- Character data updates on logout and doesn't exist for a character that has never logged in.
  (That's documented for all profile namespaces too.) [namespaces]

## Characters on Forever: no realm, a surname

Forever characters have `name` and `surname` and **no realm** in the account profile. Their links
look like:

```json
"character": { "href": "https://eu.api.blizzard.com/profile/wow/character/{name}-{surname}?namespace=profile-forever-eu" },
"protected_character": { "href": "https://eu.api.blizzard.com/profile/user/wow/protected-character/{realmId}-{characterId}?namespace=profile-forever-eu" },
"name": "...", "surname": "..."
```

So the hidden realm survives as the `realmId` in the protected-character link. [forum-forever]

The public lookup takes the place of `{realmSlug}/{characterName}` with one segment, the
lower-case `{name}-{surname}`: `/profile/wow/character/{name}-{surname}[/...]`. Verified with
real characters (see "Verified").

Blizzard's own Armory pages use the same key:
`https://worldofwarcraft.blizzard.com/{locale}/forever/{region}/armory/character/{name}-{surname}`,
for example `.../en-gb/forever/eu/armory/character/aldric-thornwood`. A character the Armory
knows gets a 200 page titled with its name; an unknown one gets an "Error 500" page, not a 404.
The pattern was reported by a third-party tool [phantom-armory]; checked on 2026-11-26 with a
real EU character and a made-up one.

## Endpoints

All paths on `https://eu.api.blizzard.com`, `namespace=profile-forever-eu`, app token unless
marked. The paths come from the [Classic profile API][classic-profile] (and retail, for the ones
Classic doesn't list); the status column is what we saw on Forever on 2026-11-17.

| Endpoint | Path | Forever status |
|----------|------|----------------|
| Account profile summary | `/profile/user/wow` (player token) | Works [forum-forever]; 403 with an app token |
| Account collections | `/profile/user/wow/collections` (player token) | Works [forum-forever] |
| Character profile summary | `/profile/wow/character/{name}-{surname}` | **200** |
| Status | `.../status` | **200**: `{"id", "is_valid": true}` |
| Appearance | `.../appearance` | **200**: customizations, displayed items |
| Equipment | `.../equipment` | **200** |
| Hunter pets | `.../hunter-pets` | **200** for hunters: `hunter_pets[] {name, level, creature {name}, slot, is_active, is_summoned}`; 404 for other classes |
| Media (renders) | `.../character-media` | **200** |
| PvP summary | `.../pvp-summary` | **200**: `honorable_kills`, `pvp_rank` |
| Specializations (talents) | `.../specializations` | **200** |
| Statistics | `.../statistics` | **200**: health, power, primary stats, armor, crit, dodge, weapon damage... |
| Achievements | `.../achievements`, `.../achievements/statistics` | **200**: Forever has its own achievements (ids 62000+) |
| Professions | `.../professions` | **200** (retail endpoint, not in the Classic docs) |
| Reputations | `.../reputations` | **200** (retail endpoint) |
| Quests | `.../quests` | **200**: `in_progress` list (retail endpoint) |
| Titles, encounters, collections, mythic keystone | `.../titles`, `.../encounters`, ... | 200 but empty or index-only so far |
| Guild | `/data/wow/guild/{guild-slug}` | **200**, realmless like characters: `id`, `name`, `name_search`, `faction`, `member_count`, `achievement_points`, `created_timestamp`, `ruleset` |
| Guild roster | `/data/wow/guild/{guild-slug}/roster` | **200**: `_links`, `guild`, `members[] {rank, character {key, name, surname, id, slug, level, playable_class, playable_race, faction}}`. The whole roster in one response, no paging (see Verified) |
| Guild achievements, activity | `/data/wow/guild/{guild-slug}/achievements`, `.../activity` | 200, empty so far |

Static and dynamic data (classes, races, items, realms) are in the [Classic Game Data APIs][classic-data];
on Forever there are no realms.

### Character profile summary

`GET /profile/wow/character/{name}-{surname}?namespace=profile-forever-eu&locale=en_GB`, shape
with made-up values and the `_links` / `href` fields left out:

```json
{
  "id": 1234567,
  "name": "Aldric",
  "surname": "Thornwood",
  "name_search": "Aldric Thornwood",
  "gender": { "type": "FEMALE", "name": "Female" },
  "faction": { "type": "ALLIANCE", "name": "Alliance" },
  "race": { "name": "Night Elf", "id": 4 },
  "character_class": { "name": "Rogue", "id": 4 },
  "level": 26,
  "experience": 4991,
  "achievement_points": 0,
  "last_login_timestamp": 1794955893000,
  "average_item_level": 12,
  "equipped_item_level": 12,
  "guild": { "name": "Some Guild", "id": 98765, "slug": "some-guild",
             "faction": { "type": "ALLIANCE", "name": "Alliance" } },
  "ruleset": { "name": "Normal", "id": 2 },
  "is_remix": false
}
```

- No `realm`; `guild` is missing when the character has none. `last_login_timestamp` is in ms.
- **Item levels can be missing.** On 2026-11-25, 8 of 18 summaries zesquad fetched had no
  `average_item_level` or `equipped_item_level` key, and their `equipment` items had no
  `level`. They were exactly the characters last logged in at or after 2026-11-25 05:12 UTC;
  every one last logged in at or before 2026-11-24 22:35 UTC still had both. The cut falls
  around the weekly Wednesday maintenance, so profiles saved since then seem to leave item
  levels out, at levels 14 to 60 alike. Still so on 2026-12-01: of 39 summaries (two guilds'
  members and a squad's), the 2 last logged in before the cut had both keys, the 37 since
  (levels 10 to 60, some an hour old) had neither. Not yet known whether Blizzard will bring
  them back.
- The summary links to `achievements`, `titles`, `pvp_summary`, `encounters`, `media`,
  `specializations`, `statistics`, `mythic_keystone_profile`, `equipment`, `appearance`,
  `collections`, `reputations`, `quests`, `achievements_statistics`, `professions`.
- `ruleset` (dynamic namespace) is new with Forever; "Normal" is the only value seen so far;
  the cards show its `name`. The ruleset index lists the others (see Auction houses).

### Other responses zesquad reads

- **character-media**: `assets: [{key, value}]` with keys `avatar`, `avatar-sd`, `main-raw`,
  `main-sd-raw`; URLs like `https://render.worldofwarcraft.com/forever-eu/character/31/<id>-avatar.jpg`.
  Every endpoint's `character` object repeats `name`, `id`, `surname` and `slug`.
- **equipment**: `equipped_items[]` with `slot {type, name}`, `name`, `quality {type, name}`
  (`POOR`, `COMMON`, `UNCOMMON`, `RARE`, `EPIC`, ...), `level {value}`, `item {id}`, and tooltip
  details (armor, stats, durability, requirements, sell price). The tooltip comes ready worded:
  zesquad shows Blizzard's `display_string`s rather than composing its own. Seen in our stored
  responses (2026-12-21); every key below is optional:
  - `binding {type, name}` (`ON_ACQUIRE` "Binds when picked up", `ON_EQUIP`),
    `unique_equipped` (a plain string, "Unique-Equipped"), `inventory_type {type, name}` (where
    it's worn: "Two-Hand", "Finger"), `item_class {name}`, `item_subclass {name}` ("Mace",
    "Mail") and `is_subclass_hidden: true` where the game doesn't print the subclass (rings,
    necks, trinkets, cloaks, shirts).
  - `armor {value, display {display_string, color}}` ("126 Armor"); a shield's
    `shield_block` the same ("1,940 Block").
  - `weapon {damage {display_string, min_value, max_value, damage_class}, attack_speed
    {display_string, value}, dps {display_string, value}}` ("82 - 124 Damage", "Speed 3.30",
    "(31.2 damage per second)").
  - `stats[] {type {type, name}, value, display {display_string, color}, is_equip_bonus?}`.
    Base stats come white (`color` 255/255/255) with a signed string ("+5 Agility",
    "-3 Strength"); equip bonuses come green (0/255/0, "+12 Attack Power") and are flagged
    `is_equip_bonus`, though a few green ones weren't flagged.
  - `enchantments[] {display_string, enchantment_id, enchantment_slot {id, type}}`, e.g.
    "Enchanted: Stamina +2 and Armor +16" (`PERMANENT`). `source_item` wasn't in ours.
  - `spells[] {spell {id, name}, description}`, the description already led by "Use:" or
    "Equip:".
  - `set {display_string, item_set {id, name}, items[] {item {id, name}, is_equipped?},
    effects[] {display_string, required_count}}`; the display string counts the pieces worn
    ("Lanternkeeper's Garb (2/3)"). No `is_active` on effects in ours, so a bonus counts as active
    when at least `required_count` pieces are `is_equipped`. The document also has a top-level
    `equipped_item_sets[]` when a set piece is worn.
  - `requirements {level {value, display_string}}` ("Requires Level 18"), `description` (the
    flavour text), `durability`, `sell_price`, `transmog`, `context`, `quantity`, `media`.
  - No `level` (item level) on any item in our live responses, unlike the fixture.
- **specializations**: `specialization_groups[] {is_active, specializations[] {specialization_name,
  spent_points, talents[] {talent {id, name}, talent_rank, spell_tooltip}}}`, the Classic talent
  trees. `talents` lists only the talents taken, with the ranks taken; nothing says where a
  talent sits in the tree (tier, column) or how many ranks it has, and the order isn't the
  tree's. `spell_tooltip` is `{spell {id, name}, description, cast_time, power_cost}` plus
  `range` and `cooldown` when the spell has them: `cast_time` is `Passive` or `Instant` on the
  talents seen, `power_cost` is `null` for passives and like `7 Rage` or `58 Mana` otherwise,
  `range` like `Melee Range` or `20 yd range`, `cooldown` like `3 min cooldown`. Checked on 30
  stored talents of live responses, 2026-12-21.
- **professions**: `primaries[]` / `secondaries[]` with `profession {name}` and
  `tiers[] {skill_points, max_skill_points, known_recipes[]}`, one tier per profession on
  Forever. `max_skill_points` is the trained rank's cap, as in Classic: 75 Apprentice, 150
  Journeyman, 225 Expert, 300 Artisan. Live responses had exactly these four values, for
  primaries and secondaries (checked 2026-11-29).

Renders aren't redrawn at logout. A character logged in at 22:55 UTC, levelled and changed
weapon, and logged out around 23:05; the Armory data showed it at 23:05, but `main-raw` still
had `Last-Modified` 18:29 (the session before) at 23:09, with or without a query string, and
Blizzard's Armory page showed the same old render (2026-11-29). The render host is S3
(`Server: AmazonS3`), with `Last-Modified` and `ETag` and no `Cache-Control`, and answers
`If-Modified-Since`.

Item ids are the game's, and Wowhead has a WoW Forever database that uses them:
`https://www.wowhead.com/forever/item=<id>`. Classic items keep their Classic ids there (3310,
Barbaric Cloth Vest, is the same on `/classic/` and `/forever/`); items new in Forever, with ids
like 253885, are only under `/forever/` and 404 on `/classic/` and retail (checked 2026-11-29).

Character renders: `character-media` lists `avatar`, `inset`, `main` image URLs, generated on
logout. The URL is built from the character id, so it stays the same when the render changes.
The render host ignores query parameters it doesn't know: `/shadow/avatar/1-0.jpg?v=1764300000`
served the same image as without (checked 2026-11-28), so zesquad adds `?v=` to bust Discord's
image cache. On Forever, `main-raw` is a 1600×1200 RGBA PNG (about 200 KB) with the
character about 300×550 in the middle, and `inset` and `main` (`.jpg`) answer 403 (checked
2026-11-28 for one character). A missing avatar can fall back to a generic one with
`?alt=/shadow/avatar/{race-id}-{gender-id}.jpg` (gender 0 male, 1 female). [renders]

## Auction houses

Forever has no realms (see Verified), so auctions hang off **rulesets** instead, in
`dynamic-forever-{region}`. Auctions went live around 2026-11-06. [forum-works]

| Path | Answer |
|------|--------|
| `/data/wow/ruleset/index` | 1 PvP, 2 Normal, 3 Roleplay, 15 Roleplay PvP |
| `/data/wow/ruleset/{id}` | `id`, `name`, `status {type: "UP"}`, a link to `.../auctions/` |
| `/data/wow/ruleset/{id}/auctions/index` | 15 houses: `id` and `name` (Alliance / Horde / Blackwater Auction House) |
| `/data/wow/ruleset/{id}/auctions/{house}` | Item auctions: `id`, `item {id, context?, modifiers?}`, `bid?`, `buyout?`, `quantity`, `time_left` |
| `/data/wow/ruleset/{id}/auctions/{house}/commodities` | Stackables: `id`, `item {id}`, `quantity`, `unit_price`, `time_left` |

- **The ruleset in the path doesn't filter anything.** Every ruleset lists the same 15 house ids,
  and house 110 under rulesets 1 and 2 returned the same 148,941 auctions. [forum-works], verified
- **House ids are the same in EU and US**: Alliance 110, 111, 112, 119, 123; Horde 113, 114,
  115, 120, 124; Blackwater (neutral) 116, 117, 118, 121, 125. [goldbook-houses], verified
- **Which house serves which servers isn't in the API.** By size there are two big houses per
  faction, a PvP and a PvE one (Goldbook labels 110/113 PvP and 111/114 PvE), then smaller ones,
  probably the roleplay rulesets. Item counts on 2026-11-20 (ruleset 1):

  | Houses | EU | US |
  |--------|----|----|
  | 110, 111 (Alliance) | 148,941; 153,067 | 91,641; 96,731 |
  | 113, 114 (Horde) | 152,064; 143,936 | 99,147; 105,875 |
  | 119, 123 / 120, 124 | 12-23k each | 17-25k each |
  | 116, 117 (Blackwater) | 14,845; 16,314 | 9,244; 10,104 |
  | 121, 125 (Blackwater) | 382; 378 | 431; 609 |
  | 112, 115, 118 | 0 | 0 |
- **Items and commodities are separate**: no auction id or item id is in both dumps of a house.
  Item auctions all had `quantity` 1; 5 of 148,941 had no `buyout` (bid only).
- **Random suffixes are in `item.bonus_lists`**, not `modifiers`. In EU house 110's item dump of
  2026-12-08 (178,068 auctions), 52,875 had `bonus_lists`, always one id, 89 different ids in
  all: the 16 listings of one random-enchant green (7476) had 16 different ones. Which id is
  which suffix ("of the Monkey") isn't in the API. 41,210 had `modifiers`, all of `type`
  28 (unknown), and 54,809 a `context`. zesquad counts every variant as the plain item; the
  archived dumps (see `docs/architecture.md`) keep the ids. Per item and suffix, a snapshot
  would be about 24,400 rows instead of 5,900.
- **Auction ids and `time_left`** are what zesquad estimates sales from (`zesquad_core::sales`):
  an auction gone by the next dump, with more time left than passed, was bought or cancelled.
  `time_left` is `SHORT`, `MEDIUM`, `LONG` or `VERY_LONG`, the bands the game shows: under 30
  minutes, 30 minutes to 2 hours, 2 to 12 hours, over 12 hours (retail's `AUCTION_TIME_LEFT*`
  strings). The bands aren't verified on Forever yet.
- **Ids stay and rise.** An auction keeps its id while it's up, and a partly bought commodity
  auction keeps its id with a smaller `quantity` (as on retail). New auctions get higher ids
  than older ones. Seen comparing consecutive dumps of EU house 111, 2026-11-30.
- **Commodities at one price sell newest first** (last in, first out), so matching the lowest
  price puts a listing first in line and undercutting by a copper gains nothing; Forever does
  this against undercutting wars (players' reports). Checked on consecutive dumps of EU house
  111, 14:22 and 15:22 UTC on 2026-11-30: at the 378 prices where a stack was partly bought
  (where that hour's buying stopped) and other auctions were up at the same price, the 4,170
  of those left untouched were all older than the partly bought one, none newer.
- **Size**: one big house is about 150k item auctions (28 MB of formatted JSON) plus 125k
  commodity auctions (19 MB); about 2.6 MB gzipped. Both dumps arrive in a few seconds with
  `Accept-Encoding: gzip`.
- **How often it changes**: about hourly, all followed houses in both regions together, at no
  fixed minute: new dumps showed up between about :20 and :35 past the hour (our server's logs,
  November 2026). Both dumps of a house carry the same `Last-Modified`.
- **Conditional requests work**: responses have `Last-Modified` and
  `Cache-Control: public, max-age=86400`, no `ETag`. Sending that `Last-Modified` back as
  `If-Modified-Since` gets `304` with an empty body; an older date gets the full `200`. Tried by
  hand on EU and US house 110, items and commodities, 2026-11-20;
  `reads_real_auction_houses_in_eu_and_us` in `tests/network.rs` checks it.
- The forum says the index needs its trailing slash (`.../auctions/`). Our client drops trailing
  slashes, and `.../auctions/index` works.
- `/data/wow/auctions/commodities` (retail's region-wide commodities) answers 404.
- The forum reports that 43% of the item ids on an EU Alliance house 404 on the item endpoint.
  Not verified.

## Items

Item details are in the static namespaces: `GET /data/wow/item/{id}`. Forever has its own,
`static-forever-{region}` (build `static-1.60.1_70399-forever-eu` on 2026-11-25), but it lacks
many Classic items, so zesquad falls back to Classic Era's `static-classic1x-{region}`.
Tried with our client on the EU host, 2026-11-25:

- An item answers `id`, `name`, `quality {type, name}`, `item_class {id, name}`,
  `item_subclass {id, name}`, `inventory_type {type, name}`, `level`, `required_level`,
  `sell_price` and `purchase_price` (copper), `is_stackable`, `is_equippable`, a `media` link
  and a `preview_item` tooltip. `crates/zesquad-core/fixtures/item.json` is Light Leather (2318).
- **Trade goods' subclasses** (`item_class` 7, "Trade Goods") are what the material pages list:
  5 Cloth (Linen Cloth 2589, Felcloth 14256), 6 Leather (Light Leather 2318, Rugged Hide 8171,
  Refined Deeprock Salt 15409), 7 Metal & Stone (Copper Ore 2770, Thorium Bar 12359), 9 Herb
  (Peacebloom 2447, Black Lotus 13468), 10 Elemental (Essence of Fire 7078) and 12 Enchanting
  (Strange Dust 10940, Illusion Dust 16204). Arcane Crystal (12363) is 11, Other. Forever's item
  data, EU host, 2026-12-08.
- `purchase_price` is there whether or not a vendor sells the item: Light Leather, which none
  does, has 60 (with `purchase_quantity` 1). So it's only a vendor's price for items known to be
  sold by one, such as vials.
- **About 7,600 items** were on sale in EU and US houses 110 and 113 together: 6,174 in the item
  dumps and 1,426 commodities. 1,234 of them have ids over 100,000, items new with Forever.
- **About 41% aren't in Forever's item data**: 62 of 150 random ids answered 404 (the forum
  says 43%). [forum-works] Most are Classic world-drop gear, such as random-enchant greens.
  22 of 25 of those were in `static-classic1x-eu` and `static-classic-eu`; the other 3 (ids
  over 280,000) were in no namespace, retail's `static-eu` included.
- **The top-level `sell_price` can be wrong in Forever's item data; `preview_item.sell_price.value`
  (the tooltip's) is what the game shows.** Of 4,606 Forever items stored on 2026-11-25, 105
  had a top-level 0 with a tooltip price (Red Dragonscale Leggings, 252603: 0 against 42,088)
  and 15 had both set but different (Hammer of the Northern Wind, 810: 45,267 against 47,649).
  425 had no tooltip price: 248 of those had a top-level 0 (quest items and the like, which
  can't be sold) and 176 had 1 (ammunition). In Classic Era's item data the two always agreed.
  `crates/zesquad-core/fixtures/item-epic.json` is item 252603.
- `/data/wow/media/item/{id}` gives the icon: `assets [{key: "icon", value, file_data_id}]`,
  with URLs like `https://render.worldofwarcraft.com/forever-eu/icons/56/{file_data_id}.jpg`.
  Forever's media has icons for items its item data lacks (9950 and 264077 answered, though
  9950's item 404s). Classic Era's media names icons by file name instead
  (`.../classic1x-eu/icons/56/inv_misc_leatherscrap_03.jpg`).
- The render host serves icons at 18, 36 and 56 pixels (0.9-1.7 KB JPEGs; `large` is 403),
  with `Access-Control-Allow-Origin: *`; an unknown file id is 403. 134400 is the game's red
  question mark (`INV_Misc_QuestionMark`). Tried 2026-11-25.
- `/data/wow/search/item` answers 404 in `static-forever-eu` and `static-classic-eu`, so items
  are looked up one by one.
- A Forever namespace of another region answers 403 on the EU host (`static-forever-us`).

## Recipes

Forever's static namespace has retail's profession and recipe endpoints, though Classic's docs
list none. Tried with our client on the EU host, `static-forever-eu`
(`static-1.60.1_70399-forever-eu`), 2026-12-08:

| Path | Answer |
|------|--------|
| `/data/wow/profession/index` | **200**: `professions[] {id, name}` (Tailoring 197, Leatherworking 165, Alchemy 171, Mining 186, Enchanting 333, ...) |
| `/data/wow/profession/{id}` | **200**: `skill_tiers[] {id, name}`, one each (Alchemy's is 2937) |
| `/data/wow/profession/{id}/skill-tier/{tier}` | **200**: `categories[] {name, recipes[] {id, name}}`: Alchemy has Elixirs (62), Recovery Potions (17), Potions (51), Draughts (11), Weapon Oils (2), Reagents (10), Miscellaneous (3), Lesser (11) and Greater (2) Transmutations, Flasks (9), Season of Discovery (15) and Camping (3), read again 2026-12-11 |
| `/data/wow/recipe/{id}` | **200**: `name`, `description`, `crafted_item {id, name}`, `crafted_quantity {value}` (a float, `2.0` for Smelt Bronze), `reagents[] {reagent {id, name}, quantity}` |

- **No skill or cooldown**: a recipe says nothing of the skill it needs or how often it can be
  made.
- **Season of Discovery's recipes are included**: categories named `SEASON OF DISCOVERY` (15 recipes in
  Alchemy, 54 in Tailoring, 80 in Leatherworking) whose recipes may not be in Forever.
- **Characters' known recipes link here**: the professions endpoint's `known_recipes[]` carry
  `/data/wow/recipe/{id}` links in the same namespace.
- **First Aid makes Forever's healing potions**: its skill tier (2942) has Bandages,
  Curatives, Camping and Healing Potions (Minor to Major, recipes 54191 to 54196), read
  2026-12-11. Alchemy's Recovery Potions have six Discolored Healing Potions too, which
  carry a debuff.
- **Item uses aren't recipes.** Turning essences into each other is the items' own use, in
  their `preview_item.spells[].description`.

## Waylaid crates

Forever's Waylaid crates are items 248682 to 248699 (gathered goods) and 248702 to 248713
(crafted goods); 248700 and 248701 answer 404. Read with our client in `static-forever-eu`
(`static-1.60.1_70399-forever-eu`), 2026-12-08:

- **The bundles are in the item data**: each crate's `preview_item.spells[]` has a "Stock
  Crate" spell whose `description` lists them, by name and count: "Use: Fill the crate with any
  bundle from the following list:\r\n- 20 Wool Cloth\r\n- 40 Silk Cloth\r\n- 20 Medium
  Leather". Names only; we matched them to item ids and checked each id's name in the same
  namespace (all 96 match).
- **The Favor isn't**: nothing in a crate's data says what it pays, and the filled crates, which
  bind, aren't among the ids around them. Item search answers 404 (see Items), so we couldn't
  look for them by name. `level` in `requirements` is the crate's level: 10, 20 or 35.

## Limits and errors

- 36,000 requests per hour per client, 100 per second. Going over the per-second limit gives 429
  for the rest of that second; going over the hourly quota slows responses. [getting-started]
  Whether a 429 carries `Retry-After` isn't documented or seen yet; zesquad honours it if so.
- 404 means unknown character **or** a character that hasn't logged out since its data was
  published; the API doesn't tell them apart.

### Keeping player data

Blizzard's [data protection notice and FAQ](https://us.forums.blizzard.com/en/blizzard/t/data-protection-notice-and-faq/609)
(2019-2020, so from before Forever; read 2026-12-28) asks that:

- player data is refreshed at least every 30 days, as "it could belong to a user who has asked for
  their data to be made private or erased"; "anything past 30 days is non-compliant";
- data is deleted, not hidden or anonymised, when the API answers 404. It may be stored again if it
  comes back;
- guilds and leaderboards are public data and exempt.

A 404 also has harmless causes (see above), so zesquad keeps a character's data through one and
deletes it 30 days after the last good answer. That grace period is our reading; the FAQ doesn't
spell it out. Nor does it say whether older versions may be kept while a character is still
refreshed; zesquad keeps them.

## Verified with our client

Requests made with zesquad's own client credentials (app token, EU host) on 2026-11-17, two
weeks after launch; the auction rows on 2026-11-20, on the EU and US hosts. `just api <path>`
repeats any of them.

| Request | Result |
|---------|--------|
| `POST https://oauth.battle.net/token` (client credentials) | 200, token |
| `/data/wow/region/index?namespace=dynamic-forever-eu` | 200: one region, id 93 |
| `/data/wow/region/93?namespace=dynamic-forever-eu` | 200: `"name": "CAMWOW Europe", "tag": "EU", "patch_string": "1.60.1"` |
| `/data/wow/realm/index`, `/data/wow/connected-realm/index` (`dynamic-forever-eu`) | 404: no realms published |
| `/data/wow/search/realm?namespace=dynamic-forever-eu` | 200, zero results |
| `/data/wow/playable-class/index?namespace=static-forever-eu` | 200. **Plain `static-forever-eu` works now** (the forum saw 403 before launch); links point at `static-1.60.1_70399-forever-eu` |
| ... classes | 1 Warrior, 2 Paladin, 3 Hunter, 4 Rogue, 5 Priest, 7 Shaman, 8 Mage, 9 Warlock, 11 Druid |
| `/data/wow/playable-race/index?namespace=static-forever-eu` | 1 Human, 2 Orc, 3 Dwarf, 4 Night Elf, 5 Undead, 6 Tauren, 7 Gnome, 8 Troll, plus two new ones: 95 High Order Skyborne, 96 Windshaper Skyborne |
| `/profile/wow/character/madeup-nobodyhere?namespace=profile-forever-eu` | 404 **with a JSON body** `{"code":404,"type":"BLZWEBAPI00000404","detail":"Not Found"}` and a `battlenet-namespace` header |
| `/this/path/does/not/exist?namespace=profile-forever-eu` | 404, **empty body** |
| `/profile/wow/character/amnennar/madeupnobody?namespace=profile-classic1x-eu` | same JSON 404 as the Forever lookup |
| `/profile/wow/character/x-y?namespace=profile-forever-us` on the EU host | 403: namespace region must match the host |
| `/profile/user/wow?namespace=profile-forever-eu` | 403: needs a player token, as documented |

| `/data/wow/auctions`, `/auctions/index`, `/region/93/auctions` (`dynamic-forever-eu`, 2026-11-20) | 404, empty body: not routed |
| `/data/wow/auctions/commodities`, `/connected-realm/93/auctions[/index]` (same) | 404, JSON body |
| `/data/wow/ruleset/index`, `/ruleset/{1,2,3,15}/auctions/index` (EU and US, 2026-11-20) | **200**, see Auction houses |
| `/data/wow/ruleset/{1,2}/auctions/{house}[/commodities]` for every house id, EU and US | **200**, see Auction houses |
| `/data/wow/guild/{slug}`, `/roster` for a real guild | **200**, see Endpoints |
| `/data/wow/guild/{slug}`, `/roster` for a big US guild (`profile-forever-us`, 2026-11-23) | **200**: `member_count` 823 and 823 `members`, no paging keys; about 650 KB indented. Ranks 0-6, 0 is the guild master |
| `/profile/wow/character/{name}-{surname}[/...]` for real level 10-30 characters | **200** for the summary and every sub-endpoint listed above, except `hunter-pets` (404; neither is a hunter) |

An unrouted path gives an empty 404, which is what the forum saw for `/{name}-{surname}` before
launch. Now the path is routed: real characters return data, and unknown ones get the JSON
"not found" 404 that Classic Era gives too.

## What zesquad does with this

- Squad members are entered as `Name-Surname`, in their squad's region (EU, US or TW).
- A background job fetches the summary, character-media, equipment, specializations,
  professions and, for hunters, hunter-pets in `profile-forever-{region}` with the app token (5-6
  requests per character, well within the limits), keeps each raw response, and shows level,
  race, class, faction, guild, last login, avatar, talents, professions, gear and pets (not
  item levels, see the summary above). A 404 on the summary shows "not on
  the Armory": a typo, or a character that hasn't logged out since it was created. One found
  before keeps its last data for 30 days.
- With `ZESQUAD_AUCTIONS`, a second background job follows auction houses 110, 111, 113 and 114
  in EU and US (both factions, PvP and PvE). It reads both dumps of a house about hourly and
  keeps prices per item (lowest, median by units, quantity, auctions) for a week, and condensed
  per day for good. Not yet: the roleplay and Blackwater houses, item names.
- A guild's page (`/g/{region}/{slug}`, linked from character cards) fetches the guild and its
  roster: 2 requests per guild, not one per member. It shows the roster's own name, level,
  class, race and rank, refreshed while people keep opening the page. Possible later: import a
  guild's roster into a squad.
- Not built: "sign in with Battle.net" to import a player's characters through
  `/profile/user/wow`. Not needed now that the public lookup works.

[getting-started]: https://community.developer.battle.net/documentation/guides/getting-started
[oauth]: https://community.developer.battle.net/documentation/guides/using-oauth
[oauth-cc]: https://community.developer.battle.net/documentation/guides/using-oauth/client-credentials-flow
[oauth-code]: https://community.developer.battle.net/documentation/guides/using-oauth/authorization-code-flow
[oauth-apis]: https://community.developer.battle.net/documentation/battle-net/oauth-apis
[regionality]: https://community.developer.battle.net/documentation/guides/regionality-and-apis
[namespaces]: https://community.developer.battle.net/documentation/world-of-warcraft/guides/namespaces
[classic-profile]: https://community.developer.battle.net/documentation/world-of-warcraft-classic/profile-apis
[classic-data]: https://community.developer.battle.net/documentation/world-of-warcraft-classic/game-data-apis
[renders]: https://community.developer.battle.net/documentation/world-of-warcraft/guides/character-renders
[forum-forever]: https://us.forums.blizzard.com/en/blizzard/t/world-of-warcraft-forever-api-namespace/59774
[tierlist]: https://wowforevertierlist.com/armory
[forum-works]: https://us.forums.blizzard.com/en/blizzard/t/wow-forever-api-what-works-so-far-plus-a-ts-client/60334
[goldbook-houses]: https://github.com/jkc-be/goldbook/issues/96
[phantom-armory]: https://accountshark.net/blog/phantom-armory-wow-forever-update
