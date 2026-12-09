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
- **Per Favor**, three ways, each divided by the crate's Favor less the 50c each Favor pays
  back:
  - **Yours instead of selling**: a crate and a bundle you already have aren't free. Handing
    them in costs what selling them would have brought: each at its cheapest listing, less the
    auction house's 5% cut, the bundle worth least to sell (a crate not listed counts as
    nothing). It's the figure for a gatherer deciding between the auction house and the camp.
  - **Crate found**: buying the cheapest bundle for a crate that dropped, the crate counted as
    free though it could have been sold: compare the empty crate's price.
  - **Crate bought**: buying the empty crate too.

Rows are cheapest first by the last column, then those whose crate isn't on sale by the
bundle alone, then those that can't be filled from what's on sale.

## Where the figures come from

- **Crates and bundles** are Battle.net's item data (Waylaid crates in `battlenet-api.md`),
  `zesquad_core::waylaid::CRATES`. One guide said Journeyman Textiles takes 40 Wool Cloth; the
  item data says 20.
- **Favor** isn't in Battle.net's data. Players' guides agree on 5, 10 and 15 for Apprentice,
  Journeyman and Expert crates of gathered goods and twice that for crafted goods (Fabrics,
  Ingots, Parts), with 50c a Favor in silver. The Artisan crates' 20 and 40 are reported but
  not confirmed, and the page says so. Read on 2026-12-08 from [Timesaver][timesaver] and
  [Metammo][metammo] (facts checked 2026-11-26).

[timesaver]: https://timesaver.gg/tools/wow-forever/merchants-favor/waylaid-crates
[metammo]: https://metammo.com/wow-forever/waylaid-crates
