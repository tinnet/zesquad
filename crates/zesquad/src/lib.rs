//! zesquad: friend squads for WoW: Forever. A squad is a link (a random id) with a name and
//! a list of characters, each with free-form tags; character details come from the Battle.net
//! Armory in the background.

pub mod archive;
pub mod armory;
mod assets;
pub mod auctions;
mod auth;
mod cards;
pub mod cli;
pub mod db;
pub mod discord;
pub mod limits;
pub mod login;
pub mod ranking;
mod s3;
mod sync;
pub mod telemetry;
pub mod version;
mod web;

use std::future::Future;
use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use axum::body::Body;
use axum::extract::MatchedPath;
use axum::http::{Request, Response, StatusCode};
use futures_util::FutureExt as _;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tower_http::compression::CompressionLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

/// Responses slower than this are logged as warnings.
const SLOW_RESPONSE: Duration = Duration::from_millis(250);

// Docker kills a container ten seconds after asking it to stop. All of a stop fits well within
// that: these two, then a second each for the last traces (`telemetry`) and for work left on
// other threads (`main`).
/// How long open requests and news on its way to Discord get to finish once the server is told
/// to stop.
const LAST_WORK: Duration = Duration::from_secs(4);
/// How long closing the database may take after that.
const CLOSE_DATABASE: Duration = Duration::from_secs(2);

/// Pause before a background task that panicked is started again, so one that panics every time
/// doesn't spin.
const AFTER_PANIC: Duration = Duration::from_mins(1);

/// Each request's span, which slow statements and other events inside it are logged in. It
/// names the route, not the URI: paths hold squad ids and invite tokens, which don't belong in
/// logs.
fn request_span(request: &Request<Body>) -> tracing::Span {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("-", MatchedPath::as_str);
    let method = request.method();
    tracing::info_span!(
        "request",
        otel.name = format!("{method} {route}"),
        otel.kind = "server",
        http.request.method = %method,
        http.route = route,
        http.response.status_code = tracing::field::Empty,
    )
}

/// Logs each response with how long it took, as a warning when slow.
fn log_response<B>(response: &Response<B>, latency: Duration, span: &tracing::Span) {
    let status = response.status().as_u16();
    span.record("http.response.status_code", status);
    let ms = u64::try_from(latency.as_millis()).unwrap_or(u64::MAX);
    if latency >= SLOW_RESPONSE {
        tracing::warn!(status, ms, "slow response");
    } else {
        tracing::info!(status, ms, "response");
    }
}

/// Everything `start` needs, independent of how it was configured.
pub struct Settings {
    pub listen: SocketAddr,
    pub database: PathBuf,
    pub refresh: Duration,
    /// The region new squads start in.
    pub default_region: zesquad_core::Region,
    pub armory: Option<armory::Config>,
    /// The shared password; `None` leaves the app open.
    pub password: Option<String>,
    /// Follow auction house prices (needs `armory`).
    pub auctions: bool,
    /// Logging in with Battle.net; `None` leaves accounts off.
    pub login: Option<login::Config>,
    /// Keep the raw auction dumps (needs `auctions`).
    pub archive: Option<archive::Config>,
    /// Posting squads' news to Discord.
    pub discord: discord::Config,
    /// How often one client may log in, start squads and change things.
    pub limits: limits::Limits,
    /// Where the client's address comes from, for a reverse proxy in front.
    pub trust_proxy: limits::TrustProxy,
    /// Item icons on link-preview cards, fetched from Blizzard; off in tests.
    pub card_icons: bool,
}

/// A started server.
pub struct Running {
    /// The bound address (useful when listening on port 0).
    pub addr: SocketAddr,
    pub server: JoinHandle<anyhow::Result<()>>,
}

