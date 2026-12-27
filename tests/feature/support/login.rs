//! Logging in for real, for the tests about that. Others act as a user: see [`db::user`].

use std::collections::HashMap;

use laravel::axum::extract::Query;
use zesquad::http::handlers::login;

use super::*;

/// Gives the shared password.
pub async fn log_in(app: &Application, password: &str, next: &str) -> TestResponse {
    app.post("/login")
        .form([("password", password), ("next", next)])
        .await
}

/// Starts a login with Battle.net: what holds the login's session, and the `state` sent along.
pub async fn start_login(app: &Application, next: &str) -> (TestResponse, String) {
    let login = route!(login::create, next = next).unwrap();
    let response = app.get(login).await;
    let state = sent_to_battle_net(&response);

    (response, state)
}

/// Checks that `response` sends someone to Battle.net's login as it should, and returns the
/// `state` sent along.
pub fn sent_to_battle_net(response: &TestResponse) -> String {
    let to = response.location().parse().unwrap();
    let Query(query): Query<HashMap<String, String>> = Query::try_from_uri(&to).unwrap();
    assert!(to.path().ends_with("/authorize"), "{to}");
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], CLIENT_ID);
    // Nothing but who you are.
    assert_eq!(query["scope"], "openid");
    assert_eq!(query["redirect_uri"], format!("{PUBLIC_URL}/auth/callback"));
    let set = set_session(response);
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("; Secure"),
        "{set}"
    );

    query["state"].clone()
}

/// Logs in with Battle.net as Testhero#1234; the response holds the session.
pub async fn log_in_with_battle_net(app: &Application, next: &str) -> TestResponse {
    let (started, state) = start_login(app, next).await;

    let response = come_back(app, &started, &state).await;
    assert_eq!(response.location(), next);
    response
}

/// Comes back from Battle.net, which let Testhero#1234 in.
pub async fn come_back(app: &Application, started: &TestResponse, state: &str) -> TestResponse {
    app.get(format!("/auth/callback?code={GOOD_CODE}&state={state}"))
        .with_cookies_from(started)
        .await
}

/// The whole `Set-Cookie` for the session, attributes included.
pub fn set_session(response: &TestResponse) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|v| v.starts_with("zesquad_session="))
        .unwrap()
}
