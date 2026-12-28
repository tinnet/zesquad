# Design

## Crates

- `zesquad-core`: no I/O. Character names (`Name-Surname`, normalised; the lower-case key is
  what the database and the API use), tags (case-insensitive, first spelling kept), squad
  names, regions, when a character is due for a refresh, reading Battle.net JSON into a `Profile`, and
  the tags and tag colours that come from it; the auction houses followed and turning their
  dumps into prices per item and per day.
  Parsing is lenient because Forever's responses are undocumented.
- `zesquad`: the binary. `cli` (clap, every option also an env var), `db` (sqlx + SQLite, all
  queries), `armory` (Battle.net client), `sync` (background refresh), `auctions` (background
  auction prices), `web` (axum handlers,
  askama templates), `assets` (CSS and htmx embedded with rust-embed).

## Data

```mermaid
erDiagram
    squads ||--o{ characters : has
    squads ||--o{ tag_colours : picks
    characters ||--o{ character_tags : has
    characters }o--|| armory : "region + char_key"
    armory ||--o{ armory_documents : stores
    armory ||--o{ armory_snapshots : "keeps every version"
    armory ||--o{ armory_renders : "keeps every look"
    squads ||--o{ squad_members : has
    users ||--o{ squad_members : "is in"
    users ||--o{ sessions : has
    guilds ||--o{ guild_documents : stores
```

- A squad has a region (`eu`, `us`, `tw`), picked when it's made and fixed after; its characters
  are looked up there, with that region's host, namespace and locale. Squads from before
  regions took their characters' region, or `ZESQUAD_BNET_REGION` when empty.
- A character belongs to one squad; the same character in two squads is two rows.
- `armory` holds one row per `(region, char_key)`, shared by every squad with that character, so
  each character is fetched once. Rows for characters no squad has any more aren't refreshed,
  and go after 30 days (see Expiry). When a squad adds one of those again, its row starts over
  (`db::follow`): the last data may be weeks old, so it isn't shown, and the first fetch isn't
  compared with it.
- `tag_colours` holds the colours picked for a squad's tags, by tag key, separate from the
  tags themselves: a colour stays when a tag goes away and comes back.
- `guilds` holds one row per `(region, slug)` someone opened a page for, apart from squads, and
  `guild_documents` its guild and roster JSON, like `armory` and `armory_documents` (see Guilds).
- `auction_houses`, `auction_snapshots`, `auction_snapshot_times` and `auction_daily` hold
  auction prices by region and house, apart from squads (see Auction prices);
  `auction_listings`, `auction_sales`, `auction_daily_sales` and `auction_days` the sales
  estimated from them (see Sales).
- `armory_documents` keeps each endpoint's raw JSON from the last good fetch; the pages parse it
  the first time a character is shown after a fetch and keep the result in memory. Showing a new
  field needs no refetch, and a failed fetch or a 404 keeps the old data.
- `armory_snapshots` keeps every version of those documents, and `armory_renders` every look
  (see Armory snapshots).

## Stopping

Docker kills a container ten seconds after asking it to stop, so a stop takes at most eight.
The background tasks are aborted. Open requests and news on its way to Discord
(`discord::Outgoing`) get four seconds to finish: once a character's new level is stored, the
next fetch finds nothing new, so what's left from there to the post isn't cut off. A post that
takes longer than that, or a crash, still loses its news. Then the database is closed, for
which there are two seconds: SQLite keeps recent changes in a `-wal` file beside the database,
and closing it moves them into the database file (`db::close`), so that a stopped server's
file holds everything on its own. When it can't be closed in time, or the process is killed,
the changes stay in the `-wal` file and the next start reads them from there. Sending the last
traces and work left on other threads get a second each.

## Noticing trouble

`/healthz` reads a row from the database file, dropping what SQLite has cached first (a plain
query is answered from memory even when the file is unreadable). It says nothing about the
background tasks. One that panics is logged as an error and started again a minute later
(`keep_running`), while the site stays up; if it panics every time, so does the error.

## Armory sync

One task loops: fetch every due character, then sleep until woken (a character added or a
refresh asked for) or a minute passes. Due means never fetched or asked for (`pending`),
or older than the interval (found / not found), or a tenth of it after a failure.

Per character it fetches the summary first; a 404 there marks the character not found. That
doesn't mean it's gone (see `docs/battlenet-api.md`), so one the Armory answered for before keeps
its last data: the pages show it, saying it's from before and how old it is
(`armory.answered_at`; `fetched_at` is the last try, whatever came of it), and the next good
fetch is compared with it, so a level gained in between is still news. Then media, equipment,
specializations, professions and, for hunters, hunter pets. A 404 on one of those is skipped; any
other error marks the whole fetch failed. The app token is cached until five minutes before it
expires (halfway, for one that lives shorter), and a 401 gets one retry with a new token; a
second 401 fails the fetch.

### Armory snapshots

Every good fetch also writes each document to `armory_snapshots` when its JSON differs from that
endpoint's last snapshot, so a character's gear, talents and levels over time are there to look
at later. The first good fetch after a character is new, or starts over, writes every document,
changed or not: a squad's history of it starts there. Unchanged refreshes add nothing, but the
summary changes on every login (`last_login_timestamp`), so it's most of the rows. Snapshots
have no foreign key to `armory` and stay when a character leaves every squad. The migration
seeded them with the documents stored at the time. Nothing reads them yet except the Discord gear posts, which ask for every
item id a character was seen wearing (`db::worn_items`).

