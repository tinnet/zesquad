use crate::support::*;

#[tokio::test]
async fn creating_a_squad_leads_to_its_page() {
    let app = app(false).await;
    let squad = app.squad("  Thursday   raiders ").await;
    let id = squad.strip_prefix("/s/").unwrap();
    assert_eq!(id.len(), 26, "{id}");
    assert!(
        id.bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() && !b"ilou".contains(&c)),
        "{id}"
    );
    let (status, page) = app.get(&squad).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(">Thursday raiders</h1>"), "{page}");
    assert!(page.contains("No characters yet"));
}

#[tokio::test]
async fn squads_with_an_old_uuid_link_still_open() {
    let app = app(false).await;
    let old = "3f2b9c1e-8a4d-4e7f-9b21-6c0d5a7e8f13";
    let db = db::open(&app.dir.path().join("zesquad.db")).await;
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at, updated_at)
         VALUES (?, 'Old raiders', 'eu', '2020-01-01 00:00:00', '2020-01-01 00:00:00')",
    )
    .bind(old)
    .execute(&db)
    .await
    .unwrap();
    let (status, page) = app.get(&format!("/s/{old}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(">Old raiders</h1>"), "{page}");
}

#[tokio::test]
async fn a_squad_needs_a_name() {
    let app = app(false).await;
    let r = app.post("/squads", &[("name", "   ")]).await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.text().await.unwrap().contains("give the squad a name"));
}

#[tokio::test]
async fn the_squads_page_lists_squads_you_opened() {
    let app = app(false).await;
    let (_, page) = app.get("/squads").await;
    assert!(!page.contains("Your squads"), "{page}");

    let raiders = app.squad("Raiders").await;
    let alts = app.squad("Alt army").await;
    app.add(&raiders, "Aldric-Thornwood", "").await;

    // Each squad page remembers itself, newest first.
    let r = app.get_with(&raiders, "").await;
    let set = r.headers()[header::SET_COOKIE].to_str().unwrap().to_owned();
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && !set.contains("Secure"),
        "{set}"
    );
    let cookie = recent_cookie(&r);
    let cookie = recent_cookie(&app.get_with(&alts, &cookie).await);
    let page = app.get_with("/squads", &cookie).await.text().await.unwrap();
    let (first, second) = (
        page.find("Alt army").unwrap(),
        page.find("Raiders").unwrap(),
    );
    assert!(first < second, "{page}");
    assert!(
        page.contains("1 character<") && page.contains("0 characters"),
        "{page}"
    );
    assert!(page.contains(&format!("href=\"{raiders}\"")), "{page}");

    // Opening one again moves it to the top.
    let cookie = recent_cookie(&app.get_with(&raiders, &cookie).await);
    let page = app.get_with("/squads", &cookie).await.text().await.unwrap();
    assert!(page.find("Raiders").unwrap() < page.find("Alt army").unwrap());

    // Forgetting takes it off the list and leaves the squad alone.
    let alts_id = alts.strip_prefix("/s/").unwrap();
    let r = app
        .http
        .post(format!("{}/recent/{alts_id}/forget", app.base))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/squads");
    let cookie = recent_cookie(&r);
    let page = app.get_with("/squads", &cookie).await.text().await.unwrap();
    assert!(
        page.contains("Raiders") && !page.contains("Alt army"),
        "{page}"
    );
    assert_eq!(app.get(&alts).await.0, StatusCode::OK);

    // Forgetting the last one clears the cookie.
    let raiders_id = raiders.strip_prefix("/s/").unwrap();
    let r = app
        .http
        .post(format!("{}/recent/{raiders_id}/forget", app.base))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert!(
        r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
}

#[tokio::test]
async fn squads_that_are_gone_or_made_up_drop_off_the_list() {
    let app = app(false).await;
    let raiders = app.squad("Raiders").await;
    let raiders_id = raiders.strip_prefix("/s/").unwrap();
    let gone = "00000000000000000000000001";
    let cookie = format!("zesquad_recent={gone}.{raiders_id}.<b>nope</b>");
    let r = app.get_with("/squads", &cookie).await;
    assert_eq!(r.status(), StatusCode::OK);
    // The cookie is written back without the squad that doesn't exist.
    assert_eq!(recent_cookie(&r), format!("zesquad_recent={raiders_id}"));
    let page = r.text().await.unwrap();
    assert!(page.contains("Raiders") && !page.contains("nope"), "{page}");

    // A 404 isn't remembered.
    let r = app.get_with(&format!("/s/{gone}"), "").await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    assert_eq!(set_cookie(&r, "zesquad_recent"), None);
}

