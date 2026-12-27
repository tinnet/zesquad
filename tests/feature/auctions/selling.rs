use crate::support::*;

#[laravel::test(app = with_auctions)]
async fn the_selling_ladder_skips_to_picks_far_up_it(app: Application) {
    use zesquad_core::sales::{Listing, TimeLeft};
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let item = 424_242;
    // One unit at each of 40 prices, 1s to 1s 39c; two sold an hour, none dearer than 1s 35c.
    let listings: Vec<Listing> = (0..40)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(100 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    auctions::list_for_selling(item, "Made-up Ladder Item", &listings, 135).await;

    // Fast waits behind up to 2 units, typical 16, patient 48 but no dearer than 1s 35c: the
    // first ten steps, then a gap to typical's, another to patient's, and the rest after.
    let page = app
        .page(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let table = &page[page.find(r#"<table class="data ladder">"#).unwrap()..];
    let table = &table[..table.find("</table>").unwrap()];
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = squash(&text_of(table));
    assert!(
        text.contains("1 s 9 c 1 9 about 4 hours of buying … 6 more, 1 s 10 c to 1 s 15 c 1 s 16 c 1 16 about 8 hours of buying ← Typical ← Typical"),
        "{text}"
    );
    assert!(
        text.contains("… 18 more, 1 s 17 c to 1 s 34 c 1 s 35 c 1 35 about 18 hours of buying ← Patient ← Patient and 4 more, dearer"),
        "{text}"
    );
    assert_eq!(table.matches("<tr").count(), 1 + 10 + 4 + 1, "{table}");
    // How to read the ladder, then how the waits are worked out, folded, with the doc.
    let selling = &page[page.find(r#"<section class="panel selling">"#).unwrap()..];
    let selling = &selling[..selling.find("</section>").unwrap()];
    assert!(selling.contains("match a price rather than undercut it. The waits are a best case."));
    let folds = method_folds(selling);
    assert_eq!(folds.len(), 1);
    assert_eq!(folds[0].1, "selling.md");
    assert!(
        folds[0]
            .0
            .contains("A listing sells once the units under it are bought"),
        "{}",
        folds[0].0
    );

    // What to list it at comes first, under the figures; then the charts it's read from,
    // then the other houses.
    let at = |heading: &str| page.find(heading).unwrap_or_else(|| panic!("{heading}"));
    let order = [
        r#"<dl class="stats">"#,
        "<h2>Listing it</h2>",
        "<h2>Typical price, units on sale and units sold</h2>",
        "<h2>Time of day</h2>",
        "In every house</h2>",
    ]
    .map(at);
    assert!(order.is_sorted(), "{order:?}");
}

#[laravel::test(app = with_auctions)]
async fn nothing_is_suggested_when_everything_on_sale_is_dearer_than_buyers_pay(app: Application) {
    use zesquad_core::sales::{Listing, TimeLeft};
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let item = 424_243;
    // On sale from 3g; buyers went no dearer than 1g.
    let listings: Vec<Listing> = (0..3)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: Some(30_000 + i),
            time_left: TimeLeft::Long,
            commodity: true,
        })
        .collect();
    auctions::list_for_selling(item, "Made-up Overpriced Item", &listings, 10_000).await;

    let page = app
        .page(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let panel = selling_panel(&page);
    assert!(
        panel.contains("Everything on sale is dearer than buyers have paid in most hours, so there's no price to suggest."),
        "{panel}"
    );
    assert!(!page.contains(r#"class="pick""#), "{page}");
    // The ladder still shows what's on sale.
    assert!(panel.contains("3 g 1 0 first in line"), "{panel}");
}

/// Gold is grouped in thousands wherever an amount is shown, so a dear listing reads at a
/// glance: the fixture's 15,000g auction on the item page, and a listing dearer still.

#[laravel::test(app = with_auctions)]
async fn a_price_left_out_of_listing_it_says_why(app: Application) {
    use zesquad_core::sales::{Listing, TimeLeft};
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let item = 424_245;
    // 5 at 1s, 200 at 1s 10c, 3 at 5g; two sold an hour, none dearer than 1s 10c. Patient
    // would wait at 1s 10c too, as nobody pays 5g.
    let listing = |id, quantity, price| Listing {
        id,
        item,
        quantity,
        unit_price: Some(price),
        time_left: TimeLeft::Long,
        commodity: true,
    };
    let listings = [
        listing(1, 5, 100),
        listing(2, 200, 110),
        listing(3, 3, 50_000),
    ];
    auctions::list_for_selling(item, "Made-up Steady Item", &listings, 110).await;

    let page = app
        .page(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    let panel = selling_panel(&page);
    assert_eq!(page.matches(r#"<div class="pick">"#).count(), 2, "{panel}");
    assert!(
        panel.contains(
            "No patient price: it would be the same as the typical one, as the next listing \
             up, at 5g, is dearer than buyers have paid in most hours."
        ),
        "{panel}"
    );
}

#[laravel::test(app = with_auctions)]
async fn gear_says_why_it_has_no_price_to_list_at(app: Application) {
    use zesquad_core::sales::{Listing, TimeLeft};
    let _services = Services::fake();
    auctions::follow(&app).await;
    app.page_after_work("/auctions", "1 in neither, 5 with icons.")
        .await;
    let item = 424_244;
    // Seven of it in the items dump, one bid-only: buyers pick those by their stats, not
    // cheapest first. Six hours had one gone, at 50s.
    let listings: Vec<Listing> = (0..7)
        .map(|i| Listing {
            id: i + 1,
            item,
            quantity: 1,
            unit_price: (i < 6).then_some(5_000 + i * 100),
            time_left: TimeLeft::Long,
            commodity: false,
        })
        .collect();
    auctions::list_for_selling(item, "Made-up Gear Item", &listings, 5_000).await;

    let page = app
        .page(&format!("/auctions/items/{item}?region=eu&house=110"))
        .await;
    assert!(page.contains("<h2>Time of day</h2>"), "{page}");
    let panel = selling_panel(&page);
    assert!(
        panel.contains("No price to suggest for gear: buyers pick each piece for its stats"),
        "{panel}"
    );
    // The five cheapest buyouts, then the rest, the bid-only one included.
    assert!(
        panel.contains("50 s , 51 s , 52 s , 53 s , 54 s , and 2 more."),
        "{panel}"
    );
    assert!(
        panel.contains(
            "Auctions gone over the last two weeks asked mostly 50 s . Some may have been"
        ),
        "{panel}"
    );
    assert!(!page.contains(r#"class="pick""#), "{page}");
    assert!(!page.contains(r#"class="data ladder""#), "{page}");
}
