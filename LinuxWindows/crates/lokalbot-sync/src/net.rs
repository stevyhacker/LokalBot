use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

pub fn is_allowed_peer(ip: IpAddr) -> bool {
    match unmap(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || is_cgnat(v4),
        IpAddr::V6(v6) => v6.is_loopback() || is_ipv6_link_local(v6) || is_ipv6_ula(v6),
    }
}

pub(crate) fn unmap(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

fn is_cgnat(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (b & 0xc0) == 64
}

fn is_ipv6_link_local(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

fn is_ipv6_ula(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xfe00) == 0xfc00
}

pub(crate) fn local_addresses() -> Vec<String> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut found: Vec<IpAddr> = Vec::new();
    for interface in interfaces {
        let ip = unmap(interface.ip());
        if ip.is_loopback() || !is_allowed_peer(ip) || found.contains(&ip) {
            continue;
        }
        if let IpAddr::V6(v6) = ip
            && is_ipv6_link_local(v6)
        {
            continue;
        }
        found.push(ip);
    }
    found.sort_by_key(|ip| {
        let rank = match ip {
            IpAddr::V4(v4) if v4.is_private() => 0,
            IpAddr::V4(v4) if is_cgnat(*v4) => 1,
            IpAddr::V6(_) => 2,
            IpAddr::V4(_) => 3,
        };
        (rank, *ip)
    });
    found.iter().map(ToString::to_string).collect()
}

pub(crate) fn is_allowed_pairing_address(address: &str) -> bool {
    let Some(host) = extract_pairing_host(address) else {
        return false;
    };
    let bare = host.strip_suffix('.').unwrap_or(host);
    if bare.is_empty() || bare.ends_with('.') {
        return false;
    }
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return is_allowed_peer(ip);
    }
    is_allowed_local_hostname(bare)
}

fn extract_pairing_host(address: &str) -> Option<&str> {
    let address = address.trim();
    if address.is_empty() {
        return None;
    }
    if let Some(rest) = address.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        if host.parse::<Ipv6Addr>().is_err() {
            return None;
        }
        if !after.is_empty() {
            let port = after.strip_prefix(':')?;
            port.parse::<u16>().ok()?;
        }
        return Some(host);
    }
    if address.parse::<IpAddr>().is_ok() {
        return Some(address);
    }
    if let Some((host, port)) = address.rsplit_once(':') {
        if host.contains(':') || host.is_empty() {
            return None;
        }
        port.parse::<u16>().ok()?;
        return Some(host);
    }
    Some(address)
}

fn is_valid_dns_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn is_allowed_local_hostname(host: &str) -> bool {
    if host.len() > 253 {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" {
        return true;
    }
    let prefix = lower
        .strip_suffix(".local")
        .or_else(|| lower.strip_suffix(".ts.net"))
        .or_else(|| lower.strip_suffix(".home.arpa"));
    let Some(prefix) = prefix else {
        return false;
    };
    !prefix.is_empty() && prefix.split('.').all(is_valid_dns_label)
}

pub(crate) fn resolve(address: &str, default_port: u16) -> Vec<SocketAddr> {
    resolve_unfiltered(address, default_port)
        .into_iter()
        .filter(|socket| is_allowed_peer(socket.ip()))
        .collect()
}

fn resolve_unfiltered(address: &str, default_port: u16) -> Vec<SocketAddr> {
    let address = address.trim();
    if address.is_empty() {
        return Vec::new();
    }
    if let Ok(socket) = address.parse::<SocketAddr>() {
        return vec![socket];
    }
    if let Ok(ip) = address.parse::<IpAddr>() {
        return vec![SocketAddr::new(ip, default_port)];
    }
    if let Some(ip) = address
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|inner| inner.parse::<IpAddr>().ok())
    {
        return vec![SocketAddr::new(ip, default_port)];
    }
    let (host, port) = match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => match port.parse::<u16>() {
            Ok(port) => (host, port),
            Err(_) => (address, default_port),
        },
        _ => (address, default_port),
    };
    (host, port)
        .to_socket_addrs()
        .map(|found| found.collect())
        .unwrap_or_default()
}

pub(crate) fn connect(socket: SocketAddr, timeout: Duration) -> std::io::Result<TcpStream> {
    if !is_allowed_peer(socket.ip()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "refusing to connect to a non-local address",
        ));
    }
    TcpStream::connect_timeout(&socket, timeout)
}
