use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser as _;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use zesquad::cli::{BnetArgs, Cli, Command, ServeArgs};
use zesquad::{Settings, armory};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// How long work on other threads (a dump being compressed, a host name being looked up) may
/// hold up the exit. Cut off, it's done again after the next start.
const LAST_THREADS: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("zesquad: starting the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(run_command());
    runtime.shutdown_timeout(LAST_THREADS);
    code
}

async fn run_command() -> ExitCode {
    // A missing .env is normal (containers use real environment variables).
    let _ = dotenvy::dotenv();
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Serve(args) => serve(*args).await,
        Command::Healthcheck { listen } => return healthcheck(listen).await,
        Command::Backup { file, database } => zesquad::db::backup(&database, &file).await,
        Command::Api {
            path,
            namespace,
            bnet,
        } => api(&path, &namespace, &bnet).await,
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zesquad: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(args: ServeArgs) -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let logs = if args.log_json {
        tracing_subscriber::fmt::layer().json().boxed()
    } else {
        tracing_subscriber::fmt::layer().boxed()
    };
    let exporter = zesquad::telemetry::Exporter::from_env()?;
    tracing_subscriber::registry()
        .with(filter)
        .with(logs)
        .with(exporter.as_ref().map(zesquad::telemetry::Exporter::layer))
        .init();
    if exporter.is_some() {
        tracing::info!("exporting traces over OTLP");
    }
    let served = run(args).await;
    if let Some(exporter) = exporter {
        exporter.shutdown();
    }
    served
}

async fn run(args: ServeArgs) -> anyhow::Result<()> {
    let settings = Settings {
        listen: args.listen,
        database: args.database.clone(),
        refresh: args.refresh(),
        default_region: args.bnet.region,
        armory: args.bnet.config()?,
        password: args.password.clone(),
        auctions: args.auctions,
        login: args.login()?,
        archive: args.archive.config()?,
        discord: args.discord()?,
        limits: zesquad::limits::Limits::default(),
        trust_proxy: args.trust_proxy,
        card_icons: true,
    };
    let running = zesquad::start(settings, zesquad::shutdown_signal()).await?;
    tracing::info!(
        version = zesquad::version::short(),
        "listening on http://{}",
        running.addr
    );
    running.server.await?
}

/// Exit code only, no output: it runs every few seconds in a container.
async fn healthcheck(listen: SocketAddr) -> ExitCode {
    // A server on 0.0.0.0 is reached on loopback.
    let host = if listen.ip().is_unspecified() {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        listen.ip()
    };
    let url = format!("http://{}/healthz", SocketAddr::new(host, listen.port()));
    let healthy = async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()?;
        anyhow::Ok(client.get(url).send().await?.status().is_success())
    };
    match healthy.await {
        Ok(true) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

async fn api(path: &str, namespace: &str, bnet: &BnetArgs) -> anyhow::Result<()> {
    let Some(config) = bnet.config()? else {
        anyhow::bail!(
            "set ZESQUAD_BNET_CLIENT_ID and ZESQUAD_BNET_CLIENT_SECRET (or put them in .env)"
        );
    };
    let (status, body) = armory::Client::new(config)?
        .raw(bnet.region, path, namespace)
        .await?;
    println!("{status}");
    match serde_json::from_str::<serde_json::Value>(&body) {
        Ok(json) => println!("{}", serde_json::to_string_pretty(&json)?),
        Err(_) => println!("{body}"),
    }
    Ok(())
}