#[tokio::test]
async fn the_recent_cookie_is_secure_behind_https() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let r = app
        .http
        .get(format!("{}{squad}", app.base))
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap();
    assert!(
        r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("; Secure")
    );
}

#[tokio::test]
async fn a_squad_page_shows_its_full_link_to_copy() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    let (_, page) = app.get(&squad).await;
    let link = format!("{}{squad}", app.base);
    assert!(
        page.contains(&format!("data-copy-text=\"{link}\" hidden>Copy link<")),
        "{page}"
    );
    let script = page
        .split("src=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/share.js?")))
        .unwrap();
    assert_eq!(app.get(script).await.0, StatusCode::OK);
    // Empty, the form stays above, where the empty roster says it is; with characters, a
    // phone shows them first.
    assert!(
        !page.contains("has-members") && page.contains("Add the first one above"),
        "{page}"
    );
    app.add(&squad, "Aldric-Thornwood", "").await;
    assert!(
        app.get(&squad)
            .await
            .1
            .contains("<section id=\"roster\" class=\"has-members\"")
    );

    // Behind a proxy, the link is the one the browser used.
    let page = app
        .http
        .get(format!("{}{squad}", app.base))
        .header("x-forwarded-host", "squads.example")
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(&format!("data-copy-text=\"https://squads.example{squad}\"")),
        "{page}"
    );

    // A host that isn't one counts for nothing: the link has the one it was really sent to.
    let page = app
        .http
        .get(format!("{}{squad}", app.base))
        .header("x-forwarded-host", "evil.example/\"><script>")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        page.contains(&format!("data-copy-text=\"{link}\"")) && !page.contains("evil"),
        "{page}"
    );
}

#[tokio::test]
async fn link_previews_show_the_squad_and_pages_have_an_icon() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(
        front.contains(r#"<meta property="og:title" content="zesquad">"#),
        "{front}"
    );
    let icon = front
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/favicon.svg?")))
        .unwrap();
    let r = app
        .http
        .get(format!("{}{icon}", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CONTENT_TYPE], "image/svg+xml");

    let squad = app.squad("Thursday <raiders>").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.add(&squad, "Brena-Ashvale", "").await;
    // The count is the whole squad's, whatever the filter.
    let (_, page) = app.get(&format!("{squad}?tag=raid")).await;
    assert!(
        page.contains(r#"<meta property="og:title" content="Thursday &lt;raiders&gt;">"#),
        "{page}"
    );
    assert!(
        page.contains(
            r#"<meta property="og:description" content="2 characters in Europe on zesquad"#
        ),
        "{page}"
    );
    assert_eq!(page.matches("property=\"og:title\"").count(), 1, "{page}");
}

#[tokio::test]
async fn renaming_a_squad() {
    let app = app(false).await;
    let squad = app.squad("Old name").await;
    let (_, page) = app.get(&squad).await;
    assert!(
        page.contains(&format!("href=\"{squad}/settings\"")),
        "{page}"
    );
    let r = app
        .post(&format!("{squad}/name"), &[("name", "New name")])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], format!("{squad}/settings"));
    assert!(
        app.get(&format!("{squad}/settings"))
            .await
            .1
            .contains("value=\"New name\"")
    );
    assert!(app.get(&squad).await.1.contains(">New name</h1>"));
}

