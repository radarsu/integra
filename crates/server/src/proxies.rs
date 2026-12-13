//! Who a request comes from ([`ClientAddr`]): the address of its connection, or, when that
//! connection is a reverse proxy's this server trusts (`--trusted-proxy`, e.g. a Cloudflare
//! Tunnel's `cloudflared`), the client's address as the proxy names it in `--client-ip-header`.
//!
//! Every per-address rule reads this address: the connections allowed from one address, the
//! sign-in the control plane is asked for, and the operator API's loopback rule. Without it a
//! server behind a proxy would see every player at the proxy's one address, and would let anyone
//! the proxy carries into the operator API when the proxy runs on the same machine.
//!
//! A header is believed only from a trusted proxy: anyone else could write any address in it. A
//! trusted proxy's request that names no address is refused, as a misconfiguration to fix, rather
//! than counted at the proxy's address. A header holding a list (`X-Forwarded-For`) is read from
//! its last entry: the one the trusted proxy appended itself.

use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::header::{HeaderMap, HeaderName};
use axum::http::request::Parts;

/// A network of addresses: one address, or `address/prefix`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    address: IpAddr,
    prefix: u8,
}

impl Network {
    /// Whether `ip` is in this network (an IPv4 address mapped into IPv6 counts as the IPv4 one).
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        match (self.address, ip) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                masked(net.to_bits().into(), self.prefix, 32) == masked(ip.to_bits().into(), self.prefix, 32)
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                masked(net.to_bits(), self.prefix, 128) == masked(ip.to_bits(), self.prefix, 128)
            }
            _ => false,
        }
    }
}

/// The first `prefix` of the `width` bits of `bits`.
fn masked(bits: u128, prefix: u8, width: u8) -> u128 {
    let host = width - prefix;
    if host >= 128 { 0 } else { bits >> host << host }
}

impl FromStr for Network {
    type Err = String;

    fn from_str(text: &str) -> Result<Network, String> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address: IpAddr = address.trim().parse().map_err(|_| format!("`{text}`: not an IP address"))?;
        let address = address.to_canonical();
        let width = if address.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|&p| p <= width)
                .ok_or_else(|| format!("`{text}`: the prefix must be a number of bits from 0 to {width}"))?,
            None => width,
        };
        Ok(Network { address, prefix })
    }
}

/// The reverse proxies this server trusts, and the header they name their client in.
#[derive(Debug)]
pub struct Proxies {
    networks: Vec<Network>,
    header: HeaderName,
}

impl Proxies {
    pub fn new(networks: Vec<Network>, header: HeaderName) -> Arc<Proxies> {
        Arc::new(Proxies { networks, header })
    }

    /// Trusting nobody: every request comes from its connection's address.
    #[cfg(test)]
    pub fn none() -> Arc<Proxies> {
        Proxies::new(Vec::new(), HeaderName::from_static("x-forwarded-for"))
    }

    /// The address a request on a connection from `peer`, with these `headers`, comes from.
    pub fn client(&self, peer: IpAddr, headers: &HeaderMap) -> Result<IpAddr, (StatusCode, String)> {
        if !self.networks.iter().any(|network| network.contains(peer)) {
            return Ok(peer);
        }
        headers
            .get(&self.header)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.rsplit(',').next())
            .and_then(|last| last.trim().parse::<IpAddr>().ok())
            .map(|client| client.to_canonical())
            .ok_or_else(|| {
                (
                    StatusCode::BAD_REQUEST,
                    format!("a trusted proxy ({peer}) sent no client address in `{}`", self.header),
                )
            })
    }
}

/// The address a request comes from (see the module's docs).
pub struct ClientAddr(pub IpAddr);

impl<S> FromRequestParts<S> for ClientAddr
where
    Arc<Proxies>: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = (StatusCode, String);

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ConnectInfo(peer) = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .copied()
            .ok_or((StatusCode::INTERNAL_SERVER_ERROR, "the server keeps no connection addresses".to_string()))?;
        Arc::<Proxies>::from_ref(state).client(peer.ip(), &parts.headers).map(ClientAddr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn headers(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn networks_parse_and_contain() {
        let docker: Network = "172.16.0.0/12".parse().unwrap();
        assert!(docker.contains(ip("172.18.0.5")));
        assert!(docker.contains(ip("::ffff:172.31.255.255")));
        assert!(!docker.contains(ip("172.32.0.1")));
        assert!(!docker.contains(ip("fd00::1")));
        let one: Network = "10.0.0.7".parse().unwrap();
        assert!(one.contains(ip("10.0.0.7")) && !one.contains(ip("10.0.0.8")));
        let everyone: Network = "0.0.0.0/0".parse().unwrap();
        assert!(everyone.contains(ip("203.0.113.9")));
        let six: Network = "fd00::/8".parse().unwrap();
        assert!(six.contains(ip("fd12:3456::1")) && !six.contains(ip("fe80::1")));
        assert!("::/0".parse::<Network>().unwrap().contains(ip("2001:db8::1")));
        for bad in ["172.16.0.0/33", "fd00::/129", "nonsense", "10.0.0.0/x", ""] {
            assert!(bad.parse::<Network>().is_err(), "{bad} parsed");
        }
    }

    #[test]
    fn only_a_trusted_proxy_names_the_client() {
        let proxies = Proxies::new(vec!["172.16.0.0/12".parse().unwrap()], HeaderName::from_static("cf-connecting-ip"));
        let named = headers("cf-connecting-ip", "198.51.100.4");
        // The proxy's own connection: the client is the one it names.
        assert_eq!(proxies.client(ip("172.20.0.3"), &named), Ok(ip("198.51.100.4")));
        // Anyone else: what they write is not believed.
        assert_eq!(proxies.client(ip("203.0.113.9"), &named), Ok(ip("203.0.113.9")));
        // A trusted proxy that names nobody is refused, not counted at its own address.
        let (status, _) = proxies.client(ip("172.20.0.3"), &HeaderMap::new()).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = proxies.client(ip("172.20.0.3"), &headers("cf-connecting-ip", "unknown")).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn a_list_is_read_from_the_entry_the_proxy_appended() {
        let proxies = Proxies::new(vec!["10.0.0.1".parse().unwrap()], HeaderName::from_static("x-forwarded-for"));
        // The client wrote the first entry itself; the proxy appended the address it saw.
        let forwarded = headers("x-forwarded-for", "127.0.0.1, 2001:db8::7");
        assert_eq!(proxies.client(ip("10.0.0.1"), &forwarded), Ok(ip("2001:db8::7")));
        assert_eq!(Proxies::none().client(ip("10.0.0.1"), &forwarded), Ok(ip("10.0.0.1")));
    }
}