/// Opens the database, binds the listener and spawns the server, the Armory sync and, when
/// asked for, the auction sync. When `shutdown` completes the server stops: the syncs are
/// aborted, open requests and news on its way to Discord get [`LAST_WORK`] to finish, and the
/// database is closed.
///
/// # Errors
///
/// When the database can't be opened, the address can't be bound or the HTTP client fails to
/// build.
pub async fn start(
    settings: Settings,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<Running> {
    let icon_host = settings
        .card_icons
        .then(|| settings.discord.render_url.clone());
    let db = db::open(&settings.database, settings.default_region).await?;
    let wake = Arc::new(Notify::new());
    let discord = Arc::new(discord::Discord::new(settings.discord, db.clone())?);

    let mut syncs = Vec::new();
    let mut auctions_enabled = false;
    let archiving = settings.archive.is_some();
    if let Some(config) = settings.armory {
        let client = Arc::new(armory::Client::new(config)?);
        let syncer = Arc::new(sync::Syncer {
            db: db.clone(),
            client: client.clone(),
            interval: settings.refresh,
            wake: wake.clone(),
            discord: discord.clone(),
        });
        syncs.push(tokio::spawn(keep_running("armory sync", move || {
            syncer.clone().run()
        })));
        if settings.auctions {
            auctions_enabled = true;
            let archive = settings
                .archive
                .map(archive::Archive::new)
                .transpose()?
                .map(Arc::new);
            let auctions = Arc::new(auctions::AuctionSync {
                db: db.clone(),
                client,
                archive,
            });
            syncs.push(tokio::spawn(keep_running("auction sync", move || {
                auctions.clone().run()
            })));
        }
    } else {
        tracing::warn!("no Battle.net credentials: Armory lookups are off");
        if settings.auctions {
            tracing::warn!("no Battle.net credentials: auction prices are off");
        }
    }
    if archiving && !auctions_enabled {
        tracing::warn!("auction prices are off, so no dumps are archived");
    }
    let armory_enabled = !syncs.is_empty();

    let auth = match settings.password.as_deref().filter(|p| !p.is_empty()) {
        Some(password) => Some(Arc::new(auth::Auth::new(&db, password).await?)),
        None => None,
    };
    let login = if let Some(config) = settings.login {
        Some(Arc::new(login::Login::new(config)?))
    } else {
        tracing::info!("no ZESQUAD_PUBLIC_URL or Battle.net credentials: logging in is off");
        None
    };
    let state = web::AppState {
        login,
        db: db.clone(),
        wake,
        default_region: settings.default_region,
        armory_enabled,
        auctions_enabled,
        armory_cache: Arc::default(),
        guild_cache: Arc::default(),
        auth,
        discord: discord.clone(),
        limiter: Arc::new(limits::Limiter::new(settings.limits, settings.trust_proxy)),
        cards: Arc::new(cards::Cards::new(icon_host)?),
    };
    let app = web::router(state).layer((
        TraceLayer::new_for_http()
            .make_span_with(request_span)
            .on_response(log_response),
        CompressionLayer::new(),
        TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)),
    ));

    let listener = tokio::net::TcpListener::bind(settings.listen)
        .await
        .with_context(|| format!("listening on {}", settings.listen))?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(serve(listener, app, shutdown, db, syncs, discord));
    Ok(Running { addr, server })
}

/// Runs a background task, and again [`AFTER_PANIC`] later whenever it panics: a bug met with one
/// character shouldn't end lookups until someone restarts the server.
async fn keep_running<F: Future<Output = ()>>(task: &str, run: impl Fn() -> F) {
    while let Err(panic) = AssertUnwindSafe(run()).catch_unwind().await {
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("no message");
        tracing::error!(
            task,
            "a background task panicked, starting it again in {AFTER_PANIC:?}: {message}"
        );
        tokio::time::sleep(AFTER_PANIC).await;
    }
}

/// Serves until `shutdown` completes, then stops within [`LAST_WORK`] and [`CLOSE_DATABASE`].
async fn serve(
    listener: tokio::net::TcpListener,
    app: axum::Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
    db: SqlitePool,
    syncs: Vec<JoinHandle<()>>,
    discord: Arc<discord::Discord>,
) -> anyhow::Result<()> {
    let running: Vec<_> = syncs.iter().map(JoinHandle::abort_handle).collect();
    let stopping = Arc::new(Notify::new());
    let told = stopping.clone();
    let serve = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        for sync in running {
            sync.abort();
        }
        told.notify_one();
    });
    let finish = async {
        let served = serve.await;
        // Only then can no more news come.
        for sync in syncs {
            let _ = sync.await;
        }
        discord.outgoing.finished().await;
        served
    };
    let out_of_time = async {
        stopping.notified().await;
        tokio::time::sleep(LAST_WORK).await;
    };
    let served = tokio::select! {
        served = finish => served,
        () = out_of_time => {
            tracing::warn!("stopping with requests or Discord posts still open");
            Ok(())
        }
    };
    let closed = tokio::time::timeout(CLOSE_DATABASE, db::close(&db)).await;
    if let Err(e) = closed.map_err(Into::into).flatten() {
        tracing::warn!(
            "closing the database failed, its last changes stay in the -wal file: {e:#}"
        );
    }
    served.context("serving HTTP")
}

/// Resolves on SIGINT or SIGTERM.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::error!("can't listen for Ctrl-C: {e}");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::error!("can't listen for SIGTERM: {e}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    tracing::info!("shutting down");
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::time::Instant;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_task_that_panics_is_started_again_after_a_pause() {
        let start = Instant::now();
        let runs = Mutex::new(Vec::new());
        keep_running("test", || async {
            let run = {
                let mut runs = runs.lock().unwrap();
                runs.push(start.elapsed());
                runs.len()
            };
            assert!(run >= 3, "run {run} fails");
        })
        .await;
        assert_eq!(
            *runs.lock().unwrap(),
            [Duration::ZERO, AFTER_PANIC, 2 * AFTER_PANIC]
        );
    }
}
