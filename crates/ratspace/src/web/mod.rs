//! `ratspace web`: a small web app for phones, to see desks and agents,
//! read a pane and type into it. It is a separate process that talks to
//! Ratspace over its API socket. It listens on one address (loopback by
//! default, meant to sit behind `tailscale serve` for HTTPS on a private
//! network), and every request needs a device session made by pairing.
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde_json::{Value, json};

const PAGE: &str = include_str!("index.html");
/// Connections at once, and of those, live event streams.
const MAX_CONNECTIONS: usize = 48;
const MAX_STREAMS: usize = 4;
/// Connections still sending their request.
const MAX_UNREAD: usize = 16;
const MAX_HEADERS: u64 = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;
/// The whole request must arrive within this.
const REQUEST_TIME: Duration = Duration::from_secs(10);
/// An event stream ends after this; the page connects again.
const STREAM_LIFETIME: Duration = Duration::from_secs(15 * 60);
/// A pairing link works once, within this.
const PAIRING_TIME: u64 = 10 * 60;
/// What the web app may ask Ratspace for; reading needs no list.
const WRITE_METHODS: &[&str] = &["pane.send", "pane.focus", "desk.focus"];

#[derive(Subcommand)]
pub(crate) enum WebCommand {
    /// Serve the web app (Ratspace starts it when [web] is enabled).
    Serve {
        /// Address to listen on, such as 127.0.0.1:7681.
        #[arg(long, default_value = "127.0.0.1:7681")]
        listen: SocketAddr,
    },
    /// Print a pairing link: open it on the phone within ten minutes. It
    /// works once.
    Url {
        /// The address the phone reaches, such as
        /// https://desktop.tailnet.ts.net; [web] listen by default.
        #[arg(long)]
        base: Option<String>,
    },
    /// Unpair every device.
    Revoke,
}

impl WebCommand {
    pub(crate) fn run(self) -> Result<()> {
        match self {
            Self::Serve { listen } => serve(listen),
            Self::Url { base } => {
                let base = match base {
                    Some(base) => base,
                    None => format!("http://{}", crate::config::Config::load()?.web.listen),
                };
                let code = random()?;
                let now = now();
                write_private(&state_file("web-pairing")?, &format!("{code} {now}\n"))?;
                println!("{}/pair?code={code}", base.trim_end_matches('/'));
                Ok(())
            }
            Self::Revoke => {
                for name in ["web-sessions", "web-pairing"] {
                    let _ = std::fs::remove_file(state_file(name)?);
                }
                println!("every device is unpaired");
                Ok(())
            }
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn state_file(name: &str) -> Result<PathBuf> {
    Ok(dirs::state_dir()
        .context("find the state directory")?
        .join("ratspace")
        .join(name))
}

fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .context("read random bytes")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Writes a file only this user reads, replacing it whole.
fn write_private(path: &std::path::Path, text: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let directory = path.parent().context("no directory")?;
    std::fs::create_dir_all(directory)?;
    let temporary = directory.join(format!(".web.{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .with_context(|| format!("write {}", temporary.display()))?;
    file.write_all(text.as_bytes())?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Device sessions, read on every request so revoking takes effect at once.
fn has_session(given: &str) -> bool {
    let Ok(sessions) =
        state_file("web-sessions").and_then(|path| Ok(std::fs::read_to_string(path)?))
    else {
        return false;
    };
    given.len() >= 32
        && sessions
            .lines()
            .fold(false, |found, line| found | same(line.trim(), given))
}

/// Uses up a pairing code, making a device session.
fn pair(code: &str) -> Option<String> {
    static PAIRING: Mutex<()> = Mutex::new(());
    let _guard = PAIRING.lock().unwrap_or_else(|p| p.into_inner());
    let path = state_file("web-pairing").ok()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let (expected, made) = text.trim().split_once(' ')?;
    let made: u64 = made.parse().ok()?;
    if !same(expected, code) {
        return None;
    }
    std::fs::remove_file(&path).ok()?;
    if now().saturating_sub(made) > PAIRING_TIME {
        return None;
    }
    let session = random().ok()?;
    // Appended, so a revoke meanwhile (another process) is never undone.
    use std::os::unix::fs::OpenOptionsExt;
    let mut sessions = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(state_file("web-sessions").ok()?)
        .ok()?;
    sessions.write_all(format!("{session}\n").as_bytes()).ok()?;
    Some(session)
}

/// Loopback, or a Tailscale address.
fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_loopback() || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64)
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

struct Limits {
    open: AtomicUsize,
    unread: AtomicUsize,
    streams: AtomicUsize,
}

/// Holds one of a limited number of places; frees it when dropped.
struct Place<'a>(&'a AtomicUsize);

impl<'a> Place<'a> {
    fn take(count: &'a AtomicUsize, max: usize) -> Option<Self> {
        if count.fetch_add(1, Ordering::AcqRel) >= max {
            count.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Self(count))
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn serve(listen: SocketAddr) -> Result<()> {
    if listen.ip().is_unspecified() {
        bail!("listen on one address, not {listen}: the web app controls your terminals");
    }
    if !private(listen.ip()) {
        eprintln!(
            "ratspace web: {listen} is neither loopback nor a Tailscale address; anyone who can reach it can try to pair"
        );
    }
    let listener = TcpListener::bind(listen).with_context(|| format!("listen on {listen}"))?;
    eprintln!("ratspace web: listening on http://{listen}");
    let limits: &'static Limits = Box::leak(Box::new(Limits {
        open: AtomicUsize::new(0),
        unread: AtomicUsize::new(0),
        streams: AtomicUsize::new(0),
    }));
    let hub: &'static Hub = Box::leak(Box::default());
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let Some(place) = Place::take(&limits.open, MAX_CONNECTIONS) else {
            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
            let _ = respond(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                "",
                b"busy",
            );
            continue;
        };
        thread::spawn(move || {
            let _place = place;
            let _ = handle(stream, limits, hub);
        });
    }
    Ok(())
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn param(&self, name: &str) -> Option<&str> {
        self.query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then_some(value)
        })
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie")?.split(';').find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
    }
}

