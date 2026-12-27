use crate::support::*;

#[tokio::test]
async fn added_characters_get_their_armory_details() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let r = app.add(&squad, " aldric-THORNWOOD ", "Raid, alts").await;
    assert_eq!(r.status(), StatusCode::FOUND);

    let page = app.wait_for(&squad, "Night Elf").await;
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
    let (_, character) = app.get(&character_page(&page, 0)).await;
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

#[tokio::test]
async fn characters_the_armory_doesnt_know_are_marked() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Nobody-Atall", "").await;
    let page = app.wait_for(&squad, "Not on the Armory").await;
    assert!(
        !page.contains("/armory/character/"),
        "no link to an Armory page that doesn't exist: {page}"
    );
}

#[tokio::test]
async fn a_squad_looks_its_characters_up_in_its_region() {
    let app = app(true).await;
    let (status, index) = app.get("/squads").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        index.contains(r#"<option value="eu" selected>Europe</option>"#),
        "{index}"
    );
    assert!(
        index.contains(r#"<option value="us">Americas</option>"#),
        "{index}"
    );

    let r = app
        .post("/squads", &[("name", "Raiders"), ("region", "us")])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let squad = r.headers()[header::LOCATION].to_str().unwrap().to_owned();
    let (_, page) = app.get(&squad).await;
    assert!(page.contains("Characters from Americas"), "{page}");
    // The fake knows this character in EU only.
    app.add(&squad, "Aldric-Thornwood", "").await;
    app.wait_for(&squad, "Not on the Armory").await;

    let eu = app.squad("Raiders").await;
    app.add(&eu, "Aldric-Thornwood", "").await;
    app.wait_for(&eu, "Level ").await;
}

#[tokio::test]
async fn refresh_fetches_again() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Night Elf").await;
    let before = app.fake.lookups.load(Ordering::SeqCst);
    let id = member_id(&page, 0);
    let r = app
        .post(&format!("{squad}/characters/{id}/refresh"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    for _ in 0..100 {
        if app.fake.lookups.load(Ordering::SeqCst) >= before + 5 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no new lookups after refresh");
}

#[tokio::test]
async fn a_squad_posts_joins_and_level_ups_to_discord() {
    let app = app(true).await;
    let squad = app.squad("Thursday raiders").await;
    let id = squad.strip_prefix("/s/").unwrap();
    let settings = format!("{squad}/settings");
    // It's set up on the settings page, out of the roster's way.
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("Discord"), "{page}");
    let (_, page) = app.get(&settings).await;
    assert!(page.contains("Post to Discord"), "{page}");

    // Setting it up says hello, so whoever pasted the URL sees it work.
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    let r = app
        .post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let hello = app.discord_messages(1).await;
    assert!(
        hello[0].contains(&format!("[Thursday raiders](<{PUBLIC_URL}/s/{id}>)")),
        "{hello:?}"
    );
    {
        let posts = app.fake.discord.lock().unwrap();
        let (path, body) = &posts[0];
        assert_eq!(
            path,
            &format!("/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}?wait=true")
        );
        assert_eq!(body["allowed_mentions"]["parse"], serde_json::json!([]));
    }
    // The page says it's on but never shows the token.
    let (_, page) = app.get(&settings).await;
    assert!(
        page.contains("Posting to Discord") && page.contains("…5678"),
        "{page}"
    );
    assert!(!page.contains(WEBHOOK_TOKEN), "{page}");

    // A character joining, then going up a level on a later refresh.
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    // The join waits for the first fetch, so it can show who joined.
    assert_eq!(app.discord_messages(2).await[1], "Aldric Thornwood joined");
    let card = app.fake.discord_embed(1);
    assert_eq!(
        card["description"],
        "Level 26 Night Elf Rogue\n\\<Order of the Lantern\\>"
    );
    // In the corner, the render cropped to the character, uploaded with the message.
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(card.get("image"), None, "{card}");
    assert_eq!(app.fake.discord_picture(1), Some(cropped_render()));
    // Going up a level with new gear and a talent point is a card.
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.fake.talents.store(1, Ordering::SeqCst);
    app.fake.renders_down.store(true, Ordering::SeqCst);
    let member = member_id(&page, 0);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    let messages = app.discord_messages(3).await;
    assert_eq!(messages[2], "Aldric Thornwood reached level 27");
    let card = app.fake.discord_embed(2);
    // The title opens the character's page, the squad its own.
    let roster = app.get(&squad).await.1;
    assert_eq!(
        card["url"],
        format!("{PUBLIC_URL}{}", character_page(&roster, 0))
    );
    assert_eq!(card["author"]["name"], "Thursday raiders");
    assert_eq!(card["author"]["url"], format!("{PUBLIC_URL}/s/{id}"));
    assert_eq!(card["color"], 0x00ff_f468, "a rogue's yellow");
    // The new render couldn't be had, so the last one kept is shown.
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(app.fake.discord_picture(2), Some(cropped_render()));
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
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_messages().len(), 3);

    // Stopping.
    let r = app.post(&format!("{squad}/discord/delete"), &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert!(app.get(&settings).await.1.contains("Post to Discord"));
    app.add(&squad, "Brena-Ashvale", "").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.fake.discord_messages().len(), 3);
}

#[tokio::test]
async fn every_version_of_a_characters_documents_is_kept() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.talents.store(1, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    app.wait_for(&squad, "Level 27").await;
    // The same documents again add nothing.
    app.refresh_quietly(&squad, &member).await;

    let db = app.db().await;
    let count = || async {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT s.endpoint, count(*) FROM armory_snapshots s
             JOIN armory_characters c ON c.id = s.armory_character_id
             WHERE c.key = ? GROUP BY s.endpoint ORDER BY s.endpoint",
        )
        .bind(KNOWN)
        .fetch_all(&db)
        .await
        .unwrap();
        rows
    };
    let expected = [
        ("equipment".to_owned(), 1),
        ("media".to_owned(), 1),
        ("professions".to_owned(), 1),
        ("specializations".to_owned(), 2),
        ("summary".to_owned(), 2),
    ];
    assert_eq!(count().await, expected);
    // They outlive the character.
    let r = app
        .post(&format!("{squad}/characters/{member}/delete"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(count().await, expected);
}

#[tokio::test]
async fn cards_get_the_new_look_once_blizzard_draws_it() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;
    // The fixture character logged in at 1794955893.
    let login = 1_794_955_893;

    // Level and gear show up, but the render is still the one drawn before this session.
    app.fake.render_drawn.store(login - 3600, Ordering::SeqCst);
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 27"
    );
    // The card shows the last look kept, and the old render isn't kept as a new look.
    assert_eq!(app.fake.discord_picture(2), Some(cropped_render()));
    let looks = || async {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM armory_renders")
            .fetch_one(&app.db().await)
            .await
            .unwrap();
        n
    };
    assert_eq!(looks().await, 1);

    // Still the old one on the next refresh: nothing to edit.
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_edits.lock().unwrap().len(), 0);

    // Blizzard draws the new one: it's kept, and the card is edited to show it.
    app.fake.render_drawn.store(login + 600, Ordering::SeqCst);
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(looks().await, 2);
    for _ in 0..100 {
        if !app.fake.discord_edits.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let edits = app.fake.discord_edits.lock().unwrap().clone();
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
    let new_look = zesquad_core::render::crop(
        &std::fs::read(format!(
            "{}/crates/zesquad-core/fixtures/render-2.png",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    );
    assert_eq!(picture, &new_look);

    // Once is enough.
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_edits.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn every_new_look_is_kept() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    let db = app.db().await;
    let kept = || async {
        let rows: Vec<(Option<i64>, Vec<u8>)> = sqlx::query_as(
            "SELECT r.level, p.png FROM armory_renders r
             JOIN render_pictures p ON p.armory_render_id = r.id
             JOIN armory_characters c ON c.id = r.armory_character_id
             WHERE c.key = ? ORDER BY r.id",
        )
        .bind(KNOWN)
        .fetch_all(&db)
        .await
        .unwrap();
        rows
    };
    // The first fetch keeps the render, cropped.
    assert_eq!(kept().await, [(Some(26), cropped_render())]);

    // Without new gear the render isn't fetched again, even if it changed.
    app.fake.render_changed.store(true, Ordering::SeqCst);
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(kept().await.len(), 1);

    // New gear fetches it, and a new look is kept.
    app.fake.level.store(27, Ordering::SeqCst);
    app.fake.gear.lock().unwrap().push(equipped(
        9001,
        "Gloves of the Quiet Lantern",
        "Hands",
        "rare",
    ));
    app.refresh_quietly(&squad, &member).await;
    let looks = kept().await;
    assert_eq!(looks.len(), 2);
    assert_eq!(looks[1].0, Some(27));
    assert_ne!(looks[1].1, looks[0].1);

    // Other gear with the same look keeps nothing more.
    app.fake.gear.lock().unwrap().clear();
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(kept().await.len(), 2);
}

#[tokio::test]
async fn joins_are_posted_once_the_armory_answered() {
    let app = app(true).await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    let first = app.squad("Raiders").await;
    app.add(&first, "Aldric-Thornwood", "").await;
    app.wait_for(&first, "Level 26").await;
    let second = app.squad("Thursday raiders").await;
    app.post(&format!("{second}/discord"), &[("webhook", url.as_str())])
        .await;
    app.discord_messages(1).await;

    // A character the Armory doesn't know is the line of text.
    app.add(&second, "Brena-Ashvale", "").await;
    let messages = app.discord_messages(2).await;
    assert!(
        messages[1].starts_with("**Brena Ashvale** joined [Thursday raiders]")
            && messages[1].contains(").\n-# "),
        "{messages:?}"
    );
    // One already fetched for another squad is a card straight away.
    app.add(&second, "Aldric-Thornwood", "").await;
    assert_eq!(app.discord_messages(3).await[2], "Aldric Thornwood joined");
    // Each join is posted once.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.fake.discord_messages().len(), 3);
}

#[tokio::test]
async fn at_max_level_only_new_good_gear_is_posted() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;

    app.fake.level.store(60, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood reached level 60"
    );
    assert_eq!(app.fake.discord_picture(2), Some(cropped_render()));

    // A new epic is news.
    let helm = equipped(9100, "Helm of the Lantern Watch", "Head", "epic");
    app.fake.gear.lock().unwrap().push(helm.clone());
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(4).await[3],
        "Aldric Thornwood has new gear"
    );
    let card = app.fake.discord_embed(3);
    assert_eq!(
        card["fields"][0]["value"],
        "🟪 [Helm of the Lantern Watch](<https://www.wowhead.com/forever/item=9100>) · Head"
    );
    assert_eq!(card["thumbnail"]["url"], "attachment://render.png");
    assert_eq!(app.fake.discord_picture(3), Some(cropped_render()));

    // Taking it off for another set and putting it back on isn't, and neither is a green.
    app.fake.gear.lock().unwrap().clear();
    app.refresh_quietly(&squad, &member).await;
    app.fake.gear.lock().unwrap().push(helm);
    app.refresh_quietly(&squad, &member).await;
    app.fake.gear.lock().unwrap().push(equipped(
        9200,
        "Belt of Mild Interest",
        "Waist",
        "uncommon",
    ));
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(
        app.fake.discord_messages().len(),
        4,
        "{:?}",
        app.fake.discord_messages()
    );
}

