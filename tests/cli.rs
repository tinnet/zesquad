//! The command line itself, run as the built binary.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn run(arg: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_zesquad"))
        .arg(arg)
        .output()
        .expect("run zesquad");
    assert!(out.status.success(), "zesquad {arg}: {out:?}");
    String::from_utf8(out.stdout).expect("utf-8 version")
}

/// `--version` leads with the same version as `-V` (the release tag, or `dev`), not the Cargo
/// package version; the release smoke test relies on it.
#[test]
fn long_version_starts_with_the_short_version() {
    let short = run("-V");
    let long = run("--version");
    let short = short.trim_end();
    assert!(short.starts_with("zesquad "), "{short}");
    assert_ne!(short, "zesquad 0.1.0", "-V shows the Cargo version");
    assert_eq!(long.lines().next(), Some(short), "{long}");
    assert!(long.contains("commit_hash:"), "{long}");
}

/// `start` serves, works the queue and stops at `SIGTERM`, all in one process: a guild's page
/// says 404 once a worker asked the Battle.net faked here, which knows no guild.
#[test]
fn start_serves_and_works_the_queue() {
    let dir = std::env::temp_dir().join(format!("zesquad-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let battle_net = fake_battle_net();
    let mut zesquad = Command::new(env!("CARGO_BIN_EXE_zesquad"))
        .arg("start")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .envs([
            (
                "APP_KEY",
                "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=",
            ),
            ("APP_ENV", "testing"),
            ("APP_URL", "http://localhost"),
            ("SERVER_HOST", "127.0.0.1"),
            ("SERVER_PORT", "0"),
            ("QUEUE_CONNECTION", "database"),
            ("CACHE_STORE", "database"),
            ("AUCTIONS_ENABLED", "false"),
            ("SITE_PASSWORD", ""),
            ("OTEL_SDK_DISABLED", "true"),
            ("BATTLENET_CLIENT_ID", "id"),
            ("BATTLENET_CLIENT_SECRET", "secret"),
            ("BATTLENET_API_URL", &battle_net),
            ("BATTLENET_OAUTH_URL", &battle_net),
        ])
        .env(
            "DATABASE_URL",
            format!("sqlite://{}/test.db?mode=rwc", dir.display()),
        )
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut log = BufReader::new(zesquad.stderr.take().unwrap()).lines();
    let address = log
        .by_ref()
        .map(Result::unwrap)
        .find_map(|line| Some(line.split_once("http://")?.1.split_once('`')?.0.to_owned()))
        .expect("start says where it serves");
    // Read on, so it never waits for room to write.
    let log = std::thread::spawn(move || log.map_while(Result::ok).collect::<Vec<_>>());

    let started = Instant::now();
    let mut statuses = Vec::new();
    while statuses.last() != Some(&404) && started.elapsed() < Duration::from_secs(20) {
        statuses.push(status_of(&address, "/g/eu/no-such-guild"));
        std::thread::sleep(Duration::from_millis(50));
    }

    let stopping = Instant::now();
    Command::new("kill")
        .arg(zesquad.id().to_string())
        .status()
        .unwrap();
    let exit = zesquad.wait().unwrap();
    let log = log.join().unwrap().join("\n");
    std::fs::remove_dir_all(&dir).unwrap();

    assert_eq!(statuses.first(), Some(&200), "{log}");
    assert_eq!(statuses.last(), Some(&404), "{log}");
    assert!(exit.success(), "{exit}: {log}");
    assert!(stopping.elapsed() < Duration::from_secs(6), "{log}");
}

/// Hands out a token and knows nothing else.
fn fake_battle_net() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut request = [0; 4096];
            let read = stream.read(&mut request).unwrap();
            let (status, body) = if request[..read].starts_with(b"POST /token") {
                ("200 OK", r#"{"access_token":"token","expires_in":86399}"#)
            } else {
                ("404 Not Found", "{}")
            };
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
            )
            .unwrap();
        }
    });

    format!("http://{address}")
}

fn status_of(address: &str, path: &str) -> u16 {
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();

    response.split(' ').nth(1).unwrap().parse().unwrap()
}