Renders are kept the same way, in `armory_renders`: the full-body render cropped to the
character (see the Discord section), a PNG of about 100 KB, with the level at the time.
Blizzard serves a character's render at one URL, so one not kept is gone for good. It redraws
it some time after logout, not at it: the Armory data can show new gear while the render (on
Blizzard's own Armory page too) is still the old look. The sync fetches the render when the gear
changed or none is kept yet. If it was drawn (`Last-Modified`) before the login of the session
that changed things, it's the old look: it isn't kept (unless there's nothing else to show), and
the character waits in `render_waits`. Every refresh then asks again with `If-Modified-Since`,
which costs a 304 while nothing changed, until a new render is drawn or two days pass (new gear
starts them over; a character without any render then waits another two). A new
look is kept when it differs from the last one. Discord cards show the newest kept render; one
posted while the character waits is remembered in `stale_cards` and edited to show the new look
when it comes (the webhook may edit its own messages, `PATCH .../messages/{id}`). A card holds
its webhook's path, token included, so each round of the sync first drops those whose webhook no
squad uses any more, and those whose two days are over (`db::forget_stale_cards`).

**TODO:** a character the Armory keeps answering for keeps every snapshot. Once the tables get
big, thin them out (keep, say, the last one per level and per week) or move them and the renders
to object storage like the auction archive.

### Expiry

Blizzard wants player data refreshed or deleted within 30 days (see Keeping player data in
`docs/battlenet-api.md`). So after each round of refreshes the sync deletes everything the Armory
said about a character it last gave details for more than 30 days ago (`db::expire_armory`):
documents, snapshots, renders, and Discord cards waiting for a render. That's a character the
Armory answers 404 for, one no squad has any more, or all of them after a month's outage. In a
squad, the character stays with its name and tags, and its next good fetch is its first again.
When the last answer was is `armory.answered_at`, or the newest snapshot where that's empty.
Guilds don't expire: Blizzard counts them as public data. Backups aren't touched, so they keep
expired data for as long as they're kept.

## Guilds

`/g/<region>/<slug>` shows a guild: its name, member count, faction and age, then its roster
as a table (name, level, class, race, rank), 100 members a page with links to jump between
pages (the first, the last and those either side of the current one,
`zesquad_core::paging::numbers`). On a phone the race and class fold into a line under the
name, so the table fits without scrolling sideways. Character cards link their guild there (`guild.slug` in the
summary), when Armory lookups are on.

A guild costs two requests, the guild and its roster, which already has every member's name,
level, class and race (as ids, named in `zesquad_core::guild`). Members aren't looked up one by
one: that would be 5-6 requests each, 4,000 or more for a big guild. Battle.net sends the
whole roster at once, even 800 members (about 650 KB).

The first time anyone opens a guild it's added to `guilds` as pending and the Armory sync is
woken; the page polls itself (htmx, `hx-select`) until it's there. Opening guilds nobody opened
before counts towards a limit of its own (10 an hour per client), so links can't make the server
fetch any number of guilds. After that the sync refreshes a guild like a character (same interval
and `refresh::is_due`), but only while someone opened its page in the last 7 days (`viewed_at`,
written at most hourly). A 404 on the guild shows "not on the Armory" with a 404 status, and
links to the same slug in the other regions; a guild the Armory answered for before keeps its
last roster, with a line saying so. Until the Armory has named the guild, the page is titled with
a guess from the slug (`Slug::name_guess`: `order-of-the-lantern` is "Order of the Lantern"),
marked as from the link.

The roster is parsed once per fetch, off the async threads, and kept in memory
(`db::GuildCache`, the same kind of cache as the characters'). Searching, the filters (class,
level band: 60 or levelling, and rank number), sorting (rank, name, level) and paging are
`zesquad_core::guild::page`, done per request on the parsed roster: every word typed has to
appear in `name surname`. Ranks are numbers only, 0 the guild master: the roster doesn't name
them (see `docs/battlenet-api.md`). They're plain links and a GET form,
so they work without script; with htmx the search updates the table as you type, the links
(`hx-boost`) swap in just the roster, both put the query in the address bar, and the roster
dims while it's fetched. The search form's hidden fields for the other filters sit inside the
roster (tied to the form with `form=`), so they're swapped in with it.

## Auction prices

With `ZESQUAD_AUCTIONS` (and credentials), a second task follows the big PvP and PvE houses of
both factions in EU and US (`zesquad_core::auctions::HOUSES`; the rest is a TODO there). It runs
apart from the Armory sync so a 50 MB dump never delays a character. Every minute it goes
through the houses:

- A house not asked for in 15 minutes is fetched: its item and commodity dumps (gzipped), read
  into one snapshot off the async threads. Per item: lowest unit price, median by units (so one
  cheap stack of 20 outweighs one dear single), units on sale, and auctions. Bid-only auctions
  are left out; item variants count as the plain item.
- Battle.net updates the dumps about hourly, so most checks find the same auctions. Each dump
  is asked for with `If-Modified-Since` set to the `Last-Modified` of the one stored last
  (`auction_houses.items_modified` / `commodities_modified`); when both answer 304 nothing is
  downloaded or stored. When only one changed, the other is fetched again to make a whole
  snapshot. A dump that suddenly lists nothing, in a house that had auctions of its kind (items or
  commodities), counts as a failed fetch: nothing of it is stored, so it can't look like the
  whole house selling out. As a backstop, a snapshot whose fingerprint (from the auction ids) matches the last
  one isn't stored again.
- Finished UTC days are condensed into `auction_daily`: lowest price, the median, lowest and
  highest of the snapshots' medians, average units and auctions, number of snapshots. (The
  lowest median, `low_price`, is kept since 2026-11-29, and `auctions` since 2026-12-04: days
  condensed before that whose snapshots were gone have none.) `condensed_through` remembers how far.
- Snapshots older than fourteen whole days are deleted, but never before their day is
  condensed. Two weeks give an item's hours of the day a dozen samples an hour.

- Each stored snapshot is compared with the one before to estimate what sold (see Sales).

Sizes, measured on 2026-11-20: a big house has about 6,600-7,000 different items, so a round of
snapshots is about 54,000 rows, 2.2 MB in SQLite. Hourly for a week that's about 9 million
rows, under 400 MB; snapshots and sales together came to about 45 MB a day across the eight
houses on 2026-11-30, so about 630 MB for the two weeks kept. `auction_daily` grows by the
same 2.2 MB a day, about 800 MB a year.
Fetching and reading a house's two dumps takes about a second.

`auction_snapshot_times` has a row per stored snapshot. Pages count snapshots there, and find a
few items' prices and sales by looking each one up in each snapshot by key (about 170 snapshots a
week), instead of scanning millions of rows. It also keeps the house's units sold since the
snapshot before (`sold`), so an item's hours of the day don't sum every item's sales.

