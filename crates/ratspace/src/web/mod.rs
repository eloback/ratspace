//! `ratspace web`: a small web app for phones, to see desks and agents,
//! read a pane and type into it. It is a separate process that talks to
//! Ratspace over its API socket. It listens on one address (loopback by
//! default, meant to sit behind `tailscale serve` for HTTPS on a private
//! network), and every request needs the pairing token.
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde_json::{Value, json};

const PAGE: &str = include_str!("index.html");
const MAX_CONNECTIONS: usize = 32;
const MAX_HEADERS: usize = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;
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
    /// Print the pairing link: open it once on the phone.
    Url {
        /// The address the phone reaches, such as
        /// https://desktop.tailnet.ts.net.
        #[arg(long)]
        base: Option<String>,
    },
    /// Make a new token, unpairing every device.
    Revoke,
}

impl WebCommand {
    pub(crate) fn run(self) -> Result<()> {
        match self {
            Self::Serve { listen } => serve(listen),
            Self::Url { base } => {
                let token = token()?;
                let base = base.unwrap_or_else(|| "http://127.0.0.1:7681".into());
                println!("{}/pair?token={token}", base.trim_end_matches('/'));
                Ok(())
            }
            Self::Revoke => {
                let path = token_path()?;
                let _ = std::fs::remove_file(&path);
                token()?;
                println!("new token in {}; pair devices again", path.display());
                Ok(())
            }
        }
    }
}

fn token_path() -> Result<PathBuf> {
    let state = dirs::state_dir().context("find the state directory")?;
    Ok(state.join("ratspace").join("web-token"))
}

/// The pairing token, made on first use.
fn token() -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = token_path()?;
    if let Ok(token) = std::fs::read_to_string(&path) {
        let token = token.trim().to_owned();
        if token.len() >= 32 {
            return Ok(token);
        }
    }
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .context("read random bytes")?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("write {}", path.display()))?;
    file.write_all(token.as_bytes())?;
    Ok(token)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn serve(listen: SocketAddr) -> Result<()> {
    if listen.ip().is_unspecified() {
        bail!("listen on one address, not {listen}: the web app controls your terminals");
    }
    let token = Arc::new(token()?);
    let listener = TcpListener::bind(listen).with_context(|| format!("listen on {listen}"))?;
    eprintln!("ratspace web: listening on http://{listen}");
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let (token, open) = (token.clone(), open.clone());
        thread::spawn(move || {
            let _ = handle(stream, &token);
            open.fetch_sub(1, Ordering::AcqRel);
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

fn read_request(stream: &TcpStream) -> Result<Request> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut head = Vec::new();
    loop {
        let before = head.len();
        reader.read_until(b'\n', &mut head)?;
        if head.len() == before {
            bail!("connection closed");
        }
        if head.len() > MAX_HEADERS {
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
    let length: usize = request
        .header("content-length")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    if length > MAX_BODY {
        bail!("body too large");
    }
    request.body.resize(length, 0);
    reader.read_exact(&mut request.body)?;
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

fn handle(mut stream: TcpStream, token: &str) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let request = read_request(&stream)?;
    if request.method == "GET" && request.path == "/pair" {
        return match request.param("token") {
            Some(given) if same(given, token) => {
                // Secure when the phone came through HTTPS (tailscale serve).
                let secure = if request.header("x-forwarded-proto") == Some("https") {
                    "; Secure"
                } else {
                    ""
                };
                let cookie = format!(
                    "Set-Cookie: ratspace={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000{secure}\r\nLocation: /\r\n"
                );
                respond(
                    &mut stream,
                    "303 See Other",
                    "text/plain",
                    &cookie,
                    b"paired",
                )
            }
            _ => respond(
                &mut stream,
                "403 Forbidden",
                "text/plain",
                "",
                b"wrong token",
            ),
        };
    }
    let bearer = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "));
    let authorized = request
        .cookie("ratspace")
        .or(bearer)
        .is_some_and(|given| same(given, token));
    if !authorized {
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
        ("GET", path) if path.starts_with("/api/panes/") && path.ends_with("/screen") => {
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
        ("GET", "/api/events") => events(stream),
        _ => respond(&mut stream, "404 Not Found", "text/plain", "", b"not found"),
    }
}

/// Workspace changes as server-sent events, until either side goes away.
fn events(mut stream: TcpStream) -> Result<()> {
    let (first, mut reader) =
        ratspace_component::workspace::request(api()?, "events.subscribe", &json!({}))?;
    reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\ndata: {}\n\n",
        json!({"workspace": first["workspace"]})
    )?;
    stream.flush()?;
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                let event: Value = serde_json::from_str(&line).unwrap_or_default();
                write!(stream, "data: {}\n\n", event["params"])?;
            }
            // Quiet: keep the connection alive through proxies.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                write!(stream, ": ping\n\n")?;
            }
            Err(error) => return Err(error.into()),
        }
        stream.flush()?;
    }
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
    fn requests_parse() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let client = thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .write_all(b"POST /api/call?x=1&token=t HTTP/1.1\r\nHost: a\r\nCookie: a=b; ratspace=tok\r\nContent-Length: 2\r\n\r\n{}")
                .unwrap();
        });
        let (stream, _) = listener.accept().unwrap();
        let request = read_request(&stream).unwrap();
        client.join().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/api/call");
        assert_eq!(request.param("token"), Some("t"));
        assert_eq!(request.cookie("ratspace"), Some("tok"));
        assert_eq!(request.body, b"{}");
    }
}
