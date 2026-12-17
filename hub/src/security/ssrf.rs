//! SSRF Guard: validasi URL keluar, resolusi DNS, pemblokiran IP privat/terlarang,
//! DNS pinning, penonaktifan redirect, dan timeout wajib (Bagian J.1).

use std::collections::HashMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use laravel::http::client::{Client, reqwest};
use laravel::time::SignedDuration;

/// Kebijakan validasi SSRF dan transport HTTP keluar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsrfPolicy {
    /// Izinkan `http://localhost` atau `http://127.0.0.1` hanya bila mode local-dev diaktifkan eksplisit.
    pub allow_local_dev: bool,
    /// Izinkan domain `.test` untuk kompatibilitas `http::client::fake` pada pengujian non-SSRF.
    pub allow_test_domains: bool,
    /// Batas waktu koneksi TCP/TLS wajib.
    pub connect_timeout: Duration,
    /// Batas waktu total permintaan HTTP wajib.
    pub request_timeout: Duration,
    /// Batas waktu resolusi DNS.
    pub dns_timeout: Duration,
}

impl Default for SsrfPolicy {
    fn default() -> Self {
        Self {
            allow_local_dev: false,
            allow_test_domains: false,
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(15),
            dns_timeout: Duration::from_secs(5),
        }
    }
}

impl SsrfPolicy {
    #[must_use]
    pub fn strict() -> Self {
        Self::default()
    }

    /// Baca flag eksplisit `HUB_SSRF_ALLOW_LOCAL_DEV` (`1` / `true`) dari environment.
    #[must_use]
    pub fn from_env() -> Self {
        let allow_local_dev = std::env::var("HUB_SSRF_ALLOW_LOCAL_DEV")
            .ok()
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"));
        Self {
            allow_local_dev,
            ..Self::default()
        }
    }

    #[must_use]
    pub const fn with_local_dev(mut self, enabled: bool) -> Self {
        self.allow_local_dev = enabled;
        self
    }

    #[must_use]
    pub const fn with_test_domains(mut self, enabled: bool) -> Self {
        self.allow_test_domains = enabled;
        self
    }

    #[must_use]
    pub fn with_timeouts(mut self, connect_timeout: Duration, request_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout.max(Duration::from_millis(500));
        self.request_timeout = request_timeout.max(Duration::from_millis(1000));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SsrfError {
    InvalidUrl(String),
    DisallowedScheme(String),
    EmbeddedCredentials,
    MissingHost,
    DnsResolutionFailed(String),
    EmptyDnsResult,
    ForbiddenIpAddress,
}

impl SsrfError {
    /// Pesan aman untuk respons eksternal dan log tanpa membocorkan alamat IP internal.
    #[must_use]
    pub fn safe_message(&self) -> String {
        match self {
            Self::InvalidUrl(_) => "URL tujuan tidak valid.".to_owned(),
            Self::DisallowedScheme(_) => {
                "Skema URL tidak diizinkan; hanya HTTPS yang diperbolehkan.".to_owned()
            }
            Self::EmbeddedCredentials => {
                "URL tidak boleh mengandung kredensial tersemat (userinfo).".to_owned()
            }
            Self::MissingHost => "URL tujuan tidak memiliki host yang valid.".to_owned(),
            Self::DnsResolutionFailed(_) => "Gagal menyelesaikan nama host tujuan.".to_owned(),
            Self::EmptyDnsResult => {
                "Resolusi DNS tidak menghasilkan alamat tujuan yang valid.".to_owned()
            }
            Self::ForbiddenIpAddress => {
                "Alamat tujuan ditolak oleh kebijakan keamanan jaringan (SSRF guard).".to_owned()
            }
        }
    }
}

impl fmt::Display for SsrfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.safe_message())
    }
}

impl std::error::Error for SsrfError {}

/// Abstraksi resolusi DNS untuk mendukung sistem nyata dan mock resolver pada pengujian.
#[async_trait]
pub trait DnsResolver: Send + Sync {
    async fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, SsrfError>;
}

/// Resolver DNS standar berbasis sistem (`ToSocketAddrs`) dengan dukungan eksekusi non-blocking.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemDnsResolver;

#[async_trait]
impl DnsResolver for SystemDnsResolver {
    async fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, SsrfError> {
        let host_owned = host.to_owned();
        let in_app_context = laravel::context::Context::current().is_some();

        let addrs = if in_app_context {
            laravel::task::spawn_blocking(move || -> std::io::Result<Vec<SocketAddr>> {
                (host_owned.as_str(), port)
                    .to_socket_addrs()
                    .map(Iterator::collect)
            })
            .await
            .map_err(|err| SsrfError::DnsResolutionFailed(err.to_string()))?
            .map_err(|err| SsrfError::DnsResolutionFailed(err.to_string()))?
        } else {
            (host_owned.as_str(), port)
                .to_socket_addrs()
                .map(Iterator::collect)
                .map_err(|err| SsrfError::DnsResolutionFailed(err.to_string()))?
        };

        if addrs.is_empty() {
            return Err(SsrfError::EmptyDnsResult);
        }
        Ok(addrs)
    }
}

