use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use laravel::console::command;
use laravel::http::client;
use laravel::prelude::*;

/// Ask the zesquad running at `SERVER_HOST` and `SERVER_PORT` for its /healthz; exits 0 when
/// healthy. Read-only.
///
/// No output: it runs every few seconds in a container.
#[command("healthcheck")]
pub async fn healthcheck() -> laravel::Result<u8> {
    let server = &laravel::config().server;
    let address = SocketAddr::new(reachable(server.host.parse()?), server.port);
    let answer = client::get(format!("http://{address}/healthz"))
        .timeout(3.seconds())
        .await;

    Ok(u8::from(
        !answer.is_ok_and(|answer| answer.status().is_success()),
    ))
}

/// A server on every address is reached on loopback.
fn reachable(host: IpAddr) -> IpAddr {
    match host {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        host => host,
    }
}
