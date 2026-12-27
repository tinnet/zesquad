# Time of day on an item's page

An item's page has a **Time of day** panel under its candles. It answers one question: *is
this item cheaper or dearer at some hours than others, and when do people actually trade it?*
For example: is a player in North America on an EU house losing out by trading in their late
evening, which is the small hours of the morning in Europe?

The code is `zesquad_core::time_of_day` (the maths and the SVG layout), `models/auction_history.rs`
(the rows) and `charts::hours_chart` (the tooltips). This page explains the choices behind them.

## What's on it

1. **Band chart.** 24 slots, midnight to 23:00, on the clock picked under *Hours in*.
   - The solid line is the lowest listing's median deviation for that hour, across the days.
     The shaded band is the middle half of those deviations (25th to 75th percentile).
   - The dashed line is the same median for the median listing price, without a band.
   - Under them, bars are this item's estimated units sold an hour. A faint line is the whole
     house's, on its own scale, to show when people trade at all.
   - Hovering an hour shows its figures: both spreads, how many days are behind them, the units
     on sale, and both sales rates. The same are a table folded under the chart.
2. **Heatmap.** A row a day and a column an hour, coloured by how far that hour's lowest listing
   was from the 24 hours around it: blue cheaper, orange dearer. Colour is full at the scale in
   the caption (a round percentage at or above nine cells in ten, and never under 10%,
   `MIN_HEAT_SCALE`). Hovering a cell shows the price and the deviation; a table folded under it has every
   cell's deviation, a row a day.

Small or thin data mustn't look sure of itself. The band chart's percent levels are at least 5%
apart (`MIN_LEVEL_STEP`), so a price that barely moves is drawn flat rather than as a wave
filling a ±1% axis, and the heatmap's 10% floor keeps a copper's difference on a cheap item
pale: before these, an item listed at 1c most hours had full-colour rows. An item whose market
in the house is thin (`zesquad_core::market::thin`: fewer than 5 auctions on sale now or
fewer than 10 sold a day over the last week) gets no panel at all, only a line saying so: with
a few sellers and buyers, their habits would pass for a pattern of the hours.

They answer different questions. The band chart says what a typical day looks like and how sure
we can be. The heatmap says whether that pattern holds every day or comes from one odd day: a
pattern that holds shows as a column, one odd day as a row. With only two weeks of data both
matter, and the average alone would hide the second.

## How a deviation is measured

For each snapshot of the item, the reference is the **median of the item's snapshots within 12
hours either side of it** (a centred 24-hour window). The deviation is
`price / reference − 1`, in percent. This is done separately for the lowest listing and the
median listing price.

Why not measure from midnight, as first sketched?

- **One bad reading would shift a whole day.** If every hour is measured against 00:00, one
  odd midnight snapshot moves all 23 others with it.
- **A trend would show up as a pattern.** If an item falls 15% over the week, every day's later
  hours come out below its midnight. That looks like "evenings are cheap" when it is only the
  week's slide. A centred window moves with the price, so a steady trend nets out. A test
  checks this: a price falling a copper an hour reads within 0.2% at every hour.
- **A median shrugs off outliers.** A whole-day mean would be dragged by a single silly listing;
  the median of the window isn't.

A snapshot is measured only when its window is fair:

- it holds at least 12 snapshots (`MIN_WINDOW`), so one or two readings can't be the
  reference;
- it reaches at least 9 hours both ways (`MIN_REACH`). The newest snapshots only have hours
  behind them; measured against those, any trend would bias them. So the last and first nine
  hours of what's kept are left blank. Those are the blank cells at the start and end of the
  heatmap.

For each hour of the day, the deviations across the days are summarised as their median and
middle half. An hour needs at least **3 days** (`MIN_DAYS`) before it gets a spread; fewer say
nothing about how much it varies.

The heatmap cell for an hour is the median of that hour's snapshots that day. Usually there is
only one, as Battle.net makes about one dump an hour.

## Why the lowest listing leads

Both prices are shown, but the line with the band, and the heatmap, use the **lowest listing**:

- It is what a buyer pays.
- It reacts. Auctions stay up for hours (the dumps' `time_left` runs past 12 hours, see
  `battlenet-api.md`), so the median of what is on sale is an average over many hours of
  postings. It moves slowly and smooths most within-day movement away. The
  lowest listing moves as soon as someone undercuts, relists or buys the cheapest stack.

The median is still drawn (dashed) as the typical asking price. When the two disagree, it is
usually the lowest listing moving and the rest of what's on sale staying put.

## Sales by hour