#[tokio::test]
async fn a_squad_needs_a_known_region() {
    let app = app(false).await;
    let r = app
        .post("/squads", &[("name", "Raiders"), ("region", "kr")])
        .await;
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = r.text().await.unwrap();
    assert!(page.contains("unknown region"), "{page}");
    assert!(page.contains(r#"value="Raiders""#), "{page}");
}

#[tokio::test]
async fn only_working_discord_webhooks_are_kept() {
    let app = app(false).await;
    let squad = app.squad("Raiders").await;
    for (url, says) in [
        (
            "https://evil.example/api/webhooks/1/x",
            "isn&#039;t a Discord webhook URL",
        ),
        ("not a url", "isn&#039;t a Discord webhook URL"),
        (
            &*format!("https://discord.com/api/webhooks/{DELETED_WEBHOOK}/{WEBHOOK_TOKEN}"),
            "Discord didn&#039;t take a message",
        ),
    ] {
        let r = app
            .post(&format!("{squad}/discord"), &[("webhook", url)])
            .await;
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY, "{url}");
        let page = r.text().await.unwrap();
        assert!(page.contains(says), "{url}: {page}");
        assert!(page.contains("Post to Discord"), "{page}");
    }
    assert_eq!(app.fake.discord_messages(), Vec::<String>::new());
}

#[tokio::test]
async fn starting_a_squad_takes_a_login_and_makes_you_its_owner() {
    let app = app_with_login(None).await;
    let (_, front) = app.get("/squads").await;
    assert!(
        front.contains("Log in with Battle.net to start a squad"),
        "{front}"
    );
    assert!(
        !front.contains("method=\"post\" action=\"/squads\""),
        "{front}"
    );
    let r = app.post("/squads", &[("name", "Sneaky")]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/auth/login?next=%2Fsquads");
    let db = app.db().await;
    let squads: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM squads")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(squads, 0);

    let me = log_in_bnet(&app, "/").await;
    let (_, front) = app.page_as(&me, "/squads").await;
    assert!(
        front.contains("method=\"post\" action=\"/squads\""),
        "{front}"
    );
    let squad = app.squad_as(&me, "Thursday raiders").await;
    let id = squad.strip_prefix("/s/").unwrap();
    let (visibility, token): (String, String) =
        sqlx::query_as("SELECT visibility, invite_token FROM squads WHERE id = ?")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(visibility, "unlisted");
    assert_eq!(token.len(), 64);
    let members: Vec<(String, String)> = sqlx::query_as(
        "SELECT u.battletag, m.role FROM squad_members m JOIN users u ON u.id = m.user_id
         WHERE m.squad_id = ?",
    )
    .bind(id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(members, [("Testhero#1234".to_owned(), "owner".to_owned())]);
}

#[tokio::test]
async fn without_accounts_squads_are_open_and_nobodys() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(!front.contains("to start a squad"), "{front}");
    let squad = app.squad("Thursday raiders").await;
    let db = app.db().await;
    let (visibility, token): (String, Option<String>) =
        sqlx::query_as("SELECT visibility, invite_token FROM squads WHERE id = ?")
            .bind(squad.strip_prefix("/s/").unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((visibility.as_str(), token), ("open", None));
    let members: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM squad_members")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(members, 0);
}

#[tokio::test]
async fn only_members_change_a_squad() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let r = app
        .post_as(
            &owner,
            &format!("{squad}/characters"),
            &[("character", "Aldric-Thornwood"), ("tags", "raid")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let (_, page) = app.page_as(&owner, &squad).await;
    let id = member_id(&page, 0);
    assert!(
        page.contains("action=\"/s/") && page.contains("/characters\""),
        "{page}"
    );
    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&owner, &settings).await;
    assert!(page.contains("Rename"), "{page}");
    assert!(page.contains("<h2>Tag colours</h2>"), "{page}");
    let db = app.db().await;
    let before = squad_state(&db, &squad).await;

    // Logged out or not in the squad: the roster, read-only, and every change refused.
    for who in ["", stranger.as_str()] {
        let (status, page) = app.page_as(who, &squad).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("Thursday raiders") && page.contains("Aldric"),
            "{page}"
        );
        assert!(!page.contains("method=\"post\" action=\"/s/"), "{page}");
        assert!(
            page.contains("Ask a member for the invite link to edit"),
            "{page}"
        );
        assert!(!page.contains("/settings\""), "{page}");
        assert_eq!(app.page_as(who, &settings).await.0, StatusCode::FORBIDDEN);
        let (status, partial) = app.page_as(who, &format!("{squad}/roster")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!partial.contains("method=\"post\""), "{partial}");
        for (path, form) in squad_posts(&id) {
            let r = app.post_as(who, &format!("{squad}{path}"), &form).await;
            assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path}");
            assert!(r.text().await.unwrap().contains("invite link"), "{path}");
            // htmx can't swap a 403, so it's told to reload, which shows the read-only page.
            let r = app.htmx_as(who, &format!("{squad}{path}"), &form).await;
            assert_eq!(r.status(), StatusCode::OK, "{path}");
            assert_eq!(r.headers()["hx-refresh"], "true", "{path}");
        }
    }
    assert_eq!(squad_state(&db, &squad).await, before);

    // A member edits the roster, but renaming and Discord are the owner's.
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    sqlx::query(
        "INSERT INTO squad_members (squad_id, user_id, role, created_at, updated_at)
         SELECT ?, id, 'member', created_at, created_at FROM users
         WHERE battletag = 'Friendly#5678'",
    )
    .bind(squad.strip_prefix("/s/").unwrap())
    .execute(&db)
    .await
    .unwrap();
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(page.contains("/characters\""), "{page}");
    assert!(!page.contains("Ask a member"), "{page}");
    let (status, page) = app.page_as(&friend, &settings).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !page.contains("Rename") && !page.contains("Discord"),
        "{page}"
    );
    for (path, form) in squad_posts(&id) {
        let r = app.post_as(&friend, &format!("{squad}{path}"), &form).await;
        let expected = if path.starts_with("/name") || path.starts_with("/discord") {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::FOUND
        };
        assert_eq!(r.status(), expected, "{path}");
    }
    let r = app
        .post_as(&owner, &format!("{squad}/name"), &[("name", "Renamed")])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let (_, page) = app.page_as("", &squad).await;
    assert!(page.contains("Renamed"), "{page}");
}

