use crate::support::*;

#[laravel::test(app = with_armory)]
async fn added_characters_get_their_armory_details(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, " aldric-THORNWOOD ", "Raid, alts")
        .await
        .assert_redirect_to(&squad);

    let page = app.page_after_work(&squad, "Night Elf").await;
    for shown in [
        "Aldric <span class=\"surname\">Thornwood</span>",
        "Level 26",
        "Rogue",
        "&lt;Order of the Lantern&gt;</a>",
        "Talents Combat 17 / Assassination 5",
        ">Gear, professions and history<span aria-hidden=\"true\"> →</span></a>",
        // When the Armory last answered, beside when it last played.
        ">updated just now</span>",
        "https://render.worldofwarcraft.com/forever-eu/character/1-avatar.jpg",
        "class-rogue",
        "href=\"https://worldofwarcraft.blizzard.com/en-gb/forever/eu/armory/character/aldric-thornwood\"",
        ">Raid<",
        ">alts<",
    ] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    assert!(!page.contains("Pets"), "a rogue has no pets section");
    assert!(
        !page.contains("class=\"ruleset\""),
        "the usual ruleset goes without saying: {page}"
    );
    // The Armory gives item levels only for profiles from before 2026-11-25, so none show.
    assert!(!page.contains("item level"), "{page}");
    // Gear and professions are on the character's page, not repeated on the squad's.
    assert!(!page.contains("Red Defias Mask"), "{page}");
    let character = app.page(&character_page(&page, 0)).await;
    for shown in [
        "href=\"https://www.wowhead.com/forever/item=7997\" target=\"_blank\" rel=\"external noopener\" title=\"On Wowhead\">Red Defias Mask</a>",
        "<span class=\"rank\">Expert</span> · 158 / 225",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
}

#[laravel::test(app = with_armory)]
async fn characters_the_armory_doesnt_know_are_marked(app: Application) {
    let _services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Nobody-Atall", "").await;
    let page = app.page_after_work(&squad, "Not on the Armory").await;
    assert!(
        !page.contains("/armory/character/"),
        "no link to an Armory page that doesn't exist: {page}"
    );
}

