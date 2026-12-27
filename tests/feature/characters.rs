use crate::support::*;

#[tokio::test]
async fn gear_has_tooltips_like_the_game() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let (status, page) = app.get(&character_page(&page, 0)).await;
    assert_eq!(status, StatusCode::OK);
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
    let r = app.get_with(script, "").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(r.text().await.unwrap().contains("showPopover"));
}

#[tokio::test]
async fn a_character_has_a_page() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    // The roster links to it, by an id that isn't the character's number.
    let path = character_page(&page, 0);
    let page_id = path.rsplit('/').next().unwrap();
    assert_eq!(page_id.len(), 16, "{path}");
    assert_ne!(page_id, member);

    let (status, page) = app.get(&path).await;
    assert_eq!(status, StatusCode::OK);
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
    let r = app
        .http
        .get(format!("{}{path}/looks/{look}", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(r.bytes().await.unwrap(), cropped_render());

    // What happens shows up in its history.
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    app.wait_for(&squad, "Level 27").await;
    let (_, page) = app.get(&path).await;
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
        format!("{squad}/c/{member}"),
        format!("{squad}/c/0000000000000000"),
        format!("{path}/looks/999999.png"),
        format!("{path}/looks/x"),
    ] {
        assert_eq!(app.get(&path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_characters_page_opens_on_what_changed() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    let page = app.wait_for(&squad, "Level 27").await;

    // Worn items are queued for the item sync, which finds their icons.
    let db = app.db().await;
    let queued: Vec<i64> = sqlx::query_scalar("SELECT id FROM items ORDER BY id")
        .fetch_all(&db)
        .await
        .unwrap();
    assert!(
        queued.contains(&7997) && queued.contains(&9001),
        "{queued:?}"
    );
    sqlx::query("UPDATE items SET icon = 135000 WHERE id = 9001")
        .execute(&db)
        .await
        .unwrap();

    let (_, character) = app.get(&character_page(&page, 0)).await;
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
        "class=\"quiet copy-link\" data-copy-text=\"http://",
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

#[tokio::test]
async fn a_characters_page_lists_the_talents_it_took() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let (_, character) = app.get(&character_page(&page, 0)).await;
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

#[tokio::test]
async fn a_character_the_armory_does_not_know_says_so_on_its_page() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Nobody-Atall", "").await;
    let page = app.wait_for(&squad, "Not on the Armory").await;
    let (_, character) = app.get(&character_page(&page, 0)).await;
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

#[tokio::test]
async fn a_hunters_page_shows_its_pets() {
    let app = app(true).await;
    app.fake.hunter.store(true, Ordering::SeqCst);
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Hunter").await;
    let (_, character) = app.get(&character_page(&page, 0)).await;
    assert!(character.contains("<h2>Pets</h2>"), "{character}");
    assert!(
        character.contains("Biscuit (Plainstrider), level 24 · active"),
        "{character}"
    );
}

#[tokio::test]
async fn looks_are_links_a_script_opens_bigger() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let path = character_page(&page, 0);
    let (_, one) = app.get(&path).await;
    assert!(
        !one.contains("lightbox.js"),
        "one look is the big picture, no strip: {one}"
    );

    // New gear is what makes the sync fetch the render again.
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    // The render is kept a moment after the level is stored: wait for the strip itself.
    let two = app.wait_for(&path, ">Looks<").await;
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
        assert_eq!(app.get(link).await.0, StatusCode::OK, "{link}");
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
    let r = app.get_with(script, "").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(
        r.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
}

#[tokio::test]
async fn a_squad_sees_nothing_from_before_it_added_a_character() {
    let app = app(true).await;
    // One squad has had the character for a while: levelled, new gear, a new look.
    let first = app.squad("First").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&first, "Level 26").await;
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{first}/characters/{member}/refresh"), &[])
        .await;
    let page = app.wait_for(&first, "Level 27").await;
    // The render is kept a moment after the level is stored.
    let first_page = app.wait_for(&character_page(&page, 0), ">Looks<").await;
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

    // Times are in seconds: the next squad adds it a second later.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let second = app.squad("Second").await;
    app.add(&second, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&second, "Level 27").await;
    let path = character_page(&page, 0);
    let (_, second_page) = app.get(&path).await;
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
    assert_eq!(
        app.get(&format!("{path}/looks/{now}")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        app.get(&format!("{path}/looks/{old_look}")).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn polling_waits_while_someone_is_typing() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let _held = app.fake.gate.write().await;
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "Aldric-Thornwood"), ("tags", "")],
        )
        .await;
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

#[tokio::test]
async fn a_form_post_returns_to_the_same_filter() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let r = app
        .post(
            &format!("{squad}/characters"),
            &[
                ("character", "Aldric-Thornwood"),
                ("tags", "Main tank"),
                ("filter", "Main TANK"),
            ],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("{squad}?tag=main%20tank")
    );
}

#[tokio::test]
async fn the_roster_sorts_and_sums_up() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Zora-Unknown", "raid").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.add(&squad, "Bryn-Unknown", "").await;
    app.wait_for(&squad, "Night Elf").await;
    app.wait_for(&squad, "Not on the Armory").await;

    // By level unless asked otherwise; characters the Armory doesn't know go last, whatever
    // the sort, and among them the same order.
    let (_, page) = app.get(&squad).await;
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
    let (_, page) = app.get(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"]);
    let (_, page) = app.get(&format!("{squad}?sort=last-played")).await;
    assert!(
        page.contains("aria-current=\"true\">Last played<"),
        "{page}"
    );
    // An unknown sort, or the one there used to be, is the default rather than an error.
    assert!(!page.contains(">item level<"), "{page}");
    for old in ["nonsense", "added", "item-level"] {
        let (status, page) = app.get(&format!("{squad}?sort={old}")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(member_names(&page), ["Aldric", "Bryn", "Zora"]);
    }

    // Filter and sort together: the summary counts what's shown, links keep both.
    let (_, page) = app.get(&format!("{squad}?tag=raid&sort=name")).await;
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
    let view = [("filter", "raid"), ("sort", "name")];
    let r = app
        .post(&format!("{squad}/characters/{id}/refresh"), &view)
        .await;
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("{squad}?tag=raid&sort=name")
    );
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/tags"),
            &[("tags", "alt"), view[0], view[1]],
        )
        .await;
    assert_eq!(member_names(&roster), ["Aldric", "Zora"]);
    assert!(roster.contains("name=\"sort\" value=\"name\""), "{roster}");
}

#[tokio::test]
async fn characters_the_armory_does_not_know_go_last() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Abel-Unknown", "").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.wait_for(&squad, "Night Elf").await;
    app.wait_for(&squad, "Not on the Armory").await;
    // Even sorted by name, where Abel would come first.
    let (_, page) = app.get(&format!("{squad}?sort=name")).await;
    assert_eq!(member_names(&page), ["Aldric", "Abel"], "{page}");
}

