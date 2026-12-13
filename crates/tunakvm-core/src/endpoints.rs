//! Address hints are short lived. Only transport authentication establishes identity.
use serde_json::Value;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

pub(crate) const MAX_RETRY_DELAY: Duration = Duration::from_secs(5);
const TTL: Duration = Duration::from_secs(90);
const MAX_HINTS: usize = 8;

#[derive(Default)]
pub(crate) struct EndpointManager {
    hints: HashMap<String, (Instant, Vec<SocketAddr>)>,
    last_refresh: Option<Instant>,
}

impl EndpointManager {
    pub fn refresh_due(&mut self, now: Instant) -> bool {
        if self
            .last_refresh
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(30))
        {
            return false;
        }
        self.last_refresh = Some(now);
        true
    }

    pub fn observe(&mut self, devices: &[Value], trusted: impl Fn(&str) -> bool, now: Instant) {
        self.hints.retain(|_, (t, _)| now.duration_since(*t) < TTL);
        for hit in devices {
            let Some(id) = hit["node_id"].as_str().filter(|s| trusted(s)) else {
                continue;
            };
            let Some(port) = hit["port"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n != 0)
            else {
                continue;
            };
            let mut candidates = Vec::new();
            for value in std::iter::once(&hit["address"])
                .chain(hit["addresses"].as_array().into_iter().flatten())
            {
                let Some(ip) = value.as_str().and_then(|s| s.parse::<IpAddr>().ok()) else {
                    continue;
                };
                if ip.to_canonical().is_loopback()
                    || ip.is_multicast()
                    || ip.is_unspecified()
                    || matches!(ip, IpAddr::V4(v) if v.is_broadcast())
                {
                    continue;
                }
                let addr = SocketAddr::new(ip, port);
                if !candidates.contains(&addr) {
                    candidates.push(addr);
                }
                if candidates.len() == MAX_HINTS {
                    break;
                }
            }
            if !candidates.is_empty() {
                self.hints.insert(id.to_owned(), (now, candidates));
            }
        }
    }

    pub fn merge(&self, id: &str, addresses: &mut Vec<SocketAddr>, now: Instant) {
        if let Some((seen, hints)) = self.hints.get(id) {
            if now.duration_since(*seen) < TTL {
                for addr in hints {
                    if !addresses.contains(addr) {
                        addresses.push(*addr);
                    }
                }
            }
        }
        // RFC 6598 shared space is a fallback candidate, never proof of a Tailscale path.
        addresses.sort_by_key(|a| match path_type(a.ip()) {
            "loopback" => 0,
            "lan" => 1,
            "tailscale" => 3,
            _ => 2,
        });
    }
}

pub(crate) fn next_address(addresses: &[SocketAddr], route: &mut usize) -> SocketAddr {
    let address = addresses[*route % addresses.len()];
    *route = route.wrapping_add(1);
    address
}

pub(crate) async fn dial_pinned(
    endpoint: &quinn::Endpoint,
    address: SocketAddr,
    expected: &str,
) -> anyhow::Result<quinn::Connection> {
    use tunakvm_protocol::transport::{connect_device, peer_fingerprint};
    let c = tokio::time::timeout(
        Duration::from_millis(1400),
        connect_device(endpoint, address),
    )
    .await??;
    let actual = peer_fingerprint(&c)?;
    if !actual.eq_ignore_ascii_case(expected) {
        tracing::warn!(event = "wrong_peer_at_address", %address, %expected, %actual);
        c.close(2u32.into(), b"pin mismatch");
        anyhow::bail!("pin mismatch");
    }
    Ok(c)
}

