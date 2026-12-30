use std::io::Read as _;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Utc};
use lokalbot_core::calendar::{CalendarEvent, provider};

use super::ics::{self, ParseOptions};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkRefused {
    #[error("calendar links start with https:// or webcal://")]
    NotACalendarLink,
    #[error(
        "this link is not encrypted (http://), so it is not opened; use its https:// or webcal:// address"
    )]
    NotEncrypted,
}

pub fn redacted(link: &str) -> String {
    let normalized = match normalize(link) {
        Ok(normalized) => normalized,
        Err(LinkRefused::NotEncrypted) => link.trim().to_string(),
        Err(LinkRefused::NotACalendarLink) => return "a calendar link".to_string(),
    };
    let scheme = normalized
        .split_once("://")
        .map_or("https", |(scheme, _)| scheme);
    match lokalbot_core::calendar::url_host(&normalized) {
        Some(host) => format!("{scheme}://{host}/…"),
        None => "a calendar link".to_string(),
    }
}

pub fn normalize(link: &str) -> Result<String, LinkRefused> {
    let trimmed = link.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["webcals://", "webcal://"] {
        if lower.starts_with(prefix) {
            return Ok(format!("https://{}", &trimmed[prefix.len()..]));
        }
    }
    if lower.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    if lower.starts_with("http://") {
        let (address, _) = split_credentials(trimmed);
        return if lokalbot_core::access::is_loopback_url(&address) {
            Ok(trimmed.to_string())
        } else {
            Err(LinkRefused::NotEncrypted)
        };
    }
    Err(LinkRefused::NotACalendarLink)
}

pub fn fetch(link: &str, options: &ParseOptions) -> Result<Vec<CalendarEvent>> {
    let url = normalize(link)?;
    let (url, authorization) = split_credentials(&url);
    let initial_is_https = !url.to_ascii_lowercase().starts_with("http://");
    let agent = agent(initial_is_https);
    let response = send_with_safe_redirects(&url, initial_is_https, |target, keep_auth| {
        let mut request = agent
            .get(target)
            .header("Accept", "text/calendar, */*;q=0.5");
        if keep_auth && let Some(authorization) = &authorization {
            request = request.header("Authorization", authorization);
        }
        request.call()
    })?;
    let status = response.status().as_u16();
    if status == 401 || status == 403 {
        bail!("{} refused the link (HTTP {status})", redacted(&url));
    }
    let body = if (200..300).contains(&status) {
        read_body(response)?
    } else {
        String::new()
    };
    if looks_like_icalendar(&body) {
        return ics::parse_events(
            &body,
            &ParseOptions {
                provider: provider::ICS.into(),
                ..options.clone()
            },
        );
    }
    caldav_query(&agent, &url, authorization.as_deref(), options)
        .with_context(|| format!("{} is not a calendar feed", redacted(&url)))
}

fn caldav_query(
    agent: &ureq::Agent,
    url: &str,
    authorization: Option<&str>,
    options: &ParseOptions,
) -> Result<Vec<CalendarEvent>> {
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop><c:calendar-data/></d:prop>
  <c:filter>
    <c:comp-filter name="VCALENDAR">
      <c:comp-filter name="VEVENT">
        <c:time-range start="{}" end="{}"/>
      </c:comp-filter>
    </c:comp-filter>
  </c:filter>
</c:calendar-query>"#,
        caldav_time(options.from),
        caldav_time(options.to)
    );
    let initial_is_https = !url.to_ascii_lowercase().starts_with("http://");
    let response = send_with_safe_redirects(url, initial_is_https, |target, keep_auth| {
        let mut request = ureq::http::Request::builder()
            .method("REPORT")
            .uri(target)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8");
        if keep_auth && let Some(authorization) = authorization {
            request = request.header("Authorization", authorization);
        }
        let request = request
            .body(body.clone())
            .map_err(|err| ureq::Error::BadUri(err.to_string()))?;
        agent.run(request)
    })
    .map_err(|err| anyhow::anyhow!("the CalDAV request failed ({err})"))?;
    let status = response.status().as_u16();
    if status != 207 {
        bail!("the server answered HTTP {status}");
    }
    let xml = read_body(response)?;
    let documents = calendar_data(&xml)?;
    let caldav = ParseOptions {
        provider: provider::CALDAV.into(),
        ..options.clone()
    };
    let mut events = Vec::new();
    for document in documents {
        match ics::parse_events(&document, &caldav) {
            Ok(found) => events.extend(found),
            Err(err) => log::debug!("skipping an unreadable CalDAV object: {err:#}"),
        }
    }
    events.sort_by_key(|a| a.start);
    events.dedup_by(|a, b| a.external_id == b.external_id);
    Ok(events)
}