#[tokio::test]
async fn a_private_squad_is_not_there_for_anyone_else() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let squad = app.squad_as(&owner, "Secret raiders").await;
    let db = app.db().await;
    sqlx::query("UPDATE squads SET visibility = 'private'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(app.page_as(&owner, &squad).await.0, StatusCode::OK);
    for who in ["", stranger.as_str()] {
        let (status, page) = app.page_as(who, &squad).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!page.contains("Secret raiders"), "{page}");
        assert_eq!(
            app.page_as(who, &format!("{squad}/roster")).await.0,
            StatusCode::NOT_FOUND
        );
        for (path, form) in squad_posts("1") {
            let r = app.post_as(who, &format!("{squad}{path}"), &form).await;
            assert_eq!(r.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}

#[tokio::test]
async fn open_squads_stay_editable_by_anyone_with_the_link() {
    let app = app_with_login(None).await;
    let db = app.db().await;
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at, updated_at)
         VALUES ('oldsquad', 'Old raiders', 'eu', '2020-01-01 00:00:00', '2020-01-01 00:00:00')",
    )
    .execute(&db)
    .await
    .unwrap();
    let r = app.add("/s/oldsquad", "Aldric-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let r = app
        .post("/s/oldsquad/name", &[("name", "Older raiders")])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let (_, page) = app.get("/s/oldsquad").await;
    assert!(
        page.contains("Older raiders") && page.contains("see and edit"),
        "{page}"
    );
}

#[tokio::test]
async fn with_accounts_off_only_open_squads_change_and_private_ones_stay_hidden() {
    let app = app(false).await;
    let open = app.squad("Thursday raiders").await;
    let private = app.squad("Secret raiders").await;
    let unlisted = app.squad("Quiet raiders").await;
    let db = app.db().await;
    // As if made while accounts were on, which are now off.
    for (squad, visibility) in [(&private, "private"), (&unlisted, "unlisted")] {
        sqlx::query("UPDATE squads SET visibility = ? WHERE id = ?")
            .bind(visibility)
            .bind(squad.strip_prefix("/s/").unwrap())
            .execute(&db)
            .await
            .unwrap();
    }
    let r = app.add(&open, "Aldric-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let (_, page) = app.get(&format!("{open}/settings")).await;
    assert!(
        page.contains("Rename") && page.contains("Discord"),
        "{page}"
    );
    // Nobody's a member, so there's no invite link or members list.
    assert!(
        !page.contains("Invite link") && !page.contains("Members ("),
        "{page}"
    );

    let (status, page) = app.get(&private).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!page.contains("Secret raiders"), "{page}");
    assert_eq!(
        app.add(&private, "Aldric-Thornwood", "").await.status(),
        StatusCode::NOT_FOUND
    );

    let (status, page) = app.get(&unlisted).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !page.contains("/settings\"") && page.contains("Quiet raiders"),
        "{page}"
    );
    assert_eq!(
        app.get(&format!("{unlisted}/settings")).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.add(&unlisted, "Aldric-Thornwood", "").await.status(),
        StatusCode::FORBIDDEN
    );

    // Nor does the squads page list the private one from the browser's history.
    let ids = [&private, &unlisted]
        .map(|p| p.strip_prefix("/s/").unwrap().to_owned())
        .join(".");
    let (_, front) = app
        .page_as(&format!("zesquad_recent={ids}"), "/squads")
        .await;
    assert!(
        front.contains("Quiet raiders") && !front.contains("Secret raiders"),
        "{front}"
    );
}

