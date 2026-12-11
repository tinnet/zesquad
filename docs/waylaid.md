# Waylaid crates

`/auctions/waylaid` asks what a Merchant's Favor costs in the house picked.

Waylaid crates drop from monsters in WoW: Forever and sell empty on the auction house. A crate
is filled with any one of its bundles (20 Peacebloom, say, or 10 Earthroot) and handed in at a
faction's supply camp: Three Corners in Redridge for the Alliance, outside the Crossroads for
the Horde. It pays Merchant's Favor, which buys recipes, a pet, a mount and titles, and a
little silver. A filled crate binds to you, so it can't be bought: only empty crates and the
materials trade.

## How a Favor is priced

- **The bundle**: of a crate's bundles, the one cheapest to buy, each priced as a craft's
  reagents are (`docs/crafting.md`): what buying that many takes from the cheapest listing up.
  A bundle not on sale in full doesn't count.
- **The crate**: its cheapest listing.
- **Per Favor**: the bundle, and the crate too in the last column, divided by the crate's Favor,
  less the 50c each Favor pays back. Where the silver is more than the filling costs, what's
  left over shows in green as "back": a Favor that pays you to earn it. Found means a crate that dropped for you, counted as
  free though it could have been sold: compare the empty crate's price.

Rows are cheapest first by the last column, those paying back more than they cost first, then those whose crate isn't on sale by the
bundle alone, then those that can't be filled from what's on sale. The headers sort it
instead (`?sort=crate`, `empty`, `bundle` or `found`): a price cheapest first with what isn't
on sale last, or the crate, Apprentice to Artisan and by name within each.

## Where the figures come from

- **Crates and bundles** are Battle.net's item data (Waylaid crates in `battlenet-api.md`),
  `zesquad_core::waylaid::CRATES`. One guide said Journeyman Textiles takes 40 Wool Cloth; the
  item data says 20.
- **Favor** isn't in Battle.net's data. Players' guides agree on 5, 10, 15 and 20 for
  Apprentice, Journeyman, Expert and Artisan crates of gathered goods and twice that for
  crafted goods (Fabrics, Ingots, Parts), with 50c a Favor in silver; they called Artisan's
  unconfirmed. Read on 2026-12-08 from [Timesaver][timesaver] and [Metammo][metammo] (facts
  checked 2026-11-26).
- **Wowhead's quest data** confirms all eight. [Merchant's Favor][favor]'s "Reward from" tab
  lists eight "A Sealed Crate" quests paying 5, 10, 10, 15, 20, 20, 30 and 40 Favor (and the
  two one-off Shipping Label quests, 50 each). It doesn't say which crate each quest takes,
  but those are exactly the eight payouts above, and no other split fits four tiers of two
  kinds. Read on 2026-12-08. A quest in Wowhead's data is in the game's files; whether every
  one can be handed in today, the cheapest Expert and Artisan crates (a few copper for the
  herb and ore ones) leave in doubt.
- **Wowhead** agrees for Apprentice and Journeyman crates. Its table of sealed crates, the
  filled crates as they're handed in, gives a Sealed Apprentice Crate 5 Favor as a common
  (white) one, from gathered goods, and 10 as an uncommon (green) one, from crafted goods; a
  Sealed Journeyman Crate 10 and 20. It also lists a rare (blue) Sealed Apprentice Crate
  without a Favor figure, which the guides don't explain; the page leaves it out. Read on
  2026-12-08 from [Wowhead's Azeroth Commerce Authority guide][wowhead] (updated
  2026-11-26).

[timesaver]: https://timesaver.gg/tools/wow-forever/merchants-favor/waylaid-crates
[metammo]: https://metammo.com/wow-forever/waylaid-crates
[wowhead]: https://www.wowhead.com/forever/guide/azeroth-commerce-authority-reputation-professions
[favor]: https://www.wowhead.com/forever/currency=3402/merchants-favor