pub(crate) fn calendar_data(xml: &str) -> Result<Vec<String>> {
    let document = roxmltree::Document::parse(xml).context("the CalDAV reply is not XML")?;
    Ok(document
        .descendants()
        .filter(|node| {
            node.is_element()
                && node.tag_name().name() == "calendar-data"
                && node.tag_name().namespace() == Some("urn:ietf:params:xml:ns:caldav")
        })
        .filter_map(|node| node.text().map(str::to_string))
        .filter(|text| !text.trim().is_empty())
        .collect())
}

fn describe(err: &ureq::Error) -> String {
    match err {
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::HostNotFound => "host not found".into(),
        ureq::Error::ConnectionFailed => "connection failed".into(),
        ureq::Error::TooManyRedirects | ureq::Error::RedirectFailed => "redirect failed".into(),
        ureq::Error::BadUri(_) => "the link is not a valid address".into(),
        ureq::Error::Io(io) => format!("network error: {:?}", io.kind()),
        ureq::Error::Tls(_) => "secure connection failed".into(),
        ureq::Error::RequireHttpsOnly(_) => {
            "it redirects to an address that is not encrypted".into()
        }
        _ => "the request failed".into(),
    }
}

fn caldav_time(value: DateTime<Utc>) -> String {
    value.format("%Y%m%dT%H%M%SZ").to_string()
}

fn looks_like_icalendar(body: &str) -> bool {
    body.trim_start_matches('\u{feff}')
        .trim_start()
        .get(..15)
        .is_some_and(|start| start.eq_ignore_ascii_case("BEGIN:VCALENDAR"))
}

fn agent(initial_is_https: bool) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .https_only(initial_is_https)
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        .max_redirects(0)
        .user_agent(concat!("LokalBot/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(TIMEOUT))
        .build();
    ureq::Agent::new_with_config(config)
}

fn is_disallowed_ipv4(v4: std::net::Ipv4Addr) -> bool {
    let [a, ..] = v4.octets();
    v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || a == 0
        || a >= 224
}

fn is_disallowed_ipv6(v6: std::net::Ipv6Addr) -> bool {
    let segments = v6.segments();
    let compat_v4 =
        (segments[..6] == [0; 6] && !v6.is_loopback() && !v6.is_unspecified()).then(|| {
            std::net::Ipv4Addr::new(
                (segments[6] >> 8) as u8,
                segments[6] as u8,
                (segments[7] >> 8) as u8,
                segments[7] as u8,
            )
        });
    let nat64_v4 = (segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0]).then(|| {
        std::net::Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            segments[6] as u8,
            (segments[7] >> 8) as u8,
            segments[7] as u8,
        )
    });
    let mapped_v4 = v6.to_ipv4_mapped().or(compat_v4).or(nat64_v4);
    v6.is_unspecified()
        || v6.is_multicast()
        || (segments[0] & 0xffc0) == 0xfe80
        || (segments[0] & 0xffc0) == 0xfec0
        || mapped_v4.is_some_and(is_disallowed_ipv4)
}

fn is_strict_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(v4)) => v4.is_loopback(),
        Some(url::Host::Ipv6(v6)) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(url::Host::Domain(domain)) => {
            let name = domain.strip_suffix('.').unwrap_or(domain);
            name.eq_ignore_ascii_case("localhost")
        }
        None => false,
    }
}