type MockDnsMap = HashMap<String, Result<Vec<IpAddr>, String>>;

/// Mock resolver deterministik untuk pengujian SSRF dan uji koneksi tanpa DNS eksternal.
#[derive(Debug, Clone, Default)]
pub struct MockDnsResolver {
    records: Arc<RwLock<MockDnsMap>>,
}

impl MockDnsResolver {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_host(&self, host: impl Into<String>, ips: Vec<IpAddr>) -> &Self {
        let key = normalize_host(&host.into());
        self.records
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, Ok(ips));
        self
    }

    pub fn insert_failure(&self, host: impl Into<String>, reason: impl Into<String>) -> &Self {
        let key = normalize_host(&host.into());
        self.records
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, Err(reason.into()));
        self
    }
}

#[async_trait]
impl DnsResolver for MockDnsResolver {
    async fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, SsrfError> {
        let key = normalize_host(host);
        let entry = self
            .records
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();

        match entry {
            Some(Ok(ips)) => {
                if ips.is_empty() {
                    return Err(SsrfError::EmptyDnsResult);
                }
                Ok(ips
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, port))
                    .collect())
            }
            Some(Err(reason)) => Err(SsrfError::DnsResolutionFailed(reason)),
            None => Err(SsrfError::DnsResolutionFailed(format!(
                "host `{key}` tidak ditemukan di MockDnsResolver"
            ))),
        }
    }
}

fn normalize_host(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Periksa apakah alamat IPv4 berada di rentang privat, loopback, link-local, CGNAT,
/// unspecified, multicast, atau broadcast yang dilarang untuk koneksi keluar.
#[must_use]
pub const fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 0.0.0.0/8 ("this" network / unspecified)
    if o[0] == 0 {
        return true;
    }
    // 10.0.0.0/8 (RFC 1918)
    if o[0] == 10 {
        return true;
    }
    // 100.64.0.0/10 (Carrier-grade NAT, RFC 6598)
    if o[0] == 100 && (o[1] & 0b1100_0000) == 64 {
        return true;
    }
    // 127.0.0.0/8 (Loopback)
    if o[0] == 127 {
        return true;
    }
    // 169.254.0.0/16 (Link-local & metadata cloud 169.254.169.254)
    if o[0] == 169 && o[1] == 254 {
        return true;
    }
    // 172.16.0.0/12 (RFC 1918)
    if o[0] == 172 && o[1] >= 16 && o[1] <= 31 {
        return true;
    }
    // 192.168.0.0/16 (RFC 1918)
    if o[0] == 192 && o[1] == 168 {
        return true;
    }
    // 224.0.0.0/4 (Multicast) & 255.255.255.255 (Broadcast)
    ip.is_multicast() || ip.is_broadcast() || ip.is_unspecified()
}

/// Periksa apakah alamat IPv6 terlarang (`::`, `::1`, `fc00::/7`, `fe80::/10`, multicast,
/// atau IPv4-mapped/compatible yang mengarah ke IPv4 terlarang).
#[must_use]
pub const fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped_v4) = ip.to_ipv4_mapped() {
        return is_forbidden_ipv4(mapped_v4);
    }

    let seg = ip.segments();
    // IPv4-compatible IPv6 (::w.x.y.z) selain :: dan ::1
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        if ip.is_unspecified() || ip.is_loopback() {
            return true;
        }
        let compat_v4 = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            (seg[6] & 0xff) as u8,
            (seg[7] >> 8) as u8,
            (seg[7] & 0xff) as u8,
        );
        return is_forbidden_ipv4(compat_v4);
    }

    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return true;
    }

    // fc00::/7 (Unique Local Addresses: fc00::..fdff::)
    if (seg[0] & 0xfe00) == 0xfc00 {
        return true;
    }

    // fe80::/10 (Link-Local)
    if (seg[0] & 0xffc0) == 0xfe80 {
        return true;
    }

    false
}

/// Periksa apakah suatu `IpAddr` (IPv4 maupun IPv6) dilarang oleh SSRF guard.
#[must_use]
pub const fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_ipv6(v6),
    }
}

/// Hasil validasi URL yang sudah melalui SSRF guard beserta IP hasil pin DNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedTarget {
    pub url: String,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub pinned_addrs: Vec<SocketAddr>,
    pub used_local_dev_bypass: bool,
    pub used_test_domain: bool,
}