#[tokio::test]
async fn profession_ranks_are_posted() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    let url = format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{WEBHOOK_TOKEN}");
    app.post(&format!("{squad}/discord"), &[("webhook", url.as_str())])
        .await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let member = member_id(&page, 0);
    app.discord_messages(2).await;
    // No render was ever had for this one.
    sqlx::query("DELETE FROM armory_renders")
        .execute(&app.db().await)
        .await
        .unwrap();
    app.fake.renders_down.store(true, Ordering::SeqCst);
    let set = |name: &str, skill, max| {
        app.fake
            .professions
            .lock()
            .unwrap()
            .insert(name.to_owned(), (skill, max));
    };

    // Skill points alone aren't news.
    set("Skinning", 170, 225);
    app.refresh_quietly(&squad, &member).await;
    assert_eq!(app.fake.discord_messages().len(), 2);

    // Training the next rank is, at any level.
    set("Skinning", 225, 300);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(3).await[2],
        "Aldric Thornwood is now an Artisan in Skinning"
    );
    // Without a render, the avatar, with the fetch time so Discord doesn't show one it
    // cached earlier.
    let card = app.fake.discord_embed(2);
    let avatar = card["thumbnail"]["url"].as_str().unwrap();
    assert!(
        avatar
            .starts_with("https://render.worldofwarcraft.com/forever-eu/character/1-avatar.jpg?v="),
        "{card}"
    );
    assert_eq!(app.fake.discord_picture(2), None);

    // Together with a level-up it goes on the level card, secondaries too.
    set("Cooking", 75, 150);
    app.fake.level.store(27, Ordering::SeqCst);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(4).await[3],
        "Aldric Thornwood reached level 27"
    );
    let card = app.fake.discord_embed(3);
    assert_eq!(card["fields"][0]["name"], "Professions");
    assert_eq!(card["fields"][0]["value"], "🍳 Journeyman Cooking");

    // And so is reaching 300.
    set("Skinning", 300, 300);
    app.post(&format!("{squad}/characters/{member}/refresh"), &[])
        .await;
    assert_eq!(
        app.discord_messages(5).await[4],
        "Aldric Thornwood mastered Skinning"
    );
}

#[tokio::test]
async fn armory_details_stay_while_refreshing_and_after_a_failure() {
    let app = app(true).await;
    let squad = app.squad("Raiders").await;
    app.add(&squad, "Aldric-Thornwood", "").await;
    let page = app.wait_for(&squad, "Level 26").await;
    let refresh = format!("{squad}/characters/{}/refresh", member_id(&page, 0));

    let held = app.fake.gate.write().await;
    app.post(&refresh, &[]).await;
    let (_, page) = app.get(&squad).await;
    assert!(
        page.contains("Updating from the Armory") && page.contains("Level 26"),
        "{page}"
    );
    app.fake.down.store(true, Ordering::SeqCst);
    drop(held);

    let page = app.wait_for(&squad, "what it said before").await;
    assert!(page.contains("Couldn't reach the Armory"), "{page}");
    for shown in ["Level 26", "Rogue", "Order of the Lantern"] {
        assert!(page.contains(shown), "missing {shown:?} in {page}");
    }
    let (_, character) = app.get(&character_page(&page, 0)).await;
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