#[tokio::test]
async fn an_empty_squad_has_no_summary() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("Sort by"), "{page}");
}

#[tokio::test]
async fn bad_input_is_explained_and_kept() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;

    let (status, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "Aldric"), ("tags", "raid")],
        )
        .await;
    assert_eq!(status, StatusCode::OK, "htmx only swaps 2xx responses");
    assert!(roster.starts_with("<section id=\"roster\""), "{roster}");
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
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "Aldric-Thornwood"), ("tags", &"x".repeat(33))],
        )
        .await;
    assert!(
        roster.contains("Check the tags: tags are at most 32 characters."),
        "{roster}"
    );
    assert!(
        roster
            .contains("autocomplete=\"off\" aria-invalid=\"true\" aria-describedby=\"add-error\">"),
        "the tags field this time: {roster}"
    );

    let r = app.add(&squad, "A-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.text().await.unwrap().contains("2 to 24 letters"));

    app.add(&squad, "Aldric-Thornwood", "").await;
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "aldric thornwood")],
        )
        .await;
    assert!(
        roster.contains("Aldric-Thornwood is already in this squad"),
        "{roster}"
    );
}

#[tokio::test]
async fn tags_filter_the_roster() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "Raid, Main tank").await;
    app.add(&squad, "Bryn-Ashvale", "alts").await;

    let (_, all) = app.get(&squad).await;
    assert!(all.contains("Aldric") && all.contains("Bryn"));
    let (_, raid) = app.get(&format!("{squad}?tag=RAID")).await;
    assert!(raid.contains("Aldric") && !raid.contains("Bryn"), "{raid}");
    let (_, tank) = app.get(&format!("{squad}?tag=main%20tank")).await;
    assert!(tank.contains("Aldric") && !tank.contains("Bryn"));
    let (_, none) = app.get(&format!("{squad}?tag=healer")).await;
    assert!(none.contains("No one has that tag"));
}

#[tokio::test]
async fn tagging_and_untagging() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);

    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/tags"),
            &[("tags", "Healer, raid")],
        )
        .await;
    assert!(
        roster.contains(">Healer<") && roster.contains(">raid<"),
        "{roster}"
    );

    let (_, roster) = app
        .htmx(&format!("{squad}/characters/{id}/tags/healer/delete"), &[])
        .await;
    assert!(
        !roster.contains(">Healer<") && roster.contains(">raid<"),
        "{roster}"
    );
}