fn is_disallowed_host(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(v4)) => is_disallowed_ipv4(v4),
        Some(url::Host::Ipv6(v6)) => is_disallowed_ipv6(v6),
        Some(url::Host::Domain(domain)) => {
            let name = domain.strip_suffix('.').unwrap_or(domain);
            name.is_empty()
                || name.eq_ignore_ascii_case("metadata.google.internal")
                || name.eq_ignore_ascii_case("metadata.goog")
        }
        None => true,
    }
}

fn validate_redirect(current: &str, location: &str, initial_is_https: bool) -> Result<String> {
    let location = location.trim();
    if location.is_empty() {
        bail!("redirect failed");
    }
    let base = url::Url::parse(current).map_err(|_| anyhow::anyhow!("redirect failed"))?;
    let next = base
        .join(location)
        .map_err(|_| anyhow::anyhow!("redirect failed"))?;
    if !next.username().is_empty() || next.password().is_some() {
        bail!("redirect failed");
    }
    match next.scheme() {
        "https" => {
            if is_disallowed_host(&next) {
                bail!("redirect refused");
            }
        }
        "http" => {
            if initial_is_https || !is_strict_loopback(&next) || is_disallowed_host(&next) {
                bail!("it redirects to an address that is not encrypted");
            }
        }
        _ => bail!("redirect failed"),
    }
    Ok(next.into())
}

fn same_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

fn send_with_safe_redirects<F>(
    initial_url: &str,
    initial_is_https: bool,
    mut send: F,
) -> Result<ureq::http::Response<ureq::Body>>
where
    F: FnMut(&str, bool) -> std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
{
    let mut current = initial_url.to_string();
    for hop in 0..=MAX_REDIRECTS {
        let keep_auth = same_origin(initial_url, &current);
        let response = send(&current, keep_auth).map_err(|err| {
            anyhow::anyhow!(
                "{} did not answer ({})",
                redacted(initial_url),
                describe(&err)
            )
        })?;
        let status = response.status().as_u16();
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        let Some(location) = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
        else {
            return Ok(response);
        };
        if hop == MAX_REDIRECTS {
            bail!("{} did not answer (redirect failed)", redacted(initial_url));
        }
        current = validate_redirect(&current, location, initial_is_https)
            .map_err(|err| anyhow::anyhow!("{} did not answer ({err})", redacted(initial_url)))?;
    }
    bail!("{} did not answer (redirect failed)", redacted(initial_url))
}

