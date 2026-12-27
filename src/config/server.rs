use laravel::config::server::Server;
use laravel::config::{self, Env};
use laravel::prelude::*;

/// Stopping takes 5 seconds at most, whatever is running: 3 to finish and up to 2 to close.
/// Docker kills after 10. A job cut off is worked again.
#[config::section]
fn server(env: &Env) -> Server {
    let mut server = Server::from_env(env);

    if env.get::<u64>("SERVER_SHUTDOWN_TIMEOUT").is_none() {
        server.shutdown_timeout = 3.seconds().into();
    }

    server
}
