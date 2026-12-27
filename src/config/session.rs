use laravel::config::session::{Driver, Session};
use laravel::config::{self, Env};
use laravel::prelude::*;

/// People stay logged in for 30 days after their last visit. Sessions live in the database (see
/// `services::sessions`), not in the cookie (the framework's default): else logging out
/// everywhere couldn't end them.
#[config::section]
fn session(env: &Env) -> Session {
    let mut session = Session::from_env(env);
    session.driver = Driver::Custom("sessions".into());

    if env.get::<String>("SESSION_COOKIE").is_none() {
        session.cookie = "zesquad_session".into();
    }

    if env.get::<u64>("SESSION_LIFETIME").is_none() {
        session.lifetime = 30.days().into();
    }

    session
}