pub(crate) fn path_type(ip: IpAddr) -> &'static str {
    match ip.to_canonical() {
        ip if ip.to_canonical().is_loopback() => "loopback",
        IpAddr::V4(v) if matches!(v.octets(), [100, 64..=127, _, _]) => "tailscale",
        IpAddr::V4(v) if v.is_private() || v.is_link_local() => "lan",
        IpAddr::V6(v) if v.is_unique_local() || v.is_unicast_link_local() => "lan",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn adb_hotplug_retries_lan_then_tailscale() {
        let now = Instant::now();
        let mut routes = EndpointManager::default();
        let lan = "192.168.1.8:9000".parse().unwrap();
        let tail = "100.64.1.2:9000".parse().unwrap();
        routes.observe(
            &[json!({"node_id":"peer","address":"192.168.1.8",
            "addresses":["127.0.0.1","::1","::ffff:127.0.0.1"],"port":9000})],
            |id| id == "peer",
            now,
        );
        for usb in ["127.0.0.1:8100", "[::1]:8100"] {
            let usb = usb.parse().unwrap();
            let mut addresses = vec![tail, lan, usb];
            routes.merge("peer", &mut addresses, now);
            assert_eq!(addresses, [usb, lan, tail]);
            let mut route = 0;
            // A disconnected forward can remain configured until the next retry.
            for expected in [usb, lan, tail, usb] {
                assert_eq!(next_address(&addresses, &mut route), expected);
            }
            let mut unplugged = vec![tail];
            routes.merge("peer", &mut unplugged, now);
            assert_eq!(unplugged, [lan, tail]);
            let mut replugged = vec![tail, usb];
            routes.merge("peer", &mut replugged, now + TTL);
            assert_eq!(replugged, [usb, tail]);
        }
    }

    #[tokio::test]
    async fn loopback_rejects_another_trusted_peer() -> anyhow::Result<()> {
        use tunakvm_protocol::transport::{endpoint, fingerprint, generate_identity};
        let (a, ak) = generate_identity()?;
        let (b, bk) = generate_identity()?;
        let (other, _) = generate_identity()?;
        let bind = "127.0.0.1:0".parse()?;
        let client = endpoint(bind, &a, &ak, &[b.clone(), other.clone()])?;
        let server = endpoint(bind, &b, &bk, &[a])?;
        let addr = server.local_addr()?;
        for expected in [fingerprint(&other), fingerprint(&b).to_ascii_uppercase()] {
            let (result, incoming) = tokio::time::timeout(Duration::from_secs(4), async {
                tokio::join!(dial_pinned(&client, addr, &expected), async {
                    server.accept().await.unwrap().await
                })
            })
            .await?;
            if expected == fingerprint(&other) {
                assert_eq!(result.unwrap_err().to_string(), "pin mismatch");
            } else {
                incoming?;
                result?;
            }
        }
        Ok(())
    }

    #[test]
    fn path_ranges() {
        for (address, expected) in [
            ("100.63.255.255", "other"),
            ("100.64.0.0", "tailscale"),
            ("100.127.255.255", "tailscale"),
            ("100.128.0.0", "other"),
            ("192.168.0.1", "lan"),
            ("172.31.1.1", "lan"),
            ("10.1.0.1", "lan"),
            ("::1", "loopback"),
            ("::ffff:127.0.0.1", "loopback"),
            ("fc00::1", "lan"),
        ] {
            assert_eq!(path_type(address.parse().unwrap()), expected);
        }
    }
    #[test]
    fn only_known_hints_expire_without_replacing_config() {
        let mut routes = EndpointManager::default();
        let now = Instant::now();
        assert!(routes.refresh_due(now));
        assert!(!routes.refresh_due(now));
        routes.observe(&[
            json!({"node_id":"a","addresses":["10.0.0.1","10.0.0.1","::1","224.1.1.1"],"port":1}),
            json!({"node_id":"b","address":"10.0.0.2","port":1}),
        ], |id| id=="a", now);
        let fallback = "100.64.1.1:1".parse().unwrap();
        let mut candidates = vec![fallback];
        routes.merge("a", &mut candidates, now);
        assert_eq!(candidates, vec!["10.0.0.1:1".parse().unwrap(), fallback]);
        let mut remaining = vec![fallback];
        routes.merge("b", &mut remaining, now);
        routes.merge("a", &mut remaining, now + TTL);
        assert_eq!(remaining, vec![fallback]);
    }
}
