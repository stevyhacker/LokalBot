use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Datelike, NaiveDateTime, Timelike, Utc};
use parking_lot::Mutex;
use serde_json::Value;

use crate::error::AiError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CACHED_AGENTS: usize = 32;

fn build_agent(loopback: bool, timeout: Option<Duration>) -> ureq::Agent {
    let connect_timeout = timeout.map_or(CONNECT_TIMEOUT, |t| t.min(CONNECT_TIMEOUT));
    let mut builder = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(concat!("LokalBot/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(connect_timeout));
    if let Some(timeout) = timeout {
        builder = builder.timeout_global(Some(timeout));
    }
    if loopback {
        builder = builder.proxy(None);
    }
    ureq::Agent::new_with_config(builder.build())
}

fn pooled_agent(base_url: &str) -> &'static ureq::Agent {
    static LOOPBACK_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    static REMOTE_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    if lokalbot_core::access::is_loopback_url(base_url) {
        LOOPBACK_AGENT.get_or_init(|| build_agent(true, None))
    } else {
        REMOTE_AGENT.get_or_init(|| build_agent(false, None))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Client {
    agent: &'static ureq::Agent,
    timeout: Duration,
}

#[derive(Clone, Copy)]
pub(crate) struct RequestAgent<'a> {
    agent: &'a ureq::Agent,
    timeout: Option<Duration>,
}

impl<'a> From<&'a Client> for RequestAgent<'a> {
    fn from(client: &'a Client) -> Self {
        Self {
            agent: client.agent,
            timeout: Some(client.timeout),
        }
    }
}

impl<'a> From<&'a ureq::Agent> for RequestAgent<'a> {
    fn from(agent: &'a ureq::Agent) -> Self {
        Self {
            agent,
            timeout: None,
        }
    }
}

pub(crate) fn client(base_url: &str, timeout: Duration) -> Client {
    Client {
        agent: pooled_agent(base_url),
        timeout,
    }
}

pub(crate) fn agent(base_url: &str, timeout: Duration) -> ureq::Agent {
    static TIMED_AGENTS: LazyLock<Mutex<HashMap<(bool, Duration), ureq::Agent>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let loopback = lokalbot_core::access::is_loopback_url(base_url);
    let key = (loopback, timeout);
    let mut cache = TIMED_AGENTS.lock();
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }
    let built = build_agent(loopback, Some(timeout));
    if cache.len() < MAX_CACHED_AGENTS {
        cache.insert(key, built.clone());
    }
    built
}

fn with_timeout<B>(
    request: ureq::RequestBuilder<B>,
    timeout: Option<Duration>,
) -> ureq::RequestBuilder<B> {
    match timeout {
        Some(timeout) => request.config().timeout_global(Some(timeout)).build(),
        None => request,
    }
}

pub(crate) struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    pub retry_after: Option<Duration>,
    pub request_id: Option<String>,
    pub content_type: Option<String>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.body)
            .map_err(|_| AiError::BadResponse("the server returned invalid JSON".into()).into())
    }

    pub fn status_error(&self) -> AiError {
        let detail = serde_json::from_slice::<Value>(&self.body)
            .ok()
            .and_then(|json| {
                json.get("error").and_then(|e| {
                    e.get("message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| e.as_str().map(str::to_string))
                })
            })
            .unwrap_or_else(|| {
                let text = String::from_utf8_lossy(&self.body).trim().to_string();
                if text.is_empty() {
                    "empty error response".into()
                } else {
                    text
                }
            });
        let (redacted, _) = lokalbot_core::text::redaction(&detail);
        let detail: String = redacted.chars().take(600).collect();
        let detail = match &self.request_id {
            Some(id) => format!("{detail} (request ID: {id})"),
            None => detail,
        };
        AiError::HttpStatus {
            code: self.status,
            detail,
            retry_after: self.retry_after,
        }
    }
}

fn unreachable(base: &str, err: ureq::Error) -> anyhow::Error {
    let (redacted, _) = lokalbot_core::text::redaction(&err.to_string());
    log::warn!(
        "text engine transport failure host={} error={redacted}",
        host_label(base)
    );
    AiError::ServerUnreachable(base.to_string()).into()
}

pub(crate) fn host_label(url: &str) -> String {
    lokalbot_core::access::origin_of(url)
        .and_then(|o| o.split_once("://").map(|(_, h)| h.to_string()))
        .unwrap_or_else(|| "unknown".into())
}

