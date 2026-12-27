use serde_json::Value;

use crate::support::*;

/// Items as Forever's item data has them: the id, name, trade good subclass and data.
async fn know_items(items: &[(u32, &str, Option<u32>, Value)]) {
    for (id, name, subclass, document) in items {
        db::know_item(*id, name, *subclass, document.clone()).await;
    }
}

#[laravel::test]
async fn the_auction_overview_says_what_cooldown_crafts_make(app: Application) {
    // Mooncloth (14342) from two Felcloth (14256): 85s profit on Horde PvP after the 5% cut,
    // 45c on Alliance PvP. Legionite (251290 from 251291 and 248819) loses 50s. Arcanite's crystal isn't on
    // sale, so it isn't shown.
    for (house, items) in [
        (113, vec![(14256, 10_000), (14342, 30_000)]),
        (
            110,
            vec![
                (14256, 10_000),
                (14342, 21_100),
                (251_291, 10_000),
                (248_819, 14_000),
                (251_290, 20_000),
                (12359, 5_000),
                (12360, 400_000),
            ],
        ),
    ] {
        auctions::seed_house(house, &items).await;
    }

    let crafts = |page: String| {
        let lists = overview_lists(&page);
        let (_, rows) = lists.iter().find(|(t, _)| t == "Cooldown crafts").unwrap();
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    };

    // Nothing picked yet: the first house, Alliance PvP, and a way to pick on the cooldowns page.
    let page = app.page("/auctions").await;
    assert!(page.contains(r#"<meta property="og:title" content="Auction house">"#));
    assert!(
        page.contains("in Alliance PvP: the first of these houses until you pick one"),
        "{page}"
    );
    assert!(page.contains(
        r#"<a href="/auctions/cooldowns?region=eu&amp;faction=alliance&amp;ruleset=pvp">"#
    ));
    assert_eq!(
        crafts(page),
        "Item 14342from 2 × Item 14256 2g 2g 11s 45c \
         Item 251290from Item 251291, Item 248819 2g 40s 2g −50s"
    );

    // The house picked last on an auction page: Horde PvP, where Legionite isn't on sale.
    let app = &app;
    let with_house = |path: &'static str| async move {
        let r = app.get(path).header("cookie", "zesquad_house=eu-113").await;
        r.text()
    };
    let page = with_house("/auctions").await;
    assert!(page.contains("in Horde PvP: the house you picked last."));
    assert_eq!(crafts(page), "Item 14342from 2 × Item 14256 2g 3g 85s");

    // Unless the overview is filtered to other houses: then the first of those.
    let page = with_house("/auctions?faction=alliance").await;
    assert!(crafts(page).starts_with("Item 14342from 2 × Item 14256 2g 2g 11s 45c"));
}

#[laravel::test]
async fn the_waylaid_page_prices_a_favor_from_each_crate(app: Application) {
    // Horde PvP: an empty Apprentice Herbs crate at 10s, and 10 Earthroot at 2s each fill it
    // (Peacebloom is cheaper, but 10 aren't the 20 it takes). 10 Bronze Bars at 3s fill an
    // Apprentice Ingots crate, which isn't on sale.
    auctions::seed_house(
        113,
        &[(248_682, 1_000), (2449, 200), (2447, 100), (2841, 300)],
    )
    .await;

    let page = app
        .page("/auctions/waylaid?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(picked_pages(&page), ["Waylaid crates"]);
    let rows: Vec<String> = page
        .split("<tbody>")
        .nth(1)
        .unwrap()
        .split("<tr>")
        .skip(1)
        .map(|r| text_of(r).split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(rows.len(), 30);
    // Buying the crate too: 30s for 5 Favor is 6s each, less the 50c each pays back.
    assert_eq!(
        rows[0],
        "Waylaid Crate: Apprentice Herbs Level 10 · fill with 20 Peacebloom or 20 Silverleaf \
         or 10 Earthroot or 10 Mageroyal or 10 Briarthorn 5 10 s 20 s 10 Earthroot 3 s 50 c \
         5 s 50 c"
    );
    // No crate on sale: after those that have one.
    assert!(
        rows[1].ends_with("10 not on sale 30 s 10 Bronze Bar 2 s 50 c —"),
        "{}",
        rows[1]
    );
    assert!(
        rows[29].contains("not on sale not on sale — —"),
        "{}",
        rows[29]
    );
    assert!(
        page.contains(r#"<meta property="og:title" content="Waylaid crates: Horde PvP, Europe">"#)
    );
    // Sorted by a header: the bundle alone puts Herbs (20s) before Ingots (30s); a Favor in a
    // crate found puts Ingots (2s 50c) before Herbs (3s 50c); the crate, Apprentice first and
    // by name. The house links keep the sort.
    let names = |page: &str| -> Vec<String> {
        page.split("<tbody>")
            .nth(1)
            .unwrap()
            .split("<tr>")
            .skip(1)
            .map(|r| {
                let r = &r[r.find("Waylaid Crate: ").unwrap() + 15..];
                r[..r.find('<').unwrap()].to_owned()
            })
            .collect()
    };
    let sorted = |by: &'static str| {
        let app = &app;
        async move {
            app.page(&format!(
                "/auctions/waylaid?region=eu&faction=horde&ruleset=pvp&sort={by}"
            ))
            .await
        }
    };
    let page = sorted("bundle").await;
    assert_eq!(names(&page)[..2], ["Apprentice Herbs", "Apprentice Ingots"]);
    assert!(page.contains(r#"<th class="num" aria-sort="ascending"><a href="/auctions/waylaid?region=eu&amp;faction=horde&amp;ruleset=pvp&amp;sort=bundle">"#));
    assert!(page.contains(
        r#"href="/auctions/waylaid?region=eu&amp;faction=alliance&amp;ruleset=pvp&amp;sort=bundle""#
    ));
    let page = sorted("found").await;
    assert_eq!(names(&page)[..2], ["Apprentice Ingots", "Apprentice Herbs"]);
    let page = sorted("crate").await;
    assert_eq!(
        names(&page)[..3],
        [
            "Apprentice Curiosities",
            "Apprentice Fabrics",
            "Apprentice Herbs"
        ]
    );
    assert_eq!(names(&page)[29], "Flowering Artisan Herbs");
}

#[laravel::test]
async fn a_favor_paying_back_more_than_it_costs_shows_the_silver_left_over(app: Application) {
    // Horde PvP: 2 Large Glimmering Shards at 1c fill an Apprentice Curiosities crate for 1c a
    // Favor, 49c less than each pays back; 10 Earthroot at 2s fill an Apprentice Herbs crate
    // for 3s 50c a Favor.
    auctions::seed_house(113, &[(11084, 1), (2449, 200)]).await;

    for sort in ["", "&sort=found", "&sort=bundle"] {
        let page = app
            .page(&format!(
                "/auctions/waylaid?region=eu&faction=horde&ruleset=pvp{sort}"
            ))
            .await;
        let rows: Vec<String> = page
            .split("<tbody>")
            .nth(1)
            .unwrap()
            .split("<tr>")
            .skip(1)
            .map(|r| text_of(r).split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        // The gain sorts before any cost.
        assert!(
            rows[0].ends_with("5 not on sale 2 c 2 Large Glimmering Shard + 49 c back —"),
            "{sort}: {}",
            rows[0]
        );
        assert!(rows[1].contains("Apprentice Herbs"), "{sort}: {}", rows[1]);
        assert!(page.contains(r#"<td class="num up">+<span class="money">"#));
    }
}

#[laravel::test]
async fn the_potions_page_prices_each_brew_in_its_section(app: Application) {
    know_items(&[
        (13463, "Dreamfoil", None, json!({})),
        (13467, "Icecap", None, json!({})),
        (8925, "Crystal Vial", None, json!({"purchase_price": 400})),
        (3371, "Empty Vial", None, json!({"purchase_price": 4})),
    ])
    .await;
    // Horde PvP: a Major Mana Potion from 3 Dreamfoil at 20s, 2 Icecap at 30s and a vendor's
    // 4s Crystal Vial sells at 2g. A Minor Mana Potion's Mageroyal and Peacebloom are on sale
    // but not the potion. A Flask of the Titans is, but not 30 Gromsblood or a Black Lotus.
    auctions::seed_house(
        113,
        &[
            (13463, 2_000),
            (13467, 3_000),
            (13444, 20_000),
            (785, 100),
            (2447, 50),
            (13510, 500_000),
            (8846, 100),
        ],
    )
    .await;

    let page = app
        .page("/auctions/potions?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert_eq!(picked_pages(&page), ["Potions"]);
    assert!(page.contains(r#"<meta property="og:title" content="Potions: Horde PvP, Europe">"#));
    // The Major Mana Potion costs 1g 24s and sells for 1g 90s after the cut: 66s buying the
    // herbs, 72s over selling them (each would have left 95% of its price). The Minor Mana
    // Potion and Minor Rejuvenation Potion can be made but not sold here: after, cheapest
    // first.
    let recovery = section_text(&page, r#"<section class="overview-list" id="recovery">"#);
    assert!(
        recovery.contains(
            "Bought Major Mana Potion from 3 × Dreamfoil, 2 × Icecap, Crystal Vial (vendor) · \
             Alchemy 1 g 24 s 2 g 72 s 66 s Minor Mana Potion"
        ),
        "{recovery}"
    );
    assert!(
        recovery.contains(
            "Minor Mana Potion from Item 785, Item 2447, Empty Vial (vendor) · \
             Alchemy 1 s 54 c not on sale — — Minor Rejuvenation Potion"
        ),
        "{recovery}"
    );
    assert!(
        recovery.ends_with("8 more have neither their reagents nor their result on sale here."),
        "{recovery}"
    );
    // A flask on sale whose reagents aren't: its price, but no cost.
    let flasks = section_text(&page, r#"<section class="overview-list" id="flasks">"#);
    assert!(
        flasks.contains(
            "Flask of the Titans from 30 × Item 8846, 10 × Item 13423, Item 13468, \
             Crystal Vial (vendor) · Alchemy not on sale 50 g — —"
        ),
        "{flasks}"
    );
    assert!(page.contains(r##"<a class="segment" href="#flasks">Flasks</a>"##));
}

#[laravel::test]
async fn the_cooldowns_page_prices_each_craft_in_the_house_picked(app: Application) {
    know_items(&[
        (14342, "Mooncloth", None, json!({})),
        (14256, "Felcloth", None, json!({})),
    ])
    .await;
    // Mooncloth from two Felcloth at 1g: 3g on Horde PvP. Arcanite's bar and crystal are on
    // sale there too, but not the bar it makes.
    auctions::seed_house(
        113,
        &[
            (14256, 10_000),
            (14342, 30_000),
            (12359, 5_000),
            (12363, 600_000),
        ],
    )
    .await;
    // Horde PvE's last snapshot is eight days old: not a price now.
    let old = db::now() - 8 * 24 * 3_600;
    auctions::seed_house_at(114, old, &[(14256, 10_000), (14342, 30_000)]).await;

    // Nothing picked yet: the region's first house, Alliance PvP, never collected here, and
    // the page asks for the visitor's house.
    let page = app.page("/auctions/cooldowns").await;
    assert_eq!(picked_pages(&page), ["Cooldowns"]);
    assert_eq!(picked(&page), ["Europe", "Alliance PvP"]);
    assert!(page.contains("Pick the house you trade in"));
    assert!(page.contains("No prices from the Alliance PvP house in the last 7 days"));
    // A link to it previews as the page and its house, not as the site.
    assert!(
        page.contains(r#"<meta property="og:title" content="Cooldowns: Alliance PvP, Europe">"#)
    );
    assert!(page.contains(
        "<meta property=\"og:description\" content=\"What each cooldown craft makes in \
         Alliance PvP, Europe, buying"
    ));

    // Horde PvP, picked in the link: remembered.
    let response = app
        .get("/auctions/cooldowns?region=eu&faction=horde&ruleset=pvp")
        .await;
    response.assert_cookie("zesquad_house", "eu-113");
    let page = response.text();
    assert_eq!(picked(&page), ["Europe", "Horde PvP"]);
    assert!(!page.contains("Pick the house you trade in"));
    let table = {
        let at = page.find(r#"<table class="data market decide">"#).unwrap();
        let table = &page[at..at + page[at..].find("</table>").unwrap()];
        text_of(table)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Mooncloth first, as it pays: 3g less the 5% cut is 2g 85s. Your own Felcloth would
    // have left 95s each: 95s, 24s a day over 95 hours. Bought at 1g each: 85s, 21s 47c.
    // Arcanite's bar isn't on sale, so it can't be priced and goes last.
    assert!(
        table.starts_with(
            "Craft Reagents Sells for Profit over selling your reagents Vs selling Profit, buying them Bought \
             Mooncloth Tailoring 250 · from 2 × Felcloth, every 95 hours 2 g 3 g \
             95 s 24 s a day 85 s 21 s 47 c a day"
        ),
        "{table}"
    );
    assert!(
        table.contains("every 47 hours, shared with Transmute: Legionite"),
        "{table}"
    );
    let arcanite = table.find("Transmute: Arcanite").unwrap();
    assert!(
        table[arcanite..].contains("60 g 50 s not on sale — —"),
        "{table}"
    );
    // An item opens on the house shown.
    assert!(page.contains(r#"href="/auctions/items/14342?region=eu&amp;house=113""#));
    // The links to the other pages keep it.
    assert!(
        page.contains(r#"href="/auctions/processing?region=eu&amp;faction=horde&amp;ruleset=pvp""#)
    );

    // Remembered from the cookie.
    let page = app
        .get("/auctions/cooldowns")
        .header("cookie", "zesquad_house=eu-113")
        .await
        .text();
    assert_eq!(picked(&page), ["Europe", "Horde PvP"]);
    // An old snapshot isn't now.
    let page = app
        .page("/auctions/cooldowns?region=eu&faction=horde&ruleset=pve")
        .await;
    assert!(page.contains("No prices from the Horde PvE house in the last 7 days"));
    // From the overview.
    let page = app.page("/auctions").await;
    assert_eq!(picked_pages(&page), ["Overview"]);
    assert!(page.contains(r#"href="/auctions/cooldowns?region=eu""#));
}

#[laravel::test]
async fn a_craft_costs_the_same_on_its_item_page_and_the_cooldowns_page(app: Application) {
    // Arcane Crystals: 37 at 15g and ten at 25g, so the median says 25g, but a transmute
    // needs only one and can have it for 15g. A Thorium Bar at 1g, the Arcanite Bar at 32g.
    let now = db::now();
    auctions::seed_house(111, &[(12359, 10_000), (12363, 250_000), (12360, 320_000)]).await;
    auctions::seed_listings(111, now, &[(12363, 150_000, 37)]).await;

    // 32g less the 5% cut is 30g 40s, 14g 40s more than the 16g of reagents.
    let profit = "14 g 40 s";
    let page = app
        .page("/auctions/cooldowns?region=eu&faction=alliance&ruleset=pve")
        .await;
    let row = {
        let at = page.find("Transmute: Arcanite</a>").expect("arcanite");
        let row = &page[at..at + page[at..].find("</tr>").unwrap()];
        text_of(row)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(row.contains("16 g 32 g"), "{row}");
    assert!(row.contains(profit), "{row}");
    let page = app.page("/auctions/items/12360?region=eu&house=111").await;
    let panel = &page[page.find(r#"<section class="panel crafting">"#).unwrap()..];
    let panel = text_of(&panel[..panel.find("</section>").unwrap()])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        panel.contains(&format!("Profit buying the reagents {profit}")),
        "{panel}"
    );
}

#[laravel::test]
async fn the_processing_page_says_whether_processing_pays(app: Application) {
    know_items(&[
        (2589, "Linen Cloth", Some(5), json!({})),
        (2996, "Bolt of Linen Cloth", Some(5), json!({})),
        (783, "Light Hide", Some(6), json!({})),
        (4231, "Cured Light Hide", Some(6), json!({})),
        (4289, "Salt", None, json!({"purchase_price": 50})),
    ])
    .await;
    auctions::seed_house(110, &[(2589, 100), (2996, 300), (783, 1_000), (4231, 500)]).await;

    let page = app.page("/auctions/processing").await;
    assert_eq!(picked_pages(&page), ["Processing"]);
    // A bolt sells for 3s, 2s 85c after the cut; two Linen Cloth would have left 1s 90c:
    // 95c more, or 85c buying them at 2s.
    let cloth = section_text(&page, r#"id="cloth""#);
    assert!(
        cloth.contains("Bolt of Linen Cloth from 2 × Linen Cloth · Tailoring 3 s 2 s 95 c 85 c"),
        "{cloth}"
    );
    // Curing a hide loses both ways (4s 75c after the cut against 9s 50c for the hide and
    // 50c of salt), so it's folded away.
    let leather = section_text(&page, r#"id="leather""#);
    assert!(
        leather
            .contains("Nothing here pays in this house right now. 1 that loses either way Makes"),
        "{leather}"
    );
    assert!(
        leather.contains(
            "Cured Light Hide from Light Hide, Salt (vendor) · Leatherworking 5 s 10 s 50 c \
             − 5 s 25 c − 5 s 75 c"
        ),
        "{leather}"
    );
    assert!(page.contains(r##"<a class="segment" href="#cloth">Bolts of cloth</a>"##));
    // Leaded Vials were never seen, so nothing knows their price yet: they're queued to be
    // looked up with the items seen at houses.
    assert!(db::items().await.contains(&3372));
    // Only what can be priced here: no essences are on sale.
    assert!(!page.contains("Medium Leather") && !page.contains("Item 2319"));
    assert!(!page.contains("<h3>Enchanting essences</h3>"));
}

#[laravel::test]
async fn a_materials_page_shows_that_kind_on_sale(app: Application) {
    know_items(&[
        (14256, "Felcloth", Some(5), json!({"level": 50})),
        (2589, "Linen Cloth", Some(5), json!({"level": 5})),
        (14047, "Runecloth", Some(5), json!({"level": 50})),
        (2770, "Copper Ore", Some(7), json!({"level": 10})),
        (2320, "Coarse Thread", Some(5), json!({"level": 5})),
        (2996, "Bolt of Linen Cloth", Some(5), json!({"level": 10})),
    ])
    .await;
    auctions::seed_house(
        110,
        &[
            (14256, 30_000),
            (2589, 60),
            (2770, 25),
            (2320, 10),
            (2996, 200),
        ],
    )
    .await;

    let page = app.page("/auctions/materials/cloth").await;
    assert_eq!(picked_pages(&page), ["Cloth"]);
    assert!(
        page.contains("<h2>Cloth <span class=\"house-name\">· Alliance PvP, Europe</span></h2>")
    );
    // Lowest level first; Runecloth isn't on sale, the ore isn't cloth.
    let linen = page.find(">Linen Cloth</a>").expect("linen");
    let felcloth = page.find(">Felcloth</a>").expect("felcloth");
    assert!(linen < felcloth);
    assert!(!page.contains("Runecloth") && !page.contains("Copper Ore"));
    // By where it comes from: cloth, then bolts made from it, then thread from vendors.
    let at = |text: &str| page.find(text).unwrap_or_else(|| panic!("no {text}"));
    assert!(at("<h3>From humanoids</h3>") < linen && felcloth < at("<h3>Made from them</h3>"));
    assert!(at("<h3>Made from them</h3>") < at(">Bolt of Linen Cloth</a>"));
    assert!(at("<h3>From vendors</h3>") < at(">Coarse Thread</a>"));
    assert!(!page.contains("<h3>Not sorted yet</h3>"));
    assert_eq!(picked(&page), ["Europe", "Alliance PvP", "Level"]);

    // Dearest first, and the house links keep it.
    let page = app.page("/auctions/materials/cloth?sort=price").await;
    assert_eq!(picked(&page), ["Europe", "Alliance PvP", "Price"]);
    assert!(page.find(">Felcloth</a>").unwrap() < page.find(">Linen Cloth</a>").unwrap());
    assert!(page.contains(
        r#"href="/auctions/materials/cloth?region=eu&amp;faction=horde&amp;ruleset=pvp&amp;sort=price""#
    ));
    // One house, so no region heading over its table.
    assert!(!page.contains(r#"<h3 class="region">"#));
    // An item's page opens on the house shown.
    assert!(page.contains(r#"href="/auctions/items/2589?region=eu&amp;house=110""#));

    // Another house has none.
    let page = app
        .page("/auctions/materials/cloth?region=eu&faction=horde&ruleset=pvp")
        .await;
    assert!(page.contains("No prices from the Horde PvP house"));

    let page = app.page("/auctions/materials/ore").await;
    assert_eq!(picked_pages(&page), ["Metal &amp; stone"]);
    assert!(page.contains(">Copper Ore</a>"));
    app.get("/auctions/materials/silk").await.assert_not_found();
}

#[laravel::test(app = with_auctions)]
async fn a_crafted_items_page_prices_its_reagents(app: Application) {
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    // Cerulean Dye (2 Frilled Lichen and an Empty Vial) and Mooncloth (2 Felcloth), with the
    // dye and lichen on sale in EU house 110 and the vial's vendor price in its item data.
    for (id, name, json) in [
        (249_409, "Cerulean Dye", json!({})),
        (249_399, "Frilled Lichen", json!({})),
        (
            3371,
            "Empty Vial",
            json!({"purchase_price": 20, "purchase_quantity": 5}),
        ),
        (14342, "Mooncloth", json!({})),
    ] {
        db::know_item(id, name, None, json).await;
    }
    let at = db::latest_snapshot_at(Region::Eu, 110).await.unwrap();
    auctions::seed_listings(
        110,
        at,
        &[
            (249_409, 9_378, 10),
            (249_399, 4_200, 10),
            (14342, 100_000, 10),
        ],
    )
    .await;
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let panel = |page: &str| {
        let start = page.find(r#"<section class="panel crafting">"#)?;
        let panel = &page[start..];
        Some(squash(&text_of(
            &panel[..panel.find("</section>").unwrap()],
        )))
    };

    // The lichen at 42s, two of them; the vial 4c (20c for 5). 84s 4c in all, against 93s 78c
    // for the dye: 89s 10c after the 5% cut, 5s 6c more. From your own lichen, which would
    // have fetched 39s 90c each after the cut, it's 9s 26c more than selling them.
    let page = app.page("/auctions/items/249409?region=eu&house=110").await;
    let text = panel(&page).expect("a crafting panel");
    assert!(text.starts_with("Crafting it Alchemy 40 "), "{text}");
    assert!(
        text.contains("Frilled Lichen cheapest on sale 2 42 s 84 s Empty Vial vendor 1 4 c 4 c"),
        "{text}"
    );
    assert!(text.contains("Reagents 84 s 4 c"), "{text}");
    assert!(
        text.contains("Sells for (cheapest listing) 93 s 78 c"),
        "{text}"
    );
    assert!(
        text.contains("Profit buying the reagents 5 s 6 c"),
        "{text}"
    );
    assert!(
        text.contains("Gain over selling your own reagents 9 s 26 c"),
        "{text}"
    );
    assert!(
        page.contains(r#"href="/auctions/items/249399?region=eu&amp;house=110&amp;res=hour""#),
        "{page}"
    );
    assert!(
        text.contains(
            "How it's worked out Reagents cost what buying them takes from the cheapest listing up;"
        ),
        "{text}"
    );
    let crafting = &page[page.find(r#"<section class="panel crafting">"#).unwrap()..];
    let folds = method_folds(&crafting[..crafting.find("</section>").unwrap()]);
    assert_eq!(folds.len(), 1);
    assert_eq!(folds[0].1, "crafting.md");

    // Felcloth isn't on sale: no profit to work out.
    let page = app.page("/auctions/items/14342?region=eu&house=110").await;
    let text = panel(&page).expect("a crafting panel");
    assert!(text.contains("Tailoring 250"), "{text}");
    assert!(
        text.contains("Item 14256 cheapest on sale 2 not on sale"),
        "{text}"
    );
    assert!(
        text.contains("Profit buying the reagents unknown"),
        "{text}"
    );

    // An item without a recipe priced has no panel.
    let page = app.page("/auctions/items/2589?region=eu&house=110").await;
    assert_eq!(panel(&page), None);
}
