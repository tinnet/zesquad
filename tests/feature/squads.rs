use crate::support::*;
use db::{Role, Visibility};
use laravel::http::Method;

#[laravel::test]
async fn creating_a_squad_leads_to_its_page(app: Application) {
    let squad = app.squad("  Thursday   raiders ").await;
    let id = squad.strip_prefix("/s/").unwrap();
    assert_eq!(id.len(), 26, "{id}");
    assert!(
        id.bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase() && !b"ilou".contains(&c)),
        "{id}"
    );
    let page = app.page(&squad).await;
    assert!(page.contains(">Thursday raiders</h1>"), "{page}");
    assert!(page.contains("No characters yet"));
}

#[laravel::test]
async fn squads_with_an_old_uuid_link_still_open(app: Application) {
    let old = "3f2b9c1e-8a4d-4e7f-9b21-6c0d5a7e8f13";
    db::open_squad_with_id(old, "Old raiders").await;
    let page = app.page(&format!("/s/{old}")).await;
    assert!(page.contains(">Old raiders</h1>"), "{page}");
}

#[laravel::test]
async fn a_squad_needs_a_name(app: Application) {
    let page = app
        .submit("/squads", "/squads")
        .form([("name", "   ")])
        .await
        .text();
    assert!(page.contains("give the squad a name"), "{page}");
}

#[laravel::test]
async fn the_squads_page_lists_squads_you_opened(app: Application) {
    let page = app.page("/squads").await;
    assert!(!page.contains("Your squads"), "{page}");

    let raiders = app.squad("Raiders").await;
    let alts = app.squad("Alt army").await;
    app.add(&raiders, "Aldric-Thornwood", "").await;

    // Each squad page remembers itself, newest first.
    let r = app.get(&raiders).header("x-forwarded-proto", "http").await;
    let set = r.header("set-cookie").unwrap();
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && !set.contains("Secure"),
        "{set}"
    );
    let r = app.get(&alts).with_cookies_from(&r).await;
    app.get("/squads")
        .with_cookies_from(&r)
        .await
        .assert_see_in_order(&["Alt army", "Raiders"])
        .assert_see_html("1 character<")
        .assert_see("0 characters")
        .assert_see_html(&format!("href=\"{raiders}\""));

    // Opening one again moves it to the top.
    let r = app.get(&raiders).with_cookies_from(&r).await;
    app.get("/squads")
        .with_cookies_from(&r)
        .await
        .assert_see_in_order(&["Raiders", "Alt army"]);

    // Forgetting takes it off the list and leaves the squad alone.
    let alts_id = alts.strip_prefix("/s/").unwrap();
    let r = app
        .delete(format!("/recent/{alts_id}"))
        .with_cookies_from(&r)
        .await;
    r.assert_found().assert_redirect_to("/squads");
    app.get("/squads")
        .with_cookies_from(&r)
        .await
        .assert_see("Raiders")
        .assert_dont_see("Alt army");
    app.get(&alts).await.assert_ok();

    // Forgetting the last one clears the cookie.
    let raiders_id = raiders.strip_prefix("/s/").unwrap();
    let r = app
        .delete(format!("/recent/{raiders_id}"))
        .with_cookies_from(&r)
        .await;
    r.assert_cookie_expired("zesquad_recent");
}

#[laravel::test]
async fn squads_that_are_gone_or_made_up_drop_off_the_list(app: Application) {
    let raiders = app.squad("Raiders").await;
    let raiders_id = raiders.strip_prefix("/s/").unwrap();
    let gone = "00000000000000000000000001";
    let cookie = format!("zesquad_recent={gone}.{raiders_id}.<b>nope</b>");
    let r = app.get("/squads").header("cookie", &cookie).await;
    // The cookie is written back without the squad that doesn't exist.
    r.assert_ok()
        .assert_cookie("zesquad_recent", raiders_id)
        .assert_see("Raiders")
        .assert_dont_see("nope");

    // A 404 isn't remembered.
    let r = app.get(format!("/s/{gone}")).await;
    r.assert_not_found().assert_cookie_missing("zesquad_recent");
}

#[laravel::test]
async fn the_recent_cookie_is_secure_behind_https(app: Application) {
    let squad = app.squad("Raiders").await;
    let r = app.get(&squad).header("x-forwarded-proto", "https").await;
    let set = r.header("set-cookie").unwrap();
    assert!(set.contains("; Secure"), "{set}");
}

