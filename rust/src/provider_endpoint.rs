use std::error::Error;
use std::fmt;
use std::io;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;
use url::Host;

const DOH_ENDPOINT: &str = "https://cloudflare-dns.com/dns-query";
const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);
const DOH_QUERY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_DOH_BYTES: u64 = 16 * 1024;

#[cfg(target_os = "android")]
static ANDROID_VPN_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_luna_luna_ProviderVpnObserver_setVpnActive(
    _env: *mut std::ffi::c_void,
    _receiver: *mut std::ffi::c_void,
    active: u8,
) {
    ANDROID_VPN_ACTIVE.store(active != 0, std::sync::atomic::Ordering::Relaxed);
}

fn vpn_handles_fake_ip() -> bool {
    #[cfg(target_os = "android")]
    {
        ANDROID_VPN_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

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
                    .any(|suffix| {
                        domain
                            .get(domain.len().saturating_sub(suffix.len())..)
                            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
                    })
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

#[derive(Debug, PartialEq, Eq)]
enum ProviderDnsError {
    Restricted,
    Unresolved,
    FakeIpUnresolved,
}

impl fmt::Display for ProviderDnsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Restricted => "provider resolved to a disallowed address",
            Self::Unresolved => "provider DNS lookup failed",
            Self::FakeIpUnresolved => "provider returned a proxy fake IP and HTTPS DNS failed",
        })
    }
}

impl Error for ProviderDnsError {}

impl From<ProviderDnsError> for io::Error {
    fn from(error: ProviderDnsError) -> Self {
        let kind = match error {
            ProviderDnsError::Restricted => io::ErrorKind::PermissionDenied,
            _ => io::ErrorKind::NotFound,
        };
        Self::new(kind, error)
    }
}

pub(crate) fn dns_error_message(error: &(dyn Error + 'static)) -> Option<&'static str> {
    std::iter::successors(Some(error), |&cause| cause.source()).find_map(|cause| {
        let cause = match cause
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
        {
            Some(inner) => inner,
            None => cause,
        };
        Some(match cause.downcast_ref::<ProviderDnsError>()? {
            ProviderDnsError::Restricted => "API 域名解析到受限地址，请检查代理 DNS 设置",
            ProviderDnsError::Unresolved => "无法解析 API 域名，请检查网络和代理 DNS",
            ProviderDnsError::FakeIpUnresolved => "代理返回了虚拟地址，备用解析失败",
        })
    })
}

fn checked_addresses(
    addrs: Vec<SocketAddr>,
    loopback: bool,
) -> Result<Vec<SocketAddr>, ProviderDnsError> {
    if addrs
        .iter()
        .any(|addr| allowed_ip(addr.ip()) != Some(loopback))
    {
        Err(ProviderDnsError::Restricted)
    } else {
        Ok(addrs)
    }
}

fn is_proxy_fake_ip(ip: IpAddr) -> bool {
    match ip {
        // Common Fake-IP pools use the IPv4 benchmarking range.
        IpAddr::V4(ip) => matches!(ip.octets(), [198, 18 | 19, ..]),
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_proxy_fake_ip(mapped.into());
            }
            // Mihomo's example pool and the sing-box example pool.
            matches!(ip.segments(), [0xfdfe, 0xdcba, 0x9876, 0, ..])
                || matches!(ip.segments(), [0xfc00, 0..=0x3fff, ..])
        }
    }
}

fn select_addresses(
    system_addrs: Vec<SocketAddr>,
    loopback: bool,
    vpn_active: bool,
    fallback: impl FnOnce() -> Vec<SocketAddr>,
) -> Result<Vec<SocketAddr>, ProviderDnsError> {
    if vpn_active
        && !loopback
        && !system_addrs.is_empty()
        && system_addrs.iter().all(|addr| {
            let ip = addr.ip();
            allowed_ip(ip) == Some(false) || is_proxy_fake_ip(ip)
        })
    {
        // A VPN owns these synthetic addresses and uses them to route by hostname.
        // The HTTP client still verifies TLS for the original hostname.
        return Ok(system_addrs);
    }
    let failure = if system_addrs.is_empty() {
        ProviderDnsError::Unresolved
    } else if !loopback && system_addrs.iter().all(|addr| is_proxy_fake_ip(addr.ip())) {
        ProviderDnsError::FakeIpUnresolved
    } else {
        return checked_addresses(system_addrs, loopback);
    };

    if loopback {
        return Err(failure);
    }
    let fallback_addrs = fallback();
    if fallback_addrs.is_empty() {
        return Err(failure);
    }
    checked_addresses(fallback_addrs, false)
}

