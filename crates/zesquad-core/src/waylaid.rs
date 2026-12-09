//! Waylaid crates: WoW: Forever's crates that drop from monsters and sell empty on the auction
//! house. Filled with any one of their bundles and handed in at a faction's supply camp, they
//! pay Merchant's Favor and a little silver. A filled crate binds, so only empty crates and
//! the materials trade: the cost of Favor is a crate and its cheapest bundle.

use crate::pricing::OnSale;

/// How far along a crate's goods are; it sets the Favor paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Apprentice,
    Journeyman,
    Expert,
    Artisan,
}

/// Whether a crate takes gathered goods (herbs, ore, cloth) or crafted ones (bolts, bars,
/// parts), which pay twice as much Favor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goods {
    Gathered,
    Crafted,
}

/// One way to fill a crate: `count` of `item`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bundle {
    pub item: u32,
    pub count: u64,
    /// As the crate's tooltip names it, for while the item's details aren't known.
    pub name: &'static str,
}

const fn b(item: u32, count: u64, name: &'static str) -> Bundle {
    Bundle { item, count, name }
}

/// A Waylaid crate and the bundles that fill it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crate {
    /// The empty crate's item.
    pub item: u32,
    /// Its name after `Waylaid Crate: `.
    pub name: &'static str,
    pub tier: Tier,
    pub goods: Goods,
    /// The level needed to use it.
    pub level: u8,
    pub bundles: &'static [Bundle],
}

/// Copper paid with each Favor: 2s 50c with 5, 5s with 10 and so on, as the guides report.
pub const COPPER_PER_FAVOR: u64 = 50;

impl Crate {
    /// The Favor a filled crate pays: 5, 10, 15 or 20 by tier, twice that for crafted goods.
    #[must_use]
    pub fn favor(&self) -> u64 {
        let base = match self.tier {
            Tier::Apprentice => 5,
            Tier::Journeyman => 10,
            Tier::Expert => 15,
            Tier::Artisan => 20,
        };
        match self.goods {
            Goods::Gathered => base,
            Goods::Crafted => base * 2,
        }
    }

    /// Whether its Favor is confirmed: the guides only report the Artisan crates'.
    #[must_use]
    pub fn confirmed(&self) -> bool {
        self.tier != Tier::Artisan
    }
}

/// A crate priced in one house.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filling {
    /// The cheapest bundle to buy and what buying it from the cheapest listings up costs;
    /// `None` when none is on sale in full.
    pub bundle: Option<(Bundle, u64)>,
    /// The empty crate's cheapest listing.
    pub empty: Option<u64>,
    /// Handing in your own: the bundle whose selling would bring least, and what selling it
    /// at its cheapest listing would leave after the cut. `None` when none is listed.
    pub own: Option<(Bundle, u64)>,
}

impl Filling {
    /// What a Favor costs filling `c`: the bundle, and the crate too when `buying_crate`,
    /// divided by its Favor, less the silver it pays back. `None` when something isn't on
    /// sale.
    #[must_use]
    pub fn per_favor(&self, c: &Crate, buying_crate: bool) -> Option<u64> {
        let (_, bundle) = self.bundle?;
        let empty = if buying_crate { self.empty? } else { 0 };
        Some(each_favor(c, bundle + empty))
    }

    /// What a Favor costs handing in `c` and a bundle you have instead of selling them: what
    /// selling both at their cheapest listings would leave after the cut (nothing for a crate
    /// not listed), divided and paid back as [`Self::per_favor`]. `None` when no bundle is
    /// listed to put a price on.
    #[must_use]
    pub fn instead_of_selling(&self, c: &Crate) -> Option<u64> {
        let (_, bundle) = self.own?;
        let empty = self.empty.map_or(0, crate::crafting::after_cut);
        Some(each_favor(c, bundle + empty))
    }
}

/// `copper` spread over `c`'s Favor, less what each pays back.
fn each_favor(c: &Crate, copper: u64) -> u64 {
    copper.div_ceil(c.favor()).saturating_sub(COPPER_PER_FAVOR)
}

/// Prices filling `c` from what's `on_sale`.
#[must_use]
pub fn fill(c: &Crate, on_sale: &OnSale) -> Filling {
    let bundle = c
        .bundles
        .iter()
        .filter_map(|b| on_sale.buy(b.item, b.count).map(|cost| (*b, cost)))
        .min_by_key(|&(b, cost)| (cost, b.item));
    let own = c
        .bundles
        .iter()
        .filter_map(|b| {
            let each = crate::crafting::after_cut(on_sale.lowest(b.item)?);
            Some((*b, each * b.count))
        })
        .min_by_key(|&(b, value)| (value, b.item));
    Filling {
        bundle,
        empty: on_sale.lowest(c.item),
        own,
    }
}