#[laravel::test(app = with_armory)]
async fn a_squad_looks_its_characters_up_in_its_region(app: Application) {
    let _services = Services::fake();
    app.get("/squads")
        .await
        .assert_ok()
        .assert_see_html(r#"<option value="eu" selected>Europe</option>"#)
        .assert_see_html(r#"<option value="us">Americas</option>"#);

    let squad = app
        .post("/squads")
        .form([("name", "Raiders"), ("region", "us")])
        .await
        .location();
    app.get(&squad).await.assert_see("Characters from Americas");
    // The fake knows this character in EU only.
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.page_after_work(&squad, "Not on the Armory").await;

    let eu = app.squad("Raiders").await;
    app.add(&eu, "Aldric-Thornwood", "").await;
    app.page_after_work(&eu, "Level ").await;
}

#[laravel::test(app = with_armory)]
async fn refresh_fetches_again(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Night Elf").await;
    let before = services.character_lookups();
    app.refresh(&squad, &member_id(&page, 0)).await;
    assert_eq!(services.character_lookups(), before + 5);
}

#[laravel::test(app = with_armory)]
async fn two_fetches_in_the_same_second_both_show(app: Application) {
    let services = Services::fake();
    app.freeze_second();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;

    app.travel(1.millisecond());
    services.world().level = Some(27);
    app.refresh(&squad, &member_id(&page, 0)).await;
    app.get(&squad).await.assert_see("Level 27");
}

#[laravel::test(app = with_armory)]
async fn a_squad_posts_joins_and_level_ups_to_discord(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Thursday raiders").await;
    let id = squad.strip_prefix("/s/").unwrap();
    let settings = format!("{squad}/settings");
    // It's set up on the settings page, out of the roster's way.
    app.get(&squad).await.assert_ok().assert_dont_see("Discord");
    app.get(&settings).await.assert_see("Post to Discord");

    // Setting it up says hello, so whoever pasted the URL sees it work.
    app.connect_discord(&squad).await;
    let hello = services.discord_messages();
    assert!(
        hello[0].contains(&format!("[Thursday raiders](<{PUBLIC_URL}/s/{id}>)")),
        "{hello:?}"
    );
    let (path, body) = services.discord_post(0);
    assert_eq!(
        path,
        format!("/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}?wait=true")
    );
    assert_eq!(body["allowed_mentions"]["parse"], json!([]));
    // The page says it's on but never shows the token.
    app.get(&settings)
        .await
        .assert_see("Posting to Discord")
        .assert_see("…5678")
        .assert_dont_see(WEBHOOK_TOKEN);

    // A character joining, then going up a level on a later refresh.
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    // The join waits for the first fetch, so it can show who joined.
    assert_eq!(services.discord_messages()[1], "Aldric Thornwood joined");
    let card = services.discord_embed(1);
    assert_eq!(
        card["description"],
        "Level 26 Night Elf Rogue\n\\<Order of the Lantern\\>"
    );
    // In the corner, the render cropped to the character, uploaded with the message.
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(card.get("image"), None, "{card}");
    assert_eq!(services.discord_picture(1), Some(cropped_render(false)));
    // Going up a level with new gear and a talent point is a card.
    services.world().level = Some(27);
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    services.world().talents = 1;
    services.world().renders_down = true;
    let member = member_id(&page, 0);
    app.refresh(&squad, &member).await;
    let messages = services.discord_messages();
    assert_eq!(messages[2], "Aldric Thornwood reached level 27");
    let card = services.discord_embed(2);
    // The title opens the character's page, the squad its own.
    let roster = app.page(&squad).await;
    assert_eq!(
        card["url"],
        format!("{PUBLIC_URL}{}", character_page(&roster, 0))
    );
    assert_eq!(card["author"]["name"], "Thursday raiders");
    assert_eq!(card["author"]["url"], format!("{PUBLIC_URL}/s/{id}"));
    assert_eq!(card["color"], 0x00ff_f468, "a rogue's yellow");
    // The new render couldn't be had, so the last one kept is shown.
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(services.discord_picture(2), Some(cropped_render(false)));
    assert_eq!(
        card["fields"][0]["value"],
        "🟦 [Gloves of the Quiet Lantern](<https://www.wowhead.com/forever/item=9001>) · Hands"
    );
    assert_eq!(card["fields"][1]["value"], "+1 Combat");
    assert!(
        card["footer"]["text"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );

    // The same level again says nothing.
    app.refresh(&squad, &member).await;
    assert_eq!(services.discord_messages().len(), 3);

    // Stopping.
    app.post(format!("{squad}/discord/delete"))
        .await
        .assert_redirect();
    app.get(&settings).await.assert_see("Post to Discord");
    app.add(&squad, "Brena-Ashvale", "").await;
    background_work().await;
    assert_eq!(services.discord_messages().len(), 3);
}

#[laravel::test(app = with_armory)]
async fn every_version_of_a_characters_documents_is_kept(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    services.world().level = Some(27);
    services.world().talents = 1;
    app.refresh(&squad, &member).await;
    app.page_after_work(&squad, "Level 27").await;
    // The same documents again add nothing.
    app.refresh(&squad, &member).await;

    let expected = [
        ("equipment".to_owned(), 1),
        ("media".to_owned(), 1),
        ("professions".to_owned(), 1),
        ("specializations".to_owned(), 2),
        ("summary".to_owned(), 2),
    ];
    assert_eq!(db::document_versions(KNOWN).await, expected);
    // They outlive the character.
    app.post(format!("{squad}/characters/{member}/delete"))
        .await
        .assert_redirect();
    assert_eq!(db::document_versions(KNOWN).await, expected);
}

#[laravel::test(app = with_armory)]
async fn cards_get_the_new_look_once_blizzard_draws_it(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.connect_discord(&squad).await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    // The fixture character logged in at 1794955893.
    let login = 1_794_955_893;

    // Level and gear show up, but the render is still the one drawn before this session.
    services.world().render_drawn = Some(login - 3600);
    services.world().render_changed = true;
    services.world().level = Some(27);
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages()[2],
        "Aldric Thornwood reached level 27"
    );
    // The card shows the last look kept, and the old render isn't kept as a new look.
    assert_eq!(services.discord_picture(2), Some(cropped_render(false)));
    assert_eq!(db::looks(KNOWN).await.len(), 1);

    // Still the old one on the next refresh: nothing to edit.
    app.refresh(&squad, &member).await;
    assert_eq!(services.discord_edits().len(), 0);

    // Blizzard draws the new one: it's kept, and the card is edited to show it.
    services.world().render_drawn = Some(login + 600);
    app.refresh(&squad, &member).await;
    assert_eq!(db::looks(KNOWN).await.len(), 2);
    let edits = services.discord_edits();
    assert_eq!(edits.len(), 1, "{edits:?}");
    let (message, body, picture) = &edits[0];
    assert_eq!(message, "100000000000000003", "the level card");
    assert_eq!(
        body["embeds"][0]["title"],
        "Aldric Thornwood reached level 27"
    );
    assert_eq!(
        body["embeds"][0]["thumbnail"]["url"],
        "attachment://render.png"
    );
    assert_eq!(picture, &Some(cropped_render(true)));

    // Once is enough.
    app.refresh(&squad, &member).await;
    assert_eq!(services.discord_edits().len(), 1);
}

#[laravel::test(app = with_armory)]
async fn every_new_look_is_kept(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    // The first fetch keeps the render, cropped.
    assert_eq!(db::looks(KNOWN).await, [(Some(26), cropped_render(false))]);

    // Without new gear the render isn't fetched again, even if it changed.
    services.world().render_changed = true;
    app.refresh(&squad, &member).await;
    assert_eq!(db::looks(KNOWN).await.len(), 1);

    // New gear fetches it, and a new look is kept.
    services.world().level = Some(27);
    services.world().gear.push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh(&squad, &member).await;
    let looks = db::looks(KNOWN).await;
    assert_eq!(looks.len(), 2);
    assert_eq!(looks[1].0, Some(27));
    assert_ne!(looks[1].1, looks[0].1);

    // Other gear with the same look keeps nothing more.
    services.world().gear.clear();
    app.refresh(&squad, &member).await;
    assert_eq!(db::looks(KNOWN).await.len(), 2);
}

#[laravel::test(app = with_armory)]
async fn joins_are_posted_once_the_armory_answered(app: Application) {
    let services = Services::fake();
    let first = app.squad("Raiders").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    app.page_after_work(&first, "Level 26").await;
    let second = app.squad("Thursday raiders").await;
    app.connect_discord(&second).await;

    // A character the Armory doesn't know is the line of text.
    app.add(&second, "Brena-Ashvale", "").await;
    background_work().await;
    let messages = services.discord_messages();
    assert!(
        messages[1].starts_with("**Brena Ashvale** joined [Thursday raiders]")
            && messages[1].contains(").\n-# "),
        "{messages:?}"
    );
    // One already fetched for another squad is a card straight away.
    app.add(&second, "Aldric-Thornwood", "").await;
    background_work().await;
    assert_eq!(services.discord_messages()[2], "Aldric Thornwood joined");
    // Each join is posted once.
    app.tick("refresh-armory").await.unwrap();
    background_work().await;
    assert_eq!(services.discord_messages().len(), 3);
}

#[laravel::test(app = with_armory)]
async fn at_max_level_only_new_good_gear_is_posted(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.connect_discord(&squad).await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);

    services.world().level = Some(60);
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages()[2],
        "Aldric Thornwood reached level 60"
    );
    assert_eq!(services.discord_picture(2), Some(cropped_render(false)));

    // A new epic is news.
    let helm = equipped(9100, "Helm of the Lantern Watch", "Head", "epic");
    services.world().gear.push(helm.clone());
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages()[3],
        "Aldric Thornwood has new gear"
    );
    let card = services.discord_embed(3);
    assert_eq!(
        card["fields"][0]["value"],
        "🟪 [Helm of the Lantern Watch](<https://www.wowhead.com/forever/item=9100>) · Head"
    );
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(services.discord_picture(3), Some(cropped_render(false)));

    // Taking it off for another set and putting it back on isn't, and neither is a green.
    services.world().gear.clear();
    app.refresh(&squad, &member).await;
    services.world().gear.push(helm);
    app.refresh(&squad, &member).await;
    services
        .world()
        .gear
        .push(equipped(9200, "Belt of Mild Interest", "Waist", "uncommon"));
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages().len(),
        4,
        "{:?}",
        services.discord_messages()
    );
}