/// Reads one request, all of it within `REQUEST_TIME`.
fn read_request(stream: &TcpStream) -> Result<Request> {
    let deadline = Instant::now() + REQUEST_TIME;
    let left = || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            bail!("the request took too long");
        }
        Ok(left)
    };
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut head = Vec::new();
    loop {
        stream.set_read_timeout(Some(left()?))?;
        let room = (MAX_HEADERS + 1).saturating_sub(head.len() as u64);
        let read = (&mut reader).take(room).read_until(b'\n', &mut head)?;
        if read == 0 {
            bail!("connection closed");
        }
        if head.len() as u64 > MAX_HEADERS {
            bail!("headers too large");
        }
        if head.ends_with(b"\r\n\r\n") || head.ends_with(b"\n\n") {
            break;
        }
    }
    let head = String::from_utf8(head).context("headers aren't UTF-8")?;
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((key.trim().to_owned(), value.trim().to_owned()))
        })
        .collect();
    let mut request = Request {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        headers,
        body: Vec::new(),
    };
    if request.header("transfer-encoding").is_some() {
        bail!("chunked requests aren't supported");
    }
    let length: usize = match request.header("content-length") {
        Some(length) => length.parse().context("bad content length")?,
        None => 0,
    };
    if length > MAX_BODY {
        bail!("body too large");
    }
    request.body.resize(length, 0);
    let mut read = 0;
    while read < length {
        stream.set_read_timeout(Some(left()?))?;
        match reader.read(&mut request.body[read..])? {
            0 => bail!("connection closed"),
            n => read += n,
        }
    }
    Ok(request)
}

fn respond(
    stream: &mut TcpStream,
    status: &str,
    kind: &str,
    extra: &str,
    body: &[u8],
) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn json_response(stream: &mut TcpStream, result: Result<Value>) -> Result<()> {
    match result {
        Ok(value) => respond(
            stream,
            "200 OK",
            "application/json",
            "",
            value.to_string().as_bytes(),
        ),
        Err(error) => respond(
            stream,
            "502 Bad Gateway",
            "application/json",
            "",
            json!({"error": format!("{error:#}")})
                .to_string()
                .as_bytes(),
        ),
    }
}