fn finish(
    base: &str,
    result: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Reply> {
    let mut response = result.map_err(|err| unreachable(base, err))?;
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let retry_after = header("retry-after")
        .and_then(|v| retry_after(&v))
        .or_else(|| header("retry-after-ms").and_then(|v| retry_after_ms(&v)));
    let request_id = header("x-request-id").or_else(|| header("request-id"));
    let content_type = header("content-type");
    let body = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|err| unreachable(base, err))?;
    Ok(Reply {
        status,
        body,
        retry_after,
        request_id,
        content_type,
    })
}

fn expand_rfc850_date(normalized: &str, now: DateTime<Utc>) -> Option<String> {
    let (weekday, rest) = normalized.split_once(", ")?;
    let mut rest_parts = rest.split(' ');
    let date_part = rest_parts.next()?;
    let time_part = rest_parts.next()?;
    if rest_parts.next()? != "GMT" || rest_parts.next().is_some() {
        return None;
    }
    let mut date_parts = date_part.split('-');
    let day_str = date_parts.next()?;
    let month_str = date_parts.next()?;
    let yy_str = date_parts.next()?;
    if date_parts.next().is_some()
        || day_str.len() != 2
        || month_str.len() != 3
        || yy_str.len() != 2
        || !day_str.bytes().all(|b| b.is_ascii_digit())
        || !yy_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut time_parts = time_part.split(':');
    let hour_str = time_parts.next()?;
    let minute_str = time_parts.next()?;
    let second_str = time_parts.next()?;
    if time_parts.next().is_some()
        || ![hour_str, minute_str, second_str]
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let month = match month_str {
        "Jan" => 1u32,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let day: u32 = day_str.parse().ok()?;
    let two_digit_year: i32 = yy_str.parse().ok()?;
    let hour: u32 = hour_str.parse().ok()?;
    let minute: u32 = minute_str.parse().ok()?;
    let second: u32 = second_str.parse().ok()?;
    let now_year = now.year();
    let cutoff = (
        now_year + 50,
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
    );
    let mut year = ((now_year / 100) + 1) * 100 + two_digit_year;
    while (year, month, day, hour, minute, second) > cutoff {
        year -= 100;
    }
    Some(format!(
        "{weekday}, {day_str}-{month_str}-{year:04} {time_part} GMT"
    ))
}

fn parse_http_date(value: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let normalized = value
        .split([' ', '\t'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(expanded) = expand_rfc850_date(&normalized, now) {
        return NaiveDateTime::parse_from_str(&expanded, "%A, %d-%b-%Y %H:%M:%S GMT")
            .ok()
            .map(|naive| naive.and_utc());
    }
    for format in ["%a, %d %b %Y %H:%M:%S GMT", "%a %b %e %H:%M:%S %Y"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, format) {
            return Some(naive.and_utc());
        }
    }
    DateTime::parse_from_rfc2822(value)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub(crate) fn retry_after(value: &str) -> Option<Duration> {
    retry_after_at(value, Utc::now())
}

fn retry_after_at(value: &str, now: DateTime<Utc>) -> Option<Duration> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(seconds) = trimmed.parse::<f64>() {
        if !seconds.is_finite() {
            return None;
        }
        return Duration::try_from_secs_f64(seconds.max(0.0)).ok();
    }
    let target = parse_http_date(trimmed, now)?;
    let delta = target.signed_duration_since(now);
    if delta <= chrono::TimeDelta::zero() {
        Some(Duration::ZERO)
    } else {
        delta.to_std().ok()
    }
}

fn retry_after_ms(value: &str) -> Option<Duration> {
    let ms = value.trim().parse::<f64>().ok()?;
    if !ms.is_finite() {
        return None;
    }
    Duration::try_from_secs_f64((ms / 1000.0).max(0.0)).ok()
}

pub(crate) fn post_json<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    bearer: Option<&str>,
    body: &Value,
) -> Result<Reply> {
    let agent = agent.into();
    let bytes = serde_json::to_vec(body)?;
    let mut request = with_timeout(agent.agent.post(url), agent.timeout)
        .header("Content-Type", "application/json");
    if let Some(token) = bearer.filter(|t| !t.is_empty()) {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    finish(url, request.send(&bytes[..]))
}

pub(crate) fn get<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    bearer: Option<&str>,
) -> Result<Reply> {
    let agent = agent.into();
    let mut request = with_timeout(agent.agent.get(url), agent.timeout);
    if let Some(token) = bearer.filter(|t| !t.is_empty()) {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    finish(url, request.call())
}

pub(crate) fn post_json_with<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
) -> Result<Reply> {
    let agent = agent.into();
    let bytes = serde_json::to_vec(body)?;
    let mut request = with_timeout(agent.agent.post(url), agent.timeout)
        .header("Content-Type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    finish(url, request.send(&bytes[..]))
}

pub(crate) fn post_bytes_with<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    headers: &[(&str, String)],
    body: &[u8],
) -> Result<Reply> {
    let agent = agent.into();
    let mut request = with_timeout(agent.agent.post(url), agent.timeout);
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    finish(url, request.send(body))
}

pub(crate) fn get_with<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    headers: &[(&str, String)],
) -> Result<Reply> {
    let agent = agent.into();
    let mut request = with_timeout(agent.agent.get(url), agent.timeout);
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    finish(url, request.call())
}

