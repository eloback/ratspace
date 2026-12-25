//! The host daemon: owns terminals so they outlive the compositor. One runs
//! per user and machine, started on demand, and exits once it has no
//! terminals and no clients.
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, DirBuilder, File, Permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use smithay::reexports::rustix::fs::{FlockOperation, flock};

use super::protocol::{Frame, Message, TermSummary, VERSION, read_frame, write_frame};
use crate::terminal::Terminal;

const IDLE_EXIT: Duration = Duration::from_secs(30);
const CLIENT_QUEUE: usize = 4096;
const INPUT_QUEUE: usize = 1024;

struct Term {
    master: Box<dyn MasterPty + Send>,
    input: SyncSender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pid: Option<u32>,
    terminal: Terminal,
    owner: Option<u64>,
    exited: Option<Option<u32>>,
    info: (Option<u32>, Option<String>, Option<String>),
}

#[derive(Default)]
struct Daemon {
    terms: BTreeMap<u64, Term>,
    next_term: u64,
    clients: HashMap<u64, SyncSender<Frame>>,
    next_client: u64,
    idle_since: Option<Instant>,
}

type Shared = Arc<Mutex<Daemon>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Daemon> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Daemon {
    /// Queues a frame for a client. A client that falls this far behind is
    /// cut off: it reattaches and is repainted, which loses nothing.
    fn send(&mut self, client: u64, frame: Frame) {
        let Some(tx) = self.clients.get(&client) else {
            return;
        };
        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) = tx.try_send(frame) {
            self.drop_client(client);
        }
    }

    fn drop_client(&mut self, client: u64) {
        self.clients.remove(&client);
        for term in self.terms.values_mut() {
            if term.owner == Some(client) {
                term.owner = None;
            }
        }
        self.terms
            .retain(|_, term| term.exited.is_none() || term.owner.is_some());
    }
}

/// The directory of the daemon's socket and lock.
pub(crate) fn directory() -> PathBuf {
    crate::api::runtime_dir().join("ratspace-host")
}

pub(crate) fn socket_path() -> PathBuf {
    directory().join("host.sock")
}

/// Runs the daemon until it is idle. Returns at once if one already runs.
pub(crate) fn serve() -> Result<()> {
    let directory = directory();
    match DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).context("create the host directory"),
    }
    fs::set_permissions(&directory, Permissions::from_mode(0o700))?;
    let lock_file = File::create(directory.join("host.lock")).context("open the host lock")?;
    if flock(&lock_file, FlockOperation::NonBlockingLockExclusive).is_err() {
        return Ok(());
    }
    fs::write(directory.join("host.pid"), std::process::id().to_string())?;
    let path = socket_path();
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).context("bind the host socket")?;
    fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    let shared: Shared = Arc::default();
    lock(&shared).idle_since = Some(Instant::now());
    {
        let shared = shared.clone();
        let path = path.clone();
        thread::Builder::new()
            .name("ratspace-host-info".into())
            .spawn(move || watch(shared, &path, lock_file))?;
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = shared.clone();
        let _ = thread::Builder::new()
            .name("ratspace-host-client".into())
            .spawn(move || {
                if let Err(error) = serve_client(&shared, stream) {
                    eprintln!("ratspace host: client: {error:#}");
                }
            });
    }
    Ok(())
}

/// Reports what runs in each attached terminal, and stops the daemon once
/// it has been idle for a while.
fn watch(shared: Shared, path: &Path, _lock: File) {
    loop {
        thread::sleep(Duration::from_millis(500));
        let mut daemon = lock(&shared);
        if daemon.terms.is_empty() && daemon.clients.is_empty() {
            let since = *daemon.idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= IDLE_EXIT {
                let _ = fs::remove_file(path);
                std::process::exit(0);
            }
        } else {
            daemon.idle_since = None;
        }
        let mut updates = Vec::new();
        for (&id, term) in &mut daemon.terms {
            let (Some(owner), None) = (term.owner, term.exited) else {
                continue;
            };
            let info = inspect(term);
            if info != term.info {
                term.info = info.clone();
                updates.push((owner, id, info));
            }
        }
        for (owner, term, (foreground, cwd, command)) in updates {
            daemon.send(
                owner,
                Frame::Message(Message::Info {
                    term,
                    foreground,
                    cwd,
                    command,
                }),
            );
        }
    }
}