/// Every item priced: the crates and their bundles' materials.
#[must_use]
pub fn items() -> Vec<u32> {
    let mut ids: Vec<u32> = CRATES
        .iter()
        .flat_map(|c| std::iter::once(c.item).chain(c.bundles.iter().map(|b| b.item)))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Every crate, as Battle.net's item data has them (static-forever-eu, 2026-12-08): each
/// crate's "Stock Crate" spell lists its bundles.
pub const CRATES: &[Crate] = &[
    Crate {
        item: 248_682,
        name: "Apprentice Herbs",
        tier: Tier::Apprentice,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[
            b(2447, 20, "Peacebloom"),
            b(765, 20, "Silverleaf"),
            b(2449, 10, "Earthroot"),
            b(785, 10, "Mageroyal"),
            b(2450, 10, "Briarthorn"),
        ],
    },
    Crate {
        item: 248_683,
        name: "Apprentice Ore",
        tier: Tier::Apprentice,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[b(2770, 20, "Copper Ore"), b(2771, 20, "Tin Ore")],
    },
    Crate {
        item: 248_684,
        name: "Apprentice Textiles",
        tier: Tier::Apprentice,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[b(2589, 40, "Linen Cloth"), b(2318, 20, "Light Leather")],
    },
    Crate {
        item: 248_685,
        name: "Apprentice Curiosities",
        tier: Tier::Apprentice,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[
            b(10940, 20, "Strange Dust"),
            b(10939, 4, "Greater Magic Essence"),
            b(10978, 6, "Small Glimmering Shard"),
            b(11084, 2, "Large Glimmering Shard"),
        ],
    },
    Crate {
        item: 248_686,
        name: "Journeyman Herbs",
        tier: Tier::Journeyman,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[
            b(3820, 10, "Stranglekelp"),
            b(2453, 10, "Bruiseweed"),
            b(3355, 10, "Wild Steelbloom"),
            b(3369, 10, "Grave Moss"),
            b(3356, 10, "Kingsblood"),
        ],
    },
    Crate {
        item: 248_687,
        name: "Journeyman Ore",
        tier: Tier::Journeyman,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[b(2775, 10, "Silver Ore"), b(2772, 20, "Iron Ore")],
    },
    Crate {
        item: 248_688,
        name: "Journeyman Textiles",
        tier: Tier::Journeyman,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[
            b(2592, 20, "Wool Cloth"),
            b(4306, 40, "Silk Cloth"),
            b(2319, 20, "Medium Leather"),
        ],
    },
    Crate {
        item: 248_689,
        name: "Journeyman Curiosities",
        tier: Tier::Journeyman,
        goods: Goods::Gathered,
        level: 10,
        bundles: &[
            b(11083, 20, "Soul Dust"),
            b(11082, 4, "Greater Astral Essence"),
            b(11138, 6, "Small Glowing Shard"),
            b(11139, 2, "Large Glowing Shard"),
        ],
    },
    Crate {
        item: 248_690,
        name: "Earthly Expert Herbs",
        tier: Tier::Expert,
        goods: Goods::Gathered,
        level: 20,
        bundles: &[
            b(3357, 20, "Liferoot"),
            b(3818, 10, "Fadeleaf"),
            b(3821, 10, "Goldthorn"),
            b(3358, 10, "Khadgar's Whisker"),
        ],
    },
    Crate {
        item: 248_691,
        name: "Flowering Expert Herbs",
        tier: Tier::Expert,
        goods: Goods::Gathered,
        level: 20,
        bundles: &[
            b(3819, 10, "Wintersbite"),
            b(4625, 10, "Firebloom"),
            b(8831, 20, "Purple Lotus"),
            b(8836, 10, "Arthas' Tears"),
        ],
    },
    Crate {
        item: 248_692,
        name: "Expert Ore",
        tier: Tier::Expert,
        goods: Goods::Gathered,
        level: 20,
        bundles: &[b(2776, 10, "Gold Ore"), b(3858, 20, "Mithril Ore")],
    },
    Crate {
        item: 248_693,
        name: "Expert Textiles",
        tier: Tier::Expert,
        goods: Goods::Gathered,
        level: 20,
        bundles: &[b(4338, 40, "Mageweave Cloth"), b(4234, 20, "Heavy Leather")],
    },
    Crate {
        item: 248_694,
        name: "Expert Curiosities",
        tier: Tier::Expert,
        goods: Goods::Gathered,
        level: 20,
        bundles: &[
            b(11137, 20, "Vision Dust"),
            b(11135, 4, "Greater Mystic Essence"),
            b(11177, 6, "Small Radiant Shard"),
            b(11178, 2, "Large Radiant Shard"),
        ],
    },
    Crate {
        item: 248_695,
        name: "Earthly Artisan Herbs",
        tier: Tier::Artisan,
        goods: Goods::Gathered,
        level: 35,
        bundles: &[
            b(13464, 10, "Golden Sansam"),
            b(8838, 20, "Sungrass"),
            b(8839, 10, "Blindweed"),
            b(8845, 10, "Ghost Mushroom"),
            b(8846, 10, "Gromsblood"),
        ],
    },
    Crate {
        item: 248_696,
        name: "Flowering Artisan Herbs",
        tier: Tier::Artisan,
        goods: Goods::Gathered,
        level: 35,
        bundles: &[
            b(13463, 20, "Dreamfoil"),
            b(13465, 20, "Mountain Silversage"),
            b(13466, 20, "Plaguebloom"),
            b(13467, 20, "Icecap"),
        ],
    },
    Crate {
        item: 248_697,
        name: "Artisan Ore",
        tier: Tier::Artisan,
        goods: Goods::Gathered,
        level: 35,
        bundles: &[
            b(7911, 10, "Truesilver Ore"),
            b(10620, 20, "Thorium Ore"),
            b(11370, 20, "Dark Iron Ore"),
        ],
    },
    Crate {
        item: 248_698,
        name: "Artisan Textiles",
        tier: Tier::Artisan,
        goods: Goods::Gathered,
        level: 35,
        bundles: &[
            b(14047, 40, "Runecloth"),
            b(4304, 20, "Thick Leather"),
            b(8170, 20, "Rugged Leather"),
        ],
    },
    Crate {
        item: 248_699,
        name: "Artisan Curiosities",
        tier: Tier::Artisan,
        goods: Goods::Gathered,
        level: 35,
        bundles: &[
            b(11176, 20, "Dream Dust"),
            b(11175, 4, "Greater Nether Essence"),
            b(14343, 6, "Small Brilliant Shard"),
            b(14344, 2, "Large Brilliant Shard"),
        ],
    },
    Crate {
        item: 248_702,
        name: "Apprentice Fabrics",
        tier: Tier::Apprentice,
        goods: Goods::Crafted,
        level: 10,
        bundles: &[
            b(4231, 2, "Cured Light Hide"),
            b(2996, 20, "Bolt of Linen Cloth"),
        ],
    },
    Crate {
        item: 248_703,
        name: "Apprentice Ingots",
        tier: Tier::Apprentice,
        goods: Goods::Crafted,
        level: 10,
        bundles: &[
            b(2840, 20, "Copper Bar"),
            b(3576, 20, "Tin Bar"),
            b(2841, 10, "Bronze Bar"),
        ],
    },
    Crate {
        item: 248_704,
        name: "Apprentice Parts",
        tier: Tier::Apprentice,
        goods: Goods::Crafted,
        level: 10,
        bundles: &[
            b(4359, 16, "Handful of Copper Bolts"),
            b(4361, 16, "Copper Tube"),
            b(4363, 4, "Copper Modulator"),
        ],
    },
    Crate {
        item: 248_705,
        name: "Journeyman Fabrics",
        tier: Tier::Journeyman,
        goods: Goods::Crafted,
        level: 10,
        bundles: &[
            b(2997, 6, "Bolt of Woolen Cloth"),
            b(4305, 10, "Bolt of Silk Cloth"),
            b(4233, 2, "Cured Medium Hide"),
        ],
    },
    Crate {
        item: 248_706,
        name: "Journeyman Ingots",
        tier: Tier::Journeyman,
        goods: Goods::Crafted,
        level: 10,
        bundles: &[b(2842, 10, "Silver Bar"), b(3575, 20, "Iron Bar")],
    },
    Crate {
        item: 248_707,
        name: "Journeyman Parts",
        tier: Tier::Journeyman,
        goods: Goods::Crafted,
        level: 10,
        bundles: &[
            b(4371, 8, "Bronze Tube"),
            b(4375, 7, "Whirring Bronze Gizmo"),
            b(4382, 4, "Bronze Framework"),
            b(10558, 45, "Gold Power Core"),
        ],
    },
    Crate {
        item: 248_708,
        name: "Expert Fabrics",
        tier: Tier::Expert,
        goods: Goods::Crafted,
        level: 20,
        bundles: &[
            b(4339, 8, "Bolt of Mageweave"),
            b(4236, 2, "Cured Heavy Hide"),
        ],
    },
    Crate {
        item: 248_709,
        name: "Expert Ingots",
        tier: Tier::Expert,
        goods: Goods::Crafted,
        level: 20,
        bundles: &[
            b(3860, 20, "Mithril Bar"),
            b(3859, 15, "Steel Bar"),
            b(3577, 10, "Gold Bar"),
        ],
    },
    Crate {
        item: 248_710,
        name: "Expert Parts",
        tier: Tier::Expert,
        goods: Goods::Crafted,
        level: 20,
        bundles: &[
            b(4387, 8, "Iron Strut"),
            b(10559, 5, "Mithril Tube"),
            b(10560, 12, "Unstable Trigger"),
            b(10561, 5, "Mithril Casing"),
        ],
    },
    Crate {
        item: 248_711,
        name: "Artisan Fabrics",
        tier: Tier::Artisan,
        goods: Goods::Crafted,
        level: 35,
        bundles: &[
            b(14048, 8, "Bolt of Runecloth"),
            b(8172, 2, "Cured Thick Hide"),
        ],
    },
    Crate {
        item: 248_712,
        name: "Artisan Ingots",
        tier: Tier::Artisan,
        goods: Goods::Crafted,
        level: 35,
        bundles: &[
            b(11371, 2, "Dark Iron Bar"),
            b(6037, 10, "Truesilver Bar"),
            b(12359, 20, "Thorium Bar"),
        ],
    },
    Crate {
        item: 248_713,
        name: "Artisan Parts",
        tier: Tier::Artisan,
        goods: Goods::Crafted,
        level: 35,
        bundles: &[
            b(15994, 5, "Thorium Widget"),
            b(18631, 5, "Truesilver Transformer"),
            b(16000, 2, "Thorium Tube"),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sales::Listing;

    fn listing(item: u32, quantity: u64, unit_price: u64) -> Listing {
        Listing {
            id: u64::from(item) * 1_000 + unit_price,
            item,
            quantity,
            unit_price: Some(unit_price),
            time_left: crate::sales::TimeLeft::default(),
            commodity: true,
        }
    }

    fn apprentice_herbs() -> &'static Crate {
        CRATES.iter().find(|c| c.item == 248_682).unwrap()
    }

    #[test]
    fn favor_doubles_for_crafted_goods() {
        let favor = |name: &str| CRATES.iter().find(|c| c.name == name).unwrap().favor();
        assert_eq!(favor("Apprentice Herbs"), 5);
        assert_eq!(favor("Apprentice Fabrics"), 10);
        assert_eq!(favor("Expert Ingots"), 30);
        assert_eq!(favor("Artisan Parts"), 40);
    }

    #[test]
    fn every_crate_is_listed_once() {
        assert_eq!(CRATES.len(), 30);
        let mut ids: Vec<u32> = CRATES.iter().map(|c| c.item).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 30);
        assert!(CRATES.iter().all(|c| !c.bundles.is_empty()));
    }

    #[test]
    fn a_crate_is_filled_with_its_cheapest_bundle() {
        // 20 Peacebloom: 10 at 1s and 15 at 3s cost 25s; 10 Earthroot at 2s, 20s; the rest
        // aren't on sale in full.
        let on_sale = OnSale::of(
            &[
                listing(2447, 10, 100),
                listing(2447, 15, 300),
                listing(2449, 10, 200),
                listing(765, 5, 1),
                listing(248_682, 1, 1_000),
            ],
            &items(),
        );
        let c = apprentice_herbs();
        let f = fill(c, &on_sale);
        assert_eq!(
            f.bundle.map(|(b, cost)| (b.name, cost)),
            Some(("Earthroot", 2_000))
        );
        assert_eq!(f.empty, Some(1_000));
        // 20s for 5 Favor is 4s each, less the 50c paid back; 30s with the crate.
        assert_eq!(f.per_favor(c, false), Some(350));
        assert_eq!(f.per_favor(c, true), Some(550));
        // Your own: 20 Silverleaf would sell for 20c (the cut on 1c rounds to nothing), the
        // least to give up, and the crate for 9s 50c: 9s 70c for 5 Favor is 1s 94c each,
        // less 50c.
        assert_eq!(
            f.own.map(|(b, value)| (b.name, value)),
            Some(("Silverleaf", 20))
        );
        assert_eq!(f.instead_of_selling(c), Some(144));
    }

    #[test]
    fn nothing_on_sale_has_no_price() {
        let on_sale = OnSale::of(&[listing(248_682, 1, 1_000)], &items());
        let c = apprentice_herbs();
        let f = fill(c, &on_sale);
        assert_eq!(f.bundle, None);
        assert_eq!(f.per_favor(c, true), None);
    }
}
