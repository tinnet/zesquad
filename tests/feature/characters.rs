use crate::support::*;

#[laravel::test(app = with_armory)]
async fn gear_has_tooltips_like_the_game(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let page = app.page(&character_page(&page, 0)).await;
    let tip = |id: &str| {
        let start = page
            .find(&format!(
                "<div class=\"tip tip-gear\" id=\"{id}\" popover=\"manual\" role=\"tooltip\">"
            ))
            .unwrap_or_else(|| panic!("no tooltip {id} in {page}"));
        // The tip's own closing tag starts a line; the set's is indented.
        let len = page[start..].find("\n</div>").unwrap();
        page[start..start + len].to_owned()
    };
    // The slot is the trigger, and the script that shows it comes once.
    assert!(
        page.contains("<li class=\"slot q-uncommon\" data-tip=\"tip-gear-chest\">"),
        "{page}"
    );
    assert_eq!(page.matches("/tooltip.js?").count(), 1);

    let chest = tip("tip-gear-chest");
    for shown in [
        "<p class=\"tip-title q-uncommon\">Tanned Leather Jerkin</p>",
        "<p>Binds when picked up</p>",
        "<p>Unique-Equipped</p>",
        "<p class=\"tip-gear-pair\"><span>Chest</span><span>Leather</span></p>",
        "<p>70 Armor</p>",
        "<p>+3 Stamina</p>",
        // The enchant, green as in the game.
        "<p class=\"tip-green tip-gear-enchant\">Enchanted: Stamina +2 and Armor +16</p>",
        "<p>Requires Level 15</p>",
        "<p class=\"tip-green\">+6 Attack Power</p>",
        "<p class=\"tip-green\">Use: Light a small lantern, revealing nearby footprints. (10 Min Cooldown)</p>",
        "<p class=\"tip-gear-set-name\">Lanternkeeper&#039;s Garb (2/3)</p>",
        "<li class=\"tip-muted\">Lanternkeeper&#039;s Boots</li>",
        "<p class=\"tip-green\">(2) Set: +10 Armor.</p>",
        "<p class=\"tip-muted\">(3) Set: +5 Stamina.</p>",
        "Smells faintly of lamp oil.",
    ] {
        assert!(chest.contains(shown), "missing {shown:?} in {chest}");
    }
    // Not durability, sell price or transmog.
    for hidden in ["Durability", "Sell Price", "Borrowed Finery"] {
        assert!(!page.contains(hidden), "{hidden:?} in {page}");
    }

    let cudgel = tip("tip-gear-main-hand");
    for shown in [
        "<p class=\"tip-title q-common\">Driftwood Cudgel</p>",
        "<p class=\"tip-gear-pair\"><span>Two-Hand</span><span>Mace</span></p>",
        "<p class=\"tip-gear-pair\"><span>21 - 33 Damage</span><span>Speed 3.00</span></p>",
        "<p>(9.0 damage per second)</p>",
    ] {
        assert!(cudgel.contains(shown), "missing {shown:?} in {cudgel}");
    }
    // An empty slot has no tooltip.
    assert!(!page.contains("tip-gear-shirt"), "{page}");

    let script = page
        .split("<script src=\"")
        .filter_map(|s| s.split('"').next())
        .find(|s| s.contains("/tooltip.js?"))
        .unwrap();
    let r = app.get(script).await;
    r.assert_ok();
    assert!(r.text().contains("showPopover"));
}

