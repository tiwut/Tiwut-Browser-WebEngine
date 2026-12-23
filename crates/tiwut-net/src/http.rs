//! From-scratch HTTP/1.1 + rustls TLS 1.2/1.3 client, Base64, Data URLs, and internal pages.

use crate::cookies::CookieJar;
use crate::policy::{check_ssrf_ip, validate_request_url, SecurityPolicy};
use crate::url::{percent_decode, Origin, Url};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tiwut_gfx::deflate::{inflate_gzip, inflate_raw, inflate_zlib};

const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_REDIRECTS: usize = 8;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub final_url: String,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub is_tls: bool,
    pub tls_verified: bool,
}

#[allow(deprecated)]
fn tls_config() -> Arc<ClientConfig> {
    static CFG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

pub struct NetworkBroker {
    pub policy: Mutex<SecurityPolicy>,
    pub cookies: Mutex<CookieJar>,
}

impl Default for NetworkBroker {
    fn default() -> Self {
        Self {
            policy: Mutex::new(SecurityPolicy::default()),
            cookies: Mutex::new(CookieJar::default()),
        }
    }
}

impl NetworkBroker {
    pub fn fetch(
        &self,
        raw_url: &str,
        method: &str,
        extra_headers: &[(String, String)],
        req_body: &[u8],
        initiator: Option<&Origin>,
        top_site_host: &str,
        is_top_level: bool,
    ) -> Result<HttpResponse, String> {
        let policy = self.policy.lock().unwrap().clone();
        let current = Url::parse(raw_url).map_err(|e| format!("Invalid URL: {e}"))?;

        if current.scheme == "tiwut" || current.scheme == "about" {
            return Ok(render_internal_page(&current));
        }
        if current.scheme == "data" {
            return decode_data_url(&current);
        }
        if is_top_level && policy.https_first && current.scheme == "http" && !is_local_host(&current.host) {
            let mut upgraded = current.clone();
            upgraded.scheme = "https".to_string();
            if let Ok(resp) = self.fetch_http_loop(
                upgraded,
                method,
                extra_headers,
                req_body,
                initiator,
                top_site_host,
                is_top_level,
                &policy,
            ) {
                return Ok(resp);
            }
        }

        self.fetch_http_loop(
            current,
            method,
            extra_headers,
            req_body,
            initiator,
            top_site_host,
            is_top_level,
            &policy,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_http_loop(
        &self,
        mut url: Url,
        method: &str,
        extra_headers: &[(String, String)],
        req_body: &[u8],
        initiator: Option<&Origin>,
        top_site_host: &str,
        is_top_level: bool,
        policy: &SecurityPolicy,
    ) -> Result<HttpResponse, String> {
        let mut cur_method = method.to_string();
        let mut cur_body = req_body.to_vec();

        for _hop in 0..=MAX_REDIRECTS {
            validate_request_url(&url, initiator, is_top_level, policy)
                .map_err(|e| e.to_string())?;
            if url.scheme == "data" {
                return decode_data_url(&url);
            }
            if url.scheme == "tiwut" || url.scheme == "about" {
                return Ok(render_internal_page(&url));
            }

            let effective_top = if is_top_level || top_site_host.is_empty() {
                url.host.as_str()
            } else {
                top_site_host
            };
            let resp = self.fetch_single(
                &url,
                &cur_method,
                extra_headers,
                &cur_body,
                initiator,
                effective_top,
                is_top_level,
                policy,
            )?;

            if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                if let Some((_, loc)) = resp
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                {
                    if let Ok(next) = url.resolve(loc) {
                        if resp.status == 303 || ((resp.status == 301 || resp.status == 302) && cur_method == "POST") {
                            cur_method = "GET".to_string();
                            cur_body.clear();
                        }
                        url = next;
                        continue;
                    }
                }
            }
            return Ok(resp);
        }
        Err("Too many redirects".to_string())
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_single(
        &self,
        url: &Url,
        method: &str,
        extra_headers: &[(String, String)],
        req_body: &[u8],
        initiator: Option<&Origin>,
        top_site_host: &str,
        is_top_level: bool,
        policy: &SecurityPolicy,
    ) -> Result<HttpResponse, String> {
        let port = url.effective_port();
        let host_clean = url.host_no_brackets();
        let mut addrs: Vec<SocketAddr> = (host_clean, port)
            .to_socket_addrs()
            .map_err(|e| format!("DNS resolution failed for {host_clean}: {e}"))?
            .collect();
        // Prefer IPv4 first so networks without working IPv6 do not stall on connect timeouts.
        addrs.sort_by_key(|a| if a.is_ipv4() { 0u8 } else { 1u8 });

        let mut connected: Option<TcpStream> = None;
        let mut last_err = String::from("No reachable addresses");
        for addr in addrs {
            if let Err(e) = check_ssrf_ip(addr.ip(), initiator, is_top_level) {
                return Err(e.to_string());
            }
            match TcpStream::connect_timeout(&addr, Duration::from_secs(4)) {
                Ok(s) => {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
                    connected = Some(s);
                    break;
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        let tcp = connected.ok_or_else(|| format!("Connection failed: {last_err}"))?;

        let mut req_buf = String::with_capacity(512);
        req_buf.push_str(&format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Tiwut/0.1 (Unix; TiwutEngine)\r\nAccept: text/html,application/xhtml+xml,application/xml;q=0.9,image/png,image/jpeg,image/gif,image/svg+xml,*/*;q=0.8\r\nAccept-Encoding: gzip, deflate\r\nConnection: close\r\n",
            method,
            url.request_target(),
            url.host_header()
        ));

        {
            let jar = self.cookies.lock().unwrap();
            let site_host = if top_site_host.is_empty() {
                &url.host
            } else {
                top_site_host
            };
            if let Some(cookie_hdr) = jar.header_for_url(url, site_host, policy.block_third_party_cookies) {
                req_buf.push_str(&format!("Cookie: {cookie_hdr}\r\n"));
            }
        }

        for (k, v) in extra_headers {
            if !k.eq_ignore_ascii_case("host")
                && !k.eq_ignore_ascii_case("connection")
                && !k.eq_ignore_ascii_case("accept-encoding")
            {
                req_buf.push_str(&format!("{k}: {v}\r\n"));
            }
        }
        if !req_body.is_empty() || method.eq_ignore_ascii_case("POST") {
            req_buf.push_str(&format!("Content-Length: {}\r\n", req_body.len()));
        }
        req_buf.push_str("\r\n");

        let is_tls = url.scheme == "https";
        let (status, headers, raw_body) = if is_tls {
            let sni: ServerName<'static> = ServerName::try_from(host_clean.to_string())
                .map_err(|_| format!("Invalid TLS SNI hostname: {host_clean}"))?;
            let conn = ClientConnection::new(tls_config(), sni)
                .map_err(|e| format!("TLS setup failed: {e}"))?;
            let mut stream = StreamOwned::new(conn, tcp);
            stream
                .write_all(req_buf.as_bytes())
                .and_then(|_| stream.write_all(req_body))
                .and_then(|_| stream.flush())
                .map_err(|e| format!("TLS write failed: {e}"))?;
            read_http_response(&mut stream)?
        } else {
            let mut stream = tcp;
            stream
                .write_all(req_buf.as_bytes())
                .and_then(|_| stream.write_all(req_body))
                .and_then(|_| stream.flush())
                .map_err(|e| format!("HTTP write failed: {e}"))?;
            read_http_response(&mut stream)?
        };

        // Store Set-Cookie headers in origin-isolated cookie jar.
        {
            let mut jar = self.cookies.lock().unwrap();
            let site_host = if top_site_host.is_empty() {
                &url.host
            } else {
                top_site_host
            };
            for (k, v) in &headers {
                if k.eq_ignore_ascii_case("set-cookie") {
                    jar.store_from_header(url, site_host, v, policy.block_third_party_cookies);
                }
            }
        }

        let content_encoding = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-encoding"))
            .map(|(_, v)| v.to_ascii_lowercase())
            .unwrap_or_default();

        let body = match content_encoding.trim() {
            "gzip" | "x-gzip" => inflate_gzip(&raw_body).unwrap_or(raw_body),
            "deflate" => inflate_zlib(&raw_body)
                .or_else(|_| inflate_raw(&raw_body))
                .unwrap_or(raw_body),
            _ => raw_body,
        };

        let content_type = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "application/octet-stream".to_string());

        Ok(HttpResponse {
            status,
            final_url: url.to_string(),
            content_type,
            headers,
            body,
            is_tls,
            tls_verified: is_tls,
        })
    }
}

fn read_http_response<R: Read>(reader: &mut R) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
    let mut br = BufReader::with_capacity(16384, reader);
    let mut status;
    let mut headers = Vec::new();
    loop {
        let mut status_line = String::new();
        br.read_line(&mut status_line)
            .map_err(|e| format!("Failed reading HTTP status: {e}"))?;
        status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| format!("Malformed HTTP status line: {}", status_line.trim()))?;

        headers.clear();
        loop {
            let mut line = String::new();
            let n = br
                .read_line(&mut line)
                .map_err(|e| format!("Failed reading headers: {e}"))?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        if !(100..200).contains(&status) {
            break;
        }
    }

    let is_chunked = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
    let content_len = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok());

    let mut body = Vec::new();
    if is_chunked {
        loop {
            let mut size_line = String::new();
            match br.read_line(&mut size_line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && !body.is_empty() => break,
                Err(e) => return Err(e.to_string()),
            }
            let hex_part = size_line.split(';').next().unwrap_or("").trim();
            if hex_part.is_empty() {
                continue;
            }
            let chunk_sz = usize::from_str_radix(hex_part, 16)
                .map_err(|_| format!("Invalid chunk size: {hex_part}"))?;
            if chunk_sz == 0 {
                break;
            }
            if body.len() + chunk_sz > MAX_BODY_BYTES {
                return Err("HTTP response exceeded maximum size".to_string());
            }
            let mut chunk = vec![0u8; chunk_sz];
            match br.read_exact(&mut chunk) {
                Ok(()) => body.extend_from_slice(&chunk),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && !body.is_empty() => break,
                Err(e) => return Err(e.to_string()),
            }
            let mut trail = String::new();
            let _ = br.read_line(&mut trail);
        }
    } else if let Some(len) = content_len {
        let take = len.min(MAX_BODY_BYTES);
        body.resize(take, 0);
        if let Err(e) = br.read_exact(&mut body) {
            if e.kind() != std::io::ErrorKind::UnexpectedEof {
                return Err(e.to_string());
            }
        }
    } else {
        let mut buf = [0u8; 16384];
        loop {
            match br.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if body.len() + n > MAX_BODY_BYTES {
                        break;
                    }
                    body.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => {
                    if !body.is_empty() {
                        break;
                    }
                    return Err(e.to_string());
                }
            }
        }
    }

    Ok((status, headers, body))
}

fn is_local_host(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "127.0.0.1"
        || host == "[::1]"
        || host.starts_with("192.168.")
        || host.starts_with("10.")
}

pub fn decode_data_url(url: &Url) -> Result<HttpResponse, String> {
    let raw = url.raw_opaque.as_deref().unwrap_or("");
    let (meta, data_part) = raw.split_once(',').ok_or("Invalid data URL")?;
    let is_base64 = meta.ends_with(";base64");
    let media = meta
        .strip_suffix(";base64")
        .unwrap_or(meta);
    let content_type = if media.is_empty() {
        "text/plain;charset=US-ASCII".to_string()
    } else {
        media.to_string()
    };
    let body = if is_base64 {
        decode_base64(data_part)?
    } else {
        percent_decode(data_part)
    };
    Ok(HttpResponse {
        status: 200,
        final_url: url.to_string(),
        content_type,
        headers: Vec::new(),
        body,
        is_tls: true,
        tls_verified: true,
    })
}

pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut vals = [0u8; 4];
    let mut count = 0usize;
    for &b in input.as_bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            vals[count] = 64;
            count += 1;
        } else {
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return Err("Invalid base64 character".to_string()),
            };
            vals[count] = v;
            count += 1;
        }
        if count == 4 {
            out.push((vals[0] << 2) | (vals[1] >> 4));
            if vals[2] != 64 {
                out.push((vals[1] << 4) | (vals[2] >> 2));
            }
            if vals[3] != 64 {
                out.push((vals[2] << 6) | vals[3]);
            }
            count = 0;
        }
    }
    Ok(out)
}

fn render_internal_page(url: &Url) -> HttpResponse {
    let page = match url.host.as_str() {
        "about" | "engine" => r#"<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>About Tiwut</title>
<style>
  body { font-family: system-ui, sans-serif; max-width: 680px; margin: 56px auto; padding: 0 24px; line-height: 1.6; }
  @media (prefers-color-scheme: dark) { html, body { background: #1e1e1e; color: #f2f2f2; } }
  .card { border-radius: 14px; padding: 22px 24px; margin-top: 18px; background: rgba(128,128,128,0.08); border: 1px solid rgba(128,128,128,0.18); }
  h1 { font-size: 26px; margin: 0 0 6px 0; }
  .pill { display: inline-block; padding: 3px 10px; border-radius: 999px; font-size: 12px; background: #3584e4; color: #fff; margin-right: 6px; }
  code { font-family: monospace; font-size: 13px; }
</style></head>
<body>
  <h1>Tiwut WebEngine</h1>
  <p><span class="pill">From Scratch</span><span class="pill">Unix Multi-Process</span><span class="pill">Sandboxed</span></p>
  <div class="card">
    <strong>Architecture</strong>
    <p>Custom Rust engine: HTML5 parser, Arena DOM, CSS3 cascade (Flex &amp; Grid), sandboxed JS bytecode VM, pure-Rust PNG/JPEG/GIF/SVG decoders, and 2D SDF rasterizer.</p>
    <p>Each tab executes in an isolated OS worker process with Seatbelt / seccomp restrictions and zero direct network or filesystem write access.</p>
  </div>
</body>
</html>"#,
        _ => r##"<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><title>New Tab</title>
<style>
  html, body { height: 100%; margin: 0; font-family: system-ui, sans-serif; }
  @media (prefers-color-scheme: dark) { html, body { background: #1e1e1e; color: #f2f2f2; } }
  body { display: flex; flex-direction: column; align-items: center; justify-content: center; }
  .wrap { text-align: center; max-width: 460px; padding: 24px; }
  .mark { width: 64px; height: 64px; margin: 0 auto 18px auto; }
  h1 { font-size: 24px; font-weight: 600; margin: 0 0 8px 0; letter-spacing: -0.02em; }
  p { font-size: 14px; opacity: 0.65; margin: 0 0 22px 0; }
  .links { display: flex; gap: 10px; justify-content: center; flex-wrap: wrap; }
  a { text-decoration: none; font-size: 13px; padding: 8px 14px; border-radius: 999px; background: rgba(128,128,128,0.12); color: inherit; border: 1px solid rgba(128,128,128,0.2); }
</style></head>
<body>
  <div class="wrap">
    <svg class="mark" viewBox="0 0 24 24">
      <circle cx="12" cy="12" r="8.5" fill="none" stroke="#3584e4" stroke-width="2"/>
      <path d="M 5.2 13.8 C 8.2 9.5 15.8 9.5 18.8 13.8" fill="none" stroke="#3584e4" stroke-width="2"/>
      <path d="M 12 6.6 L 14.1 11.8 L 12 10.6 L 9.9 11.8 Z" fill="#3584e4"/>
    </svg>
    <h1>Tiwut</h1>
    <p>Type a URL or search query above</p>
    <div class="links">
      <a href="https://example.com">Example</a>
      <a href="https://www.bing.com">Bing</a>
      <a href="https://www.google.com">Google</a>
      <a href="https://en.wikipedia.org">Wikipedia</a>
      <a href="tiwut://about">About Engine</a>
    </div>
  </div>
</body>
</html>"##,
    };

    HttpResponse {
        status: 200,
        final_url: url.to_string(),
        content_type: "text/html; charset=utf-8".to_string(),
        headers: Vec::new(),
        body: page.as_bytes().to_vec(),
        is_tls: true,
        tls_verified: true,
    }
}