#[tokio::test]
async fn armory_data_tags_characters_automatically() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid, rogue").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    let page = app.wait_for(&squad, "Night Elf").await;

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
        !page.contains("/tags/rogue/delete"),
        "automatic tags can't be removed"
    );
    assert!(page.contains("/tags/raid/delete"), "typed ones can");

    let (_, filtered) = app.get(&format!("{squad}?tag=Skinning")).await;
    assert!(
        filtered.contains("Aldric") && !filtered.contains("Bryn"),
        "{filtered}"
    );
    assert!(
        filtered.contains("<details class=\"more-filters\" open>"),
        "filtering by one opens them: {filtered}"
    );
}

#[tokio::test]
async fn a_tag_keeps_its_first_spelling_across_the_squad() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let other = app.squad("Others").await;
    app.add(&squad, "Aldric-Thornwood", "Main Tank").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    app.add(&other, "Cora-Vale", "MAIN TANK").await;
    let (_, page) = app.get(&squad).await;
    let bryn = member_id(&page, 1);
    app.post(
        &format!("{squad}/characters/{bryn}/tags"),
        &[("tags", "main TANK")],
    )
    .await;

    let (_, page) = app.get(&squad).await;
    assert_eq!(
        members(&page).matches(">Main Tank</a>").count(),
        2,
        "both spelled the first way: {page}"
    );
    assert!(!page.contains("main TANK"), "{page}");
    assert!(
        app.get(&other).await.1.contains(">MAIN TANK</a>"),
        "other squads keep their own"
    );
}

#[tokio::test]
async fn the_roster_shows_levels_gained_this_week() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Night Elf").await;
    assert!(
        !page.contains("class=\"gain\""),
        "nothing gained yet: {page}"
    );

    app.fake.level.store(29, Ordering::SeqCst);
    let id = member_id(&page, 0);
    app.post(&format!("{squad}/characters/{id}/refresh"), &[])
        .await;
    let page = app.wait_for(&squad, "Level 29").await;
    assert!(
        page.contains(">+3 levels this week</span>"),
        "counted from when the squad added it: {page}"
    );
}

#[tokio::test]
async fn adding_a_character_says_so_by_the_form() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters"),
            &[("character", "aldric-thornwood"), ("tags", "")],
        )
        .await;
    assert!(
        roster.contains(
            "<p class=\"notice\" role=\"status\">Added Aldric Thornwood. Looking them up"
        ),
        "{roster}"
    );
    let (_, page) = app.get(&squad).await;
    assert!(
        !page.contains("class=\"notice\""),
        "only right after: {page}"
    );
}

#[tokio::test]
async fn picking_and_resetting_tag_colours() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let other = app.squad("Others").await;
    app.add(&squad, "Aldric-Thornwood", "Raid, Mage").await;
    app.add(&other, "Aldric-Thornwood", "raid").await;
    let settings = format!("{squad}/settings");

    // Colours are picked on the settings page; the roster links there.
    let (_, page) = app.get(&squad).await;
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
    let (_, page) = app.get(&settings).await;
    assert!(colours(&page).contains("<h3>Your tags</h3>"), "{page}");
    assert!(colours(&page).contains(">Set colour<"), "{page}");

    // Without htmx: a plain post and a redirect back to them.
    let r = app
        .post(
            &format!("{squad}/tags/raid/colour"),
            &[("colour", "#3FC7EB")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("{settings}#tag-colours")
    );
    let (_, page) = app.get(&squad).await;
    let raid = chip(&page, "Raid").unwrap();
    assert!(
        raid.contains("coloured") && raid.contains("--tag: #3fc7eb; --tag-text: #000000"),
        "{raid}"
    );
    let (_, page) = app.get(&settings).await;
    assert!(
        colours(&page).contains("type=\"color\" name=\"colour\" value=\"#3fc7eb\""),
        "{page}"
    );
    assert!(
        colours(&page).contains(">Reset<"),
        "a picked colour can be reset: {page}"
    );
    assert!(
        !app.get(&other).await.1.contains("#3fc7eb"),
        "colours are per squad"
    );

    // A class tag starts in its class colour, can be changed and goes back on reset.
    let mage = "--tag: #69ccf0";
    assert!(
        chip(&app.get(&squad).await.1, "Mage")
            .unwrap()
            .contains(mage)
    );
    app.post(
        &format!("{squad}/tags/mage/colour"),
        &[("colour", "#000000")],
    )
    .await;
    assert!(
        chip(&app.get(&squad).await.1, "Mage")
            .unwrap()
            .contains("--tag: #000000; --tag-text: #ffffff")
    );
    app.post(
        &format!("{squad}/tags/mage/colour"),
        &[("colour", "#000000"), ("reset", "1")],
    )
    .await;
    assert!(
        chip(&app.get(&squad).await.1, "Mage")
            .unwrap()
            .contains(mage)
    );

    // Resetting a tag that isn't a class leaves it uncoloured.
    app.post(&format!("{squad}/tags/raid/colour"), &[("reset", "1")])
        .await;
    assert!(
        !chip(&app.get(&squad).await.1, "Raid")
            .unwrap()
            .contains("coloured")
    );
}