pub(crate) fn post_form<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    fields: &[(&str, &str)],
) -> Result<Reply> {
    let agent = agent.into();
    let mut sorted = fields.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let body = sorted
        .iter()
        .map(|(key, value)| format!("{key}={}", form_escaped(value)))
        .collect::<Vec<_>>()
        .join("&");
    let request = with_timeout(agent.agent.post(url), agent.timeout)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json");
    finish(url, request.send(body.as_bytes()))
}

pub(crate) fn form_escaped(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

const MAX_STREAM_LINE_BYTES: usize = 4 * 1024 * 1024;
const MAX_STREAM_TOTAL_BYTES: usize = 64 * 1024 * 1024;

enum BoundedLineError {
    LimitExceeded,
    InvalidUtf8,
    Io(std::io::Error),
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    max_line_bytes: usize,
    remaining_total_bytes: usize,
) -> std::result::Result<Option<(String, usize)>, BoundedLineError> {
    let mut raw = Vec::new();
    let mut consumed_total = 0usize;
    loop {
        let available = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(BoundedLineError::Io(err)),
        };
        if available.is_empty() {
            if raw.is_empty() {
                return Ok(None);
            }
            break;
        }
        let (take, found_newline) = match available.iter().position(|&b| b == b'\n') {
            Some(pos) => (pos + 1, true),
            None => (available.len(), false),
        };
        if raw.len().saturating_add(take) > max_line_bytes
            || consumed_total.saturating_add(take) > remaining_total_bytes
        {
            reader.consume(take);
            return Err(BoundedLineError::LimitExceeded);
        }
        raw.extend_from_slice(&available[..take]);
        consumed_total += take;
        reader.consume(take);
        if found_newline {
            break;
        }
    }
    let mut line = String::from_utf8(raw).map_err(|_| BoundedLineError::InvalidUtf8)?;
    while line.ends_with('\n') || line.ends_with('\r') {
        line.pop();
    }
    Ok(Some((line, consumed_total)))
}

pub(crate) struct LineStream {
    pub status: u16,
    reader: Option<BufReader<ureq::BodyReader<'static>>>,
    pub error: Option<Reply>,
    max_line_bytes: usize,
    remaining_total_bytes: usize,
}

impl LineStream {
    #[cfg(test)]
    pub(crate) fn with_limits(mut self, max_line_bytes: usize, max_total_bytes: usize) -> Self {
        self.max_line_bytes = max_line_bytes;
        self.remaining_total_bytes = max_total_bytes;
        self
    }

    pub fn next_line(&mut self, base: &str) -> Result<Option<String>> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(None);
        };
        match read_bounded_line(reader, self.max_line_bytes, self.remaining_total_bytes) {
            Ok(None) => Ok(None),
            Ok(Some((line, consumed))) => {
                self.remaining_total_bytes = self.remaining_total_bytes.saturating_sub(consumed);
                Ok(Some(line))
            }
            Err(BoundedLineError::LimitExceeded) => {
                self.reader = None;
                Err(
                    AiError::BadResponse("the server stream exceeded the allowed size".into())
                        .into(),
                )
            }
            Err(BoundedLineError::InvalidUtf8) => {
                self.reader = None;
                Err(AiError::BadResponse("the server stream returned invalid UTF-8".into()).into())
            }
            Err(BoundedLineError::Io(err)) => {
                log::warn!(
                    "text engine stream failure host={} error={err}",
                    host_label(base)
                );
                Err(AiError::ServerUnreachable(base.to_string()).into())
            }
        }
    }
}

