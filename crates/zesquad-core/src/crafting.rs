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
    /// A flask, potion, elixir or draught: what it costs to make, against what it sells for.
    Brew(Brew),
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

/// The Potions page's sections, in its order: Battle.net's categories of Alchemy recipes, and
/// First Aid's healing potions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brew {
    Flask,
    Healing,
    Recovery,
    Potion,
    Elixir,
    Draught,
}

impl Brew {
    pub const ALL: [Self; 6] = [
        Self::Flask,
        Self::Healing,
        Self::Recovery,
        Self::Potion,
        Self::Elixir,
        Self::Draught,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Flask => "Flasks",
            Self::Healing => "Healing potions",
            Self::Recovery => "Mana and recovery potions",
            Self::Potion => "Other potions",
            Self::Elixir => "Elixirs",
            Self::Draught => "Draughts",
        }
    }

    /// Its section's id.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::Flask => "flasks",
            Self::Healing => "healing",
            Self::Recovery => "recovery",
            Self::Potion => "potions",
            Self::Elixir => "elixirs",
            Self::Draught => "draughts",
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
            Kind::Processing(_) | Kind::Brew(_) => None,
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

/// A First Aid healing potion making one `product`.
const fn first_aid(name: &'static str, product: u32, reagents: &'static [Reagent]) -> Recipe {
    Recipe {
        profession: Some("First Aid"),
        ..brew(Brew::Healing, name, product, reagents)
    }
}

/// An Alchemy recipe in `brew`'s category, making one `product`.
const fn brew(
    brew: Brew,
    name: &'static str,
    product: u32,
    reagents: &'static [Reagent],
) -> Recipe {
    Recipe {
        name,
        product,
        makes: 1,
        profession: Some("Alchemy"),
        skill: None,
        reagents,
        kind: Kind::Brew(brew),
    }
}

const TRANSMUTE: Option<&str> = Some("Transmute");