#[derive(Deserialize)]
struct DnsResponse {
    #[serde(rename = "Status")]
    status: u16,
    #[serde(default, rename = "TC")]
    truncated: bool,
    #[serde(default, rename = "Answer")]
    answers: Vec<DnsAnswer>,
}

#[derive(Deserialize)]
struct DnsAnswer {
    #[serde(rename = "type")]
    kind: u16,
    data: String,
}

fn https_dns_lookup(host: &str, port: u16) -> Vec<SocketAddr> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let Some(client) = CLIENT.get_or_init(|| {
        // Bootstrap without system DNS. TLS still verifies cloudflare-dns.com.
        reqwest::Client::builder()
            .no_proxy()
            .resolve_to_addrs(
                "cloudflare-dns.com",
                &[
                    (Ipv4Addr::new(1, 1, 1, 1), 443).into(),
                    (
                        Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111),
                        443,
                    )
                        .into(),
                ],
            )
            .timeout(DOH_QUERY_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()
    }) else {
        return Vec::new();
    };
    crate::api::provider_config::block_on_http(async move {
        let (mut addresses, ipv6) = tokio::join!(
            query_dns_answers(client, host, port, "A"),
            query_dns_answers(client, host, port, "AAAA"),
        );
        addresses.extend(ipv6);
        addresses
    })
}

async fn query_dns_answers(
    client: &reqwest::Client,
    host: &str,
    port: u16,
    rr_type: &str,
) -> Vec<SocketAddr> {
    let Ok(mut response) = client
        .get(DOH_ENDPOINT)
        .header("Accept", "application/dns-json")
        .query(&[("name", host), ("type", rr_type)])
        .send()
        .await
    else {
        return Vec::new();
    };
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let remaining = MAX_DOH_BYTES as usize - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if body.len() == MAX_DOH_BYTES as usize {
            break;
        }
    }
    parse_dns_answers(body.as_slice(), port)
}

fn parse_dns_answers(reader: impl Read, port: u16) -> Vec<SocketAddr> {
    let Ok(response) = serde_json::from_reader::<_, DnsResponse>(reader.take(MAX_DOH_BYTES)) else {
        return Vec::new();
    };
    if response.status != 0 || response.truncated {
        return Vec::new();
    }
    response
        .answers
        .into_iter()
        .filter_map(|record| {
            let ip: IpAddr = match record.kind {
                1 => record.data.parse::<Ipv4Addr>().ok()?.into(),
                28 => record.data.parse::<Ipv6Addr>().ok()?.into(),
                _ => return None,
            };
            Some(SocketAddr::new(ip, port))
        })
        .collect()
}

fn resolve_host(host: &str, port: u16, allow_vpn_fake_ip: bool) -> Result<Vec<SocketAddr>, ProviderDnsError> {
    let ip: IpAddr = match Host::parse(host).map_err(|_| ProviderDnsError::Restricted)? {
        Host::Domain(host) => {
            let loopback = loopback_or_public(Host::Domain(host.as_str()))
                .ok_or(ProviderDnsError::Restricted)?;
            let system_addrs = (host.as_str(), port)
                .to_socket_addrs()
                .map(|addrs| addrs.collect())
                .unwrap_or_default();
            return select_addresses(system_addrs, loopback, allow_vpn_fake_ip && vpn_handles_fake_ip(), || {
                https_dns_lookup(&host, port)
            });
        }
        Host::Ipv4(ip) => ip.into(),
        Host::Ipv6(ip) => ip.into(),
    };
    allowed_ip(ip).ok_or(ProviderDnsError::Restricted)?;
    Ok(vec![SocketAddr::new(ip, port)])
}

