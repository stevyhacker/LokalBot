use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use crate::net::{connect, is_allowed_pairing_address, is_allowed_peer, local_addresses, resolve};
use crate::server::listen_hosts;

#[test]
fn listen_hosts_follow_the_loopback_choice() {
    assert_eq!(listen_hosts(true), ("[::1]", "127.0.0.1"));
    assert_eq!(listen_hosts(false), ("[::]", "0.0.0.0"));
}

#[test]
fn address_filter_table() {
    let cases = [
        ("127.0.0.1", true),
        ("127.255.0.9", true),
        ("::1", true),
        ("10.0.0.1", true),
        ("10.255.255.255", true),
        ("172.16.0.1", true),
        ("172.31.255.254", true),
        ("172.15.255.255", false),
        ("172.32.0.1", false),
        ("192.168.1.20", true),
        ("192.169.0.1", false),
        ("169.254.10.10", true),
        ("fe80::1", true),
        ("febf::1", true),
        ("fec0::1", false),
        ("fc00::1", true),
        ("fd7a:115c:a1e0::1", true),
        ("fdff:ffff::1", true),
        ("fe00::1", false),
        ("100.64.0.1", true),
        ("100.101.102.103", true),
        ("100.127.255.255", true),
        ("100.63.255.255", false),
        ("100.128.0.0", false),
        ("::ffff:192.168.1.20", true),
        ("::ffff:100.100.1.1", true),
        ("::ffff:8.8.8.8", false),
        ("::ffff:127.0.0.1", true),
        ("8.8.8.8", false),
        ("1.1.1.1", false),
        ("145.239.232.15", false),
        ("0.0.0.0", false),
        ("255.255.255.255", false),
        ("224.0.0.1", false),
        ("2001:4860:4860::8888", false),
        ("::", false),
        ("ff02::1", false),
        ("::192.168.1.20", false),
    ];
    for (address, allowed) in cases {
        let ip: IpAddr = address.parse().unwrap();
        assert_eq!(is_allowed_peer(ip), allowed, "{address}");
    }
}

#[test]
fn local_addresses_never_include_loopback() {
    let addresses = local_addresses();
    for address in &addresses {
        let ip: IpAddr = address.parse().expect("an IP address");
        assert!(!ip.is_loopback(), "{address}");
        assert!(is_allowed_peer(ip), "{address}");
        if let IpAddr::V6(v6) = ip {
            assert_ne!(
                v6.segments()[0] & 0xffc0,
                0xfe80,
                "IPv6 link-local {address}"
            );
        }
    }
    let mut unique = addresses.clone();
    unique.dedup();
    assert_eq!(unique, addresses);
}

#[test]
fn stored_addresses_resolve_to_sockets() {
    let socket = |s: &str| s.parse::<SocketAddr>().unwrap();
    assert_eq!(
        resolve("192.168.1.20", 17890),
        [socket("192.168.1.20:17890")]
    );
    assert_eq!(
        resolve(" 192.168.1.20:9 ", 17890),
        [socket("192.168.1.20:9")]
    );
    assert_eq!(
        resolve("fd7a:115c:a1e0::1", 17890),
        [socket("[fd7a:115c:a1e0::1]:17890")]
    );
    assert_eq!(
        resolve("[fd7a:115c:a1e0::1]", 17890),
        [socket("[fd7a:115c:a1e0::1]:17890")]
    );
    assert_eq!(
        resolve("[fd7a:115c:a1e0::1]:4", 17890),
        [socket("[fd7a:115c:a1e0::1]:4")]
    );
    assert!(resolve("", 17890).is_empty());
    assert!(resolve("no-such-host.invalid", 17890).is_empty());
    let localhost = resolve("localhost:5", 17890);
    assert!(
        localhost
            .iter()
            .all(|s| s.port() == 5 && s.ip().is_loopback())
    );
}

#[test]
fn resolve_and_connect_drop_public_addresses() {
    for address in [
        "8.8.8.8",
        "8.8.8.8:17890",
        "1.1.1.1:443",
        "145.239.232.15",
        "0.0.0.0:17890",
        "224.0.0.1:17890",
        "2001:4860:4860::8888",
        "[2001:4860:4860::8888]:17890",
        "::ffff:8.8.8.8",
        "[::ffff:8.8.8.8]:17890",
        "134744072",
        "134744072:17890",
    ] {
        assert!(resolve(address, 17890).is_empty(), "{address}");
    }

    let public_socket: SocketAddr = "8.8.8.8:17890".parse().unwrap();
    let err = connect(public_socket, Duration::from_millis(50)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

    let mapped_public: SocketAddr = "[::ffff:8.8.8.8]:17890".parse().unwrap();
    let err = connect(mapped_public, Duration::from_millis(50)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn pairing_address_filter_table() {
    let cases = [
        ("127.0.0.1", true),
        ("127.0.0.1:17890", true),
        ("192.168.1.20", true),
        ("10.0.0.5:17890", true),
        ("172.16.0.1", true),
        ("100.101.102.103", true),
        ("169.254.1.2", true),
        ("::1", true),
        ("[::1]:17890", true),
        ("fd7a:115c:a1e0::1", true),
        ("[fd7a:115c:a1e0::1]:17890", true),
        ("fe80::1", true),
        ("::ffff:192.168.1.20", true),
        ("localhost", true),
        ("localhost:17890", true),
        ("macbook.local", true),
        ("macbook.local.", true),
        ("macbook.tail1234.ts.net", true),
        ("macbook.tail1234.ts.net:17890", true),
        ("macbook.home.arpa", true),
        ("", false),
        ("   ", false),
        ("8.8.8.8", false),
        ("8.8.8.8:17890", false),
        ("8.8.8.8.", false),
        ("1.1.1.1", false),
        ("0.0.0.0", false),
        ("2001:4860:4860::8888", false),
        ("[2001:4860:4860::8888]:17890", false),
        ("::ffff:8.8.8.8", false),
        ("[::ffff:8.8.8.8]:17890", false),
        ("134744072", false),
        ("0x08080808", false),
        ("127.1", false),
        ("attacker.example.com", false),
        ("attacker.example.com:17890", false),
        ("macbook.ts.net.attacker.com", false),
        ("ts.net", false),
        (".ts.net", false),
        ("local", false),
        (".local", false),
        ("a..ts.net", false),
        ("[192.168.1.20]", false),
    ];
    for (address, allowed) in cases {
        assert_eq!(is_allowed_pairing_address(address), allowed, "{address}");
    }
}