pub(crate) fn post_stream<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    bearer: Option<&str>,
    body: &Value,
) -> Result<LineStream> {
    let headers: Vec<(&str, String)> = bearer
        .filter(|t| !t.is_empty())
        .map(|token| ("Authorization", format!("Bearer {token}")))
        .into_iter()
        .collect();
    post_stream_with(agent, url, &headers, body)
}

pub(crate) fn post_stream_with<'a>(
    agent: impl Into<RequestAgent<'a>>,
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
) -> Result<LineStream> {
    let agent = agent.into();
    let bytes = serde_json::to_vec(body)?;
    let mut request = with_timeout(agent.agent.post(url), agent.timeout)
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream");
    for (name, value) in headers {
        request = request.header(*name, value.as_str());
    }
    let response = request
        .send(&bytes[..])
        .map_err(|err| unreachable(url, err))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let reply = finish(url, Ok(response))?;
        return Ok(LineStream {
            status,
            reader: None,
            error: Some(reply),
            max_line_bytes: MAX_STREAM_LINE_BYTES,
            remaining_total_bytes: MAX_STREAM_TOTAL_BYTES,
        });
    }
    let reader = Some(BufReader::new(response.into_body().into_reader()));
    Ok(LineStream {
        status,
        reader,
        error: None,
        max_line_bytes: MAX_STREAM_LINE_BYTES,
        remaining_total_bytes: MAX_STREAM_TOTAL_BYTES,
    })
}

#[cfg(test)]
pub(crate) mod testing {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Duration;

    use parking_lot::Mutex;
    use serde_json::Value;

    #[derive(Clone, Debug)]
    pub struct StubRequest {
        pub method: String,
        pub path: String,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
    }

    impl StubRequest {
        pub fn header(&self, name: &str) -> Option<String> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        }