/// Resolve at the actual connect boundary so rebinding or mixed answers cannot
/// bypass URL validation. Only an active Android VPN can use its Fake-IP answers.
#[cfg(test)]
pub(crate) fn resolve_provider_socket(netloc: &str) -> io::Result<Vec<SocketAddr>> {
    let (host, port) = netloc
        .rsplit_once(':')
        .ok_or(ProviderDnsError::Restricted)?;
    let port = port.parse().map_err(|_| ProviderDnsError::Restricted)?;
    resolve_host(host, port, true).map_err(Into::into)
}

/// Model endpoints are chosen by the device owner. Honor system DNS, including
/// split-horizon LAN and VPN answers. Keep backup resolution for public names.
pub(crate) struct ConfiguredEndpointDns;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum DnsMode {
    ConfiguredEndpoint,
    PublicAllowFakeIp,
    PublicStrict,
}

#[derive(Default)]
#[flutter_rust_bridge::frb(ignore)]
struct DnsCache(std::collections::HashMap<(String, bool, DnsMode), (std::time::Instant, Vec<SocketAddr>)>);

const DNS_CACHE_TTL: Duration = Duration::from_secs(45);
const DNS_CACHE_MAX_ENTRIES: usize = 32;

static DNS_CACHE: std::sync::LazyLock<std::sync::Mutex<DnsCache>> =
    std::sync::LazyLock::new(Default::default);

fn dns_cache_get(host: &str, vpn_active: bool, mode: DnsMode) -> Option<Vec<SocketAddr>> {
    let now = std::time::Instant::now();
    let mut cache = DNS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let key = (host.to_owned(), vpn_active, mode);
    if let Some((expires_at, addrs)) = cache.0.get(&key) {
        if *expires_at > now {
            return Some(addrs.clone());
        }
        cache.0.remove(&key);
    }
    None
}

fn dns_cache_put(host: String, vpn_active: bool, mode: DnsMode, addrs: &[SocketAddr]) {
    let allow_fake_ip = vpn_active && mode != DnsMode::PublicStrict;
    if addrs.is_empty() || (!allow_fake_ip && addrs.iter().all(|addr| is_proxy_fake_ip(addr.ip()))) {
        return;
    }
    let now = std::time::Instant::now();
    let mut cache = DNS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.0.len() >= DNS_CACHE_MAX_ENTRIES {
        cache.0.retain(|_, (expires_at, _)| *expires_at > now);
        if cache.0.len() >= DNS_CACHE_MAX_ENTRIES
            && let Some(oldest) = cache
                .0
                .iter()
                .min_by_key(|(_, (expires_at, _))| *expires_at)
                .map(|(k, _)| k.clone())
            {
                cache.0.remove(&oldest);
            }
    }
    cache.0.insert((host, vpn_active, mode), (now + DNS_CACHE_TTL, addrs.to_vec()));
}

impl reqwest::dns::Resolve for ConfiguredEndpointDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let vpn_active = vpn_handles_fake_ip();
            if let Some(cached) = dns_cache_get(&host, vpn_active, DnsMode::ConfiguredEndpoint) {
                return Ok(Box::new(cached.into_iter()) as reqwest::dns::Addrs);
            }
            let addrs = tokio::time::timeout(
                DNS_LOOKUP_TIMEOUT,
                tokio::task::spawn_blocking(move || {
                    let system: Vec<_> = (host.as_str(), 0).to_socket_addrs()
                        .map(|addrs| addrs.collect()).unwrap_or_default();
                    let resolved = if loopback_or_public(Host::Domain(&host)) == Some(false)
                        && (system.is_empty() || (!vpn_active
                            && system.iter().all(|addr| is_proxy_fake_ip(addr.ip()))))
                    {
                        let backup = https_dns_lookup(&host, 0);
                        if !backup.is_empty() { backup } else { system }
                    } else {
                        system
                    };
                    if resolved.is_empty() {
                        Err(ProviderDnsError::Unresolved)
                    } else {
                        dns_cache_put(host, vpn_active, DnsMode::ConfiguredEndpoint, &resolved);
                        Ok(resolved)
                    }
                }),
            )
            .await
            .map_err(|_| ProviderDnsError::Unresolved)???;
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

pub(crate) struct ProviderDns;

impl reqwest::dns::Resolve for ProviderDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        resolve_http_host(name, true)
    }
}