#[tokio::test]
async fn a_bad_tag_colour_is_explained() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;

    // A bad colour is explained on the settings page; through htmx, with a 200 to be swapped in.
    let r = app
        .post(&format!("{squad}/tags/raid/colour"), &[("colour", "red")])
        .await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let (status, page) = app
        .htmx(&format!("{squad}/tags/raid/colour"), &[("colour", "red")])
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        colours(&page).contains("pick a colour like #3fc7eb"),
        "{page}"
    );
    for colour in ["red", "#000000"] {
        let r = app
            .post(&format!("{squad}/tags/%20/colour"), &[("colour", colour)])
            .await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "blank tag with {colour}");
    }
}

#[tokio::test]
async fn a_bad_tag_is_explained_on_its_row_and_the_good_ones_kept() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);
    let long = "x".repeat(33);
    let (status, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/tags"),
            &[("tags", &format!("raid, {long}"))],
        )
        .await;
    assert_eq!(status, StatusCode::OK);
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
    let r = app
        .post(&format!("{squad}/characters/{id}/tags"), &[("tags", &long)])
        .await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_misspelled_name_is_fixed_and_keeps_its_tags() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Bryn-Ashvale", "").await;
    app.add(&squad, "Aldric-Thornwod", "raid, tank").await;
    let page = app.wait_for(&squad, "Not on the Armory").await;
    // Its Details offers to fix the name.
    let n = member_names(&page)
        .iter()
        .position(|name| *name == "Aldric")
        .unwrap();
    let id = member_id(&page, n);
    let link = character_page(&page, n);
    assert!(
        page.contains(&format!("action=\"{squad}/characters/{id}/name\"")),
        "{page}"
    );
    assert!(page.contains("value=\"Aldric-Thornwod\""), "{page}");

    // A name that isn't one, or one the squad has, is explained by the form, as typed.
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/name"),
            &[("character", "Aldric")],
        )
        .await;
    assert!(
        roster.contains("aria-describedby=\"name-error-"),
        "{roster}"
    );
    assert!(roster.contains("value=\"Aldric\""), "{roster}");
    let (_, roster) = app
        .htmx(
            &format!("{squad}/characters/{id}/name"),
            &[("character", "bryn-ashvale")],
        )
        .await;
    assert!(
        roster.contains("Bryn-Ashvale is already in this squad"),
        "{roster}"
    );

    let r = app
        .post(
            &format!("{squad}/characters/{id}/name"),
            &[("character", "aldric-thornwood")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let page = app.wait_for(&squad, "Night Elf").await;
    assert_eq!(
        character_page(&page, 0),
        link,
        "same page, now first by level"
    );
    let (_, character) = app.get(&link).await;
    assert!(
        character.contains("Aldric <span class=\"surname\">Thornwood</span>"),
        "{character}"
    );
    for tag in ["raid", "tank"] {
        assert!(chip(&page, tag).is_some(), "{tag} kept: {page}");
    }
}

#[tokio::test]
async fn removing_a_character() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&squad).await.1, 0);
    let r = app
        .post(&format!("{squad}/characters/{id}/delete"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert!(app.get(&squad).await.1.contains("No characters yet"));
}

#[tokio::test]
async fn squads_dont_touch_each_others_characters() {
    let app = app(false).await;
    let ours = app.squad("Ours").await;
    let theirs = app.squad("Theirs").await;
    app.add(&theirs, "Aldric-Thornwood", "").await;
    let id = member_id(&app.get(&theirs).await.1, 0);
    app.post(&format!("{ours}/characters/{id}/delete"), &[])
        .await;
    app.post(
        &format!("{ours}/characters/{id}/tags"),
        &[("tags", "hacked")],
    )
    .await;
    let (_, page) = app.get(&theirs).await;
    assert!(page.contains("Aldric") && !page.contains("hacked"));
}

#[tokio::test]
async fn without_credentials_names_and_tags_still_work() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    let (_, page) = app.get(&squad).await;
    assert!(page.contains("Armory lookups are off"));
    assert!(page.contains("Aldric") && page.contains(">raid<"));
    assert!(!page.contains("hx-trigger=\"every"), "nothing to poll for");
}
