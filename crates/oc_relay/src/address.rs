//! Relay addresses, as typed by players: a host name or an IP, with or without port
use std::{
    io,
    net::{SocketAddr, ToSocketAddrs},
};

/// Port of a relay when its address has none
pub const DEFAULT_PORT: u16 = 7100;
/// Public relay of Open Combat (its port shown, so players see where they connect)
pub const PUBLIC_RELAY: &str = "oc.bux.fr:7100";

/// Socket address of `address` (like `oc.bux.fr`, `oc.bux.fr:7100` or `192.168.1.10`), resolved
/// by DNS when it is a host name
pub fn resolve(address: &str) -> io::Result<SocketAddr> {
    let address = address.trim();
    let with_port = match has_port(address) {
        true => address.to_string(),
        false => format!("{address}:{DEFAULT_PORT}"),
    };
    with_port
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("No address for {address}")))
}

/// Command line parser of a relay address
pub fn parse(address: &str) -> Result<SocketAddr, String> {
    resolve(address).map_err(|error| format!("Relay address '{address}': {error}"))
}

fn has_port(address: &str) -> bool {
    match address.rsplit_once(':') {
        // `[::1]:7100`, `host:7100`, but not a bare IPv6 like `::1`
        Some((host, port)) => {
            port.parse::<u16>().is_ok() && (host.ends_with(']') || !host.contains(':'))
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_without_port_uses_default_port() {
        assert_eq!(
            resolve("127.0.0.1").unwrap(),
            "127.0.0.1:7100".parse().unwrap()
        );
    }

    #[test]
    fn address_port_is_kept() {
        assert_eq!(
            resolve("127.0.0.1:42").unwrap(),
            "127.0.0.1:42".parse().unwrap()
        );
    }

    #[test]
    fn host_name_is_resolved() {
        assert_eq!(resolve("localhost:42").unwrap().port(), 42);
    }

    #[test]
    fn public_relay_uses_default_port() {
        assert!(PUBLIC_RELAY.ends_with(&format!(":{DEFAULT_PORT}")));
    }

    #[test]
    fn ipv6_without_port_uses_default_port() {
        assert_eq!(resolve("::1").unwrap(), "[::1]:7100".parse().unwrap());
    }
}
