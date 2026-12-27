use laravel::config::cache::Cache;
use laravel::config::{self, Env};

/// In the database, so locks, throttles and Battle.net's pauses survive a restart.
#[config::section]
fn cache(env: &Env) -> Cache {
    let mut cache = Cache::from_env(env);

    if env.get::<String>("CACHE_STORE").is_none() {
        cache.default = "database".into();
    }

    cache
}
