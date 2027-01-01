// crates/blofish-server/src/service_from.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Service keys are taken only from Playfish's address.

//! A service key can act for anyone, admins included, so Blofish takes it only from the machine
//! Playfish runs on: the addresses the host of Playfish's address (the `playfish_url` setting)
//! points to. A key that leaks is no use from anywhere else.
//!
//! Where Playfish reaches Blofish from another address than people open it at (behind a reverse
//! proxy, say), `BLOFISH_SERVICE_KEY_FROM` lists the addresses or host names to take it from
//! instead, separated by commas; `*` takes it from anywhere.

use crate::state::AppState;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a host's addresses are kept before they're looked up again.
const KEEP: Duration = Duration::from_secs(60);

/// Where service keys are taken from, as set.
enum Source {
    Anywhere,
    /// Host names or addresses, and what the setting said (for the message).
    Hosts(Vec<String>, String),
    /// Playfish's address isn't set.
    Unset,
}

fn source(playfish_url: &str) -> Source {
    if let Ok(list) = crate::env("SERVICE_KEY_FROM") {
        let hosts: Vec<String> = list.split(',').map(str::trim).filter(|h| !h.is_empty()).map(str::to_string).collect();
        if hosts.iter().any(|h| h == "*") {
            return Source::Anywhere;
        }
        if !hosts.is_empty() {
            return Source::Hosts(hosts, format!("BLOFISH_SERVICE_KEY_FROM ({list})"));
        }
    }
    match url::Url::parse(playfish_url).ok().and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string())) {
        Some(host) if !host.is_empty() => Source::Hosts(vec![host], format!("Playfish's address ({playfish_url})")),
        _ => Source::Unset,
    }
}

/// The same address however it came (an IPv4 address in IPv6 clothes is IPv4).
fn plain(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

/// The hosts last looked up, when, and their addresses.
type LookedUp = (Vec<String>, Instant, Vec<IpAddr>);

static LOOKED_UP: Mutex<Option<LookedUp>> = Mutex::new(None);

/// The addresses the hosts point to (looked up at most once a minute).
async fn addresses(hosts: &[String]) -> Vec<IpAddr> {
    if let Some((h, at, ips)) = LOOKED_UP.lock().unwrap().as_ref()
        && h == hosts
        && at.elapsed() < KEEP
    {
        return ips.clone();
    }
    let mut ips = Vec::new();
    for host in hosts {
        match host.parse::<IpAddr>() {
            Ok(ip) => ips.push(plain(ip)),
            Err(_) => match tokio::net::lookup_host((host.as_str(), 0)).await {
                Ok(found) => ips.extend(found.map(|a| plain(a.ip()))),
                Err(e) => tracing::warn!("service key: can't look up {host}: {e}"),
            },
        }
    }
    *LOOKED_UP.lock().unwrap() = Some((hosts.to_vec(), Instant::now(), ips.clone()));
    ips
}

/// Whether a service key may be used from `peer` (the address the call came from); if not, why.
pub async fn check(state: &AppState, peer: Option<IpAddr>) -> Result<(), String> {
    let playfish_url = state.settings().await.playfish_url;
    let (hosts, said) = match source(&playfish_url) {
        Source::Anywhere => return Ok(()),
        Source::Unset => return Err("Blofish takes a service key only from Playfish's address, and it isn't set: set it on Blofish's page".into()),
        Source::Hosts(hosts, said) => (hosts, said),
    };
    let Some(peer) = peer.map(plain) else { return Err("Blofish can't tell where this call came from, so it can't take a service key".into()) };
    if addresses(&hosts).await.contains(&peer) {
        return Ok(());
    }
    tracing::warn!("service key refused: the call came from {peer}, not {said}");
    Err(format!("Blofish takes a service key only from {said}, and this call came from {peer}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_from() {
        assert!(matches!(source(""), Source::Unset));
        assert!(matches!(source("not a url"), Source::Unset));
        let Source::Hosts(h, _) = source("http://10.0.0.5:7980") else { panic!() };
        assert_eq!(h, ["10.0.0.5"]);
        let Source::Hosts(h, _) = source("https://playfish.example/") else { panic!() };
        assert_eq!(h, ["playfish.example"]);
        let Source::Hosts(h, _) = source("http://[::1]:7980") else { panic!() };
        assert_eq!(h, ["::1"]);
    }

    #[test]
    fn mapped_addresses_are_ipv4() {
        let mapped: IpAddr = "::ffff:10.0.0.5".parse().unwrap();
        assert_eq!(plain(mapped), "10.0.0.5".parse::<IpAddr>().unwrap());
        assert_eq!(plain("::1".parse().unwrap()), "::1".parse::<IpAddr>().unwrap());
    }

    #[tokio::test]
    async fn host_names_are_looked_up() {
        let ips = addresses(&["localhost".to_string()]).await;
        assert!(ips.iter().any(|ip| ip.is_loopback()), "{ips:?}");
        assert_eq!(addresses(&["127.0.0.1".to_string()]).await, ["127.0.0.1".parse::<IpAddr>().unwrap()]);
    }
}