/// The API socket of the running Ratspace.
fn api() -> Result<UnixStream> {
    let path = std::env::var_os("RATSPACE_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::host::server::directory().join("compositor.sock"));
    UnixStream::connect(&path).with_context(|| format!("connect to Ratspace at {}", path.display()))
}

fn call(method: &str, params: &Value) -> Result<Value> {
    let (value, _) = ratspace_component::workspace::request(api()?, method, params)?;
    Ok(value)
}

fn handle(mut stream: TcpStream, limits: &Limits, hub: &'static Hub) -> Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let request = {
        let Some(_unread) = Place::take(&limits.unread, MAX_UNREAD) else {
            return respond(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                "",
                b"busy",
            );
        };
        match read_request(&stream) {
            Ok(request) => request,
            Err(error) => {
                let _ = respond(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain",
                    "",
                    error.to_string().as_bytes(),
                );
                return Err(error);
            }
        }
    };
    if request.method == "GET" && request.path == "/pair" {
        return match request.param("code").and_then(pair) {
            Some(session) => {
                // Secure when the phone came through HTTPS (tailscale serve).
                let secure = if request.header("x-forwarded-proto") == Some("https") {
                    "; Secure"
                } else {
                    ""
                };
                let cookie = format!(
                    "Set-Cookie: ratspace={session}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000{secure}\r\nLocation: /\r\n"
                );
                respond(
                    &mut stream,
                    "303 See Other",
                    "text/plain",
                    &cookie,
                    b"paired",
                )
            }
            None => respond(
                &mut stream,
                "403 Forbidden",
                "text/plain",
                "",
                b"This pairing link was used or has expired. Run 'ratspace web url' for a new one.",
            ),
        };
    }
    let bearer = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "));
    if !request
        .cookie("ratspace")
        .or(bearer)
        .is_some_and(has_session)
    {
        let page =
            b"Not paired. Run 'ratspace web url' on the desktop and open the link it prints.";
        return respond(
            &mut stream,
            "401 Unauthorized",
            "text/plain; charset=utf-8",
            "",
            page,
        );
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => respond(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            "",
            PAGE.as_bytes(),
        ),
        ("GET", "/api/workspace") => {
            json_response(&mut stream, call("workspace.snapshot", &json!({})))
        }
        ("GET", path)
            if path.len() > "/api/panes//screen".len()
                && path.starts_with("/api/panes/")
                && path.ends_with("/screen") =>
        {
            let id = &path["/api/panes/".len()..path.len() - "/screen".len()];
            json_response(&mut stream, call("pane.capture", &json!({"id": id})))
        }
        ("POST", "/api/call") => {
            // Only the page's own requests: a form on another site can't
            // set this header.
            if request.header("x-ratspace") != Some("1") {
                return respond(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    "",
                    b"missing header",
                );
            }
            let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let method = body["method"].as_str().unwrap_or_default();
            if !WRITE_METHODS.contains(&method) {
                return respond(
                    &mut stream,
                    "403 Forbidden",
                    "text/plain",
                    "",
                    b"method not allowed",
                );
            }
            json_response(&mut stream, call(method, &body["params"]))
        }
        ("GET", "/api/events") => {
            let Some(_stream_place) = Place::take(&limits.streams, MAX_STREAMS) else {
                return respond(
                    &mut stream,
                    "503 Service Unavailable",
                    "text/plain",
                    "",
                    b"too many pages open",
                );
            };
            events(stream, hub)
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain", "", b"not found"),
    }
}

/// One subscription to Ratspace's events, shared by every open page.
#[derive(Default)]
struct Hub {
    /// The pages, and whether the upstream reader runs.
    clients: Mutex<(Vec<SyncSender<Arc<str>>>, bool)>,
    /// The last workspace, for a page that just connected.
    latest: Mutex<Option<Arc<str>>>,
}

impl Hub {
    fn join(&'static self) -> Result<(Receiver<Arc<str>>, Arc<str>)> {
        let (tx, rx) = mpsc::sync_channel(64);
        let mut clients = self.clients.lock().unwrap_or_else(|p| p.into_inner());
        if !clients.1 {
            let (first, reader) =
                ratspace_component::workspace::request(api()?, "events.subscribe", &json!({}))?;
            let data: Arc<str> = json!({"workspace": first["workspace"]}).to_string().into();
            *self.latest.lock().unwrap_or_else(|p| p.into_inner()) = Some(data);
            clients.1 = true;
            thread::spawn(move || self.relay(reader));
        }
        clients.0.push(tx);
        let latest = self
            .latest
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .unwrap_or_else(|| "{}".into());
        Ok((rx, latest))
    }

    /// Passes Ratspace's events on to the pages, until none is left.
    fn relay(&self, mut reader: BufReader<UnixStream>) {
        let _ = reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(30)));
        let mut line = Vec::new();
        loop {
            let data: Option<Arc<str>> = match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) if line.ends_with(b"\n") => {
                    let event: Value = serde_json::from_slice(&line).unwrap_or_default();
                    line.clear();
                    let params = &event["params"];
                    let data: Arc<str> = params.to_string().into();
                    if !params["workspace"].is_null() {
                        *self.latest.lock().unwrap_or_else(|p| p.into_inner()) = Some(data.clone());
                    }
                    Some(data)
                }
                // Part of a line: the rest comes with the next read.
                Ok(_) => None,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    None
                }
                Err(_) => break,
            };
            let mut clients = self.clients.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(data) = data {
                clients
                    .0
                    .retain(|client| client.try_send(data.clone()).is_ok());
            } else {
                clients.0.retain(|client| {
                    !matches!(
                        client.try_send("".into()),
                        Err(mpsc::TrySendError::Disconnected(_))
                    )
                });
            }
            if clients.0.is_empty() {
                clients.1 = false;
                return;
            }
        }
        // Ratspace went away: the pages connect again.
        let mut clients = self.clients.lock().unwrap_or_else(|p| p.into_inner());
        clients.0.clear();
        clients.1 = false;
    }
}

