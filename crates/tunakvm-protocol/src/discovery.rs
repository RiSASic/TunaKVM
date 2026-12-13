//! Untrusted LAN hints. Discovery never enrolls certificates or grants input access.
//!
//! Supports multi-path discovery:
//! 1. Per-interface IPv4 subnet directed broadcast (bound to each active LAN interface)
//! 2. Fallback global broadcast (255.255.255.255)
//! 3. Known peer address cache unicast probing (survives cross-subnet / broadcast isolation)
//! 4. Structured per-probe diagnostics for troubleshooting
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

pub const PORT: u16 = 24874;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InterfaceTarget {
    pub name: String,
    pub local_ip: Ipv4Addr,
    pub broadcast: Ipv4Addr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeDiagnostic {
    pub interface: String,
    pub local_ip: String,
    pub target: String,
    pub sent_ok: bool,
    pub responses: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryReport {
    pub devices: Vec<Value>,
    pub probes: Vec<ProbeDiagnostic>,
}

/// Returns true if an interface name clearly belongs to a virtual/container/VPN/cellular link
/// unsuitable for LAN broadcast discovery.
pub fn is_excluded_interface(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const PREFIXES: &[&str] = &[
        "lo",
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "zt",
        "tailscale",
        "wg",
        "tun",
        "tap",
        "utun",
        "awdl",
        "llw",
        "anpi",
        "dummy",
        "rmnet",
        "ccmni",
        "p2p",
        "sit",
        "ip6tnl",
        "kube",
        "cni",
        "flannel",
    ];
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// Computes IPv4 subnet broadcast address from local IP and netmask.
/// Returns `None` for /32 host routes or invalid zero masks.
pub fn subnet_broadcast(ip: Ipv4Addr, mask: Ipv4Addr) -> Option<Ipv4Addr> {
    let ip_u = u32::from(ip);
    let mask_u = u32::from(mask);
    if mask_u == 0 || mask_u == u32::MAX {
        return None;
    }
    let brd = (ip_u & mask_u) | !mask_u;
    let brd_ip = Ipv4Addr::from(brd);
    if brd_ip == ip || brd_ip.is_loopback() {
        return None;
    }
    Some(brd_ip)
}

/// Enumerates active non-loopback IPv4 LAN interfaces suitable for directed broadcast.
pub fn enumerate_lan_interfaces() -> Vec<InterfaceTarget> {
    #[cfg(unix)]
    {
        enumerate_lan_interfaces_unix(&mut Vec::new())
    }
    #[cfg(not(unix))]
    {
        enumerate_lan_interfaces_fallback()
    }
}

/// Include point-to-point VPN addresses without sending broadcast probes to them.
pub fn diagnostic_addresses() -> Vec<Ipv4Addr> {
    let mut ips = Vec::new();
    #[cfg(unix)]
    let interfaces = enumerate_lan_interfaces_unix(&mut ips);
    #[cfg(not(unix))]
    let interfaces = enumerate_lan_interfaces_fallback();
    ips.extend(interfaces.into_iter().map(|i| i.local_ip));
    #[cfg(not(unix))]
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("100.100.100.100:80").is_ok() {
            if let Ok(SocketAddr::V4(addr)) = socket.local_addr() {
                ips.push(*addr.ip());
            }
        }
    }
    ips.sort_unstable();
    ips.dedup();
    ips
}

#[cfg(unix)]
fn enumerate_lan_interfaces_unix(shared: &mut Vec<Ipv4Addr>) -> Vec<InterfaceTarget> {
    use std::ffi::CStr;
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 || ifap.is_null() {
            return enumerate_lan_interfaces_fallback();
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            cur = ifa.ifa_next;
            if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
                continue;
            }
            let flags = ifa.ifa_flags as i32;
            let is_up = (flags & libc::IFF_UP) != 0;
            let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;
            if !is_up || is_loopback {
                continue;
            }
            if (*ifa.ifa_addr).sa_family as i32 != libc::AF_INET {
                continue;
            }
            let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
            let addr_in = &*(ifa.ifa_addr as *const libc::sockaddr_in);
            let local_ip = Ipv4Addr::from(u32::from_be(addr_in.sin_addr.s_addr));
            if let [100, 64..=127, _, _] = local_ip.octets() {
                shared.push(local_ip);
            }
            if is_excluded_interface(&name) {
                continue;
            }
            if local_ip.is_loopback() || local_ip.is_unspecified() || local_ip.is_link_local() {
                continue;
            }
            let broadcast = if !ifa.ifa_netmask.is_null()
                && (*ifa.ifa_netmask).sa_family as i32 == libc::AF_INET
            {
                let mask_in = &*(ifa.ifa_netmask as *const libc::sockaddr_in);
                let mask_ip = Ipv4Addr::from(u32::from_be(mask_in.sin_addr.s_addr));
                subnet_broadcast(local_ip, mask_ip)
            } else {
                None
            };
            let Some(broadcast) = broadcast else {
                continue;
            };
            if seen.insert((local_ip, broadcast)) {
                result.push(InterfaceTarget {
                    name,
                    local_ip,
                    broadcast,
                });
            }
        }
        libc::freeifaddrs(ifap);
    }
    if result.is_empty() {
        return enumerate_lan_interfaces_fallback();
    }
    result
}

