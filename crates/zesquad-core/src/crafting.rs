//! What crafting an item costs and makes: what the reagents cost at the auction house (or a
//! vendor) against what the product sells for, for the recipes in [`RECIPES`]. See
//! `docs/crafting.md`.

/// Where a reagent comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Bought at the auction house, or farmed and sold there.
    AuctionHouse,
    /// Sold by vendors: the item data's `purchase_price`.
    Vendor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reagent {
    pub item: u32,
    pub count: u64,
    pub source: Source,
}

/// What a recipe is for, which says on which page it's priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Can only be made every so often.
    Cooldown(Cooldown),
    /// Turns a material into another: worth it, or sell the material as it is?
    Processing(Group),
}

/// How often a cooldown craft can be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cooldown {
    /// Hours until it can be made again.
    pub hours: u32,
    /// The cooldown's name when other crafts share it (`Transmute`): making one waits them all.
    pub shared: Option<&'static str>,
}

impl Cooldown {
    /// `amount` made once a cooldown, a day: how crafts with different cooldowns compare.
    #[must_use]
    pub fn per_day(self, amount: i64) -> i64 {
        let day = i128::from(amount) * 24 / i128::from(self.hours.max(1));
        i64::try_from(day).unwrap_or(if amount < 0 { i64::MIN } else { i64::MAX })
    }
}

/// The processing page's groups, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Smelting,
    Cloth,
    Leather,
    Essences,
    Enchanting,
    Alchemy,
}

impl Group {
    pub const ALL: [Self; 6] = [
        Self::Smelting,
        Self::Cloth,
        Self::Leather,
        Self::Essences,
        Self::Enchanting,
        Self::Alchemy,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Smelting => "Smelting",
            Self::Cloth => "Bolts of cloth",
            Self::Leather => "Leather and hides",
            Self::Essences => "Enchanting essences",
            Self::Enchanting => "Enchanting reagents",
            Self::Alchemy => "Alchemy reagents",
        }
    }

    /// Who makes its recipes; `None` for the essences, which anyone turns by using them.
    #[must_use]
    pub const fn profession(self) -> Option<&'static str> {
        match self {
            Self::Smelting => Some("Mining"),
            Self::Cloth => Some("Tailoring"),
            Self::Leather => Some("Leatherworking"),
            Self::Essences => None,
            Self::Enchanting => Some("Enchanting"),
            Self::Alchemy => Some("Alchemy"),
        }
    }

    /// Names it in links and its section's id.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Smelting => "smelting",
            Self::Cloth => "cloth",
            Self::Leather => "leather",
            Self::Essences => "essences",
            Self::Enchanting => "enchanting",
            Self::Alchemy => "alchemy",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipe {
    /// The recipe's name in the game (`Smelt Tin`).
    pub name: &'static str,
    pub product: u32,
    /// Units one craft makes.
    pub makes: u64,
    /// `None` for what anyone can do by using an item (an essence turned into three).
    pub profession: Option<&'static str>,
    /// The skill to learn it, where known.
    pub skill: Option<u32>,
    pub reagents: &'static [Reagent],
    pub kind: Kind,
}

impl Recipe {
    /// Who can make it: `Alchemy 275`, `Mining`, or anyone.
    #[must_use]
    pub fn made_by(&self) -> String {
        match (self.profession, self.skill) {
            (Some(p), Some(skill)) => format!("{p} {skill}"),
            (Some(p), None) => p.to_owned(),
            (None, _) => "Anyone, by using the item".to_owned(),
        }
    }

    /// Its cooldown, if it has one.
    #[must_use]
    pub fn cooldown(&self) -> Option<Cooldown> {
        match self.kind {
            Kind::Cooldown(c) => Some(c),
            Kind::Processing(_) => None,
        }
    }
}

const fn ah(item: u32, count: u64) -> Reagent {
    Reagent {
        item,
        count,
        source: Source::AuctionHouse,
    }
}

