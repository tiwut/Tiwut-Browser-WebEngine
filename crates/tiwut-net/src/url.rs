//! From-scratch URL parser, origin calculator, relative resolver, and omnibox normalizer.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl Origin {
    pub fn is_opaque(&self) -> bool {
        self.scheme.is_empty() || (self.scheme != "http" && self.scheme != "https")
    }

    pub fn serialize(&self) -> String {
        let def = default_port(&self.scheme);
        if self.port == 0 || Some(self.port) == def {
            format!("{}://{}", self.scheme, self.host)
        } else {
            format!("{}://{}:{}", self.scheme, self.host, self.port)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
    pub raw_opaque: Option<String>,
}

pub fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

impl Url {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        let s = input.trim();
        if s.is_empty() {
            return Err("empty url");
        }
        let colon = s.find(':').ok_or("missing scheme")?;
        let scheme = s[..colon].to_ascii_lowercase();
        if !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        {
            return Err("invalid scheme");
        }
        let after_scheme = &s[colon + 1..];

        if !after_scheme.starts_with("//") {
            return Ok(Self {
                scheme,
                host: String::new(),
                port: None,
                path: after_scheme.to_string(),
                query: None,
                fragment: None,
                raw_opaque: Some(after_scheme.to_string()),
            });
        }

        let rest = &after_scheme[2..];
        let (before_frag, fragment) = match rest.find('#') {
            Some(i) => (&rest[..i], Some(rest[i + 1..].to_string())),
            None => (rest, None),
        };
        let (before_query, query) = match before_frag.find('?') {
            Some(i) => (&before_frag[..i], Some(before_frag[i + 1..].to_string())),
            None => (before_frag, None),
        };
        let (authority, raw_path) = match before_query.find('/') {
            Some(i) => (&before_query[..i], &before_query[i..]),
            None => (before_query, "/"),
        };

        let host_port = match authority.rfind('@') {
            Some(i) => &authority[i + 1..],
            None => authority,
        };

        let (host, port) = if host_port.starts_with('[') {
            let close = host_port.find(']').ok_or("unclosed ipv6 host")?;
            let h = host_port[..=close].to_ascii_lowercase();
            let tail = &host_port[close + 1..];
            let p = if let Some(ps) = tail.strip_prefix(':') {
                if ps.is_empty() { None } else { Some(ps.parse::<u16>().map_err(|_| "bad port")?) }
            } else {
                None
            };
            (h, p)
        } else if let Some(c) = host_port.rfind(':') {
            let h = host_port[..c].to_ascii_lowercase();
            let ps = &host_port[c + 1..];
            let p = if ps.is_empty() {
                None
            } else {
                Some(ps.parse::<u16>().map_err(|_| "bad port")?)
            };
            (h, p)
        } else {
            (host_port.to_ascii_lowercase(), None)
        };

        let port = match (port, default_port(&scheme)) {
            (Some(p), Some(dp)) if p == dp => None,
            (p, _) => p,
        };

        let path = normalize_path(raw_path);
        Ok(Self {
            scheme,
            host,
            port,
            path,
            query,
            fragment,
            raw_opaque: None,
        })
    }

    pub fn effective_port(&self) -> u16 {
        self.port.or_else(|| default_port(&self.scheme)).unwrap_or(0)
    }

    pub fn host_no_brackets(&self) -> &str {
        self.host.trim_start_matches('[').trim_end_matches(']')
    }

    pub fn origin(&self) -> Origin {
        Origin {
            scheme: self.scheme.clone(),
            host: self.host.clone(),
            port: self.effective_port(),
        }
    }

    pub fn request_target(&self) -> String {
        let mut t = if self.path.is_empty() {
            "/".to_string()
        } else {
            self.path.clone()
        };
        if let Some(q) = &self.query {
            t.push('?');
            t.push_str(q);
        }
        t
    }

    pub fn host_header(&self) -> String {
        match self.port {
            Some(p) => format!("{}:{}", self.host, p),
            None => self.host.clone(),
        }
    }

    pub fn resolve(&self, reference: &str) -> Result<Self, &'static str> {
        let r = reference.trim();
        if r.is_empty() {
            return Ok(self.clone());
        }
        if r.starts_with('#') {
            let mut u = self.clone();
            u.fragment = Some(r[1..].to_string());
            return Ok(u);
        }
        if r.starts_with("//") {
            return Self::parse(&format!("{}:{}", self.scheme, r));
        }
        if let Some(colon) = r.find(':') {
            let prefix = &r[..colon];
            if !prefix.is_empty()
                && prefix
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
            {
                return Self::parse(r);
            }
        }
        let (r_path_q, frag) = match r.find('#') {
            Some(i) => (&r[..i], Some(r[i + 1..].to_string())),
            None => (r, None),
        };
        let (r_path, query) = match r_path_q.find('?') {
            Some(i) => (&r_path_q[..i], Some(r_path_q[i + 1..].to_string())),
            None => (r_path_q, None),
        };

        let mut out = self.clone();
        out.fragment = frag;
        if r_path.is_empty() {
            if query.is_some() {
                out.query = query;
            }
            return Ok(out);
        }
        out.query = query;
        if r_path.starts_with('/') {
            out.path = normalize_path(r_path);
        } else {
            let base_dir = match self.path.rfind('/') {
                Some(i) => &self.path[..=i],
                None => "/",
            };
            out.path = normalize_path(&format!("{base_dir}{r_path}"));
        }
        Ok(out)
    }

    pub fn from_user_input(input: &str, search_template: &str) -> String {
        let s = input.trim();
        if s.is_empty() {
            return "tiwut://newtab".to_string();
        }
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("tiwut://")
            || lower.starts_with("about:")
            || lower.starts_with("data:")
        {
            return s.to_string();
        }
        if !s.contains(char::is_whitespace) {
            let host_part = s.split('/').next().unwrap_or(s);
            let is_local = host_part == "localhost"
                || host_part.starts_with("localhost:")
                || host_part.starts_with("127.0.0.1")
                || host_part.starts_with("[::1]");
            if is_local {
                return format!("http://{s}");
            }
            if host_part.contains('.') && !host_part.starts_with('.') && !host_part.ends_with('.') {
                return format!("https://{s}");
            }
        }
        let encoded = percent_encode_query(s);
        if search_template.contains("%s") {
            search_template.replace("%s", &encoded)
        } else {
            format!("{search_template}{encoded}")
        }
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(op) = &self.raw_opaque {
            return write!(f, "{}:{}", self.scheme, op);
        }
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        write!(f, "{}", self.path)?;
        if let Some(q) = &self.query {
            write!(f, "?{q}")?;
        }
        if let Some(fr) = &self.fragment {
            write!(f, "#{fr}")?;
        }
        Ok(())
    }
}

fn normalize_path(raw: &str) -> String {
    let mut segs: Vec<&str> = Vec::new();
    let trailing_slash = raw.ends_with('/') && raw.len() > 1;
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            other => segs.push(other),
        }
    }
    if segs.is_empty() {
        "/".to_string()
    } else {
        let mut s = format!("/{}", segs.join("/"));
        if trailing_slash {
            s.push('/');
        }
        s
    }
}

pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                out.push(HEX[(other >> 4) as usize] as char);
                out.push(HEX[(other & 0x0f) as usize] as char);
            }
        }
    }
    out
}

pub fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