impl ValidatedTarget {
    /// Bangun `laravel::http::client::Client` terhardening:
    /// - tanpa redirect (`Policy::none()`),
    /// - tanpa retry transport otomatis,
    /// - `connect_timeout` dan `timeout` wajib,
    /// - DNS pinning (`resolve_to_addrs`) ke IP yang telah lolos validasi.
    #[must_use]
    pub fn build_pinned_client(&self, policy: &SsrfPolicy) -> Client {
        let host = self.host.clone();
        let addrs = self.pinned_addrs.clone();
        let should_pin = !self.used_test_domain && !addrs.is_empty();

        let connect_secs =
            SignedDuration::try_from(policy.connect_timeout).unwrap_or(SignedDuration::from_secs(5));
        let request_secs = SignedDuration::try_from(policy.request_timeout)
            .unwrap_or(SignedDuration::from_secs(15));

        Client::new()
            .connect_timeout(connect_secs)
            .timeout(request_secs)
            .configure_transport(move |transport| {
                let transport = transport
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never());
                if should_pin {
                    transport.resolve_to_addrs(&host, &addrs)
                } else {
                    transport
                }
            })
    }
}

fn is_local_dev_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1")
}

fn is_test_domain(host: &str) -> bool {
    host == "test" || host.ends_with(".test")
}

/// Validasi URL keluar terhadap kebijakan SSRF dan lakukan resolusi DNS + pemblokiran IP internal.
pub async fn validate_outgoing_url(
    raw_url: &str,
    resolver: &dyn DnsResolver,
    policy: &SsrfPolicy,
) -> Result<ValidatedTarget, SsrfError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(SsrfError::InvalidUrl("URL kosong".to_owned()));
    }

    let parsed =
        reqwest::Url::parse(trimmed).map_err(|err| SsrfError::InvalidUrl(err.to_string()))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SsrfError::EmbeddedCredentials);
    }

    let raw_host = parsed.host_str().ok_or(SsrfError::MissingHost)?;
    let host = normalize_host(raw_host);
    if host.is_empty() {
        return Err(SsrfError::MissingHost);
    }

    let scheme = parsed.scheme().to_ascii_lowercase();
    let local_dev_allowed = policy.allow_local_dev && is_local_dev_host(&host);

    match scheme.as_str() {
        "https" => {}
        "http" if local_dev_allowed => {}
        other => return Err(SsrfError::DisallowedScheme(other.to_owned())),
    }

    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| SsrfError::InvalidUrl("port tidak valid".to_owned()))?;

    if policy.allow_test_domains && is_test_domain(&host) {
        return Ok(ValidatedTarget {
            url: parsed.to_string(),
            scheme,
            host,
            port,
            pinned_addrs: Vec::new(),
            used_local_dev_bypass: false,
            used_test_domain: true,
        });
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        let local_dev_loopback = local_dev_allowed && ip == IpAddr::V4(Ipv4Addr::LOCALHOST);
        if !local_dev_loopback && is_forbidden_ip(ip) {
            return Err(SsrfError::ForbiddenIpAddress);
        }
        return Ok(ValidatedTarget {
            url: parsed.to_string(),
            scheme,
            host,
            port,
            pinned_addrs: vec![SocketAddr::new(ip, port)],
            used_local_dev_bypass: local_dev_loopback,
            used_test_domain: false,
        });
    }

    let dns_timeout =
        SignedDuration::try_from(policy.dns_timeout).unwrap_or(SignedDuration::from_secs(5));
    let resolved = laravel::task::timeout(dns_timeout, resolver.resolve(&host, port))
        .await
        .map_err(|_| SsrfError::DnsResolutionFailed("waktu resolusi DNS habis".to_owned()))??;

    if resolved.is_empty() {
        return Err(SsrfError::EmptyDnsResult);
    }

    for addr in &resolved {
        let ip = addr.ip();
        let local_dev_loopback = local_dev_allowed && ip.is_loopback();
        if !local_dev_loopback && is_forbidden_ip(ip) {
            return Err(SsrfError::ForbiddenIpAddress);
        }
    }

    Ok(ValidatedTarget {
        url: parsed.to_string(),
        scheme,
        host,
        port,
        pinned_addrs: resolved,
        used_local_dev_bypass: local_dev_allowed,
        used_test_domain: false,
    })
}

/// Validasi URL dengan `SystemDnsResolver` bawaan.
pub async fn validate_outgoing_url_default(
    raw_url: &str,
    policy: &SsrfPolicy,
) -> Result<ValidatedTarget, SsrfError> {
    let resolver = SystemDnsResolver;
    validate_outgoing_url(raw_url, &resolver, policy).await
}