fn inspect(term: &Term) -> (Option<u32>, Option<String>, Option<String>) {
    let foreground = term
        .master
        .process_group_leader()
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0);
    let pid = foreground.or(term.pid);
    let cwd = pid
        .and_then(|pid| fs::read_link(format!("/proc/{pid}/cwd")).ok())
        .map(|cwd| cwd.to_string_lossy().into_owned());
    let command = foreground
        .filter(|pid| Some(*pid) != term.pid)
        .and_then(|pid| fs::read_to_string(format!("/proc/{pid}/comm")).ok())
        .map(|comm| comm.trim().to_owned());
    (foreground, cwd, command)
}

fn serve_client(shared: &Shared, stream: UnixStream) -> Result<()> {
    let mut reader = stream.try_clone()?;
    let mut writer = io::BufWriter::new(stream);
    let (tx, rx) = mpsc::sync_channel::<Frame>(CLIENT_QUEUE);
    let id = {
        let mut daemon = lock(shared);
        daemon.next_client += 1;
        let id = daemon.next_client;
        daemon.clients.insert(id, tx);
        id
    };
    let writer_thread = thread::Builder::new()
        .name("ratspace-host-writer".into())
        .spawn(move || {
            for frame in rx {
                if write_frame(&mut writer, &frame).is_err() {
                    break;
                }
            }
        })?;
    let result = (|| -> Result<()> {
        while let Some(frame) = read_frame(&mut reader)? {
            handle(shared, id, frame)?;
        }
        Ok(())
    })();
    lock(shared).drop_client(id);
    let _ = writer_thread.join();
    result
}

fn handle(shared: &Shared, client: u64, frame: Frame) -> Result<()> {
    let mut daemon = lock(shared);
    match frame {
        Frame::Input(term, bytes) => {
            if let Some(term) = daemon.terms.get(&term).filter(|t| t.owner == Some(client)) {
                // Input past the queue's capacity is dropped, as a local
                // terminal drops input past its own.
                let _ = term.input.try_send(bytes);
            }
        }
        Frame::Output(..) => anyhow::bail!("clients don't send output"),
        Frame::Message(message) => match message {
            Message::Hello { .. } => {
                let host = hostname();
                daemon.send(
                    client,
                    Frame::Message(Message::Welcome {
                        version: VERSION,
                        host,
                        home: dirs::home_dir().map(|home| home.to_string_lossy().into_owned()),
                    }),
                );
            }
            Message::Create {
                req,
                argv,
                cwd,
                env,
                cols,
                rows,
            } => {
                let reply = match spawn(shared, &mut daemon, client, &argv, &cwd, &env, cols, rows)
                {
                    Ok((term, pid)) => Message::Ready { req, term, pid },
                    Err(error) => Message::Failed {
                        req,
                        message: format!("{error:#}"),
                    },
                };
                daemon.send(client, Frame::Message(reply));
            }
            Message::Attach {
                req,
                term,
                cols,
                rows,
            } => {
                let reply = attach(&mut daemon, client, term, cols, rows);
                match reply {
                    Ok((pid, repaint)) => {
                        daemon.send(client, Frame::Message(Message::Ready { req, term, pid }));
                        daemon.send(client, Frame::Output(term, repaint));
                    }
                    Err(message) => {
                        daemon.send(client, Frame::Message(Message::Failed { req, message }));
                    }
                }
            }
            Message::Resize { term, cols, rows } => {
                if let Some(term) = daemon
                    .terms
                    .get_mut(&term)
                    .filter(|t| t.owner == Some(client))
                {
                    resize(term, cols, rows);
                }
            }
            Message::Kill { term } => {
                if let Some(term) = daemon
                    .terms
                    .get_mut(&term)
                    .filter(|t| t.owner == Some(client))
                {
                    let _ = term.killer.kill();
                }
            }
            Message::Detach { term } => {
                if let Some(term) = daemon
                    .terms
                    .get_mut(&term)
                    .filter(|t| t.owner == Some(client))
                {
                    term.owner = None;
                }
            }
            Message::List { req } => {
                let terms = daemon
                    .terms
                    .iter()
                    .map(|(&term, t)| TermSummary {
                        term,
                        pid: t.pid,
                        attached: t.owner.is_some(),
                        exited: t.exited.is_some(),
                        cwd: inspect(t).1,
                        command: inspect(t).2,
                    })
                    .collect();
                daemon.send(client, Frame::Message(Message::Terms { req, terms }));
            }
            _ => anyhow::bail!("unexpected message"),
        },
    }
    Ok(())
}

fn resize(term: &mut Term, cols: u16, rows: u16) {
    let (cols, rows) = (cols.max(1), rows.max(1));
    let size = PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    };
    // The client reports in-band resizes itself.
    let _ = term.terminal.resize(cols, rows);
    let _ = term.master.resize(size);
}

