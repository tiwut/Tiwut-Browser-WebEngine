use std::net::IpAddr;
use tiwut_net::cookies::CookieJar;
use tiwut_net::http::NetworkBroker;
use tiwut_net::policy::{check_ssrf_ip, is_blocked_tracker, CspPolicy, SecurityPolicy};
use tiwut_net::url::Url;

#[test]
fn url_parse_resolve_and_omnibox() {
    let base = Url::parse("https://Example.COM:443/docs/v1/intro.html?a=1#sec").unwrap();
    assert_eq!(base.host, "example.com");
    assert_eq!(base.port, None);
    assert_eq!(base.resolve("../img/logo.png").unwrap().to_string(), "https://example.com/docs/img/logo.png");
    assert_eq!(base.resolve("//cdn.test.org/a.css").unwrap().to_string(), "https://cdn.test.org/a.css");

    assert_eq!(
        Url::from_user_input("rust-lang.org", "https://duckduckgo.com/?q=%s"),
        "https://rust-lang.org"
    );
    assert_eq!(
        Url::from_user_input("localhost:8080", "https://duckduckgo.com/?q=%s"),
        "http://localhost:8080"
    );
    assert_eq!(
        Url::from_user_input("rust web engine", "https://duckduckgo.com/?q=%s"),
        "https://duckduckgo.com/?q=rust+web+engine"
    );
}

#[test]
fn security_ssrf_trackers_csp_and_cookies() {
    let pub_origin = Url::parse("https://evil.example").unwrap().origin();
    let local_ip: IpAddr = "127.0.0.1".parse().unwrap();
    let lan_ip: IpAddr = "192.168.1.10".parse().unwrap();
    let public_ip: IpAddr = "93.184.216.34".parse().unwrap();

    assert!(check_ssrf_ip(local_ip, Some(&pub_origin), false).is_err());
    assert!(check_ssrf_ip(lan_ip, Some(&pub_origin), false).is_err());
    assert!(check_ssrf_ip(public_ip, Some(&pub_origin), false).is_ok());
    assert!(check_ssrf_ip(local_ip, Some(&pub_origin), true).is_ok());

    assert!(is_blocked_tracker("www.google-analytics.com"));
    assert!(!is_blocked_tracker("example.com"));

    let csp = CspPolicy::parse("default-src 'self'; img-src https: data:");
    let img_https = Url::parse("https://cdn.other.org/pic.png").unwrap();
    let script_other = Url::parse("https://cdn.other.org/app.js").unwrap();
    assert!(csp.allows("img-src", &img_https, &pub_origin));
    assert!(!csp.allows("script-src", &script_other, &pub_origin));

    let mut jar = CookieJar::default();
    let tracker_url = Url::parse("https://tracker.other.com/pixel").unwrap();
    jar.store_from_header(&tracker_url, "news.example.com", "id=123", true);
    assert!(jar.header_for_url(&tracker_url, "news.example.com", true).is_none());

    let first_party = Url::parse("https://news.example.com/home").unwrap();
    jar.store_from_header(&first_party, "news.example.com", "sid=abc; Secure; HttpOnly", true);
    assert_eq!(
        jar.header_for_url(&first_party, "news.example.com", true).as_deref(),
        Some("sid=abc")
    );
}

#[test]
fn data_url_and_internal_pages() {
    let broker = NetworkBroker::default();
    let _ = SecurityPolicy::default();
    let res = broker
        .fetch("data:text/html;base64,PGgxPkhlbGxvPC9oMT4=", "GET", &[], &[], None, "", true)
        .unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(res.body, b"<h1>Hello</h1>");

    let nt = broker
        .fetch("tiwut://newtab", "GET", &[], &[], None, "", true)
        .unwrap();
    assert!(String::from_utf8_lossy(&nt.body).contains("Tiwut"));
}
