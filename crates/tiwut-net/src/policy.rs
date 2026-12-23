//! Network security broker: SSRF private-IP firewall, tracker blocking, CSP, and HTTPS-First.

use crate::url::{Origin, Url};
use std::net::IpAddr;

#[derive(Debug, Clone)]
pub struct SecurityPolicy {
    pub block_trackers: bool,
    pub block_third_party_cookies: bool,
    pub https_first: bool,
    pub enable_js: bool,
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            block_trackers: true,
            block_third_party_cookies: true,
            https_first: true,
            enable_js: true,
        }
    }
}

pub fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64) // CGNAT 100.64.0.0/10
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (v6.segments()[0] & 0xffc0) == 0xfe80 // Link-local fe80::/10
        }
    }
}

pub fn is_origin_local(origin: &Origin) -> bool {
    if origin.host == "localhost" || origin.host.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = origin.host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        return is_private_or_loopback_ip(ip);
    }
    false
}

/// Prevents SSRF / DNS-rebinding: public origins may not fetch private/loopback IPs.
pub fn check_ssrf_ip(
    target_ip: IpAddr,
    initiator_origin: Option<&Origin>,
    is_top_level_navigation: bool,
) -> Result<(), &'static str> {
    if is_top_level_navigation {
        return Ok(());
    }
    if !is_private_or_loopback_ip(target_ip) {
        return Ok(());
    }
    if let Some(orig) = initiator_origin {
        if orig.scheme == "tiwut" || is_origin_local(orig) {
            return Ok(());
        }
    }
    Err("Blocked private-network request from public origin (SSRF protection)")
}

const TRACKER_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "google-analytics.com",
    "googletagmanager.com",
    "googletagservices.com",
    "adservice.google.com",
    "connect.facebook.net",
    "pixel.facebook.com",
    "analytics.twitter.com",
    "ads-twitter.com",
    "bat.bing.com",
    "scorecardresearch.com",
    "quantserve.com",
    "outbrain.com",
    "taboola.com",
    "criteo.com",
    "hotjar.com",
    "mixpanel.com",
    "segment.io",
    "segment.com",
    "amplitude.com",
    "sentry.io",
    "nr-data.net",
    "newrelic.com",
    "clarity.ms",
    "chartbeat.com",
    "optimizely.com",
    "demdex.net",
    "omtrdc.net",
    "adnxs.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "casalemedia.com",
];

pub fn is_blocked_tracker(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    for dom in TRACKER_DOMAINS {
        if h == *dom || h.ends_with(&format!(".{dom}")) {
            return true;
        }
    }
    false
}

pub fn validate_request_url(
    url: &Url,
    initiator: Option<&Origin>,
    is_top_level: bool,
    policy: &SecurityPolicy,
) -> Result<(), &'static str> {
    match url.scheme.as_str() {
        "http" | "https" => {
            if policy.block_trackers && !is_top_level && is_blocked_tracker(&url.host) {
                return Err("Blocked tracking/analytics domain");
            }
            Ok(())
        }
        "data" => Ok(()),
        "tiwut" | "about" => {
            if is_top_level || initiator.is_some_and(|o| o.scheme == "tiwut") {
                Ok(())
            } else {
                Err("Blocked access to internal tiwut:// resource")
            }
        }
        _ => Err("Blocked unsupported or unsafe URL scheme"),
    }
}

#[derive(Debug, Clone, Default)]
pub struct CspPolicy {
    pub default_src: Option<Vec<String>>,
    pub script_src: Option<Vec<String>>,
    pub style_src: Option<Vec<String>>,
    pub img_src: Option<Vec<String>>,
    pub connect_src: Option<Vec<String>>,
}

impl CspPolicy {
    pub fn parse(header: &str) -> Self {
        let mut p = Self::default();
        for dir in header.split(';') {
            let mut parts = dir.split_whitespace();
            let Some(name) = parts.next() else { continue };
            let vals: Vec<String> = parts.map(|s| s.to_ascii_lowercase()).collect();
            match name.to_ascii_lowercase().as_str() {
                "default-src" => p.default_src = Some(vals),
                "script-src" => p.script_src = Some(vals),
                "style-src" => p.style_src = Some(vals),
                "img-src" => p.img_src = Some(vals),
                "connect-src" => p.connect_src = Some(vals),
                _ => {}
            }
        }
        p
    }

    pub fn allows(&self, directive: &str, target: &Url, doc_origin: &Origin) -> bool {
        let list = match directive {
            "script-src" => self.script_src.as_ref().or(self.default_src.as_ref()),
            "style-src" => self.style_src.as_ref().or(self.default_src.as_ref()),
            "img-src" => self.img_src.as_ref().or(self.default_src.as_ref()),
            "connect-src" => self.connect_src.as_ref().or(self.default_src.as_ref()),
            _ => self.default_src.as_ref(),
        };
        let Some(sources) = list else {
            return true;
        };
        for src in sources {
            match src.as_str() {
                "'none'" => return false,
                "*" => return true,
                "'self'" if target.origin() == *doc_origin => return true,
                "data:" if target.scheme == "data" => return true,
                "https:" if target.scheme == "https" => return true,
                other => {
                    let (req_scheme, host_pat) = if let Some((sch, rest)) = other.split_once("://") {
                        (Some(sch), rest.split('/').next().unwrap_or(rest))
                    } else {
                        (None, other.split('/').next().unwrap_or(other))
                    };
                    if let Some(sch) = req_scheme {
                        if !target.scheme.eq_ignore_ascii_case(sch) {
                            continue;
                        }
                    }
                    let host_only = host_pat.split(':').next().unwrap_or(host_pat);
                    if host_only.eq_ignore_ascii_case(&target.host)
                        || host_only
                            .strip_prefix("*.")
                            .is_some_and(|d| target.host.eq_ignore_ascii_case(d) || target.host.ends_with(&format!(".{d}")))
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}