#[laravel::test]
async fn a_squad_page_shows_its_full_link_to_copy(app: Application) {
    let squad = app.squad("Raiders").await;
    let page = app.page(&squad).await;
    let link = format!("{PUBLIC_URL}{squad}");
    assert!(
        page.contains(&format!("data-copy-text=\"{link}\" hidden>Copy link<")),
        "{page}"
    );
    let script = page
        .split("src=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/share.js?")))
        .unwrap();
    app.get(script).await.assert_ok();
    // Empty, the form stays above, where the empty roster says it is; with characters, a
    // phone shows them first.
    assert!(
        !page.contains("has-members") && page.contains("Add the first one above"),
        "{page}"
    );
    app.add(&squad, "Aldric-Thornwood", "").await;
    assert!(app.page(&squad).await.contains(" class=\"has-members\""));

    // Behind a proxy, the link is the one the browser used.
    for scheme in ["https", "http"] {
        let page = app
            .get(&squad)
            .header("x-forwarded-host", "squads.example")
            .header("x-forwarded-proto", scheme)
            .await
            .text();
        assert!(
            page.contains(&format!(
                "data-copy-text=\"{scheme}://squads.example{squad}\""
            )),
            "{page}"
        );
    }

    // A host that isn't one counts for nothing: the link has the one it was really sent to.
    let page = app
        .get(&squad)
        .header("x-forwarded-host", "evil.example/\"><script>")
        .await
        .text();
    assert!(
        page.contains(&format!("data-copy-text=\"{link}\"")) && !page.contains("evil"),
        "{page}"
    );
}