`/auctions`, linked in the header, has a search box (a plain GET form, `?q=`, that htmx swaps
in as you type, like the guild roster's). A search shows up to 20 items whose name contains what
was typed, from `items` (names starting with it first, then shorter ones), each with its median
price in each house now, a line of it over the last seven days (an SVG path drawn on the server,
`zesquad_core::sparkline`, so no script), its lowest and highest, and the average on hover. Under
each name is what a vendor pays (the tooltip's price; see Items in `docs/battlenet-api.md`).
Money is shown with coins like the game, empty coins left out and gold grouped in thousands
with commas (`131,596g`, from `auctions::thousands`); the coins differ in shape and
lightness as well as colour (gold a full coin, silver a ring, copper a smaller dark one), and
their letters are there for screen readers and copying. A search made from a filtered overview
puts the filtered houses first in each table, underlined, and the overview's region first; one
made from an item's page leads with the house it was on. `/` jumps to the search box and Escape
empties it (`static/search-key.js`); without script it's a plain form. A search reads thousands
of prices, so only two do at once and the rest wait their turn (`web::SEARCHES`), which leaves
database connections for the other pages.

Each list and chart on the auction pages has a hint that says in a sentence how to read it;
how it's worked out (thresholds, estimates, caveats) is folded under it in a native
`<details>` ("How it's worked out"), linking the doc here that explains it in full on GitHub
(`web::docs`). Move or rename a heading those links point at and update them.

Without a search the page shows a market overview of one region (`?region=`, the default region
first), ranked in `zesquad_core::market`, eight items a list, each linking to its page (below). The
ranking keeps 25 a list (`ranking::ROWS`); a list with more than eight links to the rest
(`?more=<list>`, reloading at the list, or swapped in alone by htmx). Under the heading, a line
says how long ago the latest snapshot of the houses shown was taken and which UTC days rising and
falling compare. While htmx fetches a filter, search or list, what it will replace dims. Three
rows of filters above it, Region, Faction (`?faction=alliance|horde`) and Ruleset
(`?ruleset=pvp|pve`), narrow it to some of the region's houses (`zesquad_core::auctions::Scope`).
They're plain links that keep the other filters, swapped in by htmx like a search; a filter left
at Both or All is left out of the link, and an unknown value counts as all. A house whose latest
snapshot is more than two days behind the region's (its fetches failing, say) is left out: what it
had then isn't what's on sale now (`ranking::MAX_BEHIND`). The line under the heading names it.

- **Rising** and **Falling**: the last finished day's typical price (the median of its hourly
  medians, from `auction_daily`) against the day before, per house, an item's biggest move once.
  Both days need 20 units on sale, 12 snapshots, 5 auctions on average (`auction_daily.auctions`)
  and 10 units sold (`auction_daily_sales`); single snapshots were too noisy to rank, and
  without the auctions and sales one seller's stack of 20 listed at a thousand times the going
  price led Rising. They sit side by side under the one hint they share. A change reads as a
  percentage (`market::change`; a fall stops at −99%) until it's ten times the price or more,
  `×10` and up: `+14500%` was noise, and `÷5.4` read as sums.
- **Faction gaps**: an item's median now on the Alliance and Horde houses of the same pool, each
  with at least five auctions and ten sold a day (over the 24 hours of Most sold), so an asking
  price nobody pays isn't a gap. Only the ruleset filter narrows it: a gap is between factions.
  Its last column says which side is cheaper, and by how much, as a fall reads (`market::cheaper`).

  Moves and gaps are ranked by the money they involve, the price difference times the units on
  sale (the fewer of the two), not by how many times dearer. Forever's markets are thin and
  jumpy (a stack of herbs at 2c bought out became 4s overnight), and ranked by ratio the lists
  were all penny items; by money they show Arcanite Bars and Mooncloth.
- **Under the vendor price**: listings now cheaper than what a vendor pays
  (`items.sell_price`), by profit per unit.
- **Biggest markets**: units on sale times the median, summed over the region's houses, for
  items with five auctions across them (one listing at 11,000g isn't a market).
- **Most sold**: what sold for the most in the 24 hours up to the region's latest snapshot
  (see Sales; not up to now, so the stored ranking stays current), each house scaled to a day
  by the time it compared, summed over the region's houses. Units are worth the item's median
  on sale now in that house (or where most is on sale, if it sold out there) or what the gone
  auctions asked on average, whichever is less. Each can be a whim, and only upwards: a gone
  auction may have been cancelled, and gear's can't be told apart, so one cancelled joke
  listing at ten million gold made an axe selling at 400g the top item; and one seller's dear
  stack can make the median while the cheap ones sell. Items on sale nowhere aren't ranked. The units are all the houses' together, so an item's page
  (one house, over a week) shows fewer.

  The thresholds are `market::MIN_UNITS`, `MIN_AUCTIONS` and `MIN_SOLD`.
- **Cooldown crafts**: the crafts made once every day or few (the cooldown recipes in
  `crafting::RECIPES`: Mooncloth, Arcanite, Forever's Legionite and Refined Deeprock Salt, as in
  [wow.gg's cooldown guide](https://wow.gg/guides/wow-forever-profession-cooldowns-goldmaking);
  the Legionite ids from [gamemaps](https://www.gamemaps.net/game/wow_forever/spells/1317279-transmute-legionite)),
  priced from each house's listings as on the cooldowns page (`docs/crafting.md`), less the 5%
  auction cut. All of them, losses too. A margin stores its product and house; the overview
  shows one house's, the one the visitor picked last on an auction page (its cookie), else the
  first of the houses filtered by, as a character crafts and sells in its own house. The list
  links to the cooldowns page for that house.

Ranking a region reads its latest snapshots and two days of `auction_daily`, about 90k rows and
half a second on the server, so it's stored in `auction_rankings` (`crate::ranking`) with what it
was ranked from: each house's latest snapshot and last condensed day, and the last vendor prices
stored (when, and how many). It ranks all nine scopes from one read of the data (a few milliseconds
more) and stores them together. The auction task ranks a region again once a round's houses or its
item lookups changed any of those, and the page reads the stored ranking, a few kilobytes. The page
checks the same few values first and ranks on the spot when they differ, so it's never stale, only
slow when the task hasn't got to it (or isn't running). Change how it ranks or what it stores and
bump `ranking::VERSION`, so older rankings are ranked again instead of read. At the bottom, folded
away by default as it's internals, is how collecting is going for each house and how far item
details have got; its summary says when a house is failing.

The same task fills in `items`, the details of every item seen (a row is added for each new item
when a snapshot is stored). Each round it asks Battle.net about 120 of them, Forever's item data
first and Classic Era's when Forever's doesn't have it (see Items in `docs/battlenet-api.md`), and
keeps the name, quality and class for searching beside the whole document. An item neither has is
asked about again after a week, a failed ask after an hour; a round stops at its first failure.
Icons are looked up apart from the details, also 120 a round, from Forever's item media only
(it has icons for items Forever's item data lacks); only the icon's file id is kept. Pages link
Blizzard's render host for the image, at 36 pixels shown at 18, and the game's question mark for
items without one. The roughly 7,600 items seen take about an hour. `/auctions` says how far it has got.

When Battle.net answers 429, the client sends nothing more, for any page or task, until the
`Retry-After` has passed (10 seconds when it doesn't say, at most an hour;
`zesquad_core::retry`): the quota is per client. A round of item lookups that hits it just stops,
without marking the item as failed. So does a round of characters or guilds: the one it was at
and those after it are left as they were, still due, and later rounds (at least one a minute) try
again until Battle.net answers.

A failed fetch is logged and stored in `auction_houses.error`, and tried again on the next
check; the house's snapshots stay.

### Cooldowns, processing, potions, Waylaid crates and materials

More pages hang off `/auctions` (`web/auction_pages.rs`), linked from a row above the
overview and from each other. Each shows one house: a character trades in one house and can't
move its materials to another, so the pages answer for that house rather than compare houses.
Visitors switch house with the Region and House links (`?region=&faction=&ruleset=`); the
`zesquad_house` cookie (`eu-113`) remembers the one picked in a link, and a visitor who has
never picked one sees the region's first house and a line asking them to pick theirs. The links between
the pages, and from the overview when it's narrowed to one house, keep it.

Cooldowns, processing and potions price from the house's listings in its last dumps, materials from its
latest snapshot, either only from the last week (older counts as no prices, and the page says
the house hasn't been collected lately), and work out
what they show on the spot: no ranking is stored. Each has the overview's search box.

- `/auctions/cooldowns`: each cooldown craft, priced as in `docs/crafting.md` from the house's
  listings: the reagents and the result, its typical price's line and range over the last week,
  the profit using your own reagents and buying them, each with what it comes to a day over the
  cooldown, best a day first.
- `/auctions/processing`: each processing recipe (smelting, bolts, leather and hides,
  essences, enchanting and alchemy reagents): what it sells for, what its materials cost, what
  processing gains over selling the materials as they are, and the profit buying them. Best
  first in each group; what loses both ways is folded under the group, and recipes not priced
  in the house are left out.
- `/auctions/potions`: each flask, potion, elixir and draught (`zesquad_core::crafting::Brew`),
  in Battle.net's categories of Alchemy and First Aid's healing potions, priced and laid out as on the cooldowns page without the days:
  most profitable to buy for first, then what can be made but isn't on sale, cheapest first.
  Recipes with neither reagents nor result on sale are left out and counted under their
  section.
- `/auctions/waylaid`: each Waylaid crate (`zesquad_core::waylaid::CRATES`), its empty
  crate's cheapest listing, its cheapest bundle bought from the cheapest listings up, and what
  a Merchant's Favor costs filling one you found or buying the crate too, cheapest first
  (`docs/waylaid.md`).
- `/auctions/materials/{cloth,leather,metal,herbs,elemental,enchanting}` (also `ore` and
  `herb`): the item data's trade goods of that subclass (`items.class_id` 7, `subclass_id`
  from `zesquad_core::items::Material`) on sale now in the house, in sections by where they
  come from (`docs/materials.md`), each by item level or price (`?sort=price`), in the same
  table as a search. The item data decides which items a page lists, so a new Forever
  material shows up once its details are looked up (only the sections use written lists);
  until every item seen has been looked up, the page says some may be missing.

On a phone the cooldowns and processing tables drop the columns the profits are worked out
from, so the profits fit beside the names. A price cell draws its line and its range only once
there are two prices to draw.

### An item's page

`/auctions/items/{id}` (`?region=`, `?house=`, `?res=hour|day|week`) shows one item in one house
like a trading chart. Search results and the overview link their names to it, in their region.
Without a house it picks the region's house with the most units on sale now; an item never seen
at a house is a 404. Region, house and resolution are plain links swapped in by htmx, like the
overview's filters. It reads answer first: the figures, then Listing it, then the charts it's
read from, then crafting and the other houses. The auction pages get a wider column (80rem,
`<body class="wide">`) than the squad pages; on a wide screen each chart and the ladder have
their notes beside them.

- Figures: the typical price (the median on sale now, "half on sale cost less"; the chart and
  the search call it the same), the lowest listing, units and auctions on sale, the median
  against 24 hours and 7 days before, and sold a day over the last week (like a search's). The
  changes read prices from a week before the last snapshot (`TILE_REACH`), before the hourly
  chart's first candle, so they're the same on every chart. A change starts from the newest
  price at least that long before, up to six hours older for snapshots missed
  (`CHANGE_SLACK`); with none, as when the item wasn't on sale then, it says so. In a thin
  market (`market::thin`: under 5 auctions now or 10 sold a day) the two changes are muted and
  marked "thin market", left out of the link preview, and the time of day isn't drawn.
- Candles (`zesquad_core::candles`) of the median: hourly over the last 7 days, daily over 90,
  weekly (from Monday) over two years. Each opens at the close before, closes at its last
  reading, and its wicks reach the highest and lowest median, the open included. Readings are
  the snapshots as far back as they're kept, then condensed days before that
  (`db::item_history`, looking the item up by key per day and per snapshot), whose wicks are
  their lowest and highest median. A day without its lowest median gets no wicks at all, as one
  only up would read as never lower; its `min_price` is the lowest listing, not the lowest
  median, so it doesn't stand in.
- Under the candles, two panes, each on its own scale from zero: units on sale at each
  candle's last reading (a condensed day's average), as a line, and estimated units sold per
  candle (see Sales) as bars; a candle with nothing compared reads 0. The sale that sold an
  item out comes with the first snapshot without it, so it counts in that day's and week's
  candle; the hourly chart, with no price in that hour, has no candle to show it on.
- The chart is SVG drawn on the server like the sparklines, the candles evenly spaced (gaps in
  collecting are left out, like a trading chart), the price levels round numbers just outside
  the range, a dashed line at the last close. Each candle's figures are its `<title>`, so
  hovering shows them without script; for keyboards, touch and screen readers the last 24
  candles' figures are also a table folded under the chart ("Show the figures"), as are the
  time of day's hours and the heatmap's cells. Candle times are UTC. Each chart is drawn
  twice, the second with a narrower plot (fewer times along it, no `<title>`s) that the
  stylesheet shows instead on a phone, where the wide one's labels would scale down past
  reading; the panes' tops are kept short (`market::short`: `1.2k on sale`, `house 294k/h`).
- Time of day (`zesquad_core::time_of_day`, `db::item_hours`): the two weeks' snapshots by
  hour of the day on the visitor's clock (picked with `?tz=`, else the browser's from
  `static/time-zone.js`, else realm time). Each snapshot is measured against
  the median of the 24 hours around it. A band chart shows each hour's spread across the days,
  with units sold an hour (the item's and the whole house's) under it, and a heatmap has a row
  a day. The reasoning is in [`time-of-day.md`](time-of-day.md).
- Listing it (`zesquad_core::pricing`, see [`selling.md`](selling.md)): three prices to list
  at, fast, typical and patient, from the house's latest auctions (the packed listings kept to
  estimate sales, unpacked for the page) and the item's sales over the two weeks kept, with
  the cheapest of what's on sale as a ladder. A pace left out (two landing on one step) says
  why (`pricing::fewer`). Gear gets no prices, only why, its cheapest buyouts now and the middle
  half of what most hours' gone auctions asked.
- Crafting it (`zesquad_core::crafting`, see [`crafting.md`](crafting.md)): for the recipes
  priced, the reagents as bought from the house's cheapest listings up (or at a vendor's price,
  from the item data's `purchase_price`), what the product sells for at its cheapest listing,
  and the profit after the house's cut, buying the reagents or using your own.
- Under it, the item now in every followed house, each linking to its chart.

A search from the item page (`?q=`) shows the results in place of the item, under the same
box, headed by what was searched for (the page's h1) with a link back to the item as it was;
the crumbs (swapped too, with `hx-select-oob`) read Auction house › item › Search. Emptying
the box brings the item back.

A search that finds nothing says so, offers the first shorter search that finds something
(`items::shorter`: each word, longest first, then a long word's first four letters), and links
back to the overview. The overview's filters ride along with a search from it as hidden fields
inside `#prices` (`form="auction-search"`), so that link keeps them.

### Sales

Battle.net doesn't say what sold, but each auction keeps its id while it's up
(`zesquad_core::sales`). Every snapshot's auctions are kept as listings (id, item, units, unit
price, `time_left`), varint-packed (about 10 bytes each, under 3 MB for a big house) and
zstd-compressed, in `auction_listings`, one row per house, replaced with each stored snapshot.
The next snapshot is compared with them:

- Gone, with more time left than passed between the dumps: sold. `time_left` is a band (see
  Auction houses in `docs/battlenet-api.md`), so an hour apart that means `LONG` and
  `VERY_LONG`; anything shorter may have expired and doesn't count.
- Still up with fewer units (part of a commodity stack bought): the difference sold.
- A commodity auction gone while one ahead of it in the buying order stayed up untouched:
  cancelled, not sold. Commodities are bought by quantity, cheapest first, and at one price
  newest first (see Auction houses in `docs/battlenet-api.md`), so nothing after an untouched
  auction in that order can have been bought. People undercut, cancel and relist all day;
  before this rule (until 2026-11-30, migrations 0024 and 0025) that churn counted as sales,
  several times the real figure for busy items. Days condensed before it keep their old
  figures; the raw dumps can rebuild them.
- Cancelling the cheapest auction still looks like a sale, as does any gear auction gone with
  time left (gear is picked one by one, so no such rule holds), so items people relist often
  read high; auctions listed and bought within the hour are never seen, so quick sellers read
  low. Pages call it an estimate.
- With each item's sales goes the dearest unit sold (`auction_sales.high`): for a commodity,
  how far up its listings buying reached in that hour. Listings mark which dump they came from
  (commodities or items) in the packed format's version 2; version 1 is still read, as items.

The time between dumps is their `Last-Modified`, not our fetch times. Dumps are only compared
when both are new (neither is the last one, fetched again just to complete the snapshot) and at
most two hours apart; past that, `LONG` auctions could have expired too. Sales go in `auction_sales` by item,
with the snapshot, and the time compared in `auction_snapshot_times.compared`, so sales read as
a rate per day over however much was compared. Finished days are condensed into
`auction_daily_sales` and `auction_days` and the rows pruned with the snapshots.

A search shows about how many sold a day over the last week under each price, once a house has
six hours compared (`zesquad_core::market::MIN_COMPARED`); the overview has Most sold.

### Raw dumps

With `ZESQUAD_ARCHIVE_DIR`, every new dump is also kept as it was sent, for uses nobody has
thought of yet (the snapshots drop single auctions, bids and item variants). A dump only fetched
again to complete a snapshot isn't kept twice, unless its `Last-Modified` says Battle.net
published it in between: then it's new too. Each is written, before it's
read (so a dump we can't read is kept too), as zstd-compressed JSON at
`{region}/{house}/{YYYY-MM-DD}/{Last-Modified as 20261120T202348Z}-{items|commodities}.json.zst`
(`zesquad_core::archive`); the fetch time stands in when Battle.net sends no `Last-Modified`.

With a bucket (`ZESQUAD_ARCHIVE_S3_*`: R2, Hetzner or anything else S3-compatible), the folder
is only a queue: after each round of houses the files there are uploaded, oldest first, and
removed. A failed upload stops the round and the rest wait for the next one, so an outage
loses nothing. `s3.rs` presigns each PUT with rusty-s3 (Signature Version 4, sans-IO) and
sends it with reqwest, rather than pulling in an SDK; the signed URLs live five minutes and are
kept out of errors, since each is a credential for its upload. Without a bucket, the folder is
the archive.

Sizes: a house's two dumps are about 2.6 MB gzipped (see `docs/battlenet-api.md`); level 9 zstd
is about 13% smaller than gzip. With eight houses changing hourly that's roughly 400 MB a day,
12 GB a month. Kept for good for now; to be looked at again in December 2026.

## Tags

A character's tags are the ones people typed (`character_tags`) plus automatic ones from its
Armory data: class, main spec, race, faction and every profession (`zesquad_core::tags`). The
automatic ones are worked out when the page renders, never stored, so they follow the character
and can't be removed; a character the Armory hasn't answered for has none. The main spec is the
talent tree with the most points in the active group, if no other tree ties it. A typed tag
the Armory also gives is shown once, as automatic, and comes back as a typed one if the
character loses the automatic tag. Since tags aren't all in the database, the roster filters
by tag after loading the squad.

A typed tag's key the squad already has keeps the spelling it was first given there: adding
`TANK` where there's a `tank` adds `tank` (`db::insert_tag`). Other squads keep their own. Tags
added to a character that are too long are reported in its row, open, with what was typed kept to
shorten; the others are added (`split_tags`). A character the Armory hasn't answered for, or no
longer finds, can have its name fixed in its row (`/s/{squad}/characters/{id}/name`): same row,
tags and page, counted as added then. With only its capitals changed it's still the same
character and keeps its data.

On the roster, a character's row shows only its typed tags; the automatic ones are the words
of its line (race, class, faction), which link to the roster filtered by them. The filter shows
the typed tags first and folds the automatic ones away below them, grouped by what they say
(class, spec, race, faction, profession: `tags::TagGroup`), open while filtering by one.

A character has at most 30 typed tags (`text::MAX_TAGS`). A form that would give it more adds
none of them and is explained where it was filled in, with what was typed kept. Reading the form
stops at the limit, and `db::insert_tags` counts inside the transaction. A character with more
from before the limit keeps them and gets new ones once it's below.

Squad names and tags are tidied before they're stored (`text::tidy`): runs of spaces become
one, and invisible characters (zero-width spaces, text direction overrides) go, so there's
always something to see and `raid` with one of those in it is still `raid`. What emoji and some
scripts need, joiners and variation selectors, stays. Ones stored before that are as they were.

The roster can be sorted (`?sort=` level, name or last played; `zesquad_core::roster`) after
filtering: numbers highest first, characters without one last, ties by name. Characters the
Armory hasn't answered for (pending, not found, failed before ever answering) go after the
rest, in that order among themselves: mostly alts it hasn't published yet. Adding one says so
by the form, through htmx.

Each row says how many levels the character gained in the last week (`web::CHANGES_DAYS`),
counted from the last summary snapshot before then, or the first after the squad added it if
that's later (`db::levels_since`); snapshots from before `characters.history_from` don't count
(see the character's page). Gear and profession ranks are on the character's page:
working them out reads every equipment snapshot, too much for a roster polled every 3
seconds. Level is the
default. Item levels aren't sorted by or shown at all: the Armory stopped giving them, and
the ones from older profiles would be stale (see `battlenet-api.md`). A line above it counts
the members shown, how many share the highest level, and the factions. Every roster form posts the filter and sort it came
from, so the page comes back the same.

A tag's colour is the one picked for it in the squad, else its default: class tags default to
the classic client's class colours (`RAID_CLASS_COLORS`), others to none. Chip text is black or
white, whichever contrasts more with the colour (WCAG relative luminance). Colours are picked
on the squad's settings page, grouped like the filter (typed tags, then the automatic ones by
group), for whoever may edit the squad; the roster links there. A colour posted comes back to
them, `#tag-colours`; htmx follows that and swaps just that part in.

## Web

Every action is a plain HTML form POST that redirects back (so it works without JavaScript).
With script, clicking twice sends a plain form once (`static/send-once.js`).
With htmx, the same forms post with `HX-Request` and get the re-rendered roster section back,
which replaces the old one; validation errors come back the same way, with what was typed kept.
A change that fails (no connection, a squad deleted meanwhile, a server error) says so in an
alert (`static/slow-down.js`), as htmx doesn't swap error responses; a failed poll stays quiet.
While any character shown is still pending, the list of characters (`#roster-list`: the filters,
the summary and the rows, not the box for adding) polls itself every 3 seconds. `static/roster.js`
decides what may replace what: a poll waits, and one already asked for is dropped, while a form is
under way or a character's Details is open; a form's answer always comes in, and a second form is
sent once the first is answered. Armory filters opened by hand and a name being typed survive
both, and so do open Details when only tags changed. `static/keyboard.js` puts the keyboard back
where it was after either, or beside what's gone; each row's id (`member-<id>`, and
`colour-<tag>` on the settings page) tells it which row that was.

On every page with a search box, Back to an earlier search brings back what was typed
(`static/search-back.js`).

Static files are served under `/static/<version>/` with a one-year cache in release builds, so a
new version is never stuck behind old CSS.

Every colour in `style.css` is a `light-dark()` pair, so the page follows the system's light or
dark setting. The header's switch (Auto, Light, Dark; `zesquad_core::theme`) pins one: it posts
to `/theme`, which keeps the pick in a `zesquad_theme` cookie for a year (Auto clears it) and
redirects back, and pages then render `data-theme` on `<html>`, which sets `color-scheme`, and
the matching `theme-color`. `static/theme.js` does the same in place, without the round trip,
so a squad page being polled isn't reloaded. `/theme` needs no session, so the shared-password
page has the switch too.

A character's page (`/s/{squad}/c/{page_id}`, `character.html`) belongs to the squad, so it's
seen by whoever can see the squad and 404s for a character the squad doesn't have. `page_id`
is 16 random hex digits per squad and character (`characters.page_id`), so pages can't be
counted or guessed, and the same character has a different one in every squad. The page shows
only what happened since the squad added the character: snapshots and renders are kept per
character, and anything from before was seen because some other squad had it. The last snapshot
from before is what the first one after is compared with, but only if another squad still had
the character then. If none did, that snapshot can be months old, so the squad's history starts
at the first fetch after the adding: `characters.history_from` is set to when it was added, and
older snapshots only tell what gear it has worn. It's empty when another squad did, and for
characters added before the column was there. The page lays the
gear out like the in-game character sheet around the newest kept render (the avatar until
there is one; `armory::doll`), shows professions as bars to 300 with the rank's cap shaded,
and talents per tree. Its history (`zesquad_core::history`) is told from the snapshots: each
level reached, uncommon or better gear never worn before, and profession ranks, after the
squad adding the character at its level then; the newest 60 are shown, the adding always among
them, with a line for how many earlier ones are left out, and each day said once. Below it, the renders
kept since, newest first like the history ("Looks"), served from `armory_renders` at
`/s/{squad}/c/{id}/looks/{render}.png` with a year's private cache, since a kept render never
changes; each links to itself at full size, and `static/lightbox.js` opens it in a `<dialog>`
instead, stepping through the others with the arrow keys. Roster names and Discord card titles
link to it.

The page leads with that story, since it's what the Armory can't show: the header sums it up
(the level then and now, how many items were new, the newest step in each profession:
`history::summarise`), next to what the squad row says (levels this week, its tags) and how
fresh the data is (when the Armory last sent it, and the row's status lines). The history
sits beside the sheet, or above it on narrow screens. Gear first worn in the last week is
marked new. Talent bars run to 51, the points a level 60 has, so trees compare across
characters. Hovering or focusing a worn item (tapping it on a phone) shows its tooltip as the
game words it, from the stored equipment document (`armory::item_tips`): binding, slot and kind,
weapon damage, armor, stats, enchants and equip effects in green, the set and which of its
bonuses hold, the level needed and the flavour text; not durability, price or transmog. The
tips are in the page as hidden popovers; `static/tooltip.js` shows the one an element's
`data-tip` names beside it, in the top layer (the talent tooltips use the same `.tip` markup).
Without script they stay hidden.
Under each bar are the talents taken in that tree with their ranks, as buttons
whose popover tooltip (`data-tip`) shows the spell's cost, range, cast time, cooldown and
description; the API gives no positions, so it's a list rather than the in-game grid.
Worn items get a row in `items` when an equipment document is stored, so the
item sync finds their icons as it does for auctioned ones (only while auctions are followed);
until then a slot is an empty frame in the item's quality. A squad row's Details links here
instead of repeating gear and professions; the front page's example, which has no pages,
keeps them.

A squad page has a **Copy link** button by its name for its full link (`static/share.js`; the
button stays hidden without script, when the address bar has the same link). On a phone the
roster comes before the form to add a character, once the squad has any. The link is built from the request's `X-Forwarded-Host`
or `Host` and `X-Forwarded-Proto`, only if the host looks like one (`link.rs` in core); else
it's just the path.

Pages carry a favicon, `theme-color` and Open Graph tags, so a squad link pasted into a chat
previews as the squad's name and character count. The preview shows nothing the page doesn't.
With `ZESQUAD_PASSWORD` set, previews get the login page instead.

### Link-preview cards

Every page names a picture for its preview (`og:image`, 1200 by 630, with
`twitter:card=summary_large_image` so X shows it big): an item's page its **item card** (icon,
name, house, typical price (the median on sale), the change over 24 hours, sales a day and units on sale, and the
last 7 days' price line, with the snapshot's time in realm time), a squad's page its **squad
card** (name, the roster's summary and how many of each class), a guild's page its **guild
card** (name, faction and region, how many members are at 60 and levelling, and a bar split by
class, once the Armory has sent the roster), a character's page its
**character card** (name, level, race and class, guild, faction and ruleset, talents and
professions, the squad, and its newest render), and everything else the site's card. Text is
laid out with Inter's advance widths kept in `card.rs` (measured by drawing them; a test checks
them against resvg), so names shrink or get cut before they run into anything. `zesquad_core::card` draws them as SVG and `cards.rs` renders that to PNG with
resvg, in Inter (`fonts/`, OFL), built into the binary so the server needs no fonts. Images
come only from what the server hands over (an item's icon, fetched from Blizzard and kept, or a
character's kept render); the SVG can't name files.

A card's URL names the data it shows, so a URL's picture never changes: an item's has its
snapshot (`?region=&house=&at=`), a squad's and a guild's a digest of the drawn card (`?v=`), a character's
a digest of the card and which render it shows, the site's the version. Served with a year's `immutable` cache, Cloudflare and the apps keep each one, and the
server keeps the latest 64 drawn. An item's card whose icon couldn't be fetched is drawn without
and cached for a minute only; the icon is tried again after a minute (`cards::ICON_RETRY`).
Asked for with other data (an older snapshot, a changed
squad), it redirects to the current card, cached for five minutes. A chat app fetches the page
when the link is posted, so it shows the card as of then; an old message keeps showing the
price it was shared at, with its time on the card.

Since a card is kept wherever it went, a squad's names no character: a squad can go private
later, and its card can't be taken back. A guild's names no member either. Asking for a guild's
card never looks the guild up: one nobody opened the page of has none. A character's card names only that character, whose
page link was what got shared. Private squads and their characters get the site's card, as
their names aren't previewed either.

Someone without squads yet gets, on the front page, "how it works" in three steps and an
example squad of made-up characters, rendered with the same card (`member.html`) as a real
roster in its read-only form: no forms, no links.

Logged in, the front page lists the squads you're in first, then the others this browser
opened. Either way, squads you can't see (private ones you're not in) are left out.

The front page lists the squads this browser opened lately, from a cookie (`zesquad_recent`,
HttpOnly, `SameSite=Lax`) holding up to ten squad ids, newest first (`recent.rs` in core). A
squad page puts its id first; **Forget** takes one off. Ids of squads that are gone are dropped
and the cookie written back. The cookie only holds ids the browser already had, so it reveals
nothing new.

A squad can post its news to a Discord channel through a webhook (`discord.rs`, and
`zesquad_core::discord`): a character added, a character going up a level, new gear at the
level cap, and profession ranks. The Armory sync spots the last three by comparing the character as stored before a
fetch with the new one (`discord::news`). Only Discord's own
webhook URLs are taken, so a squad can't make the server send requests elsewhere; the
webhook's path is kept in `squads.discord_webhook`, and pages only ever show the end of its id,
since the token is a secret. Setting one up posts a hello and waits for it, so a wrong or
deleted webhook is refused on the spot; later posts go in the background and a failure is only
logged, without the token. When Discord answers that the webhook no longer exists (404 with its
code 10015; a deleted thread or message has another), it's dropped from the squads posting there
and `squads.discord_webhook_deleted_at` keeps when. The squad's page and settings say so to whoever
may change it, until they set up a new one or say they don't want to post any more. Messages turn mentions off (`allowed_mentions`) and escape Markdown, so names can't
ping anyone or add links, and they link the squad when `ZESQUAD_PUBLIC_URL` is set. Group DMs
can't have webhooks, so it's a server channel or one of its threads (`?thread_id=`).

A hello is a line of text. A join waits for the character's first Armory fetch
(`characters.announce_join`, posted by the sync after each round, or straight away when another
squad already had the character fetched), so it can be an embed: "Name joined", "Level 26 Night
Elf Rogue", the guild, the character in the corner, and a welcome in the footer. A character the
Armory doesn't know, or that still couldn't be fetched after 15 minutes, gets the line of text
instead, with the welcome in Discord's small print (`-# `); so does every join when Armory
lookups are off. Until its join is posted, a squad gets no other post about a character: the
join says how it is by then.

A level-up is an embed: the squad on top, "Name reached level N", the class colour down the
side, the character in the corner, and side by side the gear (uncommon or better) the
character never wore before, each linked to Wowhead's Forever database by item id (`<>`
around the link stop Discord previewing it), and the talent points spent since the last fetch. "Never wore
before" means its item id isn't in any equipment snapshot (see Armory snapshots), so swapping
back into an old set isn't news. At the cap there's no level to announce, so only rare or
better gear never worn before gets a post ("Name has new gear"); a healing set put on for the
evening doesn't. With no equipment snapshot yet, nothing counts as new.

Professions, primary and secondary (Cooking, First Aid, Fishing), are news when a rank past
Apprentice is trained (Journeyman, Expert, Artisan) or one reaches 300 of 300. A rank shows in
the skill cap (75, 150, 225, 300), which only rises at a trainer, so skill points gained on the
way aren't news, and neither is learning a new profession. With a level-up they're a
"Professions" field on the level card, beside gear at the cap; on their own they get a card
("Name is now an Expert in Tailoring", "Name mastered Skinning").

The corner picture is the character's full-body render, cropped: the newest one kept (see
Armory snapshots). Blizzard's render is a
1600×1200 PNG with the character small in the middle, so in Discord's 80px corner it would be
about 30px tall. zesquad downloads it (only from Blizzard's render host, at most 4 MB),
cuts off the transparent space around the character (`zesquad_core::render`, about 40 ms) and
uploads the result with the message (multipart, `attachment://render.png`), so Discord keeps its
own copy. zesquad's own address is behind a login, so Discord couldn't fetch the picture from
there. When no render was ever had, the corner shows the avatar instead, its URL with
`?v=<fetch time>`: Blizzard keeps a character's pictures at one URL, and Discord would show the
copy it cached earlier. Cards have no big picture: with one they took up most of the screen.

Each card ends with a line of flavour in the footer: a welcome for a join; for a level-up a
line for the milestone (10, 20, … 60, some per class, like a hunter's pet at 10) or else one for
the character's class or anyone; one about loot for gear; one about crafting (or the profession, or mastering it) for a
profession card. The line is picked by hashing the
name and level (or the items) rather than at random, so the same event always reads the same.

With `ZESQUAD_PUBLIC_URL` and Battle.net credentials, people can log in with Battle.net
(`login.rs`, authorization code flow, `scope=openid`): zesquad keeps the account id and
BattleTag in `users`, and nothing else. `/auth/login` puts a random `state` and the page to
return to in a short-lived cookie (`zesquad_login`, path `/auth`) and redirects to Battle.net;
`/auth/callback` checks the state, swaps the code for a player token, asks `/userinfo`, and
throws the token away. A session is a random token in `zesquad_user` (HttpOnly,
`SameSite=Lax`, `Secure` when the public URL is HTTPS); `sessions` keeps its SHA-256, so the
database alone can't log anyone in. Sessions last 30 days and are extended when used in their
second half (`login::load`, a middleware that also puts the user in the request). The renewed
cookie waits for the next page when the answer is one shared caches may keep (a card) or logs
someone in or out. **Log out** ends both this session and the shared-password one. `/account` shows your BattleTag and lets you log out
everywhere (every session of yours deleted) or delete your account (the `users` row, and
through foreign keys everything hanging off it; squads you own are handed on, see below). `/privacy`, linked from every page, lists
everything zesquad keeps.

With accounts on, a squad has members (`squad_members`): one `owner`, who started it, and
`member`s. A squad's `visibility` says who else sees it: `private` (only members), `unlisted`
(anyone with the link can look) or `public` (also listed). Squads from before accounts are
`open`: anyone with the link sees and edits them, and nobody owns them, until someone logged
in opens one: they become its owner, and it turns `unlisted` with an invite token
(`db::claim`, guarded so only the first gets it). What a role may do
with a squad of a given visibility is one function, `access::allows` in core. Starting a squad
takes a login; it starts `unlisted`, with a random invite token (`squads.invite_token`). With
accounts off, squads are made `open` and stay that way. Nobody has a role then, so squads made
while accounts were on keep their visibility but can't be changed until accounts are back: a
private one stays a 404, an unlisted one read-only. Turning logins off never exposes a squad.

Every squad route takes one of the extractors in `web.rs` (`CanView`, `CanEdit`,
`CanConfigure`, …), which loads the squad and your role and applies the rule; `db::Squad` itself
isn't an extractor, so a new route can't skip the check. A squad you can't see is a 404, the
same as one that doesn't exist; logged out, both offer the login, since it might be a private
squad of yours. One you can see but not change is a 403; for htmx it's a 200
with `HX-Refresh` instead, since htmx doesn't swap a 403, and the reload shows the page as you
may see it. Members change the roster; renaming and the Discord channel are the owner's. Anyone
else gets the roster read-only (`editable: false`), polling included.

The squad page itself is the name, the view link and the roster. Everything else lives on
`/s/<id>/settings`, linked from the squad's heading for whoever has something there (members,
and anyone with an open squad): the name, tag colours, the invite link, who can see it, the
members, Discord and deleting it, each shown only to whoever may use it. Anyone else gets a 403 there. Changes
made on it come back to it.

Members see the squad's invite link, `/join/<invite token>`, on its settings page, and can pass
it on; the squad page keeps only the view link (left out for a private squad, where it would be
a 404 to anyone else). Opening it logged
out sends you to log in and back; logged in, it asks "Join *squad*?" with one button. Only the
POST joins, so a chat app previewing the link can't join anyone. The owner can **Reset** the
token; the old link stops working at once, even for someone joining in that moment (`db::join`
takes the token, not the squad), and members who joined with it stay.

The owner picks who can see the squad on its settings page: **Only members** (`private`), **Anyone
with the link** (`unlisted`) or **Everyone** (`public`); `open` isn't offered. A private squad's
page never puts its name in the title or Open Graph tags, so even a preview made with a
member's cookies says only "zesquad"; without them it's a 404 anyway.

Members see a **Members** list: BattleTags, roles, when each joined; nobody else sees
BattleTags. The owner can remove members (which also resets the invite link, since they saw
it as members) and **Delete squad** (its characters, tags, colours
and members go through the foreign keys); a member can **Leave**; the owner can't leave, only
delete. Deleting your account hands each squad you own to the member who's been in it
longest, and deletes squads with nobody else in them (`db::delete_user`, one transaction);
`/account` lists which before you confirm.

`/squads` (**Squads** in the header, with accounts on) lists the public squads by name, with
their character count and region.

Error pages have the header, theme and login link of any other page. A request can be refused
where none of that is known, so an `AppError` only puts its text in the answer's extensions and
`draw_errors`, the outermost middleware in `web.rs`, makes the page. Its login link comes back to
the page a refused form was on (`auth::return_to`), as the form's own address isn't a page. Since
the page names who's logged in, it's `no-store`.

A form only counts when it was sent from zesquad's own pages: a `POST` whose `Sec-Fetch-Site`
names another site, or a neighbouring subdomain, is a 403 (`own_forms_only` in `web.rs`).
`SameSite=Lax` keeps the cookies out of another site's form, but logging out and forgetting a
squad work without one, and their answers clear cookies. Browsers send the header over HTTPS and
on localhost; requests without it pass.

Each client may start 10 logins a minute (Battle.net or the shared password), come back from
Battle.net 10 times a minute (each makes zesquad ask Battle.net who that is), start 10 squads an
hour and make 60 other changes (any other form post) a minute; pages, polling and logging out
aren't limited (`limits.rs`, counting in `zesquad_core::limit`). Over a limit is a 429 with
`Retry-After` and a page saying how long to wait; htmx doesn't swap that, so `slow-down.js`
says so in an alert. A client is an IPv4 address or an IPv6 /64. Behind a reverse proxy every
request comes from the proxy, so `ZESQUAD_TRUST_PROXY` names where the proxy puts the client's
address: `cloudflare` reads `CF-Connecting-IP`, which only Cloudflare sets; `forwarded-for`
reads the last `X-Forwarded-For` entry across all its header lines, the one the proxy added
(HAProxy adds a line of its own rather than appending). Trusting a header no proxy sets would
let clients pick their address, so it's off by default; with it off, the first request that
carries proxy headers logs a warning, since then everyone shares the proxy's limits. The counts
live in memory and a restart forgets them; finished windows are dropped once 10,000 clients are
counted, at most once a second.

A squad's id, a random UUID v4 written in Crockford base32 (`squad_id.rs` in core), is the
secret of an `open` squad, and the view link of the others; squads made before that have the dashed UUID form, which still works. Anything that
changes a squad checks the character belongs to that squad. Optionally, `ZESQUAD_PASSWORD`
puts one shared password in front of everything (`auth.rs`, an axum middleware). Logging in sets an HttpOnly, `SameSite=Lax` cookie holding
`sha256(key, 0, password)`, where the key is random and kept in the `settings` table: sessions
survive restarts, the cookie isn't the password, and changing the password logs everyone out.
`/login`, `/logout`, `/healthz`, `/version` and static files stay open. htmx requests without a
session get `HX-Redirect` to the login page. A wrong password costs 750 ms, to slow guessing. The cookie is `Secure` when the proxy says
the request came over HTTPS (`X-Forwarded-Proto`).
