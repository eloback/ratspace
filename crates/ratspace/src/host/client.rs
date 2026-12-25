//! The compositor's side of the host: connections to host daemons, the
//! local one over its socket and remote ones over
//! `ssh machine ratspace host bridge`, shared by their terminals.
use std::{
    collections::HashMap,
    io::{BufWriter, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};

use super::protocol::{Frame, Message, TermSummary, VERSION, read_frame, write_frame};
use crate::config::MachineConfig;

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a machine whose daemon couldn't be reached is not tried again
/// for new terminals, which then fall back to plain SSH.
const FAILURE_MEMORY: Duration = Duration::from_secs(60);

pub(crate) enum Event {
    Data(Vec<u8>),
    /// The program exited, or another client took the terminal.
    Closed(Option<u32>),
    /// The connection to the daemon went away; the terminal may still run.
    Lost,
    /// A program in the terminal asked for a graphical app.
    Launch {
        argv: Vec<String>,
        cwd: String,
    },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TermInfo {
    pub foreground: Option<u32>,
    pub cwd: Option<String>,
    pub command: Option<String>,
}

/// Where a terminal's output goes. Unbounded: the daemon keeps what is in
/// flight within its window until the pane acknowledges it.
struct Sink {
    events: Sender<Event>,
    info: Arc<Mutex<TermInfo>>,
}

/// A request waiting for its answer, and the terminal it registers.
type Pending = (SyncSender<Message>, Option<Sink>);

/// What the send thread writes.
enum Out {
    Frame(Frame),
    /// Everything before it is written: tell the sender, and stop.
    Close(Sender<()>),
}

pub(crate) struct Connection {
    frames: Sender<Out>,
    alive: AtomicBool,
    next_req: AtomicU64,
    replies: Mutex<HashMap<u64, Pending>>,
    sinks: Mutex<HashMap<u64, Sink>>,
    /// The daemon's home directory, for titles of remote terminals.
    pub home: Option<String>,
    /// The daemon's run, which its terminal IDs belong to.
    pub instance: Option<String>,
    /// Requests that timed out, and whether each created a terminal.
    abandoned: Mutex<HashMap<u64, bool>>,
    /// The ssh process of a remote connection.
    child: Mutex<Option<Child>>,
    /// When it was last handed out, so an idle one isn't closed under a
    /// terminal about to open on it.
    used: Mutex<Instant>,
}

/// How long a connection to another machine stays open with no terminal.
const IDLE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Registry {
    connections: HashMap<Option<String>, Arc<Connection>>,
    /// Machines whose daemon couldn't be reached: when, and why.
    failures: HashMap<String, (Instant, String)>,
    /// Held while connecting to a machine, so its terminals share one
    /// connection attempt instead of starting one ssh each.
    connecting: HashMap<Option<String>, Arc<Mutex<()>>>,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// The connection to a machine's daemon (the local one for `None`),
/// opened, and the daemon started, on first use and after it went away.
pub(crate) fn connection(machine: Option<&MachineConfig>) -> Result<Arc<Connection>> {
    let key = machine.map(|m| m.name.clone());
    let live = |key: &Option<String>| {
        let connection = registry()
            .connections
            .get(key)
            .filter(|c| c.alive.load(Ordering::Acquire))
            .cloned()?;
        *connection.used.lock().unwrap_or_else(|p| p.into_inner()) = Instant::now();
        Some(connection)
    };
    if let Some(connection) = live(&key) {
        return Ok(connection);
    }
    let turn = registry()
        .connecting
        .entry(key.clone())
        .or_default()
        .clone();
    let _turn = turn.lock().unwrap_or_else(|p| p.into_inner());
    // Someone else may have connected meanwhile.
    if let Some(connection) = live(&key) {
        return Ok(connection);
    }
    // Others waiting for the same machine just failed with us.
    if let Some(machine) = machine
        && let Some((at, why)) = registry().failures.get(&machine.name)
        && at.elapsed() < Duration::from_secs(1)
    {
        bail!("{why}");
    }
    // Connect without holding the registry: ssh can take seconds.
    let connection = match machine {
        None => {
            let stream = super::connect_or_start()?;
            let reader = stream.try_clone()?;
            Connection::open(Box::new(reader), Box::new(stream), None, super::keep())?
        }
        Some(machine) => connect_remote(machine)?,
    };
    let mut registry = registry();
    if let Some(name) = &key {
        registry.failures.remove(name);
    }
    registry.connections.insert(key, connection.clone());
    Ok(connection)
}

/// Whether new terminals on `machine` should try its daemon.
pub(crate) fn worth_trying(machine: &MachineConfig) -> bool {
    registry()
        .failures
        .get(&machine.name)
        .is_none_or(|(at, _)| at.elapsed() >= FAILURE_MEMORY)
}

fn note_failure(machine: &MachineConfig, why: String) {
    registry()
        .failures
        .insert(machine.name.clone(), (Instant::now(), why));
}

fn connect_remote(machine: &MachineConfig) -> Result<Arc<Connection>> {
    let mut command = Command::new("ssh");
    command
        .args(&machine.ssh_args)
        // Never prompt: a terminal that needs a password or a new host key
        // falls back to plain ssh, where the user can answer.
        .args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5"])
        // Notice a dead link (a suspend, a network change) within 30 s.
        .args([
            "-o",
            "ServerAliveInterval=10",
            "-o",
            "ServerAliveCountMax=3",
        ])
        .arg(machine.destination())
        .arg("--")
        .arg(format!("{} host bridge", machine.remote_command()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("start ssh")?;
    let reader = child.stdout.take().context("ssh stdout")?;
    let writer = child.stdin.take().context("ssh stdin")?;
    // Keep ssh's last words for the error, and keep its stderr drained.
    let said = Arc::new(Mutex::new(String::new()));
    if let Some(mut stderr) = child.stderr.take() {
        let said = said.clone();
        thread::spawn(move || {
            let mut buffer = [0u8; 1024];
            while let Ok(count) = stderr.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                let mut said = said.lock().unwrap_or_else(|p| p.into_inner());
                said.push_str(&String::from_utf8_lossy(&buffer[..count]));
                if said.len() > 4096 {
                    let cut = said.len() - 2048;
                    let cut = (cut..said.len())
                        .find(|i| said.is_char_boundary(*i))
                        .unwrap_or(0);
                    said.drain(..cut);
                }
            }
        });
    }
    // Terminals on other machines survive a lost connection.
    match Connection::open(Box::new(reader), Box::new(writer), Some(child), true) {
        Ok(connection) => Ok(connection),
        Err(error) => {
            // Give the stderr thread a moment to read what ssh printed.
            thread::sleep(Duration::from_millis(50));
            let said = said.lock().unwrap_or_else(|p| p.into_inner()).clone();
            let last = said.lines().map(str::trim).rfind(|line| !line.is_empty());
            let error = match last {
                Some(line) => error.context(line.to_owned()),
                None => error,
            }
            .context(format!("reach the host daemon on {}", machine.name));
            note_failure(machine, format!("{error:#}"));
            Err(error)
        }
    }
}

/// Closes a connection to another machine once it has had no terminal for
/// `IDLE`: the bridge there ends with its ssh. Opening a terminal there
/// again connects again.
fn close_when_idle(connection: &Arc<Connection>) {
    let weak = Arc::downgrade(connection);
    thread::spawn(move || {
        thread::sleep(IDLE);
        let Some(connection) = weak.upgrade() else {
            return;
        };
        let idle = || {
            connection
                .sinks
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty()
                && connection
                    .replies
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_empty()
                && connection
                    .used
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .elapsed()
                    >= IDLE
        };
        {
            // Out of the registry first: nothing hands it out any more.
            let mut registry = registry();
            let Some(key) = registry
                .connections
                .iter()
                .find(|(_, c)| Arc::ptr_eq(c, &connection))
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            if !idle() {
                return;
            }
            registry.connections.remove(&key);
        }
        connection.alive.store(false, Ordering::Release);
        // What was queued (the last Detach or Kill) goes first, then ssh's
        // input closes and it ends on its own.
        let (tx, rx) = mpsc::channel();
        if connection.frames.send(Out::Close(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(2));
        }
        // Out of the lock: the compositor checks it when panes close.
        let child = connection
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let deadline = Instant::now() + Duration::from_secs(5);
        if let Some(mut child) = child {
            loop {
                match child.try_wait() {
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(50))
                    }
                    Ok(Some(_)) => break,
                    _ => {
                        reap(Some(child));
                        break;
                    }
                }
            }
        }
    });
}

/// Stops tracking a remote connection's ssh, reaping it.
fn reap(child: Option<Child>) {
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Tells every daemon this compositor is done with what it sent, and waits
/// briefly until it is written: the last Kill and Detach messages of a
/// shutdown reach the daemon.
pub(crate) fn shutdown() {
    let connections: Vec<_> = registry().connections.drain().map(|(_, c)| c).collect();
    let deadline = Instant::now() + Duration::from_secs(1);
    let done: Vec<_> = connections
        .iter()
        .filter_map(|connection| {
            let (tx, rx) = mpsc::channel();
            connection.frames.send(Out::Close(tx)).ok().map(|()| rx)
        })
        .collect();
    for rx in done {
        let _ = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
    // Give ssh until the deadline to pass the last messages on; it is
    // killed only after that.
    for connection in &connections {
        let mut child = connection.child.lock().unwrap_or_else(|p| p.into_inner());
        while let Some(running) = child.as_mut() {
            match running.try_wait() {
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(Some(_)) => {
                    child.take();
                }
                _ => break,
            }
        }
    }
}

/// Asks this machine's daemon to have the compositor showing `term` launch
/// a graphical app: what `ratspace launch` does on another machine.
pub(crate) fn request_launch(term: u64, argv: Vec<String>, cwd: String) -> Result<()> {
    let stream = std::os::unix::net::UnixStream::connect(super::server::socket_path())
        .context("connect to the host daemon")?;
    stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
    let mut reader = stream.try_clone()?;
    let mut writer = stream;
    let hello = Message::Hello {
        version: VERSION,
        keep: true,
        origin: None,
    };
    write_frame(&mut writer, &Frame::Message(hello))?;
    match read_frame(&mut reader)? {
        Some(Frame::Message(Message::Welcome { version, .. })) if version == VERSION => {}
        _ => bail!("the host daemon speaks another protocol"),
    }
    let launch = Message::Launch {
        req: 1,
        term,
        argv,
        cwd,
    };
    write_frame(&mut writer, &Frame::Message(launch))?;
    loop {
        match read_frame(&mut reader)? {
            Some(Frame::Message(Message::Done { req: 1 })) => return Ok(()),
            Some(Frame::Message(Message::Failed { req: 1, message })) => bail!(message),
            Some(_) => {}
            None => bail!("the host daemon went away"),
        }
    }
}

/// This compositor session's origin: a random ID kept in the state
/// directory, so a restarted Ratspace may hang up terminals of its last run.
fn origin() -> Option<String> {
    static ORIGIN: OnceLock<Option<String>> = OnceLock::new();
    ORIGIN
        .get_or_init(|| {
            use std::{io::Read, os::unix::fs::OpenOptionsExt};
            // A home shared between machines shares the file: the host
            // name tells them apart.
            let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
            let path = dirs::state_dir()?
                .join("ratspace")
                .join(format!("origin-{}", host.trim()));
            if let Ok(origin) = std::fs::read_to_string(&path)
                && origin.trim().len() >= 16
            {
                return Some(origin.trim().to_owned());
            }
            let mut bytes = [0u8; 16];
            std::fs::File::open("/dev/urandom")
                .and_then(|mut random| random.read_exact(&mut bytes))
                .ok()?;
            let origin: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            std::fs::create_dir_all(path.parent()?).ok()?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&path)
                .ok()?;
            std::io::Write::write_all(&mut file, origin.as_bytes()).ok()?;
            Some(origin)
        })
        .clone()
}

/// Hangs up the local daemon's detached terminals this compositor session
/// created.
pub(crate) fn kill_detached_local() {
    let Ok(connection) = connection(None) else {
        return;
    };
    let Ok(terms) = connection.list() else {
        return;
    };
    for term in terms.iter().filter(|t| !t.attached && t.mine) {
        eprintln!(
            "ratspace: hanging up terminal {} that no pane shows",
            term.term
        );
        connection.send(Frame::Message(Message::Kill { term: term.term }));
    }
}

/// Tells the local daemon whether this compositor's terminals outlive it.
pub(crate) fn update_keep(keep: bool) {
    let local = registry().connections.get(&None).cloned();
    if let Some(local) = local {
        local.send(Frame::Message(Message::Keep { keep }));
    }
}

impl Connection {
    pub(crate) fn open(
        mut reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        child: Option<Child>,
        keep: bool,
    ) -> Result<Arc<Self>> {
        let mut writer = BufWriter::new(writer);
        write_frame(
            &mut writer,
            &Frame::Message(Message::Hello {
                version: VERSION,
                keep,
                origin: origin(),
            }),
        )?;
        // A pipe has no read timeout: wait for the answer on a thread.
        let (answer, answered) = mpsc::channel();
        thread::spawn(move || {
            let frame = read_frame(&mut reader);
            let _ = answer.send((frame, reader));
        });
        let (frame, mut reader) = match answered.recv_timeout(REPLY_TIMEOUT + REPLY_TIMEOUT) {
            Ok(answer) => answer,
            Err(_) => {
                reap(child);
                bail!("the host daemon didn't answer")
            }
        };
        let (home, instance) = match frame {
            Ok(Some(Frame::Message(Message::Welcome {
                version,
                home,
                instance,
                ..
            }))) if version == VERSION => (home, instance),
            Ok(Some(Frame::Message(Message::Welcome { version, .. }))) => {
                reap(child);
                bail!(
                    "the host daemon speaks protocol {version}, not {VERSION}; restart it with 'ratspace host stop'"
                )
            }
            _ => {
                reap(child);
                bail!("the host daemon didn't answer")
            }
        };
        let (frames, queue) = mpsc::channel::<Out>();
        let connection = Arc::new(Self {
            frames,
            alive: AtomicBool::new(true),
            next_req: AtomicU64::new(1),
            replies: Mutex::default(),
            sinks: Mutex::default(),
            home,
            instance,
            abandoned: Mutex::default(),
            child: Mutex::new(child),
            used: Mutex::new(Instant::now()),
        });
        thread::Builder::new()
            .name("ratspace-host-send".into())
            .spawn(move || {
                for out in queue {
                    match out {
                        Out::Frame(frame) => {
                            if write_frame(&mut writer, &frame).is_err() {
                                break;
                            }
                        }
                        Out::Close(done) => {
                            let _ = writer.flush();
                            // Closes ssh's input: it sends what it has, and ends.
                            drop(writer);
                            let _ = done.send(());
                            return;
                        }
                    }
                }
            })?;
        let weak = Arc::downgrade(&connection);
        thread::Builder::new()
            .name("ratspace-host-receive".into())
            .spawn(move || {
                while let Ok(Some(frame)) = read_frame(&mut reader) {
                    let Some(connection) = weak.upgrade() else {
                        return;
                    };
                    connection.dispatch(frame);
                }
                if let Some(connection) = weak.upgrade() {
                    connection.lost();
                }
            })?;
        Ok(connection)
    }

    fn lost(&self) {
        self.alive.store(false, Ordering::Release);
        self.replies.lock().unwrap().clear();
        self.abandoned.lock().unwrap().clear();
        let sinks: Vec<_> = self.sinks.lock().unwrap().drain().collect();
        for (_, sink) in sinks {
            let _ = sink.events.send(Event::Lost);
        }
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn dispatch(&self, frame: Frame) {
        let sinks = || self.sinks.lock().unwrap_or_else(|p| p.into_inner());
        match frame {
            Frame::Output(term, bytes) => {
                // Wait for a busy pane without holding the table.
                let events = sinks().get(&term).map(|sink| sink.events.clone());
                let unread = match events {
                    Some(events) => events.send(Event::Data(bytes)).err().map(|e| match e.0 {
                        Event::Data(bytes) => bytes.len(),
                        _ => 0,
                    }),
                    None => Some(bytes.len()),
                };
                if let Some(bytes) = unread {
                    // Nobody reads it: don't hold the terminal up.
                    let bytes = bytes as u64;
                    self.send(Frame::Message(Message::Ack { term, bytes }));
                }
            }
            Frame::Input(..) => {}
            Frame::Message(message) => match message {
                Message::Ready { req, term, .. } => {
                    // Register the terminal before reading its first output.
                    let mut replies = self.replies.lock().unwrap();
                    let pending = replies.remove(&req);
                    let abandoned = match pending {
                        Some(_) => None,
                        None => self.abandoned.lock().unwrap().remove(&req),
                    };
                    drop(replies);
                    if let Some((reply, sink)) = pending {
                        if let Some(sink) = sink {
                            sinks().insert(term, sink);
                        }
                        let _ = reply.send(message);
                    } else if let Some(created) = abandoned {
                        // Nobody waits for it any more: don't leave it behind.
                        self.send(Frame::Message(if created {
                            Message::Kill { term }
                        } else {
                            Message::Detach { term }
                        }));
                    }
                }
                Message::Launch {
                    term, argv, cwd, ..
                } => {
                    let events = sinks().get(&term).map(|sink| sink.events.clone());
                    if let Some(events) = events {
                        let _ = events.send(Event::Launch { argv, cwd });
                    }
                }
                Message::Failed { req, .. }
                | Message::Terms { req, .. }
                | Message::Done { req } => {
                    if let Some((reply, _)) = self.replies.lock().unwrap().remove(&req) {
                        let _ = reply.send(message);
                    } else {
                        self.abandoned.lock().unwrap().remove(&req);
                    }
                }
                Message::Exited { term, code } => {
                    let sink = sinks().remove(&term);
                    if let Some(sink) = sink {
                        let _ = sink.events.send(Event::Closed(code));
                    }
                }
                Message::Detached { term } => {
                    let sink = sinks().remove(&term);
                    if let Some(sink) = sink {
                        let _ = sink.events.send(Event::Closed(None));
                    }
                }
                Message::Info {
                    term,
                    foreground,
                    cwd,
                    command,
                } => {
                    if let Some(sink) = sinks().get(&term) {
                        *sink.info.lock().unwrap() = TermInfo {
                            foreground,
                            cwd,
                            command,
                        };
                    }
                }
                _ => {}
            },
        }
    }

    fn send(&self, frame: Frame) -> bool {
        self.alive.load(Ordering::Acquire) && self.frames.send(Out::Frame(frame)).is_ok()
    }

    fn request(&self, build: impl FnOnce(u64) -> Message, sink: Option<Sink>) -> Result<Message> {
        let req = self.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        self.replies.lock().unwrap().insert(req, (tx, sink));
        let message = build(req);
        let creates = matches!(message, Message::Create { .. });
        if !self.send(Frame::Message(message)) {
            self.replies.lock().unwrap().remove(&req);
            bail!("the host daemon is unavailable");
        }
        match rx.recv_timeout(REPLY_TIMEOUT) {
            Ok(message) => Ok(message),
            Err(RecvTimeoutError::Timeout) => {
                // Under the table's lock, as `dispatch` looks at both.
                let mut replies = self.replies.lock().unwrap();
                if replies.remove(&req).is_some() {
                    self.abandoned.lock().unwrap().insert(req, creates);
                    bail!("the host daemon didn't answer")
                }
                drop(replies);
                // The answer is being handed over right now: it is sent, or
                // its sender dropped, at once.
                rx.recv().map_err(|_| anyhow!("the host daemon went away"))
            }
            Err(RecvTimeoutError::Disconnected) => bail!("the host daemon went away"),
        }
    }

    pub(crate) fn list(&self) -> Result<Vec<TermSummary>> {
        match self.request(|req| Message::List { req }, None)? {
            Message::Terms { terms, .. } => Ok(terms),
            _ => Err(anyhow!("unexpected answer")),
        }
    }

    fn open_term(
        self: &Arc<Self>,
        repaint: bool,
        message: impl FnOnce(u64) -> Message,
    ) -> Result<Live> {
        let (events, output) = mpsc::channel();
        let info = Arc::new(Mutex::new(TermInfo::default()));
        let sink = Sink {
            events,
            info: info.clone(),
        };
        match self.request(message, Some(sink))? {
            Message::Ready { term, pid, .. } => Ok(Live {
                connection: self.clone(),
                term,
                pid,
                output,
                info,
                repaint,
            }),
            Message::Failed { message, .. } => Err(anyhow!(message)),
            _ => Err(anyhow!("unexpected answer")),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        reap(self.child.get_mut().unwrap().take());
    }
}

/// An attached terminal on one connection.
struct Live {
    connection: Arc<Connection>,
    term: u64,
    pid: Option<u32>,
    output: Receiver<Event>,
    info: Arc<Mutex<TermInfo>>,
    /// Attached to a running terminal: its first output is the repaint.
    repaint: bool,
}

impl Live {
    /// Lets go of the terminal: hangs it up, or leaves it running.
    fn release(&self, kill: bool) {
        let term = self.term;
        self.connection.send(Frame::Message(if kill {
            Message::Kill { term }
        } else {
            Message::Detach { term }
        }));
        let none_left = {
            let mut sinks = self.connection.sinks.lock().unwrap();
            sinks.remove(&term);
            sinks.is_empty()
        };
        let remote = self.connection.child.lock().unwrap().is_some();
        if none_left && remote {
            close_when_idle(&self.connection);
        }
    }
}

/// What a connection attempt finishing after its pane let go does with
/// the terminal it got.
const KEEP_GOING: u8 = 0;
const LET_GO: u8 = 1;
const HANG_UP: u8 = 2;

/// What to start when there is no terminal to attach to.
#[derive(Clone)]
struct Create {
    argv: Vec<String>,
    cwd: String,
    env: HashMap<String, String>,
}

enum Link {
    Live(Live),
    /// Connecting in the background: at first, after the connection went
    /// away, or while the machine is unreachable.
    Waiting {
        retry_at: Instant,
        delay: Duration,
        attempt: Option<Receiver<Result<Live>>>,
        told: bool,
    },
    Closed,
}

/// What polling a hosted terminal found.
pub(crate) enum HostedPoll {
    Data(Vec<u8>),
    Empty,
    Closed,
    /// The first connection failed: the caller may start the terminal
    /// another way.
    Unreachable(anyhow::Error),
}

/// A terminal a host daemon runs, as a pane sees it.
pub(crate) struct HostedPty {
    machine: Option<MachineConfig>,
    term: Option<u64>,
    pid: Option<u32>,
    size: (u16, u16),
    link: Link,
    create: Option<Create>,
    /// Whether it was ever attached; a terminal gone after that has exited.
    attached: bool,
    /// Whether a machine that can't be reached is retried, rather than
    /// reported so the caller can start the terminal another way.
    retry: bool,
    /// Set once the pane lets go, for an attempt still connecting.
    /// Held while a connection attempt hands its terminal over, so a pane
    /// letting go meanwhile either gets it or has the attempt release it.
    cancel: Arc<Mutex<u8>>,
    /// The next output is a repaint, and whether the last one was.
    repainting: bool,
    replayed: bool,
    /// Apps programs in the terminal asked for: argv and directory.
    launches: Vec<(Vec<String>, String)>,
    /// Input typed before the terminal was attached.
    pending: Vec<u8>,
    code: Option<u32>,
    info: TermInfo,
    home: Option<String>,
    /// The daemon run `term` belongs to.
    instance: Option<String>,
}

fn waiting() -> Link {
    Link::Waiting {
        retry_at: Instant::now(),
        delay: Duration::from_secs(1),
        attempt: None,
        told: false,
    }
}

/// Whether an attach failed because the terminal is gone, not the daemon.
fn gone(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    text.contains("no such terminal") || text.contains("program exited")
}

impl HostedPty {
    /// Starts a terminal on the local daemon.
    pub(crate) fn create_local(
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let create = Create { argv, cwd, env };
        let live = open(None, None, None, Some(&create), true, (cols, rows))
            .context("start a terminal on the host")?;
        Ok(Self::live(None, live, (cols, rows)))
    }

    /// Attaches to a terminal of the local daemon, of its run `instance`.
    pub(crate) fn attach_local(
        term: u64,
        instance: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let live = open(None, Some(term), instance, None, false, (cols, rows))?;
        Ok(Self::live(None, live, (cols, rows)))
    }

    /// A terminal on another machine, connected in the background: attached
    /// to `term` if given (and still there), else started. With `retry`, a
    /// machine that can't be reached is tried again until it can.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn remote(
        machine: &MachineConfig,
        term: Option<u64>,
        instance: Option<String>,
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        cols: u16,
        rows: u16,
        retry: bool,
    ) -> Self {
        Self {
            machine: Some(machine.clone()),
            term,
            pid: None,
            size: (cols.max(1), rows.max(1)),
            link: waiting(),
            create: Some(Create { argv, cwd, env }),
            attached: false,
            // A restored terminal waits for its machine instead of falling back.
            retry: retry || term.is_some(),
            cancel: Arc::default(),
            repainting: false,
            replayed: false,
            launches: Vec::new(),
            pending: Vec::new(),
            code: None,
            info: TermInfo::default(),
            home: None,
            instance,
        }
    }

    fn live(machine: Option<&MachineConfig>, live: Live, size: (u16, u16)) -> Self {
        let repainting = live.repaint;
        Self {
            machine: machine.cloned(),
            term: Some(live.term),
            pid: live.pid,
            size,
            home: live.connection.home.clone(),
            instance: live.connection.instance.clone(),
            link: Link::Live(live),
            create: None,
            attached: true,
            retry: true,
            cancel: Arc::default(),
            repainting,
            replayed: false,
            launches: Vec::new(),
            pending: Vec::new(),
            code: None,
            info: TermInfo::default(),
        }
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        self.size
    }

    /// The daemon run the terminal belongs to.
    pub(crate) fn instance(&self) -> Option<&str> {
        self.instance.as_deref()
    }

    /// The daemon's terminal, once known.
    pub(crate) fn term(&self) -> Option<u64> {
        self.term
    }

    /// The machine the terminal runs on; `None` is this one.
    pub(crate) fn machine(&self) -> Option<&str> {
        self.machine.as_ref().map(|m| m.name.as_str())
    }

    /// The program's process ID, on this machine only.
    pub(crate) fn process_id(&self) -> Option<u32> {
        self.pid.filter(|_| self.machine.is_none())
    }

    pub(crate) fn foreground_pid(&self) -> Option<u32> {
        self.info.foreground.filter(|_| self.machine.is_none())
    }

    /// What runs in the terminal, as its daemon last reported it.
    pub(crate) fn info(&self) -> &TermInfo {
        &self.info
    }

    /// The daemon's home directory.
    pub(crate) fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        match &self.link {
            Link::Live(live) => {
                for chunk in bytes.chunks(256 * 1024) {
                    live.connection
                        .send(Frame::Input(live.term, chunk.to_vec()));
                }
            }
            // Keep what is typed while first connecting, within reason.
            Link::Waiting { .. } if !self.attached => {
                let room = (64 * 1024usize).saturating_sub(self.pending.len());
                self.pending
                    .extend_from_slice(&bytes[..bytes.len().min(room)]);
            }
            _ => {}
        }
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        self.size = (cols.max(1), rows.max(1));
        if let Link::Live(live) = &self.link {
            live.connection.send(Frame::Message(Message::Resize {
                term: live.term,
                cols: self.size.0,
                rows: self.size.1,
            }));
        }
    }

    fn name(&self) -> &str {
        self.machine
            .as_ref()
            .map_or("the host daemon", |m| m.name.as_str())
    }

    /// Apps programs in the terminal asked for since the last call.
    pub(crate) fn take_launches(&mut self) -> Vec<(Vec<String>, String)> {
        std::mem::take(&mut self.launches)
    }

    /// Whether the output the last poll returned was a repaint of what the
    /// terminal already showed, rather than new output.
    pub(crate) fn replayed(&self) -> bool {
        self.replayed
    }

    pub(crate) fn poll(&mut self) -> HostedPoll {
        self.replayed = false;
        match &mut self.link {
            Link::Closed => HostedPoll::Closed,
            Link::Live(live) => {
                self.info = live.info.lock().unwrap().clone();
                match live.output.try_recv() {
                    Ok(Event::Data(bytes)) => {
                        live.connection.send(Frame::Message(Message::Ack {
                            term: live.term,
                            bytes: bytes.len() as u64,
                        }));
                        self.replayed = std::mem::take(&mut self.repainting);
                        HostedPoll::Data(bytes)
                    }
                    Ok(Event::Launch { argv, cwd }) => {
                        if self.launches.len() < 16 {
                            self.launches.push((argv, cwd));
                        }
                        HostedPoll::Empty
                    }
                    Ok(Event::Closed(code)) => {
                        self.code = code;
                        self.link = Link::Closed;
                        HostedPoll::Closed
                    }
                    Err(TryRecvError::Empty) => HostedPoll::Empty,
                    Ok(Event::Lost) | Err(TryRecvError::Disconnected) => {
                        let notice = format!(
                            "\r\n\x1b[0;2m[ratspace] lost the connection to {}; reconnecting…\x1b[0m\r\n",
                            self.name()
                        );
                        self.link = waiting();
                        if let Link::Waiting { told, .. } = &mut self.link {
                            *told = true;
                        }
                        HostedPoll::Data(notice.into_bytes())
                    }
                }
            }
            Link::Waiting {
                retry_at,
                delay,
                attempt,
                told,
            } => {
                if let Some(pending) = attempt {
                    match pending.try_recv() {
                        Ok(Ok(live)) => {
                            self.term = Some(live.term);
                            self.pid = live.pid;
                            self.home = live.connection.home.clone();
                            self.instance = live.connection.instance.clone();
                            self.attached = true;
                            self.repainting = live.repaint;
                            if !self.pending.is_empty() {
                                live.connection.send(Frame::Input(
                                    live.term,
                                    std::mem::take(&mut self.pending),
                                ));
                            }
                            live.connection.send(Frame::Message(Message::Resize {
                                term: live.term,
                                cols: self.size.0,
                                rows: self.size.1,
                            }));
                            self.link = Link::Live(live);
                            return HostedPoll::Empty;
                        }
                        // Gone after it was attached here: it exited meanwhile.
                        Ok(Err(error))
                            if gone(&error) && (self.create.is_none() || self.attached) =>
                        {
                            self.link = Link::Closed;
                            return HostedPoll::Closed;
                        }
                        Ok(Err(error)) if !self.attached && !self.retry => {
                            self.link = Link::Closed;
                            return HostedPoll::Unreachable(error);
                        }
                        Ok(Err(error)) => {
                            *attempt = None;
                            *retry_at = Instant::now() + *delay;
                            *delay = (*delay * 2).min(Duration::from_secs(30));
                            if !*told {
                                *told = true;
                                let notice = format!(
                                    "\r\n\x1b[0;2m[ratspace] can't reach {}: {error:#}; retrying…\x1b[0m\r\n",
                                    self.machine
                                        .as_ref()
                                        .map_or("the host daemon", |m| m.name.as_str())
                                );
                                return HostedPoll::Data(notice.into_bytes());
                            }
                        }
                        Err(TryRecvError::Empty) => {}
                        Err(TryRecvError::Disconnected) => *attempt = None,
                    }
                    return HostedPoll::Empty;
                }
                if Instant::now() >= *retry_at {
                    let (tx, rx) = mpsc::channel();
                    let machine = self.machine.clone();
                    let (term, size, create) = (self.term, self.size, self.create.clone());
                    let instance = self.instance.clone();
                    // Once attached here, a terminal that is gone has exited:
                    // don't start its program again.
                    let restart = !self.attached;
                    let cancel = self.cancel.clone();
                    thread::spawn(move || {
                        let result = open(
                            machine.as_ref(),
                            term,
                            instance.as_deref(),
                            create.as_ref(),
                            restart,
                            size,
                        );
                        // The pane let go meanwhile: don't leave the terminal behind.
                        let cancel = cancel.lock().unwrap_or_else(|p| p.into_inner());
                        let unclaimed = match *cancel {
                            KEEP_GOING => match tx.send(result) {
                                Err(mpsc::SendError(Ok(live))) => Some(live),
                                _ => None,
                            },
                            _ => result.ok(),
                        };
                        if let Some(live) = unclaimed {
                            live.release(*cancel == HANG_UP);
                        }
                    });
                    *attempt = Some(rx);
                }
                HostedPoll::Empty
            }
        }
    }

    pub(crate) fn exit_code(&self) -> u32 {
        self.code.unwrap_or(0)
    }

    /// Hangs up the terminal's program. It stays attached, so the daemon
    /// forgets it once it exits.
    pub(crate) fn kill(mut self) {
        self.let_go(true);
        self.link = Link::Closed;
    }

    /// Detaches from the terminal, or hangs it up, including one a
    /// connection attempt is handing over right now.
    fn let_go(&mut self, kill: bool) {
        let mut cancel = self.cancel.lock().unwrap_or_else(|p| p.into_inner());
        if *cancel == KEEP_GOING || kill {
            *cancel = if kill { HANG_UP } else { LET_GO };
        }
        let kill = *cancel == HANG_UP;
        match &self.link {
            Link::Live(live) => live.release(kill),
            Link::Waiting {
                attempt: Some(attempt),
                ..
            } => {
                if let Ok(Ok(live)) = attempt.try_recv() {
                    live.release(kill);
                }
            }
            _ => {}
        }
    }
}

/// Attaches to `term`, or, without one, starts `create`. A terminal of
/// another daemon run than `instance` is gone (the daemon or its machine
/// restarted), and is started again; one that is gone from this run is
/// started again only with `restart`.
fn open(
    machine: Option<&MachineConfig>,
    term: Option<u64>,
    instance: Option<&str>,
    create: Option<&Create>,
    restart: bool,
    (cols, rows): (u16, u16),
) -> Result<Live> {
    let connection = connection(machine)?;
    let same_run = instance.is_some() && connection.instance.as_deref() == instance;
    if let Some(term) = term.filter(|_| same_run) {
        match connection.open_term(true, |req| Message::Attach {
            req,
            term,
            cols,
            rows,
        }) {
            Ok(live) => return Ok(live),
            Err(error) if gone(&error) && create.is_some() && restart => {}
            Err(error) => return Err(error),
        }
    }
    let create = create.context("no such terminal")?.clone();
    connection.open_term(false, |req| Message::Create {
        req,
        argv: create.argv,
        cwd: create.cwd,
        env: create.env,
        cols,
        rows,
    })
}

impl Drop for HostedPty {
    /// A pane dropped without being closed leaves its program running, for
    /// a restored session; without session restore, it hangs up.
    fn drop(&mut self) {
        self.let_go(!super::keep());
    }
}