Battle.net doesn't say what sold. `zesquad_core::sales` estimates it by comparing each dump with
the one before (see *Sales* in `architecture.md`). Each compared snapshot covers
`auction_snapshots.compared` seconds before it, normally about an hour. Dumps arrive at no
fixed minute (between about :20 and :35 past), so a stretch usually spans two clock hours. Its
sales are **shared among the hours it covers**, by how much of the stretch falls in each:
sales found at 05:25 over the hour before count two thirds at 04:00 and one third at 05:00.
Putting a whole stretch in one hour (its middle's, say) would move a peak back and forth across
the hour boundary with the minute the dump happened to arrive.

Rates are units divided by time compared, per hour, so an hour that was compared on four days
isn't read against one compared on six. Hours never compared have no bar, which is different
from a bar of 0.

The house line is the same over every item: the house's units sold are summed once, when a
snapshot's sales are stored (`auction_snapshots.sold`), as they are the same for every
item's page. It is there because one item's sales are thin.
Many items sell a handful a day, while the whole house shows plainly when people are trading.
Usually the house line answers "is there trade volume at this hour?" and the item's bars only
say whether this item follows it.

The estimates' caveats carry over. Most cancelled commodity auctions are told apart, but
cancelling the first in line and cancelled gear still look like sales, so items people relist
often read high. Auctions listed and bought within the hour are never seen, so quick
sellers read low.

## Which clock

Snapshots are stored in UTC. The hours are read on, in order of preference:

1. **A clock picked on the page** (`?tz=`): a preset's slug (`cet`, `utc`, `et`, `ct`, `mt`,
   `pt`) or any IANA time zone name (`Europe/London`), so a link can carry anyone's clock. It
   stays in the page's links (region, house and resolution).
2. **The visitor's own**, which `public/js/time-zone.js` reads from the browser
   (`Intl.DateTimeFormat().resolvedOptions().timeZone`) and keeps in the `zesquad_tz` cookie for
   a year. It is offered first in the picker as "London (yours)". The cookie holds only the
   zone's name, which a request's language and the hours people play give away anyway.
3. **Realm time**, the guess before the script has run or without it: Central European time in
   Europe, and Eastern for the US (realms span the continent and the houses here are
   region-wide). A page drawn on the guess is marked `data-tz-guessed`; the script reloads it
   once, after setting the cookie, and only if the cookie took.

Realm time is a guess because Blizzard publishes none for Forever: the realm endpoints answer
404 (see `battlenet-api.md`) and the realm status page doesn't list Forever. The visitor's clock
makes the question mostly moot.

- Zones come from the time zone database compiled into the binary (`jiff`, its bundled
  `jiff-tzdb`), so daylight saving and odd offsets (India's +5:30, Nepal's +5:45) are right and
  no file is read. A name the database doesn't know, or anything that isn't a name (`+05:30`,
  a POSIX rule), is ignored.
- Hours are local clock hours. In India they start at half past in UTC: a snapshot is in the
  local hour it was taken in, and sales are shared among local hours.
- A day crossing a change of clock has 23 or 25 hours. Each snapshot simply lands in the
  local hour it was taken in, and an hour of a day counts once in the hour's spread however
  many snapshots it had (two, when the clock goes back).
- Times are labelled with the abbreviation in use (CEST and EDT in summer, CET and EST in
  winter, BST in a British summer, `+0530` where the database has none), so a reader can
  convert them. The picker's labels (CET, ET, a zone's city) stay the same all year.
- Taiwan isn't followed and no preset is its own, so a Taiwan house would default to UTC.

## What this can and can't show

- **Two weeks.** Hourly snapshots are kept for fourteen whole days (`KEEP_DAYS`). After that,
  a day is condensed into one row (`auction_day_prices`) and its hours are gone. So each hour
  has at most fourteen samples, about thirteen after the edges, and a weekend shows up twice. More
  would need one of:
  - keeping snapshots longer: about 45 MB a day across the eight followed houses (measured
    2026-11-30);
  - or condensing each finished day's hours into a small per-item, per-hour summary, such as
    each hour's deviation, sales and seconds compared. That would be about 24 times
    `auction_day_prices`'s rows and would let the profile cover months.

  The band chart and heatmap work unchanged with either.
- **Thin items stay noisy.** With a dozen samples an hour and a market that trades a few units a
  day, the band will be wide. That is the honest answer, and it is why the band is there. Read
  the house line for volume, and treat a single item's dip as real only when the band clears 0%
  and the heatmap shows a column.
- **Listing time isn't selling time.** An auction posted at 03:00 is still up at 20:00. For
  sellers, the question is less "when do I post" and more "will I be undercut before the buyers
  log on", so the auction's duration and the house's busy hours matter more than the posting
  hour. For buyers, the lowest listing at the hour they look is exactly what they pay, so the
  band chart answers them directly.
- **Nothing here is a trade signal.** It describes the last two weeks. Patches, holidays and
  one big seller can all change the next.