fn attach(
    daemon: &mut Daemon,
    client: u64,
    id: u64,
    cols: u16,
    rows: u16,
) -> Result<(Option<u32>, Vec<u8>), String> {
    let Some(term) = daemon.terms.get_mut(&id) else {
        return Err("no such terminal".into());
    };
    if term.exited.is_some() {
        daemon.terms.remove(&id);
        return Err("the terminal's program exited".into());
    }
    let previous = term.owner.replace(client);
    resize(term, cols, rows);
    term.info = Default::default();
    let pid = term.pid;
    let repaint = super::repaint::repaint(&term.terminal);
    if let Some(previous) = previous.filter(|c| *c != client) {
        daemon.send(previous, Frame::Message(Message::Detached { term: id }));
    }
    Ok((pid, repaint))
}

#[allow(clippy::too_many_arguments)]
fn spawn(
    shared: &Shared,
    daemon: &mut Daemon,
    client: u64,
    argv: &[String],
    cwd: &str,
    env: &HashMap<String, String>,
    cols: u16,
    rows: u16,
) -> Result<(u64, Option<u32>)> {
    let (cols, rows) = (cols.max(1), rows.max(1));
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .context("create a PTY")?;
    let mut command = match argv.split_first() {
        Some((program, args)) => {
            let mut command = CommandBuilder::new(program);
            command.args(args);
            command
        }
        None => CommandBuilder::new_default_prog(),
    };
    if let Some(dir) = expand(cwd).filter(|dir| dir.is_dir()) {
        command.cwd(dir);
    } else if let Some(home) = dirs::home_dir() {
        command.cwd(home);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    let mut child = pair
        .slave
        .spawn_command(command)
        .context("start the program")?;
    drop(pair.slave);
    let pid = child.process_id();
    let killer = child.clone_killer();
    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let (input, inputs) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    thread::Builder::new()
        .name("ratspace-host-input".into())
        .spawn(move || {
            let mut writer = writer;
            for bytes in inputs {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;
    daemon.next_term += 1;
    let id = daemon.next_term;
    daemon.terms.insert(
        id,
        Term {
            master: pair.master,
            input,
            killer,
            pid,
            terminal: Terminal::new(cols, rows)?,
            owner: Some(client),
            exited: None,
            info: Default::default(),
        },
    );
    let shared = shared.clone();
    thread::Builder::new()
        .name("ratspace-host-output".into())
        .spawn(move || {
            relay(&shared, id, reader);
            let code = child.wait().ok().map(|status| status.exit_code());
            let mut daemon = lock(&shared);
            let Some(term) = daemon.terms.get_mut(&id) else {
                return;
            };
            term.exited = Some(code);
            if let Some(owner) = term.owner {
                daemon.terms.remove(&id);
                daemon.send(owner, Frame::Message(Message::Exited { term: id, code }));
            }
        })?;
    Ok((id, pid))
}

/// Feeds a terminal's output to the daemon's copy of its screen, and to the
/// client attached to it. Detached, the daemon answers the program's
/// queries itself; attached, the client does.
fn relay(shared: &Shared, id: u64, mut reader: Box<dyn Read + Send>) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let bytes = &buffer[..count];
        let mut daemon = lock(shared);
        let Some(term) = daemon.terms.get_mut(&id) else {
            break;
        };
        let replies = term.terminal.process_output(bytes).unwrap_or_default();
        match term.owner {
            Some(owner) => daemon.send(owner, Frame::Output(id, bytes.to_vec())),
            None if !replies.is_empty() => {
                let _ = term.input.try_send(replies);
            }
            None => {}
        }
    }
}

fn expand(dir: &str) -> Option<PathBuf> {
    if dir == "~" {
        return dirs::home_dir();
    }
    if let Some(rest) = dir.strip_prefix("~/") {
        return dirs::home_dir().map(|home| home.join(rest));
    }
    (!dir.is_empty()).then(|| PathBuf::from(dir))
}

fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

/// Relays stdin and stdout to the daemon, starting it if needed: what
/// `ssh machine ratspace host bridge` runs.
pub(crate) fn bridge() -> Result<()> {
    let stream = super::connect_or_start()?;
    let mut upstream = stream.try_clone()?;
    let mut downstream = stream;
    let up = thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut upstream);
        let _ = upstream.shutdown(std::net::Shutdown::Write);
    });
    // Stdout is line buffered: flush each read, frames have no newlines.
    let mut stdout = io::stdout().lock();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match downstream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if stdout
                    .write_all(&buffer[..count])
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    drop(up);
    Ok(())
}