#[laravel::test(app = with_armory)]
async fn a_character_has_a_page(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    // The roster links to it, by an id nobody can count up from.
    let path = character_page(&page, 0);
    let page_id = path.rsplit('/').next().unwrap();
    assert_eq!(page_id.len(), 16, "{path}");

    let page = app.page(&path).await;
    for shown in [
        "<title>Aldric Thornwood · zesquad</title>",
        ">Raiders</a> › Aldric Thornwood",
        "Night Elf",
        // The character sheet, with links to Wowhead and the empty slots.
        "<a href=\"https://www.wowhead.com/forever/item=7997\" target=\"_blank\" rel=\"external noopener\" title=\"On Wowhead\">Red Defias Mask</a>",
        "<span class=\"s\">Ring 1</span>",
        // Skinning 158 of 225: Expert.
        "Skinning <span><span class=\"rank\">Expert</span> · 158 / 225</span>",
        "Combat <span>17</span>",
        "Added to Raiders at level 26",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    // No item levels, the character's or its gear's: they're stale where the Armory has them.
    assert!(!page.contains("item level"), "{page}");
    assert!(!page.contains("Head · "), "{page}");
    // The newest kept render is the big picture.
    let look = page
        .split(&format!("src=\"{path}/looks/"))
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned();
    let r = app.get(format!("{path}/looks/{look}")).await;
    r.assert_ok().assert_header("content-type", "image/png");
    assert_eq!(r.bytes().as_ref(), cropped_render(false));

    // What happens shows up in its history.
    services.world().level = Some(27);
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh(&squad, page_id).await;
    app.page_after_work(&squad, "Level 27").await;
    let page = app.page(&path).await;
    for shown in [
        "Reached level 27",
        "Put on <span class=\"q-rare\"><a href=\"https://www.wowhead.com/forever/item=9001\" target=\"_blank\" rel=\"external noopener\">Gloves of the Quiet Lantern</a></span>",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }

    // Only the squad's own characters and their renders.
    let other = app.squad("Others").await;
    for path in [
        format!("{other}/c/{page_id}"),
        format!("{other}/c/{page_id}/looks/{look}"),
        format!("{squad}/c/1"),
        format!("{squad}/c/0000000000000000"),
        format!("{path}/looks/999999.png"),
        format!("{path}/looks/x"),
    ] {
        app.get(&path).await.assert_not_found();
    }
}

#[laravel::test(app = with_armory)]
async fn a_characters_page_opens_on_what_changed(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    services.world().level = Some(27);
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh(&squad, &member).await;
    let page = app.page_after_work(&squad, "Level 27").await;

    // Worn items are queued for the item sync, which finds their icons.
    let queued = db::items().await;
    assert!(
        queued.contains(&7997) && queued.contains(&9001),
        "{queued:?}"
    );
    db::set_icon(9001, 135_000).await;

    let character = app.page(&character_page(&page, 0)).await;
    for shown in [
        // The squad row's signals come along.
        ">+1 level this week</span>",
        &format!("<a href=\"{squad}?tag=raid\" class=\"chip\" style=\"\">raid</a>"),
        // How fresh it is, and what changed since the squad added it.
        "updated just now",
        "<p class=\"since-label\">Since Raiders added Aldric, <span class=\"nowrap\">today</span></p>",
        "<p class=\"since-figures\">Level 26 → 27 · 1 new item</p>",
        "From when Raiders added Aldric: Battle.net keeps no history, so zesquad does.",
        // The new gloves: their icon, and marked new.
        "src=\"https://render.worldofwarcraft.com/forever-eu/icons/36/135000.jpg\"",
        ">Gloves of the Quiet Lantern</a> <span class=\"new-mark\"",
        // Talents out of a whole tree, not the biggest one.
        "<p class=\"hint\">Out of 51 points a tree.</p>",
        // The empty slots, for phones, and the page's link to copy.
        "<p class=\"empty-slots\">Empty: Neck, Shoulders,",
        "class=\"quiet copy-link\" data-copy-text=\"https://",
        "Combat <span>17</span></div><div class=\"track\"><i class=\"fill\" style=\"width: 33%\">",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
    assert!(
        !character.contains(">Red Defias Mask</a> <span class=\"new-mark\""),
        "worn since before isn't new: {character}"
    );
}

#[laravel::test(app = with_armory)]
async fn a_characters_page_lists_the_talents_it_took(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let character = app.page(&character_page(&page, 0)).await;
    for shown in [
        // Under the tree's bar, each talent and its rank, a button that opens its tooltip.
        "<button type=\"button\" class=\"talent-chip\" data-tip=\"tip-talent-0-1\" \
         aria-describedby=\"tip-talent-0-1\">Riposte <span class=\"talent-rank\">1</span></button>",
        ">Precision <span class=\"talent-rank\">5</span></button>",
        ">Malice <span class=\"talent-rank\">5</span></button>",
        // The tooltip, hidden until asked for: the spell's cost, range, cast and cooldown.
        "<div class=\"tip\" id=\"tip-talent-0-1\" popover=\"manual\" role=\"tooltip\">",
        "<div class=\"tip-title\">Riposte</div>",
        "<div class=\"tip-muted\">Rank 1</div>",
        "<div class=\"talent-spell\"><span>10 Energy</span><span>Melee Range</span></div>",
        "<div class=\"talent-spell\"><span>Instant</span><span>6 sec cooldown</span></div>",
        "It deals 150% weapon damage and disarms the target for 6 sec.</p>",
        // A passive talent says so, and has no cost or range.
        "<div class=\"talent-spell\"><span>Passive</span><span></span></div>\n        \
         <p class=\"talent-desc\">Increases your chance to hit with melee weapons by 5%.</p>",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
    // Talents come in the tree they were taken in: Malice is Assassination's, the second.
    let assassination = character.find(">Assassination <span>").unwrap();
    assert!(character.find(">Malice <").unwrap() > assassination);
    assert!(character.find(">Riposte <").unwrap() < assassination);
}

#[laravel::test(app = with_armory)]
async fn a_character_the_armory_does_not_know_says_so_on_its_page(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Nobody-Atall", "").await;
    let page = app.page_after_work(&squad, "Not on the Armory").await;
    let character = app.page(&character_page(&page, 0)).await;
    assert!(
        character.contains("Not on the Armory: check the spelling")
            && character.contains(&format!("removed on <a href=\"{squad}\">Raiders</a>")),
        "{character}"
    );
    assert!(
        !character.contains("since-figures"),
        "nothing to sum up: {character}"
    );
}

#[laravel::test(app = with_armory)]
async fn a_hunters_page_shows_its_pets(app: Application) {
    let services = Services::fake();
    services.world().hunter = true;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Hunter").await;
    let character = app.page(&character_page(&page, 0)).await;
    assert!(character.contains("<h2>Pets</h2>"), "{character}");
    assert!(
        character.contains("Biscuit (Plainstrider), level 24 · active"),
        "{character}"
    );
}

#[laravel::test(app = with_armory)]
async fn looks_are_links_a_script_opens_bigger(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let path = character_page(&page, 0);
    let one = app.page(&path).await;
    assert!(
        !one.contains("lightbox.js"),
        "one look is the big picture, no strip: {one}"
    );

    // New gear is what makes the sync fetch the render again.
    let member = member_id(&page, 0);
    services.world().level = Some(27);
    services.world().render_changed = true;
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh(&squad, &member).await;
    // The render is kept a moment after the level is stored: wait for the strip itself.
    let two = app.page_after_work(&path, ">Looks<").await;
    // Without script, each look is a link to its picture; the script reads the same link.
    let strip = two
        .split(">Looks<")
        .nth(1)
        .and_then(|s| s.split("</section>").next())
        .unwrap();
    let links: Vec<&str> = strip
        .split("<a href=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap())
        .collect();
    assert_eq!(links.len(), 2, "{strip}");
    for link in &links {
        assert!(link.starts_with(&format!("{path}/looks/")), "{link}");
        app.get(link).await.assert_ok();
    }
    assert!(
        strip.contains("title=\"Full size\" data-look data-caption=\"Level 27 · today\">"),
        "{strip}"
    );
    let script = strip
        .split("<script src=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap();
    assert!(script.starts_with("/js/lightbox.js?"), "{script}");
    let r = app.get(script).await;
    r.assert_ok()
        .assert_header_contains("content-type", "javascript");
}

#[laravel::test(app = with_armory)]
async fn a_squad_sees_nothing_from_before_it_added_a_character(app: Application) {
    let services = Services::fake();
    // One squad has had the character for a while: levelled, new gear, a new look.
    let first = app.squad("First").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&first, "Level 26").await;
    let member = member_id(&page, 0);
    services.world().level = Some(27);
    services.world().render_changed = true;
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh(&first, &member).await;
    let page = app.page_after_work(&first, "Level 27").await;
    // The render is kept a moment after the level is stored.
    let first_page = app
        .page_after_work(&character_page(&page, 0), ">Looks<")
        .await;
    assert!(first_page.contains("Reached level 27"), "{first_page}");
    assert!(first_page.contains(">Looks<"), "{first_page}");
    // Newest first, like the history: the oldest look comes last in the strip.
    let old_look = first_page
        .split(">Looks<")
        .nth(1)
        .unwrap()
        .split("/looks/")
        .last()
        .and_then(|s| s.split('"').next())
        .unwrap()
        .to_owned();

    // Histories go by the second: the next squad adds it a second later.
    app.travel(1.second());
    let second = app.squad("Second").await;
    app.add(&second, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&second, "Level 27").await;
    let path = character_page(&page, 0);
    let second_page = app.page(&path).await;
    // It starts where the squad came in, and only the current look is shown.
    assert!(
        second_page.contains("Added to Second at level 27"),
        "{second_page}"
    );
    for hidden in ["Reached level 27", "Put on", "First", ">Looks<"] {
        assert!(!second_page.contains(hidden), "{hidden:?} in {second_page}");
    }
    let id = |page: &str| {
        page.split("/looks/")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap()
            .to_owned()
    };
    let now = id(&second_page);
    assert_ne!(now, old_look);
    app.get(format!("{path}/looks/{now}")).await.assert_ok();
    app.get(format!("{path}/looks/{old_look}"))
        .await
        .assert_not_found();
}

#[laravel::test(app = with_armory)]
async fn polling_waits_while_someone_is_typing(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    let aldric = zesquad_core::CharacterName::new("Aldric", "Thornwood").unwrap();
    db::unfetched_character(&squad, &aldric).await;
    let roster = app.page(&format!("{squad}/roster")).await;
    assert!(roster.contains("Looking up on the Armory"), "{roster}");
    // The poll's filter skips a tick while an input is focused, a text input is not empty, or
    // a character's Details is open (the swap would close it). Every text input needs a
    // placeholder for `:placeholder-shown` to tell.
    assert!(
        roster.contains(
            "hx-trigger=\"every 3s [!this.querySelector('input:not([type=hidden]):focus, \
             input:not([type=hidden]):not(:placeholder-shown):not(details *), details.more[open]')]\""
        ),
        "{roster}"
    );
    for input in roster.split("<input").skip(1) {
        let input = input.split('>').next().unwrap();
        assert!(
            input.contains("type=\"hidden\"") || input.contains("placeholder=\""),
            "text input without a placeholder: <input{input}>"
        );
    }
}

#[laravel::test]
async fn a_form_post_returns_to_the_same_filter(app: Application) {
    let squad = app.squad("Raiders").await;
    let filtered = format!("{squad}?tag=main%20tank");
    app.add(&squad, "Aldric-Thornwood", "Main tank")
        .from(&filtered)
        .await
        .assert_redirect_to(&filtered);
}

#[laravel::test(app = with_armory)]
async fn the_roster_sorts_and_sums_up(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Zora-Unknown", "raid").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.add(&squad, "Bryn-Unknown", "").await;
    app.page_after_work(&squad, "Night Elf").await;
    app.page_after_work(&squad, "Not on the Armory").await;

    // By level unless asked otherwise; characters the Armory doesn't know go last, whatever
    // the sort, and among them the same order.
    let page = app.page(&squad).await;
    assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"], "{page}");
    assert!(
        page.contains("class=\"segment on\" aria-current=\"true\">Level<"),
        "{page}"
    );
    assert!(!page.contains(">added<"), "{page}");
    assert!(
        page.contains("3 characters · 1 at level 26 · 1 Alliance"),
        "{page}"
    );
    let page = app.page(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"]);
    let page = app.page(&format!("{squad}?sort=last-played")).await;
    assert!(
        page.contains("aria-current=\"true\">Last played<"),
        "{page}"
    );
    // An unknown sort, or the one there used to be, is the default rather than an error.
    assert!(!page.contains(">item level<"), "{page}");
    for old in ["nonsense", "added", "item-level"] {
        let page = app.page(&format!("{squad}?sort={old}")).await;
        assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"]);
    }

    // Filter and sort together: the summary counts what's shown, links keep both.
    let page = app.page(&format!("{squad}?tag=raid&sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Zora"]);
    assert!(page.contains("2 of 3 characters"), "{page}");
    assert!(
        page.contains(&format!("href=\"{squad}?sort=name\"")),
        "{page}"
    );
    assert!(
        page.contains(&format!("href=\"{squad}?tag=raid\"")),
        "{page}"
    );

    // A form posted from that view comes back to it, on its own and through htmx.
    let id = member_id(&page, 0);
    let view = format!("{squad}?tag=raid&sort=name");
    app.post(format!("{squad}/characters/{id}/lookups"))
        .from(&view)
        .await
        .assert_redirect_to(&view);
    let roster = app
        .htmx(&view, &format!("{squad}/characters/{id}/tags"))
        .form([("tags", "alt")])
        .await
        .text();
    assert_eq!(member_names(&roster), ["Aldric", "Zora"]);
}

#[laravel::test(app = with_armory)]
async fn characters_the_armory_does_not_know_go_last(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Abel-Unknown", "").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.page_after_work(&squad, "Night Elf").await;
    app.page_after_work(&squad, "Not on the Armory").await;
    // Even sorted by name, where Abel would come first.
    let page = app.page(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Abel"], "{page}");
}

#[laravel::test]
async fn an_empty_squad_has_no_summary(app: Application) {
    let squad = app.squad("Raiders").await;
    let page = app.page(&squad).await;
    assert!(!page.contains("Sort by"), "{page}");
}

#[laravel::test]
async fn bad_input_is_explained_and_kept(app: Application) {
    let squad = app.squad("Raiders").await;

    let roster = app
        .htmx(&squad, &format!("{squad}/characters"))
        .form([("character", "Aldric"), ("tags", "raid")])
        .await
        .assert_ok()
        .text();
    assert!(
        roster.contains("id=\"add-error\">Check “Aldric”: enter the character as Name-Surname.<"),
        "{roster}"
    );
    assert!(
        roster.contains("value=\"Aldric\" placeholder=\"Name-Surname\" required autocomplete=\"off\" aria-invalid=\"true\" aria-describedby=\"add-error\""),
        "keeps what was typed, marked for screen readers: {roster}"
    );
    // While it sends, its button is off.
    assert!(
        roster.contains("hx-disabled-elt=\"find button\""),
        "{roster}"
    );
    let roster = app
        .htmx(&squad, &format!("{squad}/characters"))
        .form([("character", "Aldric-Thornwood"), ("tags", &"x".repeat(33))])
        .await
        .text();
    assert!(
        roster.contains("Check the tags: tags are at most 32 characters."),
        "{roster}"
    );
    assert!(
        roster
            .contains("autocomplete=\"off\" aria-invalid=\"true\" aria-describedby=\"add-error\">"),
        "the tags field this time: {roster}"
    );

    let page = app
        .add(&squad, "A-Thornwood", "")
        .from(&squad)
        .follow_redirects()
        .await
        .text();
    assert!(page.contains("2 to 24 letters"), "{page}");

    app.add(&squad, "Aldric-Thornwood", "").await;
    let roster = app
        .htmx(&squad, &format!("{squad}/characters"))
        .form([("character", "aldric thornwood")])
        .await
        .text();
    assert!(
        roster.contains("Aldric-Thornwood is already in this squad"),
        "{roster}"
    );
}

#[laravel::test]
async fn tags_filter_the_roster(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "Raid, Main tank").await;
    app.add(&squad, "Bryn-Ashvale", "alts").await;

    let all = app.page(&squad).await;
    assert!(all.contains("Aldric") && all.contains("Bryn"));
    let raid = app.page(&format!("{squad}?tag=RAID")).await;
    assert!(raid.contains("Aldric") && !raid.contains("Bryn"), "{raid}");
    let tank = app.page(&format!("{squad}?tag=main%20tank")).await;
    assert!(tank.contains("Aldric") && !tank.contains("Bryn"));
    let none = app.page(&format!("{squad}?tag=healer")).await;
    assert!(none.contains("No one has that tag"));
}

#[laravel::test]
async fn tagging_and_untagging(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.page(&squad).await, 0);

    let roster = app
        .htmx(&squad, &format!("{squad}/characters/{id}/tags"))
        .form([("tags", "Healer, raid")])
        .await
        .text();
    assert!(
        roster.contains(">Healer<") && roster.contains(">raid<"),
        "{roster}"
    );

    let roster = app
        .htmx(&squad, &format!("{squad}/characters/{id}/tags/healer"))
        .form([("_method", "delete")])
        .await
        .text();
    assert!(
        !roster.contains(">Healer<") && roster.contains(">raid<"),
        "{roster}"
    );
}

#[laravel::test(app = with_armory)]
async fn tags_with_odd_characters_have_working_links(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "dps/heal & 50%").await;
    let page = app.page(&squad).await;
    let id = member_id(&page, 0);

    let tag = format!("{squad}/characters/{id}/tags/dps%2Fheal%20%26%2050%25");
    assert!(page.contains(&format!("action=\"{tag}\"")), "{page}");
    let removed = app.htmx(&squad, &tag).form([("_method", "delete")]);
    assert!(!removed.await.text().contains("dps/heal"));
}

#[laravel::test(app = with_armory)]
async fn armory_data_tags_characters_automatically(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid, rogue").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    let page = app.page_after_work(&squad, "Night Elf").await;

    // The Armory's tags filter the roster, grouped by what they say, apart from typed ones.
    let filters = armory_filters(&page);
    for (group, label, key) in [
        ("Class", "Rogue", "rogue"),
        ("Spec", "Combat", "combat"),
        ("Race", "Night Elf", "night%20elf"),
        ("Faction", "Alliance", "alliance"),
        ("Profession", "Skinning", "skinning"),
        ("Profession", "Cooking", "cooking"),
    ] {
        assert!(filters.contains(&format!("<dt>{group}</dt>")), "{filters}");
        assert!(
            filters.contains(&format!("href=\"{squad}?tag={key}\"")),
            "{label} in {filters}"
        );
    }
    assert!(
        filters.contains("style=\"--tag: #fff569; --tag-text: #000000\">Rogue<"),
        "class tags start in the class colour: {filters}"
    );
    assert!(
        page.contains(
            "<summary>From the Armory: class, spec, race, faction and profession</summary>"
        ),
        "{page}"
    );
    assert!(
        !filters.contains(">raid<"),
        "typed tags stay in the first row: {filters}"
    );

    // On the character, the line already says them: its words filter, and they aren't chips.
    let members = members(&page);
    assert!(
        members.contains(&format!(
            "<a href=\"{squad}?tag=rogue\" class=\"word class\">Rogue</a>"
        )),
        "{members}"
    );
    assert!(
        members.contains(&format!(
            "<a href=\"{squad}?tag=night%20elf\" class=\"word\">Night Elf</a>"
        )),
        "{members}"
    );
    assert!(
        chip(&page, "Rogue").is_none(),
        "typed and automatic shown once, as the line"
    );
    assert!(chip(&page, "Combat").is_none(), "{members}");
    assert!(
        !page.contains("/tags/rogue\""),
        "automatic tags can't be removed"
    );
    assert!(page.contains("/tags/raid\""), "typed ones can");

    let filtered = app.page(&format!("{squad}?tag=Skinning")).await;
    assert!(
        filtered.contains("Aldric") && !filtered.contains("Bryn"),
        "{filtered}"
    );
    assert!(
        filtered.contains("<details class=\"more-filters\" open>"),
        "filtering by one opens them: {filtered}"
    );
}

#[laravel::test]
async fn a_tag_keeps_its_first_spelling_across_the_squad(app: Application) {
    let squad = app.squad("Raiders").await;
    let other = app.squad("Others").await;
    app.add(&squad, "Aldric-Thornwood", "Main Tank").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    app.add(&other, "Cora-Vale", "MAIN TANK").await;
    let page = app.page(&squad).await;
    let bryn = member_id(&page, 1);
    app.post(format!("{squad}/characters/{bryn}/tags"))
        .form([("tags", "main TANK")])
        .await;

    let page = app.page(&squad).await;
    assert_eq!(
        members(&page).matches(">Main Tank</a>").count(),
        2,
        "both spelled the first way: {page}"
    );
    assert!(!page.contains("main TANK"), "{page}");
    assert!(
        app.page(&other).await.contains(">MAIN TANK</a>"),
        "other squads keep their own"
    );
}

#[laravel::test(app = with_armory)]
async fn the_roster_shows_levels_gained_this_week(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Night Elf").await;
    assert!(
        !page.contains("class=\"gain\""),
        "nothing gained yet: {page}"
    );

    services.world().level = Some(29);
    let id = member_id(&page, 0);
    app.refresh(&squad, &id).await;
    let page = app.page_after_work(&squad, "Level 29").await;
    assert!(
        page.contains(">+3 levels this week</span>"),
        "counted from when the squad added it: {page}"
    );
}

#[laravel::test(app = with_armory)]
async fn adding_a_character_says_so_by_the_form(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    let roster = app
        .htmx(&squad, &format!("{squad}/characters"))
        .form([("character", "aldric-thornwood"), ("tags", "")])
        .await
        .text();
    assert!(
        roster.contains(
            "<p class=\"notice\" role=\"status\">Added Aldric Thornwood. Looking them up"
        ),
        "{roster}"
    );
    let page = app.page(&squad).await;
    assert!(
        !page.contains("class=\"notice\""),
        "only right after: {page}"
    );
}

#[laravel::test]
async fn picking_and_resetting_tag_colours(app: Application) {
    let squad = app.squad("Raiders").await;
    let other = app.squad("Others").await;
    app.add(&squad, "Aldric-Thornwood", "Raid, Mage").await;
    app.add(&other, "Aldric-Thornwood", "raid").await;
    let settings = format!("{squad}/settings");

    // Colours are picked on the settings page; the roster links there.
    let page = app.page(&squad).await;
    assert!(
        page.contains(&format!(
            "<a href=\"{settings}#tag-colours\" class=\"colours-link\">"
        )),
        "{page}"
    );
    assert!(
        !page.contains("type=\"color\""),
        "not on the roster: {page}"
    );
    let page = app.page(&settings).await;
    assert!(colours(&page).contains("<h3>Your tags</h3>"), "{page}");
    assert!(colours(&page).contains(">Set colour<"), "{page}");

    // Without htmx: a plain post and a redirect back to them.
    let r = app
        .put(format!("{squad}/tags/raid"))
        .form([("colour", "#3FC7EB")])
        .await;
    r.assert_found()
        .assert_redirect_to(format!("{settings}#tag-colours"));
    let page = app.page(&squad).await;
    let raid = chip(&page, "Raid").unwrap();
    assert!(
        raid.contains("coloured") && raid.contains("--tag: #3fc7eb; --tag-text: #000000"),
        "{raid}"
    );
    let page = app.page(&settings).await;
    assert!(
        colours(&page).contains("type=\"color\" name=\"colour\" value=\"#3fc7eb\""),
        "{page}"
    );
    assert!(
        colours(&page).contains(">Reset<"),
        "a picked colour can be reset: {page}"
    );
    assert!(
        !app.page(&other).await.contains("#3fc7eb"),
        "colours are per squad"
    );

    // A class tag starts in its class colour, can be changed and goes back on reset.
    let mage = "--tag: #69ccf0";
    assert!(
        chip(&app.page(&squad).await, "Mage")
            .unwrap()
            .contains(mage)
    );
    app.put(format!("{squad}/tags/mage"))
        .form([("colour", "#000000")])
        .await;
    assert!(
        chip(&app.page(&squad).await, "Mage")
            .unwrap()
            .contains("--tag: #000000; --tag-text: #ffffff")
    );
    app.put(format!("{squad}/tags/mage"))
        .form([("colour", "#000000"), ("reset", "1")])
        .await;
    assert!(
        chip(&app.page(&squad).await, "Mage")
            .unwrap()
            .contains(mage)
    );

    // Resetting a tag that isn't a class leaves it uncoloured.
    app.put(format!("{squad}/tags/raid"))
        .form([("reset", "1")])
        .await;
    assert!(
        !chip(&app.page(&squad).await, "Raid")
            .unwrap()
            .contains("coloured")
    );
}

#[laravel::test]
async fn a_bad_tag_colour_is_explained(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;

    // On the settings page, which htmx follows the redirect to.
    let settings = format!("{squad}/settings");
    let page = app
        .htmx(&settings, &format!("{squad}/tags/raid"))
        .form([("_method", "put"), ("colour", "red")])
        .await
        .assert_ok()
        .text();
    assert!(
        colours(&page).contains("pick a colour like #3fc7eb"),
        "{page}"
    );
    for colour in ["red", "#000000"] {
        let r = app
            .put(format!("{squad}/tags/%20"))
            .form([("colour", colour)])
            .await;
        r.assert_not_found();
    }
}

#[laravel::test]
async fn a_bad_tag_is_explained_on_its_row_and_the_good_ones_kept(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.page(&squad).await, 0);
    let long = "x".repeat(33);
    let roster = app
        .htmx(&squad, &format!("{squad}/characters/{id}/tags"))
        .form([
            ("_form", &format!("tags-{id}")),
            ("tags", &format!("raid, {long}")),
        ])
        .await
        .assert_ok()
        .text();
    assert!(
        chip(&roster, "raid").is_some(),
        "the good one is added: {roster}"
    );
    let row = roster.split(&format!("id=\"member-{id}\"")).nth(1).unwrap();
    for shown in [
        "<details class=\"more\" open>",
        &format!("value=\"{long}\" aria-invalid=\"true\" aria-describedby=\"tags-error-{id}\""),
        "Not added: tags are at most 32 characters. The others were.",
    ] {
        assert!(row.contains(shown), "missing {shown:?} in {row}");
    }
    assert!(
        !roster
            .split("<ul class=\"members\">")
            .next()
            .unwrap()
            .contains("role=\"alert\""),
        "not above the roster: {roster}"
    );
    // Without htmx, the page comes back with the same.
    let page = app
        .submit(&squad, &format!("{squad}/characters/{id}/tags"))
        .form([("_form", &format!("tags-{id}")), ("tags", &long)])
        .await
        .text();
    assert!(
        page.contains("Not added: tags are at most 32 characters.<"),
        "{page}"
    );
}

#[laravel::test(app = with_armory)]
async fn a_misspelled_name_is_fixed_and_keeps_its_tags(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    app.add(&squad, "Aldric-Thornwod", "raid, tank").await;
    let page = app.page_after_work(&squad, "Not on the Armory").await;
    // Its Details offers to fix the name.
    let n = member_names(&page)
        .iter()
        .position(|name| *name == "Aldric")
        .unwrap();
    let id = member_id(&page, n);
    let link = character_page(&page, n);
    assert!(
        page.contains(&format!(
            "action=\"{squad}/characters/{id}\" class=\"fix-name"
        )),
        "{page}"
    );
    assert!(page.contains("value=\"Aldric-Thornwod\""), "{page}");

    // A name that isn't one, or one the squad has, is explained by the form, as typed.
    let roster = app
        .htmx(&squad, &format!("{squad}/characters/{id}"))
        .form([
            ("_method", "put"),
            ("_form", &*format!("name-{id}")),
            ("character", "Aldric"),
        ])
        .await
        .text();
    assert!(
        roster.contains("aria-describedby=\"name-error-"),
        "{roster}"
    );
    assert!(roster.contains("value=\"Aldric\""), "{roster}");
    let roster = app
        .htmx(&squad, &format!("{squad}/characters/{id}"))
        .form([
            ("_method", "put"),
            ("_form", &*format!("name-{id}")),
            ("character", "bryn-ashvale"),
        ])
        .await
        .text();
    assert!(
        roster.contains("Bryn-Ashvale is already in this squad"),
        "{roster}"
    );

    let r = app
        .put(format!("{squad}/characters/{id}"))
        .form([("character", "aldric-thornwood")])
        .await;
    r.assert_found();
    let page = app.page_after_work(&squad, "Night Elf").await;
    assert_eq!(
        character_page(&page, 0),
        link,
        "same page, now first by level"
    );
    let character = app.page(&link).await;
    assert!(
        character.contains("Aldric <span class=\"surname\">Thornwood</span>"),
        "{character}"
    );
    for tag in ["raid", "tank"] {
        assert!(chip(&page, tag).is_some(), "{tag} kept: {page}");
    }
}

#[laravel::test]
async fn removing_a_character(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.page(&squad).await, 0);
    let r = app.delete(format!("{squad}/characters/{id}")).await;
    r.assert_found();
    assert!(app.page(&squad).await.contains("No characters yet"));
    // Someone who still sees it gets the page as it is now.
    app.delete(format!("{squad}/characters/{id}"))
        .header("hx-request", "true")
        .await
        .assert_ok()
        .assert_header("hx-refresh", "true");
}

#[laravel::test]
async fn squads_dont_touch_each_others_characters(app: Application) {
    let ours = app.squad("Ours").await;
    let theirs = app.squad("Theirs").await;
    app.add(&theirs, "Aldric-Thornwood", "").await;
    let id = member_id(&app.page(&theirs).await, 0);
    app.delete(format!("{ours}/characters/{id}")).await;
    app.post(format!("{ours}/characters/{id}/tags"))
        .form([("tags", "hacked")])
        .await;
    let page = app.page(&theirs).await;
    assert!(page.contains("Aldric") && !page.contains("hacked"));
}

#[laravel::test]
async fn without_credentials_names_and_tags_still_work(app: Application) {
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let page = app.page(&squad).await;
    assert!(page.contains("Armory lookups are off"));
    assert!(page.contains("Aldric") && page.contains(">raid<"));
    assert!(!page.contains("hx-trigger=\"every"), "nothing to poll for");
}
