//! Local socket transport. The compositor owns and executes all requests.
use super::{Request, Response};
use anyhow::{Context, Result};
use serde_json::Value;
use smithay::reexports::calloop::{
    EventLoop, Interest, Mode, PostAction, channel, generic::Generic,
};
use std::{
    fs::{self, DirBuilder, Permissions},
    io::{BufRead, BufReader, BufWriter, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{Arc, Weak, mpsc},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_REQUEST: u64 = 64 * 1024;
const MAX_CONNECTIONS: usize = 16;

pub(crate) struct Message {
    pub request: Request,
    pub reply: mpsc::SyncSender<Response>,
    pub subscription: Option<Subscriber>,
}

pub(crate) struct Subscriber {
    pub events: mpsc::SyncSender<Arc<Value>>,
    pub alive: Weak<()>,
}

pub(crate) struct Server {
    path: PathBuf,
    directory: PathBuf,
}

impl Server {
    pub fn start<D: 'static>(
        event_loop: &EventLoop<'static, D>,
        sender: channel::Sender<Message>,
    ) -> Result<Self> {
        let root = super::runtime_dir();
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = root.join(format!("ratspace-{}-{nonce:x}", std::process::id()));
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .context("create API socket directory")?;
        let server = Self {
            path: directory.join("api.sock"),
            directory,
        };
        let listener = UnixListener::bind(&server.path).context("bind API socket")?;
        fs::set_permissions(&server.path, Permissions::from_mode(0o600))
            .context("protect API socket")?;
        listener.set_nonblocking(true)?;
        // Each worker holds one reference for the lifetime of its connection.
        let clients = Arc::new(());
        event_loop
            .handle()
            .insert_source(
                Generic::new(listener, Interest::READ, Mode::Level),
                move |_, listener, _| {
                    match listener.accept() {
                        Ok((stream, _)) if Arc::strong_count(&clients) <= MAX_CONNECTIONS => {
                            let client = clients.clone();
                            let sender = sender.clone();
                            if let Err(error) = thread::Builder::new()
                                .name("ratspace-api-client".into())
                                .spawn(move || {
                                    let _ = serve(stream, sender);
                                    drop(client);
                                })
                            {
                                eprintln!("ratspace: start API worker: {error}");
                            }
                        }
                        Ok(_) => {}
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                            ) => {}
                        Err(error) => eprintln!("ratspace: accept API connection: {error}"),
                    }
                    Ok(PostAction::Continue)
                },
            )
            .context("register API socket")?;
        Ok(server)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.directory);
    }
}

fn serve(stream: UnixStream, sender: channel::Sender<Message>) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut line = Vec::new();
    BufReader::new((&stream).take(MAX_REQUEST + 1)).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(());
    }
    let request = if line.len() as u64 > MAX_REQUEST {
        Err(Response::error(Value::Null, -32600, "request too large"))
    } else {
        match serde_json::from_slice::<Value>(&line) {
            Ok(value) => serde_json::from_value::<Request>(value)
                .map_err(|_| Response::error(Value::Null, -32600, "invalid request")),
            Err(_) => Err(Response::error(Value::Null, -32700, "invalid JSON")),
        }
    };
    let mut events = None;
    let mut subscription_alive = None;
    let response = match request {
        Ok(request)
            if !(request.id.is_null() || request.id.is_string() || request.id.is_number()) =>
        {
            Response::error(Value::Null, -32600, "invalid request id")
        }
        Ok(request)
            if request.jsonrpc != "2.0"
                || !(request.params.is_null() || request.params.is_object()) =>
        {
            Response::error(
                request.id,
                -32600,
                "expected a JSON-RPC 2.0 request with object params",
            )
        }
        Ok(request) => {
            let (reply, receiver) = mpsc::sync_channel(1);
            let subscription = if request.method == "events.subscribe" {
                let (sender, receiver) = mpsc::sync_channel(16);
                let alive = Arc::new(());
                let weak = Arc::downgrade(&alive);
                events = Some(receiver);
                subscription_alive = Some(alive);
                Some(Subscriber {
                    events: sender,
                    alive: weak,
                })
            } else {
                None
            };
            sender
                .send(Message {
                    request,
                    reply,
                    subscription,
                })
                .map_err(|_| anyhow::anyhow!("compositor unavailable"))?;
            receiver
                .recv_timeout(Duration::from_secs(5))
                .context("compositor did not respond")?
        }
        Err(response) => response,
    };
    let mut writer = BufWriter::new(&stream);
    serde_json::to_writer(&mut writer, &response)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    if response.error.is_none()
        && let Some(events) = events
    {
        stream.set_read_timeout(Some(Duration::from_millis(1)))?;
        loop {
            match events.recv_timeout(Duration::from_millis(250)) {
                Ok(event) => {
                    serde_json::to_writer(&mut writer, event.as_ref())?;
                    writer.write_all(b"\n")?;
                    writer.flush()?;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let mut byte = [0];
                    match (&stream).read(&mut byte) {
                        Ok(_) => break,
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) => {}
                        Err(_) => break,
                    }
                }
            }
        }
    }
    drop(subscription_alive);
    Ok(())
}