fn read_body(response: ureq::http::Response<ureq::Body>) -> Result<String> {
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("reading the calendar")?;
    if bytes.len() as u64 > MAX_BYTES {
        bail!("the calendar is larger than {} MB", MAX_BYTES / 1024 / 1024);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn split_credentials(url: &str) -> (String, Option<String>) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return (url.to_string(), None);
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(authority_end);
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return (url.to_string(), None);
    };
    let decoded = percent_decode(userinfo);
    let token = base64_encode(decoded.as_bytes());
    (
        format!("{scheme}://{host}{path}"),
        Some(format!("Basic {token}")),
    )
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((high << 4) | low);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (chunk.get(1).copied().unwrap_or(0) as u32) << 8
            | chunk.get(2).copied().unwrap_or(0) as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(TABLE[(n >> shift & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a CalDAV server"]
    fn live_caldav_report() {
        let Ok(link) = std::env::var("LOKALBOT_CALDAV_TEST_URL") else {
            return;
        };
        let now = Utc::now();
        let options = ParseOptions {
            provider: String::new(),
            from: now - chrono::Duration::days(1),
            to: now + chrono::Duration::days(1),
            my_addresses: vec!["you@example.com".into()],
            calendar_title: None,
            default_zone: None,
        };
        let (url, authorization) = split_credentials(&normalize(&link).unwrap());
        let initial_is_https = !url.to_ascii_lowercase().starts_with("http://");
        let events = caldav_query(
            &agent(initial_is_https),
            &url,
            authorization.as_deref(),
            &options,
        )
        .unwrap();
        eprintln!("{events:#?}");
        assert!(
            events
                .iter()
                .any(|e| e.title == "Weekly review" && e.provider == "caldav")
        );
        assert!(
            fetch(&link, &options)
                .unwrap()
                .iter()
                .any(|e| e.title == "Weekly review")
        );
    }

    #[test]
    fn links_are_normalized_and_redacted_to_their_host() {
        assert_eq!(
            normalize("webcal://p01-caldav.icloud.com/published/2/abc").unwrap(),
            "https://p01-caldav.icloud.com/published/2/abc"
        );
        assert_eq!(
            normalize("ftp://example.com/cal.ics"),
            Err(LinkRefused::NotACalendarLink)
        );
        assert_eq!(
            redacted(
                "https://calendar.google.com/calendar/ical/me%40gmail.com/private-0123/basic.ics"
            ),
            "https://calendar.google.com/…"
        );
        assert_eq!(
            redacted("https://ana:secret@dav.example.com:8443/cal/"),
            "https://dav.example.com/…"
        );
        assert_eq!(redacted("not a link"), "a calendar link");
    }

    #[test]
    fn unencrypted_links_are_read_only_from_this_computer() {
        for link in [
            "http://cal.example.com/private-0123/basic.ics",
            "HTTP://cal.example.com/private-0123/basic.ics",
            "http://ana:hunter2@dav.example.com/cal/",
            "http://ana:hunter2@192.168.1.20:5232/ana/cal/",
            "http://localhost@evil.example/cal/",
        ] {
            assert_eq!(normalize(link), Err(LinkRefused::NotEncrypted), "{link}");
        }
        for link in [
            "http://localhost:5232/ana/cal/",
            "http://ana:hunter2@127.0.0.1:5232/ana/cal/",
            "http://ana:hunter2@[::1]:5232/ana/cal/",
        ] {
            assert_eq!(normalize(link).as_deref(), Ok(link), "{link}");
        }
        assert_eq!(
            redacted("http://ana:hunter2@dav.example.com/private-0123/"),
            "http://dav.example.com/…"
        );
        let options = ParseOptions {
            provider: String::new(),
            from: Utc::now(),
            to: Utc::now(),
            my_addresses: Vec::new(),
            calendar_title: None,
            default_zone: None,
        };
        let error = format!(
            "{:#}",
            fetch(
                "http://ana:hunter2@192.0.2.1/private-0123/basic.ics",
                &options
            )
            .unwrap_err()
        );
        assert_eq!(
            error,
            "this link is not encrypted (http://), so it is not opened; use its https:// or webcal:// address"
        );
    }

    #[test]
    fn failures_never_repeat_the_link() {
        let options = ParseOptions {
            provider: String::new(),
            from: Utc::now(),
            to: Utc::now(),
            my_addresses: Vec::new(),
            calendar_title: None,
            default_zone: None,
        };
        let secret = "https://ana:hunter2@127.0.0.1:9/private-0123abc/basic.ics";
        let error = format!("{:#}", fetch(secret, &options).unwrap_err());
        assert!(!error.contains("private-0123abc"), "{error}");
        assert!(!error.contains("hunter2"), "{error}");
        assert!(error.starts_with("https://127.0.0.1/…"), "{error}");
        let error = format!(
            "{:#}",
            fetch("https://exa mple.com/secret-path", &options).unwrap_err()
        );
        assert!(!error.contains("secret-path"), "{error}");
    }

    #[test]
    fn credentials_move_into_a_basic_header() {
        let (url, auth) =
            split_credentials("https://ana%40example.com:pa%3Ass@dav.example.com/cal/x?y=1");
        assert_eq!(url, "https://dav.example.com/cal/x?y=1");
        assert_eq!(auth.as_deref(), Some("Basic YW5hQGV4YW1wbGUuY29tOnBhOnNz"));
        let (url, auth) = split_credentials("https://example.com/a@b");
        assert_eq!(url, "https://example.com/a@b");
        assert!(auth.is_none());
        assert_eq!(base64_encode(b"ab"), "YWI=");
        assert_eq!(base64_encode(b"a"), "YQ==");
    }

    #[test]
    fn reads_calendar_data_from_a_multistatus_reply() {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">
  <d:response><d:href>/cal/a.ics</d:href><d:propstat><d:prop>
    <cal:calendar-data>BEGIN:VCALENDAR
VERSION:2.0
END:VCALENDAR
</cal:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
  <d:response><d:href>/cal/b.ics</d:href><d:propstat><d:prop>
    <cal:calendar-data><![CDATA[BEGIN:VCALENDAR
END:VCALENDAR]]></cal:calendar-data></d:prop></d:propstat></d:response>
</d:multistatus>"#;
        let documents = calendar_data(xml).unwrap();
        assert_eq!(documents.len(), 2);
        assert!(documents[0].starts_with("BEGIN:VCALENDAR"));
        assert!(looks_like_icalendar("\u{feff}BEGIN:VCALENDAR\r\n"));
        assert!(!looks_like_icalendar("<html>"));
    }

    #[test]
    fn percent_decode_handles_multibyte_utf8_after_percent() {
        assert_eq!(percent_decode("%€"), "%€");
        assert_eq!(percent_decode("user:%aé"), "user:%aé");
        assert_eq!(
            percent_decode("ana%40example.com:pa%3Ass"),
            "ana@example.com:pa:ss"
        );
        assert_eq!(percent_decode("trailing%"), "trailing%");
        assert_eq!(percent_decode("short%2"), "short%2");
    }

    #[test]
    fn redirects_refuse_plaintext_downgrade_and_imds() {
        let local = "http://localhost:5232/cal.ics";
        let remote_https = "https://cal.example.com/cal.ics";
        for bad in [
            "http://example.com/cal.ics",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://0xa9fea9fe/latest/meta-data/",
            "http://localhost@evil.example/cal.ics",
            "http://evil.localhost/cal.ics",
            "https://metadata.google.internal/computeMetadata/v1/",
            "file:///etc/passwd",
        ] {
            assert!(
                validate_redirect(local, bad, false).is_err(),
                "expected refusal from loopback to {bad}"
            );
        }
        assert!(validate_redirect(remote_https, "http://127.0.0.1:5232/cal.ics", true).is_err());
        assert!(validate_redirect(remote_https, "http://cal.example.com/cal.ics", true).is_err());
        assert_eq!(
            validate_redirect(local, "/moved.ics", false).unwrap(),
            "http://localhost:5232/moved.ics"
        );
        assert_eq!(
            validate_redirect(local, "https://cal.example.com/cal.ics", false).unwrap(),
            "https://cal.example.com/cal.ics"
        );
    }

    #[test]
    fn loopback_feed_refuses_302_to_remote_http_and_imds() {
        use std::io::Write as _;
        use std::net::TcpListener;

        let spawn_redirect = |location: &'static str| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let response = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
            });
            format!("http://127.0.0.1:{}/feed.ics", addr.port())
        };

        let options = ParseOptions {
            provider: String::new(),
            from: Utc::now() - chrono::Duration::days(1),
            to: Utc::now() + chrono::Duration::days(1),
            my_addresses: Vec::new(),
            calendar_title: None,
            default_zone: None,
        };
        let to_imds = spawn_redirect("http://169.254.169.254/latest/meta-data/");
        let err = format!("{:#}", fetch(&to_imds, &options).unwrap_err());
        assert!(err.contains("not encrypted"), "{err}");

        let to_remote = spawn_redirect("http://evil.example/cal.ics");
        let err = format!("{:#}", fetch(&to_remote, &options).unwrap_err());
        assert!(err.contains("not encrypted"), "{err}");
    }
}