fn enumerate_lan_interfaces_fallback() -> Vec<InterfaceTarget> {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for probe in ["192.168.1.1:80", "10.0.0.1:80", "172.16.0.1:80", "1.1.1.1:80"] {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(probe).is_ok() {
                if let Ok(SocketAddr::V4(v4)) = sock.local_addr() {
                    let ip = *v4.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                        if let Some(brd) = subnet_broadcast(ip, Ipv4Addr::new(255, 255, 255, 0)) {
                            if seen.insert((ip, brd)) {
                                result.push(InterfaceTarget {
                                    name: "default".into(),
                                    local_ip: ip,
                                    broadcast: brd,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    result
}

/// Legacy signature preserved for full compatibility.
/// When `target` is `255.255.255.255:<port>`, automatically performs multi-interface
/// subnet broadcast discovery plus global broadcast fallback.
pub async fn discover(target: SocketAddr, timeout_ms: u64) -> Result<Vec<Value>> {
    let report = if target.ip() == IpAddr::V4(Ipv4Addr::BROADCAST) {
        discover_with_report(Vec::new(), Vec::new(), Some(target.port()), timeout_ms).await?
    } else {
        discover_single_target(target, timeout_ms).await?
    };
    Ok(report.devices)
}

async fn discover_single_target(target: SocketAddr, timeout_ms: u64) -> Result<DiscoveryReport> {
    ensure!(
        (50..=5000).contains(&timeout_ms),
        "discovery timeout outside 50..5000ms"
    );
    let nonce = super::pairing::random_code()?;
    let request = serde_json::to_vec(&json!({"protocol":"tunakvm-discovery/2","nonce":nonce}))?;
    let (devices, diag) = probe_once(
        "direct".into(),
        Ipv4Addr::UNSPECIFIED,
        target,
        &request,
        &nonce,
        timeout_ms,
    )
    .await;
    Ok(DiscoveryReport {
        devices: merge_devices(devices),
        probes: vec![diag],
    })
}

/// Multi-path LAN discovery with per-interface subnet broadcast, global broadcast fallback,
/// optional caller-supplied interfaces (e.g. Android WifiManager/NetworkInterface),
/// and optional known peer unicast cache probing.
pub async fn discover_with_report(
    extra_interfaces: Vec<InterfaceTarget>,
    extra_unicast: Vec<SocketAddr>,
    port_override: Option<u16>,
    timeout_ms: u64,
) -> Result<DiscoveryReport> {
    ensure!(
        (50..=5000).contains(&timeout_ms),
        "discovery timeout outside 50..5000ms"
    );
    let port = port_override.unwrap_or(PORT);
    let nonce = super::pairing::random_code()?;
    let request = serde_json::to_vec(&json!({"protocol":"tunakvm-discovery/2","nonce":nonce}))?;

    let mut interfaces = enumerate_lan_interfaces();
    for iface in extra_interfaces {
        if !iface.local_ip.is_loopback()
            && !iface.local_ip.is_unspecified()
            && !interfaces
                .iter()
                .any(|x| x.local_ip == iface.local_ip && x.broadcast == iface.broadcast)
        {
            interfaces.push(iface);
        }
    }

    // Build probe plan: (interface_name, bind_ip, target_addr)
    let mut plan: Vec<(String, Ipv4Addr, SocketAddr)> = Vec::new();
    let mut seen_targets = BTreeSet::new();

    // Priority 1: Per-interface IPv4 subnet directed broadcast
    for iface in &interfaces {
        let subnet_target = SocketAddr::new(IpAddr::V4(iface.broadcast), port);
        if seen_targets.insert((iface.local_ip, subnet_target)) {
            plan.push((iface.name.clone(), iface.local_ip, subnet_target));
        }
        // Also try limited broadcast bound to this interface for routers/stacks expecting it
        let global_target = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port);
        if seen_targets.insert((iface.local_ip, global_target)) {
            plan.push((
                format!("{}(global)", iface.name),
                iface.local_ip,
                global_target,
            ));
        }
    }

    // Fallback global broadcast on 0.0.0.0 if no interface was enumerated
    if plan.is_empty() {
        plan.push((
            "fallback".into(),
            Ipv4Addr::UNSPECIFIED,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port),
        ));
    }

    // Priority 3: Known peer address cache unicast probing
    for addr in extra_unicast {
        let probe_addr = SocketAddr::new(addr.ip(), port);
        if seen_targets.insert((Ipv4Addr::UNSPECIFIED, probe_addr)) {
            plan.push(("known-cache".into(), Ipv4Addr::UNSPECIFIED, probe_addr));
        }
    }

    // Run all probes concurrently so total latency stays bounded by timeout_ms
    let mut tasks = Vec::with_capacity(plan.len());
    for (iface_name, bind_ip, target_addr) in plan {
        let req = request.clone();
        let n = nonce.clone();
        tasks.push(tokio::spawn(async move {
            probe_once(iface_name, bind_ip, target_addr, &req, &n, timeout_ms).await
        }));
    }

    let mut all_hits = Vec::new();
    let mut probes = Vec::new();
    for handle in tasks {
        if let Ok((hits, diag)) = handle.await {
            all_hits.extend(hits);
            probes.push(diag);
        }
    }

    Ok(DiscoveryReport {
        devices: merge_devices(all_hits),
        probes,
    })
}

async fn probe_once(
    interface: String,
    bind_ip: Ipv4Addr,
    target: SocketAddr,
    request: &[u8],
    nonce: &str,
    timeout_ms: u64,
) -> (Vec<Value>, ProbeDiagnostic) {
    let bind_addr = SocketAddr::new(IpAddr::V4(bind_ip), 0);
    let socket = match tokio::net::UdpSocket::bind(bind_addr).await {
        Ok(s) => s,
        Err(e) => {
            return (
                Vec::new(),
                ProbeDiagnostic {
                    interface,
                    local_ip: bind_ip.to_string(),
                    target: target.to_string(),
                    sent_ok: false,
                    responses: 0,
                    error: Some(format!("bind failed: {e}")),
                },
            );
        }
    };
    let actual_local = socket
        .local_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| bind_ip.to_string());
    if let Err(e) = socket.set_broadcast(true) {
        return (
            Vec::new(),
            ProbeDiagnostic {
                interface,
                local_ip: actual_local,
                target: target.to_string(),
                sent_ok: false,
                responses: 0,
                error: Some(format!("set_broadcast failed: {e}")),
            },
        );
    }
    if let Err(e) = socket.send_to(request, target).await {
        return (
            Vec::new(),
            ProbeDiagnostic {
                interface,
                local_ip: actual_local,
                target: target.to_string(),
                sent_ok: false,
                responses: 0,
                error: Some(format!("send_to failed: {e}")),
            },
        );
    }

    let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
    let mut buffer = [0u8; 4096];
    let mut hits = Vec::new();
    while let Ok(Ok((n, address))) =
        tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await
    {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&buffer[..n]) {
            if v["protocol"] == "tunakvm-discovery/2"
                && v["nonce"] == nonce
                && v["node_id"].as_str().is_some_and(|s| s.len() == 64)
            {
                v["address"] = json!(address.ip().to_string());
                v["authenticated"] = json!(false);
                v["via_interface"] = json!(interface);
                hits.push(v);
                if hits.len() >= 64 {
                    break;
                }
            }
        }
    }

    let count = hits.len();
    (
        hits,
        ProbeDiagnostic {
            interface,
            local_ip: actual_local,
            target: target.to_string(),
            sent_ok: true,
            responses: count,
            error: None,
        },
    )
}

/// Deduplicates discovered entries by `node_id`, merging multiple reachable IP addresses.
fn merge_devices(hits: Vec<Value>) -> Vec<Value> {
    let mut by_node: BTreeMap<String, (Value, BTreeSet<String>)> = BTreeMap::new();
    for item in hits {
        let Some(node_id) = item["node_id"].as_str().map(str::to_string) else {
            continue;
        };
        let ip = item["address"].as_str().unwrap_or_default().to_string();
        let entry = by_node
            .entry(node_id)
            .or_insert_with(|| (item.clone(), BTreeSet::new()));
        if !ip.is_empty() {
            entry.1.insert(ip);
        }
    }
    by_node
        .into_values()
        .map(|(mut value, addrs)| {
            let list: Vec<String> = addrs.into_iter().collect();
            if let Some(first) = list.first() {
                value["address"] = json!(first);
            }
            value["addresses"] = json!(list);
            value["authenticated"] = json!(false);
            value
        })
        .collect()
}

pub async fn respond(
    node: String,
    port: u16,
    capabilities: Value,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    let socket = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).await?;
    let _ = socket.set_broadcast(true);
    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let mut buffer = [0; 512];
    let mut last = std::collections::HashMap::new();
    loop {
        let (n, address) =
            tokio::select! {r=socket.recv_from(&mut buffer)=>r?,_=stop.changed()=>return Ok(())};
        let Ok(v) = serde_json::from_slice::<Value>(&buffer[..n]) else {
            continue;
        };
        if v["protocol"] != "tunakvm-discovery/2"
            || v["nonce"].as_str().is_none_or(|s| s.len() > 32)
        {
            continue;
        }
        let now = std::time::Instant::now();
        if last
            .get(&address)
            .is_some_and(|t: &std::time::Instant| t.elapsed() < Duration::from_millis(100))
        {
            continue;
        }
        if last.len() > 256 {
            last.clear();
        }
        last.insert(address, now);
        let mut payload = json!({
            "protocol": "tunakvm-discovery/2",
            "nonce": v["nonce"],
            "node_id": node,
            "port": port,
            "capabilities": capabilities
        });
        if !hostname.is_empty() {
            payload["hostname"] = json!(hostname);
        }
        let response = serde_json::to_vec(&payload)?;
        let _ = socket.send_to(&response, address).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_interfaces_are_excluded_and_lan_interfaces_kept() {
        assert!(is_excluded_interface("lo"));
        assert!(is_excluded_interface("docker0"));
        assert!(is_excluded_interface("br-c39493d4680f"));
        assert!(is_excluded_interface("tailscale0"));
        assert!(is_excluded_interface("utun3"));
        assert!(!is_excluded_interface("wlan0"));
        assert!(!is_excluded_interface("eth0"));
        assert!(!is_excluded_interface("en0"));
        assert!(!is_excluded_interface("mig-lan-100"));
    }

    #[test]
    fn computes_subnet_broadcast_correctly() {
        assert_eq!(
            subnet_broadcast(Ipv4Addr::new(10, 50, 20, 123), Ipv4Addr::new(255, 255, 255, 0)),
            Some(Ipv4Addr::new(10, 50, 20, 255))
        );
        assert_eq!(
            subnet_broadcast(Ipv4Addr::new(10, 50, 10, 250), Ipv4Addr::new(255, 255, 255, 255)),
            None
        );
    }

    #[test]
    fn merges_multiple_addresses_for_same_node_id() {
        let node = "a".repeat(64);
        let hits = vec![
            json!({"node_id": node, "address": "192.168.1.101", "port": 24872}),
            json!({"node_id": node, "address": "192.168.1.10", "port": 24872}),
        ];
        let merged = merge_devices(hits);
        assert_eq!(merged.len(), 1);
        let addrs = merged[0]["addresses"].as_array().unwrap();
        assert_eq!(addrs.len(), 2);
        assert_eq!(merged[0]["authenticated"], json!(false));
    }
}
