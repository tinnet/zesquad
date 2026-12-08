# Where materials come from

The material pages (`/auctions/materials/...`) split each kind into sections by where its items
mostly come from: what its gathering gives (skinned, mined, picked, disenchanted or cloth from
humanoids), what recipes make from it, what creatures drop and what vendors sell. Battle.net's
item data says what kind of trade good an item is (its subclass, see Items in
`battlenet-api.md`) but not where it comes from, so `zesquad_core::items::origin` goes by lists.

## How an item is placed

1. The lists in `zesquad_core::items` (`GATHERED`, `MADE`, `DROPPED`, `VENDOR`).
2. Else a product of a recipe in `crafting::RECIPES` is made (see `crafting.md`). The lists
   come first because some items are both: Light Leather is skinned, and leatherworkers also
   make it from scraps.
3. Else what most of its kind are: herbs are picked, cloth comes from humanoids, elementals'
   materials are dropped.
4. Else **Not sorted yet**, such as a leather or metal new with Forever, until it's added here.

## Where the lists come from

From Classic as it was, not checked item by item on Forever. On 2026-12-08 Wowhead's Classic
item pages showed vendors for Coal (3857), Weak and Strong Flux (2880, 3466), Strange Dust
(10940) and Essence of Earth (7076); a script draws their other source tabs, so we
couldn't read them. Strange Dust and Essence of Earth stay under Disenchanted and Dropped, as
most of them come that way.

- **Skinned**: the leathers and hides from Ruined Leather Scraps to Rugged, scorpid, turtle and
  worn dragon scales, the dragonscales, Devilsaur, Warbear, Frostsaber, Chimera, Core and the
  primal leathers.
- **Mined**: ores and stones from Copper to Thorium and Dark Iron, and Deeprock Salt.
- **Disenchanted**: dusts, essences, shards and Nexus Crystal.
- **Made** by recipes zesquad doesn't price: grinding stones, enchanting rods.
- **Dropped**: whelp, murloc and deviate scales, Raptor and Shadowcat Hides, Thin Kodo Leather,
  Long Tail and Jet Black Feathers, spider silks, Elementium Ore.
- **Sold by vendors**: threads, Salt, Coal, fluxes.

Forever's own materials (Heavy Thorium Ore, Pitchblende and the like) aren't on the lists yet:
add them here with a source when one is known.

## Sorting

A page sorts by level (the default) or by price now, dearest first (`?sort=price`). Level is
the item data's item level, which follows the skill needed to gather it (Copper Ore 10,
Thorium Ore 50); the skill itself isn't in the item data.