#[laravel::test(app = with_armory)]
async fn profession_ranks_are_posted(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.connect_discord(&squad).await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    // No render was ever had for this one.
    db::forget_looks().await;
    services.world().renders_down = true;
    let set = |name: &str, skill, max| {
        let mut world = services.world();
        world.professions.insert(name.to_owned(), (skill, max));
    };

    // Skill points alone aren't news.
    set("Skinning", 170, 225);
    app.refresh(&squad, &member).await;
    assert_eq!(services.discord_messages().len(), 2);

    // Training the next rank is, at any level.
    set("Skinning", 225, 300);
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages()[2],
        "Aldric Thornwood is now an Artisan in Skinning"
    );
    // Without a render, the avatar, with the fetch time so Discord doesn't show one it
    // cached earlier.
    let card = services.discord_embed(2);
    let avatar = card["thumbnail"]["url"].as_str().unwrap();
    assert!(
        avatar
            .starts_with("https://render.worldofwarcraft.com/forever-eu/character/1-avatar.jpg?v="),
        "{card}"
    );
    assert_eq!(services.discord_picture(2), None);

    // Together with a level-up it goes on the level card, secondaries too.
    set("Cooking", 75, 150);
    services.world().level = Some(27);
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages()[3],
        "Aldric Thornwood reached level 27"
    );
    let card = services.discord_embed(3);
    assert_eq!(card["fields"][0]["name"], "Professions");
    assert_eq!(card["fields"][0]["value"], "🍳 Journeyman Cooking");

    // And so is reaching 300.
    set("Skinning", 300, 300);
    app.refresh(&squad, &member).await;
    assert_eq!(
        services.discord_messages()[4],
        "Aldric Thornwood mastered Skinning"
    );
}

#[laravel::test(app = with_armory)]
async fn armory_details_stay_while_refreshing_and_after_a_failure(app: Application) {
    let services = Services::fake();
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.page_after_work(&squad, "Level 26").await;
    let member = member_id(&page, 0);

    db::want_refresh(&squad, &member).await;
    app.get(&squad)
        .await
        .assert_see("Updating from the Armory")
        .assert_see("Level 26");

    services.world().armory_down = true;
    app.refresh(&squad, &member).await;
    let page = app.page_after_work(&squad, "what it said before").await;
    assert!(page.contains("Couldn't reach the Armory"), "{page}");
    for shown in ["Level 26", "Rogue", "Order of the Lantern"] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    let character = app.page(&character_page(&page, 0)).await;
    for shown in [
        "Couldn't reach the Armory",
        "what it said before",
        "Red Defias Mask",
    ] {
        assert!(
            character.contains(shown),
            "missing {shown:?} in {character}"
        );
    }
}