// Vendors' reagents.
const SALT: u32 = 4289;
const EMPTY_VIAL: u32 = 3371;
const LEADED_VIAL: u32 = 3372;
const CRYSTAL_VIAL: u32 = 8925;
const IMBUED_VIAL: u32 = 18256;
const MILD_SPICES: u32 = 2678;
const HOT_SPICES: u32 = 2692;
const SOOTHING_SPICES: u32 = 3713;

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
    // Alchemy: Flasks.
    brew(
        Brew::Flask,
        "Flask of Petrification",
        13506,
        &[
            ah(13423, 30),
            ah(13465, 10),
            ah(13468, 1),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of the Titans",
        13510,
        &[
            ah(8846, 30),
            ah(13423, 10),
            ah(13468, 1),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Distilled Wisdom",
        13511,
        &[
            ah(13463, 30),
            ah(13467, 10),
            ah(13468, 1),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Supreme Power",
        13512,
        &[
            ah(13463, 30),
            ah(13465, 10),
            ah(13468, 1),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Chromatic Resistance",
        13513,
        &[
            ah(13467, 30),
            ah(13465, 10),
            ah(13468, 1),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Natural Accuracy",
        274_273,
        &[
            ah(248_822, 1),
            ah(248_821, 12),
            ah(13464, 9),
            vendor(IMBUED_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Natural Aggression",
        274_274,
        &[
            ah(248_822, 1),
            ah(248_821, 18),
            ah(13465, 6),
            vendor(IMBUED_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Natural Precision",
        274_275,
        &[
            ah(248_822, 1),
            ah(248_823, 12),
            ah(13463, 9),
            vendor(IMBUED_VIAL, 1),
        ],
    ),
    brew(
        Brew::Flask,
        "Flask of Natural Swiftness",
        274_276,
        &[
            ah(248_822, 1),
            ah(248_823, 18),
            ah(13467, 6),
            vendor(IMBUED_VIAL, 1),
        ],
    ),
    // First Aid: Healing Potions.
    first_aid(
        "Minor Healing Potion",
        118,
        &[ah(2447, 1), vendor(MILD_SPICES, 1), vendor(EMPTY_VIAL, 1)],
    ),
    first_aid(
        "Lesser Healing Potion",
        858,
        &[ah(2450, 1), vendor(MILD_SPICES, 2), vendor(EMPTY_VIAL, 1)],
    ),
    first_aid(
        "Healing Potion",
        929,
        &[ah(2453, 1), vendor(HOT_SPICES, 1), vendor(LEADED_VIAL, 1)],
    ),
    first_aid(
        "Greater Healing Potion",
        1710,
        &[ah(3357, 1), vendor(HOT_SPICES, 3), vendor(LEADED_VIAL, 1)],
    ),
    first_aid(
        "Superior Healing Potion",
        3928,
        &[
            ah(8838, 1),
            vendor(SOOTHING_SPICES, 1),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    first_aid(
        "Major Healing Potion",
        13446,
        &[
            ah(13464, 1),
            vendor(SOOTHING_SPICES, 3),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    // Alchemy: Recovery Potions' healing potions, which carry a debuff.
    brew(
        Brew::Healing,
        "Minor Discolored Healing Potion",
        4596,
        &[ah(2447, 1), ah(730, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Healing,
        "Lesser Discolored Healing Potion",
        247_239,
        &[ah(2450, 1), ah(730, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Healing,
        "Discolored Healing Potion",
        247_240,
        &[ah(2453, 1), ah(730, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Healing,
        "Greater Discolored Healing Potion",
        247_241,
        &[ah(3356, 1), ah(730, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Healing,
        "Superior Discolored Healing Potion",
        247_242,
        &[ah(8838, 1), ah(730, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Healing,
        "Major Discolored Healing Potion",
        241_650,
        &[ah(13466, 1), ah(730, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    // Alchemy: Recovery Potions.
    brew(
        Brew::Recovery,
        "Minor Mana Potion",
        2455,
        &[ah(785, 1), ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Minor Rejuvenation Potion",
        2456,
        &[ah(785, 2), ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Lesser Mana Potion",
        3385,
        &[ah(785, 1), ah(3820, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Mana Potion",
        3827,
        &[ah(3820, 1), ah(3356, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Greater Mana Potion",
        6149,
        &[ah(3358, 1), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Wildvine Potion",
        9144,
        &[ah(8153, 1), ah(8831, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Dreamless Sleep Potion",
        12190,
        &[ah(8831, 3), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Superior Mana Potion",
        13443,
        &[ah(8838, 2), ah(8839, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Major Mana Potion",
        13444,
        &[ah(13463, 3), ah(13467, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Recovery,
        "Major Rejuvenation Potion",
        18253,
        &[
            ah(10286, 1),
            ah(13464, 4),
            ah(13463, 4),
            vendor(IMBUED_VIAL, 1),
        ],
    ),
    brew(
        Brew::Recovery,
        "Greater Dreamless Sleep Potion",
        20002,
        &[ah(13463, 2), ah(13464, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    // Alchemy: Potions.
    brew(
        Brew::Potion,
        "Swiftness Potion",
        2459,
        &[ah(2452, 1), ah(2450, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Minor Magic Resistance Potion",
        3384,
        &[ah(785, 3), ah(3355, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Lesser Invisibility Potion",
        3823,
        &[ah(3818, 1), ah(3355, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Lesser Stoneshield Potion",
        4623,
        &[ah(3858, 1), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Free Action Potion",
        5634,
        &[ah(6370, 2), ah(3820, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Great Rage Potion",
        5633,
        &[ah(5637, 1), ah(3356, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Rage Potion",
        5631,
        &[ah(5635, 1), ah(2450, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Fire Protection Potion",
        6049,
        &[ah(4402, 1), ah(6371, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Frost Protection Potion",
        6050,
        &[ah(3819, 1), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Holy Protection Potion",
        6051,
        &[ah(2453, 1), ah(2452, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Nature Protection Potion",
        6052,
        &[ah(3357, 1), ah(3820, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Shadow Protection Potion",
        6048,
        &[ah(3369, 1), ah(3356, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Swim Speed Potion",
        6372,
        &[ah(2452, 1), ah(6370, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Oil of Immolation",
        8956,
        &[ah(4625, 1), ah(3821, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Restorative Potion",
        9030,
        &[ah(7067, 1), ah(3821, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Magic Resistance Potion",
        9036,
        &[ah(3358, 1), ah(8831, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Invisibility Potion",
        9172,
        &[ah(8845, 1), ah(8838, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Mighty Rage Potion",
        13442,
        &[ah(8846, 3), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Stoneshield Potion",
        13455,
        &[ah(13423, 3), ah(10620, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Purification Potion",
        13462,
        &[ah(13467, 2), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Fire Protection Potion",
        13457,
        &[ah(7068, 1), ah(13463, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Frost Protection Potion",
        13456,
        &[ah(7070, 1), ah(13463, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Nature Protection Potion",
        13458,
        &[ah(7067, 1), ah(13463, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Arcane Protection Potion",
        13461,
        &[ah(11176, 1), ah(13463, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Shadow Protection Potion",
        13459,
        &[ah(3824, 1), ah(13463, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Holy Protection Potion",
        13460,
        &[ah(7069, 1), ah(13463, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Limited Invulnerability Potion",
        3387,
        &[ah(8839, 2), ah(8845, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Living Action Potion",
        20008,
        &[
            ah(13467, 2),
            ah(13465, 2),
            ah(10286, 2),
            vendor(CRYSTAL_VIAL, 1),
        ],
    ),
    brew(
        Brew::Potion,
        "Minor Spellblasting Potion",
        250_932,
        &[ah(765, 1), ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Lesser Spellblasting Potion",
        250_933,
        &[ah(785, 1), ah(765, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Spellblasting Potion",
        250_934,
        &[ah(3355, 1), ah(3369, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Spellblasting Potion",
        250_935,
        &[ah(3356, 2), ah(3818, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Superior Spellblasting Potion",
        250_936,
        &[ah(3819, 2), ah(3358, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Major Spellblasting Potion",
        250_937,
        &[ah(13463, 2), ah(13465, 1), vendor(IMBUED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Minor Frenzy Potion",
        250_938,
        &[ah(2449, 1), ah(765, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Lesser Frenzy Potion",
        250_939,
        &[ah(2450, 1), ah(2449, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Frenzy Potion",
        250_940,
        &[ah(3818, 2), ah(2450, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Frenzy Potion",
        250_941,
        &[ah(4625, 3), ah(3818, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Superior Frenzy Potion",
        250_942,
        &[ah(8839, 3), ah(4625, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Major Frenzy Potion",
        250_943,
        &[ah(13466, 3), ah(8839, 2), vendor(IMBUED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Minor Mender's Potion",
        250_944,
        &[ah(785, 2), ah(2453, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Lesser Mender's Potion",
        250_945,
        &[ah(3356, 2), ah(3357, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Mender's Potion",
        250_946,
        &[ah(3819, 2), ah(4625, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Greater Mender's Potion",
        250_947,
        &[ah(8836, 2), ah(8831, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Superior Mender's Potion",
        250_948,
        &[ah(8838, 2), ah(8836, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Major Mender's Potion",
        250_949,
        &[ah(13463, 3), ah(8838, 1), vendor(IMBUED_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Potion of Venomous Blood",
        250_950,
        &[ah(8846, 3), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Caustic Smog Potion",
        250_951,
        &[ah(8845, 2), ah(3369, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Dragonfire Potion",
        250_953,
        &[ah(13465, 2), ah(4625, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Potion of Elemental Purging",
        250_954,
        &[ah(4625, 2), ah(3819, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Potion,
        "Potion of Beast Slaying",
        250_955,
        &[ah(8846, 2), ah(13466, 2), vendor(IMBUED_VIAL, 1)],
    ),
    // Alchemy: Elixirs.
    brew(
        Brew::Elixir,
        "Elixir of Minor Strength",
        2454,
        &[ah(2449, 1), ah(765, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Minor Fortitude",
        2458,
        &[ah(2449, 2), ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Wisdom",
        3383,
        &[ah(785, 1), ah(2450, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Potion of Poison Cleansing",
        3386,
        &[ah(1288, 1), ah(2453, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Lesser Troll's Blood Elixir",
        3388,
        &[ah(2453, 2), ah(2450, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Lesser Defense",
        3389,
        &[ah(3355, 1), ah(3820, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Lesser Agility",
        3390,
        &[ah(3355, 1), ah(2452, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Ogre Strength",
        3391,
        &[ah(2449, 1), ah(3356, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Minor Troll's Blood Elixir",
        3382,
        &[ah(2447, 1), ah(2449, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Minor Agility",
        2457,
        &[ah(2452, 1), ah(765, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Lesser Fortitude",
        3825,
        &[ah(3355, 1), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Troll's Blood Elixir",
        3826,
        &[ah(3357, 1), ah(2453, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Minor Defense",
        5997,
        &[ah(765, 1), ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Fire Power",
        6373,
        &[ah(6371, 2), ah(3356, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Giant Growth",
        6662,
        &[ah(6522, 1), ah(2449, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Agility",
        8949,
        &[ah(3820, 1), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Defense",
        8951,
        &[ah(3355, 1), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Arcane Elixir",
        9155,
        &[ah(8839, 1), ah(3821, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Greater Intellect",
        9179,
        &[ah(8839, 1), ah(3358, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Gift of Arthas",
        9088,
        &[ah(8836, 1), ah(8839, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Greater Agility",
        9187,
        &[ah(8838, 1), ah(3821, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Greater Strength",
        9206,
        &[ah(8838, 1), ah(8846, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Shadow Power",
        9264,
        &[ah(8845, 3), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Potion of Demon Slaying",
        9224,
        &[ah(8846, 1), ah(8845, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Greater Defense",
        13445,
        &[ah(13423, 2), ah(8838, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of the Sages",
        13447,
        &[ah(13463, 1), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Brute Force",
        13453,
        &[ah(8846, 2), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of the Mongoose",
        13452,
        &[ah(13465, 2), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Greater Arcane Elixir",
        13454,
        &[ah(13463, 3), ah(13465, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Frost Power",
        17708,
        &[ah(3819, 2), ah(3358, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Mageblood Elixir",
        20007,
        &[ah(13463, 1), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Major Troll's Blood Elixir",
        20004,
        &[ah(8846, 1), ah(13466, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Holy Power",
        21546,
        &[ah(6371, 3), ah(4625, 3), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Distilled Firewater",
        246_948,
        &[ah(3819, 4), ah(8846, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Minor Arcane Elixir",
        247_754,
        &[ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Minor Force",
        247_755,
        &[ah(765, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Cunning",
        250_328,
        &[ah(13463, 3), ah(8846, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of the Phalanx",
        250_329,
        &[ah(13464, 2), ah(8838, 4), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Minor Cleric's Elixir",
        250_330,
        &[ah(785, 2), ah(2453, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Lesser Cleric's Elixir",
        250_331,
        &[ah(3356, 2), ah(3357, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Cleric's Elixir",
        250_332,
        &[ah(3819, 2), ah(4625, 2), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Greater Cleric's Elixir",
        250_333,
        &[ah(8836, 3), ah(8831, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Fortitude",
        250_334,
        &[ah(3821, 4), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Greater Fortitude",
        250_335,
        &[ah(8838, 4), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Wicked Regeneration",
        250_336,
        &[ah(13464, 3), ah(13463, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of the Owl",
        250_337,
        &[ah(13463, 4), ah(13465, 2), vendor(IMBUED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Sages",
        250_338,
        &[ah(13463, 4), ah(13464, 2), vendor(IMBUED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Minor Mageblood Elixir",
        250_339,
        &[ah(785, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Lesser Mageblood Elixir",
        250_340,
        &[ah(3356, 3), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Greater Mageblood Elixir",
        250_341,
        &[ah(8839, 3), ah(8836, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Lesser Arcane Elixir",
        250_342,
        &[ah(3356, 4), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Nature Power",
        250_343,
        &[ah(13464, 4), ah(8838, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Minor Spirit",
        250_344,
        &[ah(2449, 2), ah(2447, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Lesser Spirit",
        250_345,
        &[ah(3355, 2), ah(785, 1), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Spirit",
        250_346,
        &[ah(3358, 3), ah(3356, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Greater Spirit",
        250_347,
        &[ah(8836, 3), ah(8831, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of the Whale",
        250_348,
        &[ah(13463, 3), ah(8846, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Strength",
        250_349,
        &[ah(3355, 3), ah(3821, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Ferocity",
        250_350,
        &[ah(8846, 3), ah(8845, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of the Grizzly",
        250_351,
        &[ah(8846, 3), ah(8839, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Lesser Intellect",
        250_353,
        &[ah(3356, 3), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Elixir,
        "Elixir of Intellect",
        250_354,
        &[ah(3358, 3), vendor(LEADED_VIAL, 1)],
    ),
    // Alchemy: Draughts.
    brew(
        Brew::Draught,
        "Draught of Tongues",
        2460,
        &[ah(2449, 2), ah(785, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Detect Lesser Invisibility",
        3828,
        &[ah(3358, 1), ah(3818, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Water Breathing",
        5996,
        &[ah(3820, 1), ah(6370, 2), vendor(EMPTY_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Water Walking",
        8827,
        &[ah(6370, 1), ah(3357, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Detect Undead",
        9154,
        &[ah(8836, 1), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Dream Vision",
        9197,
        &[ah(8831, 3), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Detect Demon",
        9233,
        &[ah(8846, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Catseye Draught",
        10592,
        &[ah(3821, 1), ah(3818, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Draught of Greater Water Breathing",
        18294,
        &[ah(7972, 1), ah(8831, 2), vendor(CRYSTAL_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Revealing Draught",
        250_326,
        &[ah(3818, 3), ah(3358, 1), vendor(LEADED_VIAL, 1)],
    ),
    brew(
        Brew::Draught,
        "Potion of Predatory Senses",
        250_327,
        &[ah(3818, 2), ah(3821, 2), vendor(LEADED_VIAL, 1)],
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

/// `brew`'s recipes, in [`RECIPES`]' order.
pub fn brews(brew: Brew) -> impl Iterator<Item = &'static Recipe> {
    RECIPES.iter().filter(move |r| r.kind == Kind::Brew(brew))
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
        for b in Brew::ALL {
            assert!(brews(b).next().is_some(), "{b:?}");
            assert!(brews(b).all(|r| r.makes == 1));
        }
        assert_eq!(recipe_for(13446).unwrap().made_by(), "First Aid");
        assert_eq!(recipe_for(247_240).unwrap().made_by(), "Alchemy");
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