#[tokio::test]
async fn friends_join_with_the_invite_link() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&owner, &squad).await;
    assert!(page.contains("Anyone with this link can look"), "{page}");
    assert!(!page.contains("/join/"), "{page}");
    let (_, page) = app.page_as(&owner, &settings).await;
    assert!(
        page.contains("Anyone with this link can join and edit"),
        "{page}"
    );
    let invite = invite_path(&page);
    assert_eq!(invite.len(), "/join/".len() + 64, "{invite}");
    // Outsiders don't see it.
    let (_, outside) = app.page_as("", &squad).await;
    assert!(!outside.contains("/join/"), "{outside}");

    // Logged out: log in first, then back to the invite.
    let r = app.get_with(&invite, "").await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(
        r.headers()[header::LOCATION],
        format!("/auth/login?next={}", urlencode(&invite))
    );
    let friend = log_in_as(&app, FRIEND_CODE, &invite).await;
    // Opening it only asks; it never joins by itself.
    let (status, page) = app.page_as(&friend, &invite).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("Join <em>Thursday raiders</em>?") && page.contains("Friendly#5678"),
        "{page}"
    );
    let r = app
        .post_as(
            &friend,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = app.post_as(&friend, &invite, &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], squad.as_str());
    let r = app
        .post_as(
            &friend,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    // Members pass the link on too, but can't reset it.
    let (_, page) = app.page_as(&friend, &settings).await;
    assert_eq!(invite_path(&page), invite);
    assert!(!page.contains("/invite/reset"), "{page}");
    // Already in: the invite goes straight to the squad, and joining again changes nothing.
    let r = app.get_with(&invite, &friend).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], squad.as_str());
    app.post_as(&owner, &invite, &[]).await;
    let db = app.db().await;
    let roles: Vec<String> =
        sqlx::query_scalar("SELECT role FROM squad_members ORDER BY created_at, role DESC")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(roles, ["owner", "member"]);

    // A made-up token is nothing.
    assert_eq!(
        app.page_as(&friend, "/join/nope").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_owner_can_reset_the_invite_link() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let old = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    app.post_as(&friend, &old, &[]).await;
    let r = app
        .post_as(&friend, &format!("{squad}/invite/reset"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = app
        .post_as(&owner, &format!("{squad}/invite/reset"), &[])
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let new = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    assert_ne!(new, old);
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    assert_eq!(app.page_as(&stranger, &old).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        app.post_as(&stranger, &old, &[]).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(app.page_as(&stranger, &new).await.0, StatusCode::OK);
    // Whoever joined stays.
    let r = app
        .post_as(
            &friend,
            &format!("{squad}/characters"),
            &[("character", "Bryn-Ashvale")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
}

#[tokio::test]
async fn without_accounts_there_are_no_invites() {
    let app = app(false).await;
    let squad = app.squad("Thursday raiders").await;
    let (_, page) = app.get(&squad).await;
    assert!(!page.contains("/join/"), "{page}");
    assert_eq!(app.get("/join/anything").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn squads_from_before_accounts_go_to_whoever_opens_them_first() {
    let app = app_with_login(None).await;
    let db = app.db().await;
    sqlx::query(
        "INSERT INTO squads (id, name, region, created_at, updated_at)
         VALUES ('oldsquad', 'Old raiders', 'eu', '2020-01-01 00:00:00', '2020-01-01 00:00:00')",
    )
    .execute(&db)
    .await
    .unwrap();
    // Logged out, it stays as it was.
    let (_, page) = app.get("/s/oldsquad").await;
    assert!(
        page.contains("see and edit") && !page.contains("/join/"),
        "{page}"
    );
    let me = log_in_as(&app, GOOD_CODE, "/").await;
    // Opening it claims it, and the browser asks again for the page of what's now theirs.
    let r = app.get_with("/s/oldsquad/settings", &me).await;
    assert_eq!(r.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(r.headers()[header::LOCATION], "/s/oldsquad/settings");
    let (_, page) = app.page_as(&me, "/s/oldsquad/settings").await;
    assert!(
        page.contains("Anyone with this link can join and edit"),
        "{page}"
    );
    assert!(page.contains("/invite/reset"), "{page}");
    let (visibility, role): (String, String) = sqlx::query_as(
        "SELECT s.visibility, m.role FROM squads s JOIN squad_members m ON m.squad_id = s.id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((visibility.as_str(), role.as_str()), ("unlisted", "owner"));
    // The next one is too late: they can look, not edit.
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let (_, page) = app.page_as(&friend, "/s/oldsquad").await;
    assert!(page.contains("Ask a member for the invite link"), "{page}");
    let r = app.add("/s/oldsquad", "Aldric-Thornwood", "").await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_owner_chooses_who_can_see_a_squad() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let squad = app.squad_as(&owner, "Secret raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    app.post_as(&friend, &invite, &[]).await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;

    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&owner, &settings).await;
    assert!(page.contains("Who can see it"), "{page}");
    assert!(
        page.contains("value=\"unlisted\" checked") && page.contains("value=\"private\""),
        "{page}"
    );
    // Only the owner chooses.
    let (_, page) = app.page_as(&friend, &settings).await;
    assert!(!page.contains("Who can see it"), "{page}");
    let to = |v: &'static str| [("visibility", v)];
    let r = app
        .post_as(&friend, &format!("{squad}/visibility"), &to("private"))
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    let r = app
        .post_as(&owner, &format!("{squad}/visibility"), &to("private"))
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], settings.as_str());
    for who in ["", stranger.as_str()] {
        for path in [&squad, &settings] {
            let (status, page) = app.page_as(who, path).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(!page.contains("Secret raiders"), "{page}");
        }
    }
    // Members still see it; previews never name it, and there's no view link to pass on.
    let (status, page) = app.page_as(&friend, &squad).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("<meta property=\"og:title\" content=\"zesquad\">"),
        "{page}"
    );
    assert!(page.contains("<title>zesquad</title>"), "{page}");
    assert!(!page.contains("data-copy-text"), "{page}");
    let (_, page) = app.page_as(&friend, &settings).await;
    assert!(page.contains("<title>zesquad</title>"), "{page}");
    assert!(page.contains("id=\"invite-link\""), "{page}");

    // Back to old squads' "open" isn't a choice, nor is anything made up.
    for bad in ["open", "everyone", ""] {
        let r = app
            .post_as(&owner, &format!("{squad}/visibility"), &to(bad))
            .await;
        assert_eq!(r.status(), StatusCode::FOUND);
        assert_eq!(
            app.page_as("", &squad).await.0,
            StatusCode::NOT_FOUND,
            "{bad}"
        );
    }
    let r = app
        .post_as(&owner, &format!("{squad}/visibility"), &to("public"))
        .await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let (status, page) = app.page_as(&stranger, &squad).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("og:title\" content=\"Secret raiders\""),
        "{page}"
    );
}

#[tokio::test]
async fn the_squads_page_lists_your_squads_first() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let raiders = app.squad_as(&owner, "Thursday raiders").await;
    let alts = app.squad_as(&friend, "Friendly alts").await;
    let secret = app.squad_as(&friend, "Friendly secrets").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{raiders}/settings")).await.1);
    app.post_as(&friend, &invite, &[]).await;

    // The friend is in two squads, one theirs, and their squads page says so.
    let (_, front) = app.page_as(&friend, "/squads").await;
    let section = front.split("<section class=\"intro\">").next().unwrap();
    assert!(section.contains("Thursday raiders"), "{section}");
    assert!(section.contains("yours · 0 characters"), "{section}");
    assert!(!section.contains("Forget"), "{section}");

    // The owner opened the friend's squads in this browser; only the one they can still see
    // stays, after their own.
    app.post_as(
        &friend,
        &format!("{secret}/visibility"),
        &[("visibility", "private")],
    )
    .await;
    let ids = |paths: &[&String]| {
        paths
            .iter()
            .map(|p| p.strip_prefix("/s/").unwrap())
            .collect::<Vec<_>>()
            .join(".")
    };
    let cookie = format!(
        "{owner}; zesquad_recent={}",
        ids(&[&secret, &alts, &raiders])
    );
    let (_, front) = app.page_as(&cookie, "/squads").await;
    let section = front.split("<section class=\"intro\">").next().unwrap();
    let raiders_at = section.find("Thursday raiders").unwrap();
    let alts_at = section.find("Friendly alts").unwrap();
    assert!(raiders_at < alts_at, "{section}");
    assert!(section.contains("Also opened in this browser"), "{section}");
    assert!(!section.contains("Friendly secrets"), "{section}");
    // Logged out, the same browser sees only what anyone with the links may.
    let (_, front) = app
        .page_as(
            &format!("zesquad_recent={}", ids(&[&secret, &alts, &raiders])),
            "/squads",
        )
        .await;
    let section = front.split("<section class=\"intro\">").next().unwrap();
    assert!(
        section.contains("Friendly alts") && section.contains("Thursday raiders"),
        "{section}"
    );
    assert!(!section.contains("Friendly secrets"), "{section}");
}

#[tokio::test]
async fn members_see_each_other_and_the_owner_manages_them() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let stranger = log_in_as(&app, STRANGER_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    app.post_as(&friend, &invite, &[]).await;
    app.post_as(&stranger, &invite, &[]).await;
    let db = app.db().await;
    let friend_id = user_id(&db, "Friendly#5678").await;
    let owner_id = user_id(&db, "Testhero#1234").await;

    let settings = format!("{squad}/settings");
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(!page.contains("Members ("), "{page}");
    let (_, page) = app.page_as(&friend, &settings).await;
    assert!(page.contains("Members (3)"), "{page}");
    assert!(
        page.contains("<strong>Testhero#1234</strong> · owner"),
        "{page}"
    );
    assert!(
        page.contains("<strong>Friendly#5678</strong> · you"),
        "{page}"
    );
    assert!(
        page.contains("/leave") && !page.contains("/members/"),
        "{page}"
    );
    assert!(!page.contains("Delete squad"), "{page}");
    // Anyone else never sees BattleTags.
    let (_, page) = app.page_as("", &squad).await;
    assert!(
        !page.contains("Testhero#1234") && !page.contains("Members ("),
        "{page}"
    );

    // A member can't remove anyone; the owner can't be removed.
    let remove = |id: i64| format!("{squad}/members/{id}/delete");
    let r = app.post_as(&friend, &remove(owner_id), &[]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    app.post_as(&owner, &remove(owner_id), &[]).await;
    // The owner removes the friend, who can then only look, and can't come back with the
    // invite link they saw as a member: it changed.
    let r = app.post_as(&owner, &remove(friend_id), &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    let (_, page) = app.page_as(&friend, &squad).await;
    assert!(page.contains("Ask a member for the invite link"), "{page}");
    assert_eq!(
        app.page_as(&friend, &settings).await.0,
        StatusCode::FORBIDDEN
    );
    let r = app.post_as(&friend, &invite, &[]).await;
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let (_, page) = app.page_as(&owner, &settings).await;
    assert_ne!(invite_path(&page), invite);
    assert!(
        page.contains("Members (2)") && !page.contains("Friendly#5678"),
        "{page}"
    );

    // The stranger leaves (the invite link stays as it is); the owner can't.
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    let r = app.post_as(&stranger, &format!("{squad}/leave"), &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(
        invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1),
        invite
    );
    let r = app.post_as(&owner, &format!("{squad}/leave"), &[]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let roles: Vec<String> = sqlx::query_scalar("SELECT role FROM squad_members")
        .fetch_all(&db)
        .await
        .unwrap();
    assert_eq!(roles, ["owner"]);
}

#[tokio::test]
async fn the_owner_can_delete_a_squad() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let friend = log_in_as(&app, FRIEND_CODE, "/").await;
    let squad = app.squad_as(&owner, "Thursday raiders").await;
    let invite = invite_path(&app.page_as(&owner, &format!("{squad}/settings")).await.1);
    app.post_as(&friend, &invite, &[]).await;
    app.post_as(
        &friend,
        &format!("{squad}/characters"),
        &[("character", "Bryn-Ashvale"), ("tags", "raid")],
    )
    .await;
    let r = app.post_as(&friend, &format!("{squad}/delete"), &[]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let (_, page) = app.page_as(&friend, &format!("{squad}/settings")).await;
    assert!(!page.contains("Delete squad"), "{page}");
    let (_, page) = app.page_as(&owner, &format!("{squad}/settings")).await;
    assert!(page.contains("Delete squad"), "{page}");
    let r = app.post_as(&owner, &format!("{squad}/delete"), &[]).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()[header::LOCATION], "/squads");
    assert_eq!(app.page_as(&owner, &squad).await.0, StatusCode::NOT_FOUND);
    let db = app.db().await;
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM characters) + (SELECT COUNT(*) FROM tags) + (SELECT COUNT(*) FROM character_tag)
              + (SELECT COUNT(*) FROM squad_members) + (SELECT COUNT(*) FROM squads)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn public_squads_are_listed_for_everyone() {
    let app = app_with_login(None).await;
    let owner = log_in_as(&app, GOOD_CODE, "/").await;
    let (_, front) = app.get("/").await;
    assert!(front.contains("href=\"/squads\""), "{front}");
    let (status, page) = app.get("/squads").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("No public squads yet"), "{page}");

    let listed = app.squad_as(&owner, "zebra raiders").await;
    let unlisted = app.squad_as(&owner, "Quiet alts").await;
    let first = app.squad_as(&owner, "Alpha team").await;
    for squad in [&listed, &first] {
        app.post_as(
            &owner,
            &format!("{squad}/visibility"),
            &[("visibility", "public")],
        )
        .await;
    }
    app.post_as(
        &owner,
        &format!("{first}/characters"),
        &[("character", "Aldric-Thornwood")],
    )
    .await;
    let (_, page) = app.get("/squads").await;
    let alpha = page.find("Alpha team").unwrap();
    let zebra = page.find("zebra raiders").unwrap();
    assert!(alpha < zebra, "{page}");
    assert!(page.contains("1 character · Europe"), "{page}");
    assert!(page.contains(&format!("href=\"{listed}\"")), "{page}");
    assert!(
        !page.contains("Quiet alts") && !page.contains(&unlisted),
        "{page}"
    );
}

#[tokio::test]
async fn without_accounts_there_is_no_public_list() {
    let app = app(false).await;
    let (_, front) = app.get("/").await;
    assert!(front.contains("href=\"/squads\""), "{front}");
    let (status, page) = app.get("/squads").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"method="post" action="/squads""#), "{page}");
    assert!(!page.contains("Public squads"), "{page}");
}

#[tokio::test]
async fn public_squads_can_be_searched_and_paged() {
    let app = app_with_login(None).await;
    let db = app.db().await;
    // 25 public squads, "Made-up squad 01" to 25, and one that isn't public.
    for n in 1..=25 {
        let name = zesquad_core::SquadName::new(&format!("Made-up squad {n:02}")).unwrap();
        let id = db::create_squad(&db, &name, Region::Eu, None)
            .await
            .unwrap();
        sqlx::query("UPDATE squads SET visibility = 'public' WHERE id = ?")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    let hidden = zesquad_core::SquadName::new("Made-up squad 99").unwrap();
    db::create_squad(&db, &hidden, Region::Eu, None)
        .await
        .unwrap();
    let names = |page: &str| -> Vec<String> {
        let list = &page[page.find(r#"<div id="public-list">"#).unwrap()..];
        list.split(r#"class="grow">"#)
            .skip(1)
            .map(|s| s[..s.find('<').unwrap()].to_owned())
            .collect()
    };

    // Twenty a page, by name, with the way to the next.
    let (_, page) = app.get("/squads").await;
    let first = names(&page);
    assert_eq!(first.len(), 20);
    assert_eq!(first[0], "Made-up squad 01");
    assert!(page.contains("Page 1 of 2"), "{page}");
    assert!(
        page.contains(r#"<a href="/squads?page=2" rel="next""#),
        "{page}"
    );
    assert!(page.contains("25 squads whose owners chose to list them"));
    assert!(!page.contains("rel=\"prev\""));
    let (_, page) = app.get("/squads?page=2").await;
    assert_eq!(
        names(&page),
        (21..=25)
            .map(|n| format!("Made-up squad {n}"))
            .collect::<Vec<_>>()
    );
    assert!(page.contains(r#"<a href="/squads" rel="prev""#), "{page}");
    // Past the last page is the last.
    let (_, past) = app.get("/squads?page=9").await;
    assert_eq!(names(&past), names(&page));

    // A search narrows it, any case, and the pages follow it; one that fits shows no pages.
    let (_, page) = app.get("/squads?q=SQUAD%202").await;
    assert_eq!(
        names(&page),
        (20..=25)
            .map(|n| format!("Made-up squad {n}"))
            .collect::<Vec<_>>()
    );
    assert!(page.contains(r#"name="q" value="SQUAD 2""#), "{page}");
    assert!(page.contains("6 matching “SQUAD 2”"), "{page}");
    assert!(!page.contains("class=\"pager\""), "{page}");
    let (_, page) = app.get("/squads?q=squad%2099").await;
    assert_eq!(names(&page), Vec::<String>::new());
    assert!(
        page.contains("No public squad has a name like “squad 99”"),
        "{page}"
    );
    let (_, page) = app.get("/squads?q=%25").await;
    assert_eq!(
        names(&page),
        Vec::<String>::new(),
        "wildcards are taken literally"
    );
}

#[tokio::test]
async fn your_squads_are_paged_when_there_are_many() {
    let app = app_with_login(None).await;
    let me = log_in_as(&app, GOOD_CODE, "/").await;
    let db = app.db().await;
    let my_id = user_id(&db, "Testhero#1234").await;
    let (_, page) = app.page_as(&me, "/squads").await;
    assert!(!page.contains("Your squads"), "{page}");

    // Ten fit on one page: no pages shown.
    for n in 1..=10 {
        let name = zesquad_core::SquadName::new(&format!("Made-up squad {n:02}")).unwrap();
        db::create_squad(&db, &name, Region::Eu, Some(my_id))
            .await
            .unwrap();
    }
    let (_, page) = app.page_as(&me, "/squads").await;
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 10, "{yours}");
    assert!(!yours.contains("class=\"pager\""), "{yours}");

    // One more makes two pages, the first squad joined last.
    let name = zesquad_core::SquadName::new("Made-up squad 11").unwrap();
    db::create_squad(&db, &name, Region::Eu, Some(my_id))
        .await
        .unwrap();
    let (_, page) = app.page_as(&me, "/squads").await;
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 10, "{yours}");
    assert!(yours.contains("Page 1 of 2"), "{yours}");
    assert!(
        yours.contains(r#"<a href="/squads?mine=2" rel="next""#),
        "{yours}"
    );
    let (_, page) = app.page_as(&me, "/squads?mine=2").await;
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 1, "{yours}");
    // Paging yours keeps the public squads' page and search, and the other way round.
    let (_, page) = app.page_as(&me, "/squads?mine=2&q=raid").await;
    assert!(
        page.contains(r#"<a href="/squads?q=raid" rel="prev""#),
        "{page}"
    );
    assert!(
        page.contains(r#"<input type="hidden" name="mine" value="2">"#),
        "{page}"
    );
}