        pub fn json(&self) -> Value {
            serde_json::from_slice(&self.body).unwrap_or(Value::Null)
        }
    }

    pub enum Reply {
        Json(u16, Value),
        Text(u16, String),
        Sse(Vec<String>),
        RawSse(String),
        Lines(Vec<String>),
        File(Arc<Vec<u8>>),
    }

    type Handler = Arc<dyn Fn(&StubRequest) -> Reply + Send + Sync>;

    pub struct StubServer {
        port: u16,
        requests: Arc<Mutex<Vec<StubRequest>>>,
    }

    pub struct StubResponse;

    impl StubResponse {
        pub fn file_route(
            path: &'static str,
            bytes: Vec<u8>,
        ) -> impl Fn(&StubRequest) -> Reply + Send + Sync + 'static {
            let bytes = Arc::new(bytes);
            move |request| {
                if request.path == path {
                    Reply::File(bytes.clone())
                } else {
                    Reply::Text(404, "not found".into())
                }
            }
        }
    }

    impl StubServer {
        pub fn start(handler: impl Fn(&StubRequest) -> Reply + Send + Sync + 'static) -> Self {
            Self::start_on(TcpListener::bind("127.0.0.1:0").expect("bind"), handler)
        }

        pub fn start_on(
            listener: TcpListener,
            handler: impl Fn(&StubRequest) -> Reply + Send + Sync + 'static,
        ) -> Self {
            let port = listener.local_addr().unwrap().port();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let handler: Handler = Arc::new(handler);
            let log = requests.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let handler = handler.clone();
                    let log = log.clone();
                    std::thread::spawn(move || {
                        let _ = serve(stream, &handler, &log);
                    });
                }
            });
            Self { port, requests }
        }

        pub fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }

        pub fn requests(&self) -> Vec<StubRequest> {
            self.requests.lock().clone()
        }

        pub fn last_json(&self, path: &str) -> Value {
            self.requests()
                .into_iter()
                .rev()
                .find(|r| r.path == path)
                .map(|r| r.json())
                .unwrap_or(Value::Null)
        }
    }

    fn serve(
        stream: TcpStream,
        handler: &Handler,
        log: &Mutex<Vec<StubRequest>>,
    ) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut request_line = String::new();
        reader.read_line(&mut request_line)?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or_default().to_string();
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let length = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        let request = StubRequest {
            method: method.clone(),
            path,
            headers,
            body,
        };
        log.lock().push(request.clone());
        let reply = handler(&request);
        let mut out = stream;
        match reply {
            Reply::Json(status, value) => write(
                &mut out,
                status,
                "application/json",
                value.to_string().as_bytes(),
                &[],
            ),
            Reply::Text(status, text) => {
                write(&mut out, status, "text/plain", text.as_bytes(), &[])
            }
            Reply::Lines(lines) => {
                out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n")?;
                for line in lines {
                    out.write_all(line.as_bytes())?;
                    out.write_all(b"\n")?;
                    out.flush()?;
                }
                Ok(())
            }
            Reply::Sse(events) => {
                out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")?;
                for event in events {
                    out.write_all(format!("data: {event}\n\n").as_bytes())?;
                    out.flush()?;
                    std::thread::sleep(Duration::from_millis(2));
                }
                Ok(())
            }
            Reply::RawSse(body) => {
                out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")?;
                out.write_all(body.as_bytes())?;
                out.flush()
            }
            Reply::File(bytes) => {
                let total = bytes.len() as u64;
                let range = request.header("range").and_then(|r| {
                    let spec = r.strip_prefix("bytes=")?;
                    let (a, b) = spec.split_once('-')?;
                    let start: u64 = a.parse().ok()?;
                    let end: u64 = if b.is_empty() {
                        total - 1
                    } else {
                        b.parse().ok()?
                    };
                    Some((start, end.min(total - 1)))
                });
                let extra = [
                    ("Accept-Ranges", "bytes".to_string()),
                    ("ETag", "\"stub\"".to_string()),
                ];
                if method == "HEAD" {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: \"stub\"\r\nConnection: close\r\n\r\n"
                    );
                    return out.write_all(head.as_bytes());
                }
                match range {
                    Some((start, end)) => {
                        let slice = &bytes[start as usize..=end as usize];
                        let content_range =
                            ("Content-Range", format!("bytes {start}-{end}/{total}"));
                        write(
                            &mut out,
                            206,
                            "application/octet-stream",
                            slice,
                            &[extra[0].clone(), extra[1].clone(), content_range],
                        )
                    }
                    None => write(&mut out, 200, "application/octet-stream", &bytes, &extra),
                }
            }
        }
    }

    fn write(
        out: &mut TcpStream,
        status: u16,
        content_type: &str,
        body: &[u8],
        extra: &[(&str, String)],
    ) -> std::io::Result<()> {
        let reason = match status {
            200 => "OK",
            206 => "Partial Content",
            404 => "Not Found",
            _ => "Status",
        };
        let mut head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in extra {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        out.write_all(head.as_bytes())?;
        out.write_all(body)?;
        out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn retry_after_ignores_values_a_duration_cannot_hold() {
        let now = Utc.with_ymd_and_hms(2026, 10, 21, 7, 27, 45).unwrap();
        assert_eq!(retry_after_at("2", now), Some(Duration::from_secs(2)));
        assert_eq!(
            retry_after_at(" 0.5 ", now),
            Some(Duration::from_millis(500))
        );
        assert_eq!(retry_after_at("-3", now), Some(Duration::ZERO));
        for value in [
            "",
            "   ",
            "NaN",
            "-inf",
            "inf",
            "infinity",
            "1e309",
            "18446744073709551616",
            "not-a-date",
        ] {
            assert_eq!(retry_after_at(value, now), None, "{value}");
        }
        assert_eq!(
            retry_after_at("Wed, 21 Oct 2026 07:28:00 GMT", now),
            Some(Duration::from_secs(15))
        );
        assert_eq!(
            retry_after_at("Wednesday, 21-Oct-26 07:28:05 GMT", now),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            retry_after_at("Wed Oct 21 07:28:10 2026", now),
            Some(Duration::from_secs(25))
        );
        assert_eq!(
            retry_after_at("Wed, 21 Oct 2026 07:27:00 GMT", now),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn retry_after_ms_parses_finite_milliseconds_and_falls_back_in_finish() {
        assert_eq!(retry_after_ms("250"), Some(Duration::from_millis(250)));
        assert_eq!(
            retry_after_ms(" 1500.5 "),
            Some(Duration::from_micros(1_500_500))
        );
        assert_eq!(retry_after_ms("-5"), Some(Duration::ZERO));
        for value in ["NaN", "inf", "-inf", "abc"] {
            assert_eq!(retry_after_ms(value), None, "{value}");
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let response = "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After-Ms: 750\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
                let _ = stream.write_all(response.as_bytes());
            }
        });
        let url = format!("http://127.0.0.1:{port}/test");
        let client = client(&url, Duration::from_secs(5));
        let reply = get(&client, &url, None).unwrap();
        assert_eq!(reply.status, 429);
        assert_eq!(reply.retry_after, Some(Duration::from_millis(750)));
    }

    #[test]
    fn sequential_post_json_requests_reuse_a_single_tcp_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_server = accepts.clone();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_server = requests.clone();

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                accepts_server.fetch_add(1, Ordering::SeqCst);
                let requests_server = requests_server.clone();
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut out = stream;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            break;
                        }
                        let mut length = 0usize;
                        let mut credentials = Vec::new();
                        loop {
                            let mut header = String::new();
                            if reader.read_line(&mut header).unwrap_or(0) == 0 {
                                return;
                            }
                            let trimmed = header.trim_end();
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    length = v.trim().parse().unwrap_or(0);
                                } else if k.eq_ignore_ascii_case("authorization") {
                                    credentials.push(v.trim().to_owned());
                                }
                            }
                        }
                        let mut body = vec![0u8; length];
                        if reader.read_exact(&mut body).is_err() {
                            break;
                        }
                        requests_server.fetch_add(1, Ordering::SeqCst);
                        let payload = serde_json::to_string(&credentials).unwrap();
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{payload}",
                            payload.len()
                        );
                        if out.write_all(response.as_bytes()).is_err() || out.flush().is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        let first_client = client(&url, Duration::from_secs(5));
        let second_client = client(&url, Duration::from_secs(30));
        for (client, key) in [
            (&first_client, Some("first")),
            (&second_client, Some("second")),
            (&first_client, None),
        ] {
            let reply = post_json(client, &url, key, &serde_json::json!({})).unwrap();
            assert_eq!(reply.status, 200);
            let expected: Vec<_> = key.into_iter().map(|key| format!("Bearer {key}")).collect();
            assert_eq!(reply.json().unwrap(), serde_json::json!(expected));
        }
        assert_eq!(requests.load(Ordering::SeqCst), 3);
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "requests with different timeouts and credentials should reuse one pooled TCP connection"
        );
    }

    #[test]
    fn client_applies_per_request_global_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((_stream, _)) = listener.accept() {
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        let url = format!("http://127.0.0.1:{port}/slow");
        let started = std::time::Instant::now();
        let short = client(&url, Duration::from_millis(150));
        let err = get(&short, &url, None).err().unwrap();
        assert!(
            matches!(
                err.downcast_ref::<AiError>(),
                Some(AiError::ServerUnreachable(_))
            ),
            "{err}"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn agent_enforces_timeout_and_reuses_pooled_connections() {
        let slow_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_port = slow_listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((_stream, _)) = slow_listener.accept() {
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        let slow_url = format!("http://127.0.0.1:{slow_port}/slow");
        let started = std::time::Instant::now();
        let short_agent = agent(&slow_url, Duration::from_millis(150));
        let err = get(&short_agent, &slow_url, None).err().unwrap();
        assert!(
            matches!(
                err.downcast_ref::<AiError>(),
                Some(AiError::ServerUnreachable(_))
            ),
            "{err}"
        );
        assert!(started.elapsed() < Duration::from_secs(1));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_server = accepts.clone();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_server = requests.clone();

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                accepts_server.fetch_add(1, Ordering::SeqCst);
                let requests_server = requests_server.clone();
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut out = stream;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            break;
                        }
                        let mut length = 0usize;
                        loop {
                            let mut header = String::new();
                            if reader.read_line(&mut header).unwrap_or(0) == 0 {
                                return;
                            }
                            let trimmed = header.trim_end();
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                length = v.trim().parse().unwrap_or(0);
                            }
                        }
                        let mut body = vec![0u8; length];
                        if reader.read_exact(&mut body).is_err() {
                            break;
                        }
                        let count = requests_server.fetch_add(1, Ordering::SeqCst) + 1;
                        let payload = format!(r#"{{"n":{count}}}"#);
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{payload}",
                            payload.len()
                        );
                        if out.write_all(response.as_bytes()).is_err() || out.flush().is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        let a1 = agent(&url, Duration::from_secs(5));
        let a2 = agent(&url, Duration::from_secs(5));
        assert_eq!(
            post_json(&a1, &url, None, &serde_json::json!({"a": 1}))
                .unwrap()
                .status,
            200
        );
        assert_eq!(
            post_json(&a2, &url, None, &serde_json::json!({"a": 2}))
                .unwrap()
                .status,
            200
        );
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert_eq!(accepts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn rfc850_two_digit_year_uses_relative_fifty_year_pivot() {
        let now_2026 = Utc.with_ymd_and_hms(2026, 10, 21, 7, 27, 45).unwrap();
        let jan_2070 = Utc.with_ymd_and_hms(2070, 1, 1, 0, 0, 0).unwrap();
        let dec_1976 = Utc.with_ymd_and_hms(1976, 12, 31, 0, 0, 0).unwrap();
        let jan_2076 = Utc.with_ymd_and_hms(2076, 1, 1, 0, 0, 0).unwrap();
        let oct_1976 = Utc.with_ymd_and_hms(1976, 10, 21, 7, 27, 46).unwrap();
        let jan_1977 = Utc.with_ymd_and_hms(1977, 1, 1, 0, 0, 0).unwrap();
        let nov_1994 = Utc.with_ymd_and_hms(1994, 11, 6, 8, 49, 37).unwrap();

        assert_eq!(
            parse_http_date("Wednesday, 01-Jan-70 00:00:00 GMT", now_2026),
            Some(jan_2070)
        );
        assert_eq!(
            retry_after_at("Wednesday, 01-Jan-70 00:00:00 GMT", now_2026),
            Some((jan_2070 - now_2026).to_std().unwrap())
        );
        assert_eq!(
            parse_http_date("Friday, 31-Dec-76 00:00:00 GMT", now_2026),
            Some(dec_1976)
        );
        assert_eq!(
            retry_after_at("Friday, 31-Dec-76 00:00:00 GMT", now_2026),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_http_date("Wednesday, 01-Jan-76 00:00:00 GMT", now_2026),
            Some(jan_2076)
        );
        assert_eq!(
            parse_http_date("Thursday, 21-Oct-76 07:27:46 GMT", now_2026),
            Some(oct_1976)
        );
        assert_eq!(
            parse_http_date("Saturday, 01-Jan-77 00:00:00 GMT", now_2026),
            Some(jan_1977)
        );
        assert_eq!(
            retry_after_at("Saturday, 01-Jan-77 00:00:00 GMT", now_2026),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT", now_2026),
            Some(nov_1994)
        );

        let now_2090 = Utc.with_ymd_and_hms(2090, 6, 1, 0, 0, 0).unwrap();
        let jan_2105 = Utc.with_ymd_and_hms(2105, 1, 1, 0, 0, 0).unwrap();
        assert_eq!(
            parse_http_date("Thursday, 01-Jan-05 00:00:00 GMT", now_2090),
            Some(jan_2105)
        );
    }

    #[test]
    fn line_stream_enforces_line_and_total_byte_limits() {
        let server = testing::StubServer::start(|request| match request.path.as_str() {
            "/long-line" => testing::Reply::RawSse(format!("data: {}\n", "a".repeat(256))),
            "/many-lines" => testing::Reply::RawSse(
                (0..10)
                    .map(|i| format!("data: line-{i:02}\n"))
                    .collect::<String>(),
            ),
            _ => testing::Reply::Text(404, "not found".into()),
        });

        let url = server.url("/long-line");
        let a = agent(&url, Duration::from_secs(5));
        let mut stream = post_stream(&a, &url, None, &serde_json::json!({}))
            .unwrap()
            .with_limits(64, 1024);
        let err = stream.next_line(&url).unwrap_err();
        assert!(matches!(
            crate::error::ai_error(&err),
            Some(AiError::BadResponse(_))
        ));

        let url = server.url("/many-lines");
        let a = agent(&url, Duration::from_secs(5));
        let mut stream = post_stream(&a, &url, None, &serde_json::json!({}))
            .unwrap()
            .with_limits(64, 40);
        assert_eq!(
            stream.next_line(&url).unwrap().as_deref(),
            Some("data: line-00")
        );
        assert_eq!(
            stream.next_line(&url).unwrap().as_deref(),
            Some("data: line-01")
        );
        let err = stream.next_line(&url).unwrap_err();
        assert!(matches!(
            crate::error::ai_error(&err),
            Some(AiError::BadResponse(_))
        ));
    }
}