pub(crate) struct PublicWebDns;

impl reqwest::dns::Resolve for PublicWebDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        resolve_http_host(name, false)
    }
}

fn resolve_http_host(name: reqwest::dns::Name, allow_vpn_fake_ip: bool) -> reqwest::dns::Resolving {
    Box::pin(async move {
        let host = name.as_str().to_owned();
        let vpn_active = vpn_handles_fake_ip();
        let mode = if allow_vpn_fake_ip {
            DnsMode::PublicAllowFakeIp
        } else {
            DnsMode::PublicStrict
        };
        if let Some(cached) = dns_cache_get(&host, vpn_active, mode) {
            return Ok(Box::new(cached.into_iter()) as reqwest::dns::Addrs);
        }
        let addrs = tokio::time::timeout(
            DNS_LOOKUP_TIMEOUT,
            tokio::task::spawn_blocking(move || {
                let resolved = resolve_host(&host, 0, allow_vpn_fake_ip)?;
                dns_cache_put(host, vpn_active, mode, &resolved);
                Ok::<_, ProviderDnsError>(resolved)
            }),
        )
        .await
        .map_err(|_| ProviderDnsError::Unresolved)???;
        Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
    })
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

    #[test]
    fn ordinary_dns_and_loopback_do_not_use_backup_dns() {
        let public = "1.1.1.1:8443".parse().unwrap();
        let loopback = "[::1]:8443".parse().unwrap();
        let unexpected_fallback = || panic!("unexpected external DNS lookup");
        assert_eq!(
            select_addresses(vec![public], false, false, unexpected_fallback),
            Ok(vec![public])
        );
        assert_eq!(
            resolve_provider_socket("[::1]:8443").unwrap(),
            vec![loopback]
        );
        assert_eq!(
            select_addresses(Vec::new(), true, false, unexpected_fallback),
            Err(ProviderDnsError::Unresolved)
        );
    }

    #[test]
    fn failed_dns_and_recognized_proxy_pools_use_backup_dns() {
        let public = "1.1.1.1:8443".parse().unwrap();
        assert_eq!(
            select_addresses(Vec::new(), false, false, || vec![public]),
            Ok(vec![public])
        );
        for fake_ip in [
            "198.18.0.10:8443",
            "198.19.255.254:8443",
            "[::ffff:198.18.0.10]:8443",
            "[fdfe:dcba:9876::10]:8443",
            "[fc00:3fff::10]:8443",
        ] {
            let fake = fake_ip.parse().unwrap();
            assert_eq!(
                select_addresses(vec![fake], false, false, || vec![public]),
                Ok(vec![public])
            );
            assert_eq!(
                select_addresses(vec![fake], false, false, Vec::new),
                Err(ProviderDnsError::FakeIpUnresolved)
            );
            assert!(resolve_provider_socket(fake_ip).is_err());
        }
    }

    #[test]
    fn android_vpn_preserves_system_fake_ip_even_when_public_doh_is_blocked() {
        let ipv4 = "198.18.0.42:443".parse().unwrap();
        let ipv6 = "[fc00::42]:443".parse().unwrap();
        let public = "1.1.1.1:443".parse().unwrap();
        for system in [vec![ipv4, ipv6], vec![ipv4, public]] {
            assert_eq!(
                select_addresses(system.clone(), false, true, || panic!("VPN handles DNS")),
                Ok(system)
            );
        }
        assert!(resolve_provider_socket("198.18.0.42:443").is_err());
    }

    #[test]
    fn restricted_and_mixed_dns_answers_cannot_connect() {
        let private = "169.254.169.254:443".parse().unwrap();
        let ula = "[fd00::1]:443".parse().unwrap();
        let public = "1.1.1.1:443".parse().unwrap();
        let fake = "198.18.1.1:443".parse().unwrap();
        for system in [
            vec![private],
            vec![ula],
            vec![fake, private],
            vec![fake, public],
        ] {
            assert_eq!(
                select_addresses(system, false, false, || panic!(
                    "unexpected external DNS lookup"
                )),
                Err(ProviderDnsError::Restricted)
            );
        }
        for system in [
            vec![fake, private],
            vec![fake, ula],
            vec![private],
            vec!["[fc00:4000::1]:443".parse().unwrap()],
            vec!["[fc01::1]:443".parse().unwrap()],
            vec!["[fd12:3456::1]:443".parse().unwrap()],
        ] {
            assert_eq!(
                select_addresses(system, false, true, || panic!("unsafe system answer")),
                Err(ProviderDnsError::Restricted)
            );
        }
        assert_eq!(
            loopback_or_public(Host::Domain("METADATA.GOOGLE.INTERNAL.")),
            None
        );
        assert_eq!(
            loopback_or_public(Host::Domain("Device.LOCAL")),
            None
        );
        assert_eq!(
            loopback_or_public(Host::Domain("Api.LOCALHOST")),
            None
        );
        assert_eq!(
            loopback_or_public(Host::Domain("API.OPENAI.COM.")),
            Some(false)
        );
        assert_eq!(
            select_addresses(vec![fake], false, false, || vec![public, private]),
            Err(ProviderDnsError::Restricted)
        );
        assert_eq!(
            select_addresses(Vec::new(), false, false, || vec![fake]),
            Err(ProviderDnsError::Restricted)
        );
    }

    #[test]
    fn dns_answer_parser_preserves_addresses_and_port() {
        let reply = r#"{"Status":0,"Answer":[
            {"type":5,"data":"alias.example.com."},
            {"type":1,"data":"1.1.1.1"},
            {"type":28,"data":"2606:4700:4700::1111"}
        ]}"#;
        assert_eq!(
            parse_dns_answers(reply.as_bytes(), 8443),
            ["1.1.1.1:8443", "[2606:4700:4700::1111]:8443"].map(|address| address.parse().unwrap())
        );
        for reply in [r#"{"Status":3}"#, r#"{"Status":0,"TC":true}"#, "invalid"] {
            assert!(parse_dns_answers(reply.as_bytes(), 443).is_empty());
        }
        assert_eq!(
            select_addresses(Vec::new(), false, false, Vec::new),
            Err(ProviderDnsError::Unresolved)
        );
    }

    #[tokio::test]
    async fn reqwest_client_preserves_the_restricted_dns_diagnostic() {
        let endpoint = "https://metadata.google.internal/";
        let expected = Some("API 域名解析到受限地址，请检查代理 DNS 设置");
        let error = reqwest::Client::builder()
            .no_proxy()
            .dns_resolver(std::sync::Arc::new(ProviderDns))
            .build()
            .unwrap()
            .get(endpoint)
            .send()
            .await
            .unwrap_err();
        assert_eq!(dns_error_message(&error), expected);
    }

    #[test]
    fn dns_cache_isolates_modes_and_fake_ip_rules() {
        let host = "cache-isolation.example.invalid";
        let public: SocketAddr = "93.184.216.34:0".parse().unwrap();
        let lan: SocketAddr = "192.168.1.5:0".parse().unwrap();
        let fake: SocketAddr = "198.18.0.10:0".parse().unwrap();

        dns_cache_put(host.to_owned(), true, DnsMode::ConfiguredEndpoint, &[lan]);
        assert_eq!(
            dns_cache_get(host, true, DnsMode::ConfiguredEndpoint),
            Some(vec![lan])
        );
        assert_eq!(dns_cache_get(host, true, DnsMode::PublicAllowFakeIp), None);
        assert_eq!(dns_cache_get(host, true, DnsMode::PublicStrict), None);

        dns_cache_put(host.to_owned(), true, DnsMode::PublicAllowFakeIp, &[fake]);
        assert_eq!(
            dns_cache_get(host, true, DnsMode::PublicAllowFakeIp),
            Some(vec![fake])
        );
        assert_eq!(dns_cache_get(host, true, DnsMode::PublicStrict), None);

        dns_cache_put(host.to_owned(), true, DnsMode::PublicStrict, &[fake]);
        assert_eq!(dns_cache_get(host, true, DnsMode::PublicStrict), None);

        dns_cache_put(host.to_owned(), true, DnsMode::PublicStrict, &[public]);
        assert_eq!(
            dns_cache_get(host, true, DnsMode::PublicStrict),
            Some(vec![public])
        );
    }
}
