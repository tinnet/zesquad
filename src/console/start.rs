use std::time::Duration;

use laravel::Application;
use laravel::console::{Console, Shutdown, command};
use laravel::task;
// A command runs another one in its own process only through this trait.
use laravel::testing::MakesConsoleRequests as _;
use tokio::sync::watch;

use crate::jobs::{AUCTIONS, HIGH, SOMEONE_WAITS};

/// Run the pending migrations, then the server, the queue workers and the scheduler together.
///
/// The container runs one process and has no shell, and starting a new version is all an update
/// should take.
#[command("start", long_running)]
pub async fn start(app: &Application, console: &mut Console) -> laravel::Result<()> {
    let config = laravel::config();
    // Else it starts, and answers every page with an error.
    if config.app.key.is_none() {
        return Err(laravel::Error::msg(
            "set APP_KEY; `zesquad key:generate --show` makes one",
        ));
    }

    crate::config::warn_of_gaps();
    crate::config::database::create_folder()?;
    laravel::db::migrate().await?;

    let (serving, served) = watch::channel(());
    let stop = Stop {
        signal: console.trap_shutdown()?,
        served,
    };
    // As background work, so the server waits for the jobs in progress before it closes the
    // database.
    task::background(work(app.clone(), stop))?;

    let address = (config.server.host.as_str(), config.server.port);
    let result = app.clone().serve(address).await;
    drop(serving);

    Ok(result?)
}

/// When to stop: at Ctrl+C or `SIGTERM`, or when the server couldn't start.
#[derive(Clone)]
struct Stop {
    signal: Shutdown,
    served: watch::Receiver<()>,
}

impl Stop {
    async fn wait(&self) {
        let mut served = self.served.clone();
        tokio::select! {
            () = self.signal.wait() => {}
            _ = served.changed() => {}
        }
    }

    fn is_requested(&self) -> bool {
        self.signal.is_requested() || self.served.has_changed().is_err()
    }
}

/// Works the queues and runs the scheduler until told to stop; jobs in progress finish first.
async fn work(app: Application, stop: Stop) -> laravel::Result<()> {
    let default = format!("queue:work --queue={HIGH},default --concurrency=4 --sleep=1 --quiet");
    let auctions = format!("queue:work --queue={AUCTIONS} --sleep=2 --quiet");

    tokio::join!(
        keep_working(&app, &default, &stop),
        keep_working(&app, &auctions, &stop),
        work_at_once(&app, &stop),
        run_schedule(&app, &stop),
        async {
            stop.wait().await;
            // How a worker is told to finish its jobs and stop.
            app.command("queue:restart").await;
        },
    );

    Ok(())
}

async fn keep_working(app: &Application, worker: &str, stop: &Stop) {
    while !stop.is_requested() {
        let stopped = app.command(worker).await;
        if stopped.exit_code() != 0 {
            tracing::error!(worker, "a queue worker failed: {}", stopped.error_output());
            tokio::select! {
                () = stop.wait() => {}
                () = task::sleep(Duration::from_secs(10)) => {}
            }
        }
    }
}

/// Works what someone waits for as soon as it's queued, not when the workers next look. They
/// still take over what's queued while this is busy.
async fn work_at_once(app: &Application, stop: &Stop) {
    let work = format!("queue:work --queue={HIGH} --concurrency=4 --stop-when-empty --quiet");
    while !stop.is_requested() {
        tokio::select! {
            () = stop.wait() => {}
            () = SOMEONE_WAITS.notified() => {
                let worked = app.command(&work).await;
                if worked.exit_code() != 0 {
                    tracing::error!("working at once failed: {}", worked.error_output());
                }
            }
        }
    }
}

/// Runs what's due now, then at the start of every minute.
async fn run_schedule(app: &Application, stop: &Stop) {
    while !stop.is_requested() {
        app.command("schedule:run").await;

        let past = laravel::now().timestamp().as_second().rem_euclid(60);
        let next = Duration::from_secs(60 - past.unsigned_abs());
        tokio::select! {
            () = stop.wait() => {}
            () = task::sleep(next) => {}
        }
    }
}