/// Workspace changes as server-sent events, until either side goes away.
fn events(mut stream: TcpStream, hub: &'static Hub) -> Result<()> {
    let (events, latest) = match hub.join() {
        Ok(joined) => joined,
        Err(error) => {
            return respond(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                "",
                format!("{error:#}").as_bytes(),
            );
        }
    };
    let _ = rustix::net::sockopt::set_socket_keepalive(&stream, true);
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nretry: 3000\n\ndata: {latest}\n\n"
    )?;
    stream.flush()?;
    let end = Instant::now() + STREAM_LIFETIME;
    while Instant::now() < end {
        match events.recv_timeout(Duration::from_secs(25)) {
            Ok(data) if data.is_empty() => continue,
            Ok(data) => write!(stream, "data: {data}\n\n")?,
            // Quiet: keep the connection alive through proxies.
            Err(RecvTimeoutError::Timeout) => write!(stream, ": ping\n\n")?,
            Err(RecvTimeoutError::Disconnected) => break,
        }
        stream.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_compare_in_full() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "abcd"));
    }

    #[test]
    fn private_addresses() {
        assert!(private("127.0.0.1".parse().unwrap()));
        assert!(private("100.64.0.10".parse().unwrap()));
        assert!(private("100.127.255.1".parse().unwrap()));
        assert!(!private("100.128.0.1".parse().unwrap()));
        assert!(!private("192.168.1.5".parse().unwrap()));
        assert!(private("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(!private("fd00::1".parse().unwrap()));
    }

    fn parse(bytes: &'static [u8]) -> Result<Request> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            let _ = stream.write_all(bytes);
            let _ = stream.shutdown(std::net::Shutdown::Write);
        });
        let (stream, _) = listener.accept().unwrap();
        let request = read_request(&stream);
        client.join().unwrap();
        request
    }

    #[test]
    fn requests_parse() {
        let request = parse(
            b"POST /api/call?x=1&code=t HTTP/1.1\r\nHost: a\r\nCookie: a=b; ratspace=tok\r\nContent-Length: 2\r\n\r\n{}",
        )
        .unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/api/call");
        assert_eq!(request.param("code"), Some("t"));
        assert_eq!(request.cookie("ratspace"), Some("tok"));
        assert_eq!(request.body, b"{}");
    }

    #[test]
    fn oversized_or_chunked_requests_fail() {
        static LONG: [u8; 20000] = [b'a'; 20000];
        assert!(parse(&LONG).is_err());
        assert!(parse(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").is_err());
        assert!(parse(b"POST / HTTP/1.1\r\nContent-Length: 999999\r\n\r\n").is_err());
    }
}
