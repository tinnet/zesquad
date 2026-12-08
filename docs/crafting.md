# What crafting an item makes

Crafts are priced in three places, all from `zesquad_core::crafting::RECIPES`:

- An item's page made by one of them has a **Crafting it** panel: the reagents at the house's
  lowest listings now, what the product sells for, and the profit (laid out in `web.rs`).
- `/auctions/cooldowns` prices each cooldown craft in the house picked, at the median now,
  with what it comes to a day over its cooldown (`web/auction_pages.rs`).
- `/auctions/processing` asks of each processing recipe whether processing a material pays
  better than selling it as it is, at the median now, in the house picked.

The overview's Cooldown crafts list ranks the same cooldown recipes (`market::margins`), each
stored by its product.

A vendor's reagent that's never listed, such as Salt, has no item details to take its price
from until something asks: the cooldowns and processing pages queue the ones they lack
(`db::want_items`), and the auction task looks them up with the items seen at houses.

## The recipes

Reagents, amounts and how many a craft makes are Battle.net's: Forever's static namespace has
the retail recipe endpoints (see Recipes in `battlenet-api.md`). On 2026-12-08 we read
`/data/wow/recipe/{id}` for every recipe in Mining's Smelted Bars, Tailoring's, Leatherworking's,
Enchanting's and Alchemy's Reagents categories, and for Transmute: Arcanite (9840) and
Transmute: Legionite (59405). Left out: Refined Scale of Onyxia (bound). Mooncloth, in Tailoring's
Reagents, is priced as a cooldown craft.

- **Essences**: three lesser to a greater and back aren't recipes but the items' use, as their
  item data's tooltips say ("Turn three lesser magic essences into a greater one"). Anyone can.
- **Vendors' reagents**: we mark them by hand, as the item data has a `purchase_price` for
  items no vendor sells: Salt (4289), Empty, Leaded and Crystal Vials (3371, 3372, 8925), Purple Dye
  (4342), Volatile Rum (9260) and Elemental Flux (18567). We told the Cerulean Dye's vial
  apart from the others by its icon (134864) in Wowhead's Forever recipe list.
- **Skills** aren't in the recipe data. The cooldown crafts' are wow.gg's (below), Cerulean Dye's
  Wowhead's; the rest show their profession only. wow.gg gives Mooncloth Tailoring 230 where
  Classic had 250; zesquad still says 250.

### Cooldowns

From [wow.gg's guide to Forever's profession cooldowns][wowgg] (2026-11-27), not in the API:

| Craft | Makes | Cooldown |
|-------|-------|----------|
| Transmute: Arcanite | Arcanite Bar (12360) from a Thorium Bar and an Arcane Crystal | 47 hours, shared with Legionite |
| Transmute: Legionite | Legionite Bar (251290) from a Heavy Thorium Bar and a Fel Crystal | 47 hours, shared with Arcanite |
| Mooncloth | Mooncloth (14342) from two Felcloth | 95 hours |
| Salt Shaker (Leatherworking 250) | Refined Deeprock Salt (15409) from Deeprock Salt | 71 hours, per character |

The page divides a craft's profit by its cooldown so crafts compare by the day: a transmute
earns 24/47 of its profit a day. Shared cooldowns don't add up: an alchemist makes one transmute or the other.

[wowgg]: https://wow.gg/guides/wow-forever-profession-cooldowns-goldmaking

## The figures

All per craft, at the house's latest snapshot (the panel at the lowest listing, the pages at the
median of what's on sale, which one cheap listing doesn't move):

- **Each reagent**: its price there, or for one vendors sell (a vial) the item data's
  `purchase_price` for its `purchase_quantity`. Not on sale means no total and no profit.
- **Sells for**: the product's price there, times how many a craft makes. Matching the lowest
  listing puts a listing first in line (see `selling.md`).
- **Profit buying the reagents**: the sale after the house's cut, less the reagents' cost.
- **Gain over selling your own reagents**: the sale after the cut, less what selling the
  auction-house reagents would have left after the cut, less the vendor's. For someone who
  farmed the reagents, this is the question: craft, or sell them as they are?
- **The cut** is 5% of each sale, Classic's for a faction's own house. Not verified on
  Forever. Deposits aren't counted: they come back when an auction sells.

## What it can't know

- **Lowest listings move.** A big batch sells lower than the cheapest listing now, and buying
  many reagents climbs past it. The selling panel's ladder shows how deep each price is.
- **Cooldowns** keep these crafts' prices up. The panel prices one craft and says nothing of
  how often; the cooldowns page shares it out over the cooldown.
- **Skill-ups** (the recipe's colours) are worth something while levelling and aren't counted.
