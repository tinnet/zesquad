use laravel::config::app::App;
use laravel::config::{self, Env};

/// Traces are sent under the app's name.
#[config::section]
fn app(env: &Env) -> App {
    let mut app = App::from_env(env);

    if env.get::<String>("APP_NAME").is_none() {
        app.name = "zesquad".into();
    }

    app
}
