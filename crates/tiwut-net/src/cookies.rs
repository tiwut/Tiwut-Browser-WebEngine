//! Origin-aware Cookie Jar blocking third-party trackers by default.

use crate::url::Url;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site_lax: bool,
}

#[derive(Default)]
pub struct CookieJar {
    cookies: HashMap<String, Vec<Cookie>>,
}

impl CookieJar {
    pub fn store_from_header(
        &mut self,
        url: &Url,
        top_site_host: &str,
        set_cookie: &str,
        block_third_party: bool,
    ) {
        if block_third_party && !same_site(&url.host, top_site_host) {
            return;
        }
        let mut parts = set_cookie.split(';');
        let Some(nv) = parts.next() else { return };
        let Some((name, val)) = nv.split_once('=') else { return };
        let name = name.trim().to_string();
        let value = val.trim().to_string();
        if name.is_empty() {
            return;
        }

        let mut domain = url.host.clone();
        let mut path = "/".to_string();
        let mut secure = false;
        let mut http_only = false;
        let mut same_site_lax = true;
        let mut delete = false;

        for attr in parts {
            let attr = attr.trim();
            let (k, v) = attr.split_once('=').unwrap_or((attr, ""));
            match k.trim().to_ascii_lowercase().as_str() {
                "domain" => {
                    let d = v.trim().trim_start_matches('.').to_ascii_lowercase();
                    if !d.is_empty() && (url.host == d || url.host.ends_with(&format!(".{d}"))) {
                        domain = d;
                    }
                }
                "path" => {
                    let p = v.trim();
                    if p.starts_with('/') {
                        path = p.to_string();
                    }
                }
                "secure" => secure = true,
                "httponly" => http_only = true,
                "samesite" => {
                    same_site_lax = !v.trim().eq_ignore_ascii_case("none");
                }
                "max-age" => {
                    if v.trim().parse::<i64>().is_ok_and(|n| n <= 0) {
                        delete = true;
                    }
                }
                _ => {}
            }
        }

        let list = self.cookies.entry(domain.clone()).or_default();
        list.retain(|c| !(c.name == name && c.path == path));
        if !delete {
            list.push(Cookie {
                name,
                value,
                domain,
                path,
                secure,
                http_only,
                same_site_lax,
            });
        }
    }

    pub fn header_for_url(&self, url: &Url, top_site_host: &str, block_third_party: bool) -> Option<String> {
        if block_third_party && !same_site(&url.host, top_site_host) {
            return None;
        }
        let mut pairs = Vec::new();
        for (dom, list) in &self.cookies {
            if url.host == *dom || url.host.ends_with(&format!(".{dom}")) {
                for c in list {
                    if c.secure && url.scheme != "https" {
                        continue;
                    }
                    if !url.path.starts_with(&c.path) {
                        continue;
                    }
                    if c.same_site_lax && !same_site(&url.host, top_site_host) {
                        continue;
                    }
                    pairs.push(format!("{}={}", c.name, c.value));
                }
            }
        }
        if pairs.is_empty() {
            None
        } else {
            Some(pairs.join("; "))
        }
    }
}

fn same_site(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ra = registrable_suffix(a);
    let rb = registrable_suffix(b);
    !ra.is_empty() && ra == rb
}

fn registrable_suffix(host: &str) -> &str {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() <= 2 {
        host
    } else {
        let idx = host.len() - parts[parts.len() - 1].len() - parts[parts.len() - 2].len() - 1;
        &host[idx..]
    }
}
