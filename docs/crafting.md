# What crafting an item makes

Crafts are priced in four places, all from `zesquad_core::crafting::RECIPES` and all the same
way (`crafting::price`, below), so they agree:

- An item's page made by one of them has a **Crafting it** panel: the reagents, what the
  product sells for, and the profit (laid out in `web.rs`).
- `/auctions/cooldowns` prices each cooldown craft in the house picked, with what it comes to
  a day over its cooldown (`web/auction_pages.rs`).
- `/auctions/processing` asks of each processing recipe whether processing a material pays
  better than selling it as it is, in the house picked.
- `/auctions/potions` prices each flask, potion, elixir and draught in the house picked: what
  it costs to make and what it earns, using your own herbs or buying them.
- The overview's Cooldown crafts list ranks the cooldown recipes (`market::margins`) in the
  house picked last, each stored by its product and house.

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

On 2026-12-11 we read every recipe in Alchemy's Flasks (9), Recovery Potions (17), Potions
(51), Elixirs (62) and Draughts (11), each making one. Forever adds many to Classic's
(Spellblasting, Frenzy and Mender's potions, the Natural flasks, Cleric's elixirs). Recovery
Potions' six Discolored Healing Potions (with a Murloc Eye) carry a debuff; Forever's other
healing potions are First Aid's, whose Healing Potions (Minor to Major, from a herb, spices and
a vial) are priced too: the page shows both under Healing potions. Left out: Weapon Oils,
Miscellaneous (the stones and Gurubashi Mojo Madness), Camping and Season of Discovery. That
leaves 150 Alchemy recipes and First Aid's 6. Battle.net doesn't say whether a recipe can be
learned in Forever today, so some may never be on sale.

- **Essences**: three lesser to a greater and back aren't recipes but the items' use, as their
  item data's tooltips say ("Turn three lesser magic essences into a greater one"). Anyone can.
- **Vendors' reagents**: we mark them by hand, as the item data has a `purchase_price` for
  items no vendor sells: Salt (4289), Empty, Leaded and Crystal Vials (3371, 3372, 8925), Purple Dye
  (4342), Volatile Rum (9260), Elemental Flux (18567), Mild, Hot and Soothing Spices (2678,
  2692, 3713) and the Imbued Vial (18256), 60s each (its
  item data's 3g for 5; its 15s `sell_price` is what a vendor pays). Vendors don't run out,
  though Imbued Vials sold at about 50s to 1g on every house on 2026-12-11. We told the Cerulean Dye's vial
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

All per craft, from the house's listings in its last dumps, as a crafter would deal there:

- **Each reagent**: what buying the craft's count of it takes from the cheapest listing up
  (`pricing::buy`), or for one vendors sell (a vial) the item data's `purchase_price` for its
  `purchase_quantity`. Not enough on sale means no total and no profit.
- **Sells for**: the product's cheapest listing, times how many a craft makes. Matching it
  puts a listing first in line (see `selling.md`). The line and range under it on the
  cooldowns and potions pages are the typical price over the last week, which is often higher.
- **Profit buying the reagents**: the sale after the house's cut, less the reagents' cost.
- **Gain over selling your own reagents**: the sale after the cut, less what selling the
  auction-house reagents at their cheapest listing would have left after the cut, less the
  vendor's. For someone who
  farmed the reagents, this is the question: craft, or sell them as they are?
- **The cut** is 5% of each sale, Classic's for a faction's own house. Not verified on
  Forever. Deposits aren't counted: they come back when an auction sells.

Until 2026-12-08 the pages priced at the median of what's on sale, which one odd cheap
listing doesn't move. It also hid real bargains: in EU Alliance PvE, 37 of 78 Arcane Crystals
were at about 15g and the rest at 25g, so the median said 25g while a transmute, needing one,
could have it for 15g. Buying from the cheapest up keeps the bargain and still doesn't let one
cheap listing price a whole batch; one listing far under the market can still make a craft
needing a single unit look better than it will be once it's bought.

## What it can't know

- **Lowest listings move.** A big batch sells lower than the cheapest listing now, and buying
  many reagents climbs past it. The selling panel's ladder shows how deep each price is.
- **Cooldowns** keep these crafts' prices up. The panel prices one craft and says nothing of
  how often; the cooldowns page shares it out over the cooldown.
- **Skill-ups** (the recipe's colours) are worth something while levelling and aren't counted.
