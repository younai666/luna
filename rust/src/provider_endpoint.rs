use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};

use url::Host;

pub(crate) fn loopback_or_public(host: Host<impl AsRef<str>>) -> Option<bool> {
    match host {
        Host::Ipv4(ip) => allowed_ip(ip.into()),
        Host::Ipv6(ip) => allowed_ip(ip.into()),
        Host::Domain(domain) => {
            let domain = domain.as_ref().trim_end_matches('.');
            if domain.eq_ignore_ascii_case("localhost") {
                Some(true)
            } else if !domain.contains('.')
                || [".localhost", ".local", ".internal", ".lan", ".home.arpa"]
                    .iter()
                    .any(|suffix| domain.ends_with(suffix))
            {
                None
            } else {
                Some(false)
            }
        }
    }
}

fn allowed_ip(ip: IpAddr) -> Option<bool> {
    match ip {
        IpAddr::V4(ip) if ip.is_loopback() => Some(true),
        IpAddr::V4(ip) if is_public_v4(ip) => Some(false),
        IpAddr::V6(ip) if ip.is_loopback() => Some(true),
        IpAddr::V6(ip) => {
            // Exclude local/link-local/multicast, IPv4 tunnels, documentation
            // and special non-public prefixes. IPv4-mapped addresses obey IPv4 rules.
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return allowed_ip(mapped.into());
            }
            let [first, second, ..] = ip.segments();
            (first & 0xe000 == 0x2000
                && first != 0x2002
                && !(first == 0x2001 && (second < 0x0200 || second == 0x0db8)))
                .then_some(false)
        }
        _ => None,
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !ip.is_private() && !ip.is_link_local() && !ip.is_broadcast() && !ip.is_documentation()
        && a != 0 && a < 224
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 192 && b == 0 && c == 0)
        && !(a == 198 && (b == 18 || b == 19))
        // Azure's platform virtual address is reachable only from its own VMs.
        && ip != Ipv4Addr::new(168, 63, 129, 16)
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "provider resolved to a disallowed address",
    )
}

fn checked_addresses(addrs: Vec<SocketAddr>, loopback: bool) -> io::Result<Vec<SocketAddr>> {
    if addrs
        .iter()
        .any(|addr| allowed_ip(addr.ip()) != Some(loopback))
    {
        Err(denied())
    } else {
        Ok(addrs)
    }
}

/// Resolve at the actual connect boundary so rebinding or mixed answers cannot
/// bypass URL validation. Every connect uses the addresses vetted here.
pub(crate) fn resolve_provider_socket(netloc: &str) -> io::Result<Vec<SocketAddr>> {
    let (host, _) = netloc.rsplit_once(':').ok_or_else(denied)?;
    let parsed = Host::parse(host).map_err(|_| denied())?;
    let loopback = loopback_or_public(parsed).ok_or_else(denied)?;
    checked_addresses(netloc.to_socket_addrs()?.collect(), loopback)
}

pub(crate) struct ProviderDns;

impl reqwest::dns::Resolve for ProviderDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let host = name.as_str();
            let parsed = Host::parse(host).map_err(|_| denied())?;
            let loopback = loopback_or_public(parsed).ok_or_else(denied)?;
            let addrs = tokio::net::lookup_host((host, 0)).await?.collect();
            let allowed: reqwest::dns::Addrs =
                Box::new(checked_addresses(addrs, loopback)?.into_iter());
            Ok(allowed)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbids_private_link_local_metadata_and_mixed_dns_answers() {
        for host in [
            "10.1.1.1",
            "172.16.0.2",
            "192.168.1.2",
            "100.100.100.200",
            "169.254.169.254",
            "168.63.129.16",
            "[fd00:ec2::254]",
            "[::ffff:169.254.169.254]",
            "metadata.google.internal",
            "instance.lan",
        ] {
            assert_eq!(
                loopback_or_public(Host::parse(host).unwrap()),
                None,
                "{host}"
            );
        }
        let loopback = "127.0.0.1:443".parse().unwrap();
        let public = "1.1.1.1:443".parse().unwrap();
        assert!(checked_addresses(vec![public, loopback], false).is_err());
        assert!(checked_addresses(vec![loopback], true).is_ok());
        assert!(checked_addresses(vec![public], false).is_ok());
    }
}
