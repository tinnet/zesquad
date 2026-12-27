# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Two audiences, served as two separate products under one site:

- **Squads: friend groups playing WoW: Forever together.** One person starts a squad, drops
  its invite link in Discord, and friends log in with Battle.net and add their own characters.
  They come back to see who's levelled, what gear and professions everyone has, and when people
  last played. Much of their contact with zesquad happens inside Discord: link previews of
  squads, characters and items, and webhook posts for joins, level-ups, new gear at 60 and
  profession ranks.
- **Auction house: any Forever player trading on the EU or US houses.** They look up what an
  item sells for, when it's cheapest, what to list it at, and whether crafting it pays.

Both mostly use it on desktop, alt-tabbed out of the game or on a second screen beside it.

## Product Purpose

Tools for WoW: Forever. Squads keep track of the characters a group plays with, filled in
from the Battle.net Armory and refreshed in the background, with a history of each character
(levels, gear, profession ranks, every look) kept from snapshots Battle.net itself doesn't keep.
The auction pages turn hourly auction house dumps into prices, sales estimates, time-of-day
patterns, listing suggestions and crafting margins.

Success for squads: a group adds its characters in minutes and keeps coming back, or follows
along from Discord. Success for auctions: a trader gets a price decision answered on one page.

## Positioning

- Squads are built for Forever specifically (`Name-Surname` names, its undocumented Armory
  responses) and keep history over time: a character's gear, levels and renders are stored
  per squad, so the page shows what happened since the squad added them, which the Armory alone
  can't.
- Auction prices are estimated from hourly snapshots of the whole house, not in-game scans:
  sales are inferred, and the reasoning is written down (`docs/selling.md`,
  `docs/time-of-day.md`, `docs/crafting.md`).

## Operating Context

- Self-hostable: one static binary with a SQLite file, or a container image. Open source (MIT).
- Optional Battle.net login (account id and BattleTag only); without it, anyone with a squad
  link can see and edit it. An optional shared password can gate the whole site.
- Squad, character and item pages are shared as links in Discord and other chats; each draws its
  own 1200×630 preview card (`zesquad_core::card`, rendered with Inter).
- Battle.net updates a character only when it logs out, and redraws renders later still; the
  data on screen is always as of the last refresh.

## Capabilities and Constraints

- Server-rendered HTML (Laravel for Rust, MiniJinja) with htmx as an enhancement. Every action is
  currently a plain form POST that works without JavaScript; the user has not made this a
  binding commitment, but it's how the product works today.
- One small hand-written stylesheet (`public/css/style.css`); no build step for
  front-end assets, everything embedded in the binary.
- Regions: squads in `eu`, `us`, `tw`; auctions on EU and US houses.
- Terminology: *squad*, *character* (`Name-Surname`), *tag*, *guild roster*, *looks* (kept
  renders), *house*, *commodity*, *realm time*.

## Brand Commitments

- **Light and dark**, following the system setting.
- **Game-true colours**: class, item-quality and faction colours follow the game's conventions,
  adjusted only for contrast on light backgrounds.
- Name: `zesquad`, lower case.

## Evidence on Hand

- Example squad on the front page, made-up characters only.
- Privacy page (`resources/views/privacy.html`) states exactly what's stored: no ads, trackers or
  analytics.
- No testimonials, user counts or press. Don't invent any. The repo is public: never use real
  character, guild or player names anywhere, including design mocks.

## Product Principles

1. **Two products, one site.** Squads serve a friend group; auctions serve any trader. Don't
   blend their audiences or force one into the other's flow.
2. **Show what's true and when.** Data comes from Battle.net on its own schedule; say how fresh
   it is and what an estimate can't know, rather than implying certainty.
3. **Built to sit beside the game.** Desktop, second screen, quick glances; dense information
   that scans fast.
4. **Discord is a surface.** Previews and posts are part of the product, not an afterthought.
5. **Keep as little as it can.** Privacy is a stated feature; new data collection needs a
   reason and a line on the privacy page.