const fn vendor(item: u32, count: u64) -> Reagent {
    Reagent {
        item,
        count,
        source: Source::Vendor,
    }
}

/// A processing recipe of `group`'s profession: `name` makes `makes` of `product` from
/// `reagents`.
const fn process(
    group: Group,
    name: &'static str,
    (product, makes): (u32, u64),
    reagents: &'static [Reagent],
) -> Recipe {
    Recipe {
        name,
        product,
        makes,
        profession: group.profession(),
        skill: None,
        reagents,
        kind: Kind::Processing(group),
    }
}

/// A cooldown craft that makes one `product`.
const fn cooldown(
    (profession, skill): (&'static str, u32),
    name: &'static str,
    product: u32,
    reagents: &'static [Reagent],
    (hours, shared): (u32, Option<&'static str>),
) -> Recipe {
    Recipe {
        name,
        product,
        makes: 1,
        profession: Some(profession),
        skill: Some(skill),
        reagents,
        kind: Kind::Cooldown(Cooldown { hours, shared }),
    }
}

const TRANSMUTE: Option<&str> = Some("Transmute");

// Vendors' reagents.
const SALT: u32 = 4289;
const EMPTY_VIAL: u32 = 3371;
const LEADED_VIAL: u32 = 3372;
const CRYSTAL_VIAL: u32 = 8925;

/// The recipes priced, at most one per product. Reagents and amounts are Battle.net's
/// (`/data/wow/recipe/{id}`, 2026-12-08), cooldowns wow.gg's; see `docs/crafting.md`.
pub const RECIPES: &[Recipe] = &[
    // Cooldown crafts.
    cooldown(
        ("Tailoring", 250),
        "Mooncloth",
        14342,
        &[ah(14256, 2)],
        (95, None),
    ),
    cooldown(
        ("Alchemy", 275),
        "Transmute: Arcanite",
        12360,
        &[ah(12359, 1), ah(12363, 1)],
        (47, TRANSMUTE),
    ),
    cooldown(
        ("Alchemy", 275),
        "Transmute: Legionite",
        251_290,
        &[ah(251_291, 1), ah(248_819, 1)],
        (47, TRANSMUTE),
    ),
    cooldown(
        ("Leatherworking", 250),
        "Salt Shaker",
        15409,
        &[ah(8150, 1)],
        (71, None),
    ),
    // Smelting.
    process(Group::Smelting, "Smelt Copper", (2840, 1), &[ah(2770, 1)]),
    process(Group::Smelting, "Smelt Tin", (3576, 1), &[ah(2771, 1)]),
    process(
        Group::Smelting,
        "Smelt Bronze",
        (2841, 2),
        &[ah(2840, 1), ah(3576, 1)],
    ),
    process(Group::Smelting, "Smelt Silver", (2842, 1), &[ah(2775, 1)]),
    process(Group::Smelting, "Smelt Iron", (3575, 1), &[ah(2772, 1)]),
    process(Group::Smelting, "Smelt Gold", (3577, 1), &[ah(2776, 1)]),
    process(
        Group::Smelting,
        "Smelt Steel",
        (3859, 1),
        &[ah(3575, 1), ah(3857, 1)],
    ),
    process(Group::Smelting, "Smelt Mithril", (3860, 1), &[ah(3858, 1)]),
    process(
        Group::Smelting,
        "Smelt Truesilver",
        (6037, 1),
        &[ah(7911, 1)],
    ),
    process(
        Group::Smelting,
        "Smelt Thorium",
        (12359, 1),
        &[ah(10620, 1)],
    ),
    process(
        Group::Smelting,
        "Smelt Dark Iron",
        (11371, 1),
        &[ah(11370, 8)],
    ),
    process(
        Group::Smelting,
        "Smelt Elementium",
        (17771, 1),
        &[ah(18562, 1), ah(12360, 10), ah(17010, 1), vendor(18567, 3)],
    ),
    process(
        Group::Smelting,
        "Smelt Heavy Thorium",
        (251_291, 1),
        &[ah(248_815, 1)],
    ),
    process(
        Group::Smelting,
        "Smelt Azerothium",
        (249_726, 1),
        &[ah(249_426, 2), ah(3857, 1)],
    ),
    // Bolts of cloth.
    process(
        Group::Cloth,
        "Bolt of Linen Cloth",
        (2996, 1),
        &[ah(2589, 2)],
    ),
    process(
        Group::Cloth,
        "Bolt of Woolen Cloth",
        (2997, 1),
        &[ah(2592, 3)],
    ),
    process(
        Group::Cloth,
        "Bolt of Silk Cloth",
        (4305, 1),
        &[ah(4306, 4)],
    ),
    process(Group::Cloth, "Bolt of Mageweave", (4339, 1), &[ah(4338, 5)]),
    process(
        Group::Cloth,
        "Bolt of Runecloth",
        (14048, 1),
        &[ah(14047, 5)],
    ),
    // Leather and hides.
    process(Group::Leather, "Light Leather", (2318, 1), &[ah(2934, 3)]),
    process(Group::Leather, "Medium Leather", (2319, 1), &[ah(2318, 4)]),
    process(Group::Leather, "Heavy Leather", (4234, 1), &[ah(2319, 5)]),
    process(Group::Leather, "Thick Leather", (4304, 1), &[ah(4234, 6)]),
    process(Group::Leather, "Rugged Leather", (8170, 1), &[ah(4304, 6)]),
    process(
        Group::Leather,
        "Cured Light Hide",
        (4231, 1),
        &[ah(783, 1), vendor(SALT, 1)],
    ),
    process(
        Group::Leather,
        "Cured Medium Hide",
        (4233, 1),
        &[ah(4232, 1), vendor(SALT, 1)],
    ),
    process(
        Group::Leather,
        "Cured Heavy Hide",
        (4236, 1),
        &[ah(4235, 1), vendor(SALT, 3)],
    ),
    process(
        Group::Leather,
        "Cured Thick Hide",
        (8172, 1),
        &[ah(8169, 1), ah(8150, 1)],
    ),
    process(
        Group::Leather,
        "Cured Rugged Hide",
        (15407, 2),
        &[ah(8171, 1), ah(15409, 1)],
    ),
    // Essences, three lesser to a greater and back, by using them (their item data says so).
    process(
        Group::Essences,
        "Lesser to Greater Magic Essence",
        (10939, 1),
        &[ah(10938, 3)],
    ),
    process(
        Group::Essences,
        "Greater to Lesser Magic Essence",
        (10938, 3),
        &[ah(10939, 1)],
    ),
    process(
        Group::Essences,
        "Lesser to Greater Astral Essence",
        (11082, 1),
        &[ah(10998, 3)],
    ),
    process(
        Group::Essences,
        "Greater to Lesser Astral Essence",
        (10998, 3),
        &[ah(11082, 1)],
    ),
    process(
        Group::Essences,
        "Lesser to Greater Mystic Essence",
        (11135, 1),
        &[ah(11134, 3)],
    ),
    process(
        Group::Essences,
        "Greater to Lesser Mystic Essence",
        (11134, 3),
        &[ah(11135, 1)],
    ),
    process(
        Group::Essences,
        "Lesser to Greater Nether Essence",
        (11175, 1),
        &[ah(11174, 3)],
    ),
    process(
        Group::Essences,
        "Greater to Lesser Nether Essence",
        (11174, 3),
        &[ah(11175, 1)],
    ),
    process(
        Group::Essences,
        "Lesser to Greater Eternal Essence",
        (16203, 1),
        &[ah(16202, 3)],
    ),
    process(
        Group::Essences,
        "Greater to Lesser Eternal Essence",
        (16202, 3),
        &[ah(16203, 1)],
    ),
    // Enchanting reagents.
    process(
        Group::Enchanting,
        "Dust to Motes",
        (247_786, 3),
        &[ah(10940, 1)],
    ),
    process(
        Group::Enchanting,
        "Enchanted Leather",
        (12810, 1),
        &[ah(8170, 1), ah(16202, 1)],
    ),
    process(
        Group::Enchanting,
        "Enchanted Thorium",
        (12655, 1),
        &[ah(12359, 1), ah(11176, 3)],
    ),
    // Alchemy reagents.
    Recipe {
        skill: Some(40),
        ..process(
            Group::Alchemy,
            "Cerulean Dye",
            (249_409, 1),
            &[ah(249_399, 2), vendor(EMPTY_VIAL, 1)],
        )
    },
    process(
        Group::Alchemy,
        "Magenta Dye",
        (249_430, 1),
        &[ah(249_424, 2), vendor(LEADED_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Viridian Dye",
        (249_431, 1),
        &[ah(249_274, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Sulfuric Acid",
        (249_410, 1),
        &[ah(249_391, 2), vendor(EMPTY_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Blackmouth Oil",
        (6370, 1),
        &[ah(6358, 2), vendor(EMPTY_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Fire Oil",
        (6371, 2),
        &[ah(6359, 2), vendor(EMPTY_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Stonescale Oil",
        (13423, 2),
        &[ah(13422, 1), vendor(LEADED_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Goblin Rocket Fuel",
        (9061, 2),
        &[ah(4625, 1), vendor(9260, 1), vendor(LEADED_VIAL, 1)],
    ),
    process(
        Group::Alchemy,
        "Ghost Dye",
        (9210, 2),
        &[ah(8845, 2), vendor(4342, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
];

/// The sum of `amounts`, when every one is known.
fn total(amounts: impl IntoIterator<Item = Option<u64>>) -> Option<u64> {
    amounts
        .into_iter()
        .try_fold(0u64, |sum, a| a.map(|a| sum.saturating_add(a)))
}

/// [`price`] from what's `on_sale` in a house, vendors' reagents at `vendor`'s price.
#[must_use]
pub fn price_on(
    recipe: &Recipe,
    on_sale: &crate::pricing::OnSale,
    vendor: impl Fn(u32) -> Option<u64>,
) -> Costing {
    price(
        recipe,
        |item, units| on_sale.buy(item, units),
        |item| on_sale.lowest(item),
        vendor,
    )
}

/// Every item `recipes` use or make, once, in order.
pub fn items<'a>(recipes: impl IntoIterator<Item = &'a Recipe>) -> Vec<u32> {
    let mut ids: Vec<u32> = recipes
        .into_iter()
        .flat_map(|r| std::iter::once(r.product).chain(r.reagents.iter().map(|g| g.item)))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The recipe that makes `product`, if it's one priced.
#[must_use]
pub fn recipe_for(product: u32) -> Option<&'static Recipe> {
    RECIPES.iter().find(|r| r.product == product)
}

/// The cooldown crafts, in [`RECIPES`]' order.
pub fn cooldowns() -> impl Iterator<Item = (&'static Recipe, Cooldown)> {
    RECIPES.iter().filter_map(|r| Some((r, r.cooldown()?)))
}

/// `group`'s processing recipes, in [`RECIPES`]' order.
pub fn processing(group: Group) -> impl Iterator<Item = &'static Recipe> {
    RECIPES
        .iter()
        .filter(move |r| r.kind == Kind::Processing(group))
}

/// The auction house's cut of a sale, in percent: Classic's 5% for a faction's own house. Not
/// verified on Forever.
pub const CUT_PERCENT: u64 = 5;

/// What a sale at `price` leaves after the house's cut, rounded up as the cut is rounded down.
/// Exact for any price: hundreds and the rest are cut apart, so nothing overflows.
#[must_use]
pub fn after_cut(price: u64) -> u64 {
    price - (price / 100 * CUT_PERCENT + price % 100 * CUT_PERCENT / 100)
}

/// One craft, priced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Costing {
    /// Each reagent with what the craft's count of it costs; `None` when it can't be bought
    /// (not enough on sale, or a vendor's price unknown).
    pub reagents: Vec<(Reagent, Option<u64>)>,
    /// All the reagents for one craft, when every one can be bought.
    pub cost: Option<u64>,
    /// What one craft's products sell for at the cheapest listing, before the house's cut.
    pub sells_for: Option<u64>,
    /// Buying the reagents and selling the product: what's left after the cut, less the cost.
    pub buying: Option<i64>,
    /// Crafting from reagents of your own instead of selling them (and buying the vendor's):
    /// the product's sale after the cut less what the reagents' sales would have left.
    pub own: Option<i64>,
}

/// Prices one craft of `recipe` in a house, as a crafter would deal there:
///
/// - `buy(item, units)`: what buying that many costs from the cheapest listing up (see
///   [`crate::pricing::buy`]), for the reagents bought at the auction house;
/// - `lowest(item)`: its cheapest listing, which the product sells at, and your own reagents
///   would have (matching it puts a listing first in line, see `docs/selling.md`);
/// - `vendor(item)`: what a vendor charges for one.
#[must_use]
pub fn price(
    recipe: &Recipe,
    buy: impl Fn(u32, u64) -> Option<u64>,
    lowest: impl Fn(u32) -> Option<u64>,
    vendor: impl Fn(u32) -> Option<u64>,
) -> Costing {
    let vendors = |r: &Reagent| vendor(r.item).map(|p| p.saturating_mul(r.count));
    let reagents: Vec<(Reagent, Option<u64>)> = recipe
        .reagents
        .iter()
        .map(|r| {
            let total = match r.source {
                Source::AuctionHouse => buy(r.item, r.count),
                Source::Vendor => vendors(r),
            };
            (*r, total)
        })
        .collect();
    let cost = total(reagents.iter().map(|&(_, t)| t));
    // Your own reagents would have sold at the cheapest listing, less the cut; the vendor's
    // cost the same either way.
    let forgone = total(recipe.reagents.iter().map(|r| match r.source {
        Source::AuctionHouse => lowest(r.item).map(|p| after_cut(p).saturating_mul(r.count)),
        Source::Vendor => vendors(r),
    }));
    let sells_for = lowest(recipe.product).map(|p| p.saturating_mul(recipe.makes));
    let net = sells_for.map(after_cut);
    let less = |a: Option<u64>, b: Option<u64>| {
        a.zip(b).map(|(a, b)| {
            i64::try_from(a).unwrap_or(i64::MAX) - i64::try_from(b).unwrap_or(i64::MAX)
        })
    };
    Costing {
        buying: less(net, cost),
        own: less(net, forgone),
        reagents,
        cost,
        sells_for,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn every_recipe_is_found_by_its_product_once() {
        for r in RECIPES {
            assert_eq!(recipe_for(r.product), Some(r));
            assert!(r.makes > 0 && !r.reagents.is_empty());
            assert!(
                r.reagents
                    .iter()
                    .all(|g| g.count > 0 && g.item != r.product)
            );
        }
        assert_eq!(recipe_for(2589), None);
    }

    #[test]
    fn every_group_has_recipes_and_says_who_makes_them() {
        for g in Group::ALL {
            assert!(processing(g).next().is_some(), "{g:?}");
        }
        assert_eq!(recipe_for(12360).unwrap().made_by(), "Alchemy 275");
        assert_eq!(recipe_for(3576).unwrap().made_by(), "Mining");
        assert_eq!(
            recipe_for(10939).unwrap().made_by(),
            "Anyone, by using the item"
        );
    }

    #[test]
    fn a_cooldowns_profit_is_shared_out_over_its_days() {
        let (_, mooncloth) = cooldowns().find(|(r, _)| r.product == 14342).unwrap();
        // Every 95 hours: 95g is 24g a day.
        assert_eq!(mooncloth.per_day(950_000), 240_000);
        assert_eq!(mooncloth.per_day(-95), -24);
        let (_, arcanite) = cooldowns().find(|(r, _)| r.product == 12360).unwrap();
        assert_eq!(arcanite.shared, Some("Transmute"));
        assert_eq!(arcanite.per_day(470), 240);
    }

    /// Prices from `(item, cheapest listing)` pairs, as if each had plenty on sale at it.
    fn flat(prices: &[(u32, u64)]) -> impl Fn(u32) -> Option<u64> + '_ {
        move |item| prices.iter().find(|&&(i, _)| i == item).map(|&(_, p)| p)
    }

    #[test]
    fn a_craft_is_priced_buying_or_using_your_own() {
        // Cerulean Dye at 93s 78c; Frilled Lichen at 42s, the vial 4c from a vendor.
        let dye = recipe_for(249_409).unwrap();
        let lowest = flat(&[(249_399, 4_200), (249_409, 9_378)]);
        let buy = |item, n: u64| lowest(item).map(|p| p * n);
        let c = price(dye, buy, &lowest, |_| Some(4));
        assert_eq!(c.cost, Some(8_404));
        assert_eq!(c.sells_for, Some(9_378));
        // 9,378 less the 5% cut (468) is 8,910.
        assert_eq!(c.buying, Some(8_910 - 8_404));
        // Two lichen would have left 3,990 each after the cut.
        assert_eq!(c.own, Some(8_910 - 2 * 3_990 - 4));
        assert_eq!(
            c.reagents,
            [(dye.reagents[0], Some(8_400)), (dye.reagents[1], Some(4))]
        );
    }

    #[test]
    fn reagents_cost_what_buying_them_from_the_cheapest_up_costs() {
        // Two Felcloth for Mooncloth: one left at 1g, the next at 3g. Your own would have sold
        // at the 1g listing.
        let mooncloth = recipe_for(14342).unwrap();
        let steps = crate::pricing::ladder([(10_000, 1), (30_000, 5)]);
        let buy = |_, n| crate::pricing::buy(&steps, n);
        let lowest = flat(&[(14256, 10_000), (14342, 100_000)]);
        let c = price(mooncloth, buy, lowest, |_| None);
        assert_eq!(c.cost, Some(40_000));
        assert_eq!(c.buying, Some(95_000 - 40_000));
        assert_eq!(c.own, Some(95_000 - 2 * 9_500));
    }

    #[test]
    fn a_price_missing_leaves_the_profit_unknown() {
        let mooncloth = recipe_for(14342).unwrap();
        let c = price(mooncloth, |_, _| None, flat(&[(14342, 100_000)]), |_| None);
        assert_eq!((c.cost, c.buying, c.own), (None, None, None));
        assert_eq!(c.sells_for, Some(100_000));
        let c = price(mooncloth, |_, n| Some(10 * n), |_| None, |_| None);
        assert_eq!((c.cost, c.buying), (Some(20), None));
    }

    #[test]
    fn a_loss_is_negative() {
        let arcanite = recipe_for(12360).unwrap();
        let c = price(
            arcanite,
            |_, n| Some(10_000 * n),
            |_| Some(10_000),
            |_| None,
        );
        assert_eq!(c.buying, Some(9_500 - 20_000));
    }

    proptest! {
        #[test]
        fn the_cut_is_five_percent_rounded_down_at_any_price(price in any::<u64>()) {
            let cut = u128::from(price) * u128::from(CUT_PERCENT) / 100;
            prop_assert_eq!(u128::from(after_cut(price)), u128::from(price) - cut);
        }

        #[test]
        fn absurd_prices_saturate_instead_of_overflowing(
            reagent in any::<u64>(),
            product in any::<u64>(),
        ) {
            for recipe in RECIPES {
                let c = price(recipe, |_, _| Some(reagent), |_| Some(product), |_| Some(reagent));
                prop_assert!(c.cost.is_some() && c.sells_for.is_some());
            }
        }
    }
}