#[laravel::test]
async fn link_previews_show_the_squad_and_pages_have_an_icon(app: Application) {
    let front = app.page("/").await;
    assert!(
        front.contains(r#"<meta property="og:title" content="zesquad">"#),
        "{front}"
    );
    let icon = front
        .split("href=\"")
        .find_map(|s| s.split('"').next().filter(|h| h.contains("/favicon.svg?")))
        .unwrap();
    app.get(icon)
        .await
        .assert_ok()
        .assert_header("content-type", "image/svg+xml");

    let squad = app.squad("Thursday <raiders>").await;
    app.add(&squad, "Aldric-Thornwood", "raid").await;
    app.add(&squad, "Brena-Ashvale", "").await;
    // The count is the whole squad's, whatever the filter.
    let page = app.page(&format!("{squad}?tag=raid")).await;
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

#[laravel::test]
async fn renaming_a_squad(app: Application) {
    let squad = app.squad("Old name").await;
    let page = app.page(&squad).await;
    assert!(
        page.contains(&format!("href=\"{squad}/settings\"")),
        "{page}"
    );
    let r = app.put(&squad).form([("name", "New name")]).await;
    r.assert_found()
        .assert_redirect_to(format!("{squad}/settings"));
    assert!(
        app.page(&format!("{squad}/settings"))
            .await
            .contains("value=\"New name\"")
    );
    assert!(app.page(&squad).await.contains(">New name</h1>"));
}

#[laravel::test]
async fn a_bad_new_name_is_explained_and_changes_nothing(app: Application) {
    let squad = app.squad("Raiders").await;
    let settings = format!("{squad}/settings");
    let long = "x".repeat(65);
    let page = app
        .submit(&settings, &squad)
        .form([("_method", "put"), ("name", &long)])
        .await
        .text();
    assert!(
        page.contains("id=\"name-error\">squad names are at most 64 characters<"),
        "{page}"
    );
    assert!(page.contains(&format!("value=\"{long}\"")), "{page}");
    assert!(page.contains("<h1>Raiders · settings</h1>"), "{page}");
    // The next look at the page is clean again.
    assert!(!app.page(&settings).await.contains("name-error"));
}

#[laravel::test]
async fn a_squad_needs_a_known_region(app: Application) {
    let page = app
        .submit("/squads", "/squads")
        .form([("name", "Raiders"), ("region", "kr")])
        .await
        .text();
    assert!(page.contains("unknown region"), "{page}");
    assert!(page.contains(r#"value="Raiders""#), "{page}");
}

#[laravel::test]
async fn only_working_discord_webhooks_are_kept(app: Application) {
    let services = Services::fake();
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
        let page = app
            .submit(&format!("{squad}/settings"), &format!("{squad}/webhook"))
            .form([("webhook", url)])
            .await
            .text();
        assert!(page.contains(says), "{url}: {page}");
        assert!(page.contains("Post to Discord"), "{page}");
    }
    assert_eq!(services.discord_messages(), Vec::<String>::new());
}

#[laravel::test(app = with_login)]
async fn starting_a_squad_takes_a_login_and_makes_you_its_owner(app: Application) {
    let _services = Services::fake();
    let front = app.page("/squads").await;
    assert!(
        front.contains("Log in with Battle.net to start a squad"),
        "{front}"
    );
    assert!(
        !front.contains("method=\"post\" action=\"/squads\""),
        "{front}"
    );
    let r = app.post("/squads").form([("name", "Sneaky")]).await;
    r.assert_found()
        .assert_redirect_to("/auth/login?next=%2Fsquads");
    assert_eq!(db::squad_count().await, 0);

    let me = log_in_with_battle_net(&app, "/").await;
    let front = app.get("/squads").with_cookies_from(&me).await.text();
    assert!(
        front.contains("method=\"post\" action=\"/squads\""),
        "{front}"
    );
    let squad = app
        .post("/squads")
        .form([("name", "Thursday raiders")])
        .with_cookies_from(&me)
        .await
        .location();
    assert_eq!(db::visibility(&squad).await, Visibility::Unlisted);
    assert_eq!(db::invite_token(&squad).await.unwrap().len(), 64);
    assert_eq!(
        db::members(&squad).await,
        [("Testhero#1234".to_owned(), Role::Owner)]
    );
}

#[laravel::test]
async fn without_accounts_squads_are_open_and_nobodys(app: Application) {
    let front = app.page("/").await;
    assert!(!front.contains("to start a squad"), "{front}");
    let squad = app.squad("Thursday raiders").await;
    assert_eq!(db::visibility(&squad).await, Visibility::Open);
    assert_eq!(db::invite_token(&squad).await, None);
    assert_eq!(db::members(&squad).await, []);
}

/// Every way to change a squad, with a form for it. The character `id` must be in the squad for
/// members' requests to pass.
type Form = Vec<(&'static str, &'static str)>;

fn squad_changes(id: &str) -> Vec<(Method, String, Form)> {
    let character = format!("/characters/{id}");

    vec![
        (Method::PUT, String::new(), vec![("name", "Renamed")]),
        (
            Method::POST,
            "/webhook".into(),
            vec![("webhook", "https://discord.com/api/webhooks/1/x")],
        ),
        (Method::DELETE, "/webhook".into(), vec![]),
        (
            Method::POST,
            "/characters".into(),
            vec![("character", "Bryn-Ashvale")],
        ),
        (
            Method::POST,
            format!("{character}/tags"),
            vec![("tags", "tank")],
        ),
        (Method::DELETE, format!("{character}/tags/raid"), vec![]),
        (
            Method::PUT,
            "/tags/raid".into(),
            vec![("colour", "#ff0000")],
        ),
        (Method::POST, format!("{character}/lookups"), vec![]),
        (Method::DELETE, character, vec![]),
    ]
}

#[laravel::test(app = with_login)]
async fn only_members_change_a_squad(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let stranger = db::user("Stranger#9012").await;
    let squad = app.squad_by(Some(&owner), "Thursday raiders").await;
    let r = app
        .post(format!("{squad}/characters"))
        .form([("character", "Aldric-Thornwood"), ("tags", "raid")])
        .acting_as(&owner)
        .await;
    r.assert_found();
    let page = app.get(&squad).acting_as(&owner).await.text();
    let id = member_id(&page, 0);
    assert!(
        page.contains("action=\"/s/") && page.contains("/characters\""),
        "{page}"
    );
    let settings = format!("{squad}/settings");
    let page = app.get(&settings).acting_as(&owner).await.text();
    assert!(page.contains("Rename"), "{page}");
    assert!(page.contains("<h2>Tag colours</h2>"), "{page}");
    let before = db::squad_state(&squad).await;

    // Logged out or not in the squad: the roster, read-only, and every change refused.
    for who in [None, Some(&stranger)] {
        let page = app.get(&squad).by(who).await.assert_ok().text();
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
        app.get(&settings).by(who).await.assert_forbidden();
        let partial = app
            .get(format!("{squad}/roster"))
            .by(who)
            .await
            .assert_ok()
            .text();
        assert!(!partial.contains("method=\"post\""), "{partial}");
        for (method, path, form) in squad_changes(&id) {
            let r = app
                .request(method.clone(), format!("{squad}{path}"))
                .form(&form)
                .by(who)
                .await;
            r.assert_forbidden();
            assert!(r.text().contains("invite link"), "{path}");
            // htmx can't swap a 403, so it's told to reload, which shows the read-only page.
            let r = app
                .request(method, format!("{squad}{path}"))
                .header("hx-request", "true")
                .form(&form)
                .by(who)
                .await;
            r.assert_ok().assert_header("hx-refresh", "true");
        }
    }
    assert_eq!(db::squad_state(&squad).await, before);

    // A member edits the roster, but renaming and Discord are the owner's.
    let friend = db::user("Friendly#5678").await;
    db::join(&squad, &friend).await;
    let page = app.get(&squad).acting_as(&friend).await.text();
    assert!(page.contains("/characters\""), "{page}");
    assert!(!page.contains("Ask a member"), "{page}");
    let page = app
        .get(&settings)
        .acting_as(&friend)
        .await
        .assert_ok()
        .text();
    assert!(
        !page.contains("Rename") && !page.contains("Discord"),
        "{page}"
    );
    for (method, path, form) in squad_changes(&id) {
        let r = app
            .request(method, format!("{squad}{path}"))
            .form(&form)
            .acting_as(&friend)
            .await;
        if path.is_empty() || path == "/webhook" {
            r.assert_forbidden();
        } else {
            r.assert_found();
        }
    }
    let r = app
        .put(&squad)
        .form([("name", "Renamed")])
        .acting_as(&owner)
        .await;
    r.assert_found();
    let page = app.get(&squad).await.text();
    assert!(page.contains("Renamed"), "{page}");
}

#[laravel::test(app = with_login)]
async fn a_private_squad_is_not_there_for_anyone_else(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let stranger = db::user("Stranger#9012").await;
    let squad = app.squad_by(Some(&owner), "Secret raiders").await;
    db::set_visibility(&squad, Visibility::Private).await;
    app.get(&squad).acting_as(&owner).await.assert_ok();
    for who in [None, Some(&stranger)] {
        let page = app.get(&squad).by(who).await.assert_not_found().text();
        assert!(!page.contains("Secret raiders"), "{page}");
        app.get(format!("{squad}/roster"))
            .by(who)
            .await
            .assert_not_found();
        for (method, path, form) in squad_changes("1") {
            let r = app
                .request(method.clone(), format!("{squad}{path}"))
                .form(&form)
                .by(who)
                .await;
            r.assert_not_found();
        }
    }
}

#[laravel::test(app = with_login)]
async fn open_squads_stay_editable_by_anyone_with_the_link(app: Application) {
    let _services = Services::fake();
    let squad = db::open_squad("Old raiders").await;
    let r = app.add(&squad, "Aldric-Thornwood", "").await;
    r.assert_found();
    let r = app.put(&squad).form([("name", "Older raiders")]).await;
    r.assert_found();
    let page = app.page(&squad).await;
    assert!(
        page.contains("Older raiders") && page.contains("see and edit"),
        "{page}"
    );
}

#[laravel::test]
async fn with_accounts_off_only_open_squads_change_and_private_ones_stay_hidden(app: Application) {
    let open = app.squad("Thursday raiders").await;
    let private = app.squad("Secret raiders").await;
    let unlisted = app.squad("Quiet raiders").await;
    // As if made while accounts were on, which are now off.
    for (squad, visibility) in [
        (&private, Visibility::Private),
        (&unlisted, Visibility::Unlisted),
    ] {
        db::set_visibility(squad, visibility).await;
    }
    let r = app.add(&open, "Aldric-Thornwood", "").await;
    r.assert_found();
    let page = app.page(&format!("{open}/settings")).await;
    assert!(
        page.contains("Rename") && page.contains("Discord"),
        "{page}"
    );
    // Nobody's a member, so there's no invite link or members list.
    assert!(
        !page.contains("Invite link") && !page.contains("Members ("),
        "{page}"
    );

    let page = app.get(&private).await.assert_not_found().text();
    assert!(!page.contains("Secret raiders"), "{page}");
    app.add(&private, "Aldric-Thornwood", "")
        .await
        .assert_not_found();

    let page = app.page(&unlisted).await;
    assert!(
        !page.contains("/settings\"") && page.contains("Quiet raiders"),
        "{page}"
    );
    app.get(format!("{unlisted}/settings"))
        .await
        .assert_forbidden();
    app.add(&unlisted, "Aldric-Thornwood", "")
        .await
        .assert_forbidden();

    // Nor does the squads page list the private one from the browser's history.
    let ids = [&private, &unlisted]
        .map(|p| p.strip_prefix("/s/").unwrap().to_owned())
        .join(".");
    let front = app
        .get("/squads")
        .cookie("zesquad_recent", ids)
        .await
        .text();
    assert!(
        front.contains("Quiet raiders") && !front.contains("Secret raiders"),
        "{front}"
    );
}

#[laravel::test(app = with_login)]
async fn friends_join_with_the_invite_link(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let squad = app.squad_by(Some(&owner), "Thursday raiders").await;
    let settings = format!("{squad}/settings");
    let page = app.get(&squad).acting_as(&owner).await.text();
    assert!(page.contains("Anyone with this link can look"), "{page}");
    assert!(!page.contains("/join/"), "{page}");
    let page = app.get(&settings).acting_as(&owner).await.text();
    assert!(
        page.contains("Anyone with this link can join and edit"),
        "{page}"
    );
    let invite = invite_path(&page);
    assert_eq!(invite.len(), "/join/".len() + 64, "{invite}");
    // Outsiders don't see it.
    let outside = app.get(&squad).await.text();
    assert!(!outside.contains("/join/"), "{outside}");

    // Logged out: log in first, then back to the invite.
    let r = app.get(&invite).await;
    r.assert_redirect_to("/auth/login")
        .assert_session_has("url.intended", format!("{PUBLIC_URL}{invite}"));
    let friend = db::user("Friendly#5678").await;
    // Opening it only asks; it never joins by itself.
    let page = app.get(&invite).acting_as(&friend).await.assert_ok().text();
    assert!(
        page.contains("Join <em>Thursday raiders</em>?") && page.contains("Friendly#5678"),
        "{page}"
    );
    let r = app
        .post(format!("{squad}/characters"))
        .form([("character", "Bryn-Ashvale")])
        .acting_as(&friend)
        .await;
    r.assert_forbidden();
    let r = app.post(&invite).acting_as(&friend).await;
    r.assert_found().assert_redirect_to(&squad);
    let r = app
        .post(format!("{squad}/characters"))
        .form([("character", "Bryn-Ashvale")])
        .acting_as(&friend)
        .await;
    r.assert_found();
    // Members pass the link on too, but can't reset it.
    let page = app.get(&settings).acting_as(&friend).await.text();
    assert_eq!(invite_path(&page), invite);
    assert!(!page.contains("/invite/reset"), "{page}");
    // Already in: the invite goes straight to the squad, and joining again changes nothing.
    let r = app.get(&invite).acting_as(&friend).await;
    r.assert_found().assert_redirect_to(&squad);
    app.post(&invite).acting_as(&owner).await;
    assert_eq!(
        db::members(&squad).await,
        [
            ("Testhero#1234".to_owned(), Role::Owner),
            ("Friendly#5678".to_owned(), Role::Member)
        ]
    );

    // A made-up token is nothing.
    app.get("/join/nope")
        .acting_as(&friend)
        .await
        .assert_not_found();
}

#[laravel::test(app = with_login)]
async fn the_owner_can_reset_the_invite_link(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let friend = db::user("Friendly#5678").await;
    let squad = app.squad_by(Some(&owner), "Thursday raiders").await;
    let old = invite_path(
        &app.get(format!("{squad}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    app.post(&old).acting_as(&friend).await;
    let r = app.put(format!("{squad}/invite")).acting_as(&friend).await;
    r.assert_forbidden();
    let r = app.put(format!("{squad}/invite")).acting_as(&owner).await;
    r.assert_found();
    let new = invite_path(
        &app.get(format!("{squad}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    assert_ne!(new, old);
    let stranger = db::user("Stranger#9012").await;
    app.get(&old).acting_as(&stranger).await.assert_not_found();
    app.post(&old).acting_as(&stranger).await.assert_not_found();
    app.get(&new).acting_as(&stranger).await.assert_ok();
    // Whoever joined stays.
    let r = app
        .post(format!("{squad}/characters"))
        .form([("character", "Bryn-Ashvale")])
        .acting_as(&friend)
        .await;
    r.assert_found();
}

#[laravel::test(app = with_login)]
async fn an_invite_reset_while_someone_joins_keeps_them_out(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let friend = db::user("Friendly#5678").await;
    let squad = app.squad_by(Some(&owner), "Thursday raiders").await;

    assert!(!db::join_while_reset(&squad, &friend).await);

    // They can look, like anyone with the squad's link, and no more.
    let page = app.get(&squad).acting_as(&friend).await.text();
    assert!(page.contains("Ask a member for the invite link"), "{page}");
}

#[laravel::test]
async fn without_accounts_there_are_no_invites(app: Application) {
    let squad = app.squad("Thursday raiders").await;
    let page = app.page(&squad).await;
    assert!(!page.contains("/join/"), "{page}");
    app.get("/join/anything").await.assert_not_found();
}

#[laravel::test(app = with_login)]
async fn squads_from_before_accounts_go_to_whoever_opens_them_first(app: Application) {
    let _services = Services::fake();
    let squad = db::open_squad("Old raiders").await;
    // Logged out, it stays as it was.
    let page = app.page(&squad).await;
    assert!(
        page.contains("see and edit") && !page.contains("/join/"),
        "{page}"
    );
    let me = db::user("Testhero#1234").await;
    let settings = format!("{squad}/settings");
    // Opening it claims it, and the browser asks again for the page of what's now theirs.
    let claimed = app.get(&settings).acting_as(&me).await;
    claimed.assert_status(StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(claimed.header("location").unwrap(), settings);
    let page = app.get(&settings).acting_as(&me).await.text();
    assert!(
        page.contains("Anyone with this link can join and edit"),
        "{page}"
    );
    assert!(page.contains("/invite\""), "{page}");
    assert_eq!(db::visibility(&squad).await, Visibility::Unlisted);
    assert_eq!(
        db::members(&squad).await,
        [("Testhero#1234".to_owned(), Role::Owner)]
    );
    // The next one is too late: they can look, not edit.
    let friend = db::user("Friendly#5678").await;
    let page = app.get(&squad).acting_as(&friend).await.text();
    assert!(page.contains("Ask a member for the invite link"), "{page}");
    let r = app.add(&squad, "Aldric-Thornwood", "").await;
    r.assert_forbidden();
}

#[laravel::test(app = with_login)]
async fn the_owner_chooses_who_can_see_a_squad(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let squad = app.squad_by(Some(&owner), "Secret raiders").await;
    let invite = invite_path(
        &app.get(format!("{squad}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    let friend = db::user("Friendly#5678").await;
    app.post(&invite).acting_as(&friend).await;
    let stranger = db::user("Stranger#9012").await;

    let settings = format!("{squad}/settings");
    let page = app.get(&settings).acting_as(&owner).await.text();
    assert!(page.contains("Who can see it"), "{page}");
    assert!(
        page.contains("value=\"unlisted\" checked") && page.contains("value=\"private\""),
        "{page}"
    );
    // Only the owner chooses.
    let page = app.get(&settings).acting_as(&friend).await.text();
    assert!(!page.contains("Who can see it"), "{page}");
    let to = |v: &'static str| [("visibility", v)];
    let r = app
        .put(format!("{squad}/visibility"))
        .form(to("private"))
        .acting_as(&friend)
        .await;
    r.assert_forbidden();

    let r = app
        .put(format!("{squad}/visibility"))
        .form(to("private"))
        .acting_as(&owner)
        .await;
    r.assert_found().assert_redirect_to(&settings);
    for who in [None, Some(&stranger)] {
        for path in [&squad, &settings] {
            let page = app.get(path).by(who).await.assert_not_found().text();
            assert!(!page.contains("Secret raiders"), "{page}");
        }
    }
    // Members still see it; previews never name it, and there's no view link to pass on.
    let page = app.get(&squad).acting_as(&friend).await.assert_ok().text();
    assert!(
        page.contains("<meta property=\"og:title\" content=\"zesquad\">"),
        "{page}"
    );
    assert!(page.contains("<title>zesquad</title>"), "{page}");
    assert!(!page.contains("data-copy-text"), "{page}");
    let page = app.get(&settings).acting_as(&friend).await.text();
    assert!(page.contains("<title>zesquad</title>"), "{page}");
    assert!(page.contains("id=\"invite-link\""), "{page}");

    // Back to old squads' "open" isn't a choice, nor is anything made up.
    for bad in ["open", "everyone", ""] {
        let r = app
            .put(format!("{squad}/visibility"))
            .form(to(bad))
            .acting_as(&owner)
            .await;
        r.assert_found();
        app.get(&squad).await.assert_not_found();
    }
    let r = app
        .put(format!("{squad}/visibility"))
        .form(to("public"))
        .acting_as(&owner)
        .await;
    r.assert_found();
    let page = app
        .get(&squad)
        .acting_as(&stranger)
        .await
        .assert_ok()
        .text();
    assert!(
        page.contains("og:title\" content=\"Secret raiders\""),
        "{page}"
    );
}

#[laravel::test(app = with_login)]
async fn the_squads_page_lists_your_squads_first(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let friend = db::user("Friendly#5678").await;
    let raiders = app.squad_by(Some(&owner), "Thursday raiders").await;
    let alts = app.squad_by(Some(&friend), "Friendly alts").await;
    let secret = app.squad_by(Some(&friend), "Friendly secrets").await;
    let invite = invite_path(
        &app.get(format!("{raiders}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    app.post(&invite).acting_as(&friend).await;

    // The friend is in two squads, one theirs, and their squads page says so.
    let front = app.get("/squads").acting_as(&friend).await.text();
    let section = front.split("<section class=\"intro\">").next().unwrap();
    assert!(section.contains("Thursday raiders"), "{section}");
    assert!(section.contains("yours · 0 characters"), "{section}");
    assert!(!section.contains("Forget"), "{section}");

    // The owner opened the friend's squads in this browser; only the one they can still see
    // stays, after their own.
    app.put(format!("{secret}/visibility"))
        .form([("visibility", "private")])
        .acting_as(&friend)
        .await;
    let ids = |paths: &[&String]| {
        paths
            .iter()
            .map(|p| p.strip_prefix("/s/").unwrap())
            .collect::<Vec<_>>()
            .join(".")
    };
    let recent = ids(&[&secret, &alts, &raiders]);
    let front = app
        .get("/squads")
        .acting_as(&owner)
        .cookie("zesquad_recent", &recent)
        .await
        .text();
    let section = front.split("<section class=\"intro\">").next().unwrap();
    let raiders_at = section.find("Thursday raiders").unwrap();
    let alts_at = section.find("Friendly alts").unwrap();
    assert!(raiders_at < alts_at, "{section}");
    assert!(section.contains("Also opened in this browser"), "{section}");
    assert!(!section.contains("Friendly secrets"), "{section}");
    // Logged out, the same browser sees only what anyone with the links may.
    let front = app
        .get("/squads")
        .cookie("zesquad_recent", &recent)
        .await
        .text();
    let section = front.split("<section class=\"intro\">").next().unwrap();
    assert!(
        section.contains("Friendly alts") && section.contains("Thursday raiders"),
        "{section}"
    );
    assert!(!section.contains("Friendly secrets"), "{section}");
}

#[laravel::test(app = with_login)]
async fn members_see_each_other_and_the_owner_manages_them(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let friend = db::user("Friendly#5678").await;
    let stranger = db::user("Stranger#9012").await;
    let squad = app.squad_by(Some(&owner), "Thursday raiders").await;
    let invite = invite_path(
        &app.get(format!("{squad}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    app.post(&invite).acting_as(&friend).await;
    app.post(&invite).acting_as(&stranger).await;

    let settings = format!("{squad}/settings");
    let page = app.get(&squad).acting_as(&friend).await.text();
    assert!(!page.contains("Members ("), "{page}");
    let page = app.get(&settings).acting_as(&friend).await.text();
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
        page.contains("/membership") && !page.contains("/members/"),
        "{page}"
    );
    assert!(!page.contains("Delete squad"), "{page}");
    // Anyone else never sees BattleTags.
    let page = app.get(&squad).await.text();
    assert!(
        !page.contains("Testhero#1234") && !page.contains("Members ("),
        "{page}"
    );

    // A member can't remove anyone; the owner can't be removed.
    let remove = |id: i64| format!("{squad}/members/{id}");
    let r = app.delete(remove(owner.id)).acting_as(&friend).await;
    r.assert_forbidden();
    app.delete(remove(owner.id)).acting_as(&owner).await;
    // The owner removes the friend, who can then only look, and can't come back with the
    // invite link they saw as a member: it changed.
    let r = app.delete(remove(friend.id)).acting_as(&owner).await;
    r.assert_found();
    let page = app.get(&squad).acting_as(&friend).await.text();
    assert!(page.contains("Ask a member for the invite link"), "{page}");
    app.get(&settings)
        .acting_as(&friend)
        .await
        .assert_forbidden();
    let r = app.post(&invite).acting_as(&friend).await;
    r.assert_not_found();
    let page = app.get(&settings).acting_as(&owner).await.text();
    assert_ne!(invite_path(&page), invite);
    assert!(
        page.contains("Members (2)") && !page.contains("Friendly#5678"),
        "{page}"
    );

    // The stranger leaves (the invite link stays as it is); the owner can't.
    let invite = invite_path(
        &app.get(format!("{squad}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    let r = app
        .delete(format!("{squad}/membership"))
        .acting_as(&stranger)
        .await;
    r.assert_found();
    assert_eq!(
        invite_path(
            &app.get(format!("{squad}/settings"))
                .acting_as(&owner)
                .await
                .text()
        ),
        invite
    );
    let r = app
        .delete(format!("{squad}/membership"))
        .acting_as(&owner)
        .await;
    r.assert_forbidden();
    assert_eq!(
        db::members(&squad).await,
        [("Testhero#1234".to_owned(), Role::Owner)]
    );
}

#[laravel::test(app = with_login)]
async fn the_owner_can_delete_a_squad(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let friend = db::user("Friendly#5678").await;
    let squad = app.squad_by(Some(&owner), "Thursday raiders").await;
    let invite = invite_path(
        &app.get(format!("{squad}/settings"))
            .acting_as(&owner)
            .await
            .text(),
    );
    app.post(&invite).acting_as(&friend).await;
    app.post(format!("{squad}/characters"))
        .form([("character", "Bryn-Ashvale"), ("tags", "raid")])
        .acting_as(&friend)
        .await;
    let r = app.delete(&squad).acting_as(&friend).await;
    r.assert_forbidden();
    let page = app
        .get(format!("{squad}/settings"))
        .acting_as(&friend)
        .await
        .text();
    assert!(!page.contains("Delete squad"), "{page}");
    let page = app
        .get(format!("{squad}/settings"))
        .acting_as(&owner)
        .await
        .text();
    assert!(page.contains("Delete squad"), "{page}");
    let r = app.delete(&squad).acting_as(&owner).await;
    r.assert_found().assert_redirect_to("/squads");
    app.get(&squad).acting_as(&owner).await.assert_not_found();
    assert_eq!(db::squad_rows().await, 0);
}

#[laravel::test(app = with_login)]
async fn public_squads_are_listed_for_everyone(app: Application) {
    let _services = Services::fake();
    let owner = db::user("Testhero#1234").await;
    let front = app.page("/").await;
    assert!(front.contains("href=\"/squads\""), "{front}");
    let page = app.page("/squads").await;
    assert!(page.contains("No public squads yet"), "{page}");

    let listed = app.squad_by(Some(&owner), "zebra raiders").await;
    let unlisted = app.squad_by(Some(&owner), "Quiet alts").await;
    let first = app.squad_by(Some(&owner), "Alpha team").await;
    for squad in [&listed, &first] {
        app.put(format!("{squad}/visibility"))
            .form([("visibility", "public")])
            .acting_as(&owner)
            .await;
    }
    app.post(format!("{first}/characters"))
        .form([("character", "Aldric-Thornwood")])
        .acting_as(&owner)
        .await;
    let page = app.page("/squads").await;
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

#[laravel::test]
async fn without_accounts_there_is_no_public_list(app: Application) {
    let front = app.page("/").await;
    assert!(front.contains("href=\"/squads\""), "{front}");
    let page = app.page("/squads").await;
    assert!(page.contains(r#"method="post" action="/squads""#), "{page}");
    assert!(!page.contains("Public squads"), "{page}");
}

#[laravel::test(app = with_login)]
async fn public_squads_can_be_searched_and_paged(app: Application) {
    let _services = Services::fake();
    // 25 public squads, "Made-up squad 01" to 25, and one that isn't public.
    for n in 1..=25 {
        let name = zesquad_core::SquadName::new(&format!("Made-up squad {n:02}")).unwrap();
        db::public_squad(&name).await;
    }
    let hidden = zesquad_core::SquadName::new("Made-up squad 99").unwrap();
    db::open_squad(hidden.as_str()).await;
    let names = |page: &str| -> Vec<String> {
        let list = &page[page.find(r#"<div id="public-list">"#).unwrap()..];
        list.split(r#"class="grow">"#)
            .skip(1)
            .map(|s| s[..s.find('<').unwrap()].to_owned())
            .collect()
    };

    // Twenty a page, by name, with the way to the next.
    let page = app.page("/squads").await;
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
    let page = app.page("/squads?page=2").await;
    assert_eq!(
        names(&page),
        (21..=25)
            .map(|n| format!("Made-up squad {n}"))
            .collect::<Vec<_>>()
    );
    assert!(
        page.contains(r#"<a href="/squads?page=1" rel="prev""#),
        "{page}"
    );
    // Past the last page is the last.
    let past = app.get("/squads?page=9").follow_redirects().await.text();
    assert_eq!(names(&past), names(&page));

    // A search narrows it, any case, and the pages follow it; one that fits shows no pages.
    let page = app.page("/squads?q=SQUAD%202").await;
    assert_eq!(
        names(&page),
        (20..=25)
            .map(|n| format!("Made-up squad {n}"))
            .collect::<Vec<_>>()
    );
    assert!(page.contains(r#"name="q" value="SQUAD 2""#), "{page}");
    assert!(page.contains("6 matching “SQUAD 2”"), "{page}");
    assert!(!page.contains("class=\"pager\""), "{page}");
    let page = app.page("/squads?q=squad%2099").await;
    assert_eq!(names(&page), Vec::<String>::new());
    assert!(
        page.contains("No public squad has a name like “squad 99”"),
        "{page}"
    );
    let page = app.page("/squads?q=%25").await;
    assert_eq!(
        names(&page),
        Vec::<String>::new(),
        "wildcards are taken literally"
    );
}

#[laravel::test(app = with_login)]
async fn your_squads_are_paged_when_there_are_many(app: Application) {
    let _services = Services::fake();
    let me = db::user("Testhero#1234").await;
    let page = app.get("/squads").acting_as(&me).await.text();
    assert!(!page.contains("Your squads"), "{page}");

    // Ten fit on one page: no pages shown.
    for n in 1..=10 {
        db::squad_of(&me, &format!("Made-up squad {n:02}")).await;
    }
    let page = app.get("/squads").acting_as(&me).await.text();
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 10, "{yours}");
    assert!(!yours.contains("class=\"pager\""), "{yours}");

    // One more makes two pages, the first squad joined last.
    db::squad_of(&me, "Made-up squad 11").await;
    let page = app.get("/squads").acting_as(&me).await.text();
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 10, "{yours}");
    assert!(yours.contains("Page 1 of 2"), "{yours}");
    assert!(
        yours.contains(r#"<a href="/squads?mine=2" rel="next""#),
        "{yours}"
    );
    let page = app.get("/squads?mine=2").acting_as(&me).await.text();
    let yours = page.split("<section class=\"intro\">").next().unwrap();
    assert_eq!(yours.matches("yours · ").count(), 1, "{yours}");
    // Paging yours keeps the public squads' page and search, and the other way round.
    let page = app.get("/squads?mine=2&q=raid").acting_as(&me).await.text();
    assert!(
        page.contains(r#"<a href="/squads?q=raid&amp;mine=1" rel="prev""#),
        "{page}"
    );
    assert!(
        page.contains(r#"<input type="hidden" name="mine" value="2">"#),
        "{page}"
    );
}

#[laravel::test]
async fn regions_are_offered_in_their_own_order(app: Application) {
    let page = app.page("/squads").await;
    let at = |region: Region| {
        page.find(&format!("<option value=\"{}\"", region.as_str()))
            .expect("the region is offered")
    };

    assert!(Region::ALL.map(at).is_sorted(), "{page}");
}
