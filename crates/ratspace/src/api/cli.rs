//! Human and script friendly client for the local workspace API.
mod component;

use component::ComponentCommand;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
};

/// Your terminals and apps, together in one space.
#[derive(Parser)]
#[command(
    version,
    after_help = "IDs are stable for this Ratspace run. Tab focus also accepts its number."
)]
pub(crate) struct Cli {
    /// Start Ratspace on a TTY.
    #[arg(long)]
    pub tty: bool,
    /// Connect to a specific Ratspace API socket.
    #[arg(long, global = true, value_name = "PATH")]
    pub socket: Option<PathBuf>,
    /// Print results as JSON.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    #[command(hide = true)]
    Explorer,
    /// Create, launch and inspect native Ratatui panes.
    #[command(
        after_help = "Try `ratspace component new my-panel`, edit my-panel/src/main.rs, then run `ratspace component run my-panel --json`. Use the returned pane ID with `ratspace component inspect ID`."
    )]
    Component {
        #[command(subcommand)]
        command: ComponentCommand,
    },
    /// List, inspect or focus tabs.
    Tab {
        #[command(subcommand)]
        command: EntityCommand,
    },
    /// List, inspect or focus panes.
    Pane {
        #[command(subcommand)]
        command: EntityCommand,
    },
    /// List, inspect or focus graphical apps.
    App {
        #[command(subcommand)]
        command: EntityCommand,
    },
    /// Report program status in the calling terminal.
    Status {
        /// Target a specific pane instead of RATSPACE_PANE.
        #[arg(long)]
        pane: Option<String>,
        #[command(flatten)]
        report: crate::terminal::status::Report,
    },
    /// Inspect the whole workspace.
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommand,
    },
    /// Discover API methods.
    Api {
        #[command(subcommand)]
        command: ApiCommand,
    },
    /// Stream workspace events.
    Events,
    /// Check that Ratspace is responding.
    Ping,
}

#[derive(Subcommand)]
pub(crate) enum EntityCommand {
    /// List available items.
    List,
    /// Inspect an item by ID, or use the current context.
    Inspect { id: Option<String> },
    /// Focus an item by ID.
    Focus { id: String },
}

#[derive(Subcommand)]
pub(crate) enum WorkspaceCommand {
    /// Show the current workspace state.
    Snapshot,
}

#[derive(Subcommand)]
pub(crate) enum ApiCommand {
    /// List available API methods.
    List,
}

impl EntityCommand {
    fn request(self, kind: &str, context: Option<String>) -> (String, Option<String>) {
        match self {
            Self::List => (format!("{kind}.list"), None),
            Self::Inspect { id } => (format!("{kind}.get"), id.or(context)),
            Self::Focus { id } => (format!("{kind}.focus"), Some(id)),
        }
    }
}

pub(crate) fn run(cli: Cli) -> Result<()> {
    let Cli {
        socket,
        json: json_output,
        command,
        ..
    } = cli;
    let inherited_socket = std::env::var_os("RATSPACE_SOCKET").map(PathBuf::from);
    // Pane IDs are local to the instance that spawned the shell. Discovery
    // can connect to a different instance with the same pane number.
    let pane_context = if socket.is_none() && inherited_socket.is_some() {
        std::env::var("RATSPACE_PANE").ok()
    } else {
        None
    };
    let mut params = json!({});
    let (method, target) = match command.context("API command is required")? {
        Command::Explorer => return crate::components::explorer::run(),
        Command::Component {
            command: ComponentCommand::New { path, sdk },
        } => {
            return component::new(path, sdk, json_output);
        }
        Command::Component {
            command: ComponentCommand::Run { path, bin, pane },
        } => {
            params["component"] = json!(component::executable(&path, bin.as_deref())?);
            ("component.open".into(), pane.or(pane_context))
        }
        Command::Component {
            command: ComponentCommand::Inspect { id },
        } => {
            params["text"] = json!(true);
            ("component.get".into(), Some(id))
        }
        Command::Tab { command } => command.request("tab", None),
        Command::Pane { command } => command.request("pane", pane_context),
        Command::App { command } => command.request("app", None),
        Command::Status { pane, report } => {
            let pane = pane
                .or(pane_context)
                .context("use --pane pane-N when reporting outside a Ratspace shell")?;
            report.validate().map_err(anyhow::Error::msg)?;
            params["status"] = json!(report);
            ("pane.status".into(), Some(pane))
        }
        Command::Workspace {
            command: WorkspaceCommand::Snapshot,
        } => ("workspace.snapshot".into(), None),
        Command::Api {
            command: ApiCommand::List,
        } => ("api.list".into(), None),
        Command::Ping => ("ping".into(), None),
        Command::Events => ("events.subscribe".into(), None),
    };
    let stream = match socket.or(inherited_socket) {
        Some(path) => UnixStream::connect(&path)
            .with_context(|| format!("connect to Ratspace at {}", path.display()))?,
        None => discover_socket()?,
    };
    if let Some(id) = target {
        params["id"] = Value::String(id);
    }
    let (mut result, mut reader) = request(stream, &method, &params)?;
    if method == "component.open" {
        let addr = reader.get_ref().peer_addr()?;
        result = component::wait_for_frame(&result, |params| {
            let stream = UnixStream::connect_addr(&addr)?;
            Ok(request(stream, "component.get", params)?.0)
        })?;
        if !json_output {
            println!(
                "{} {}",
                if result["reloaded"] == true {
                    "Reloaded"
                } else {
                    "Opened"
                },
                result["id"].as_str().unwrap_or_default()
            );
            return Ok(());
        }
    }
    let mut output = std::io::stdout().lock();
    if method == "events.subscribe" {
        writeln!(output, "{result}")?;
        output.flush()?;
        reader.get_ref().set_read_timeout(None)?;
        // A pipe may buffer a short event indefinitely when the workspace
        // goes quiet. Flush each received chunk, including the final newline.
        loop {
            let bytes = reader.fill_buf()?;
            if bytes.is_empty() {
                break;
            }
            if let Err(error) = output.write_all(bytes).and_then(|_| output.flush()) {
                if error.kind() == std::io::ErrorKind::BrokenPipe {
                    break;
                }
                return Err(error.into());
            }
            let consumed = bytes.len();
            reader.consume(consumed);
        }
        return Ok(());
    }
    if method == "component.get" && !json_output {
        writeln!(
            output,
            "{}",
            result["text"].as_str().unwrap_or("Waiting for first frame")
        )?;
        return Ok(());
    }
    if method == "pane.status" && !json_output {
        return Ok(());
    }
    if json_output || !result.is_array() {
        writeln!(output, "{result:#}")?;
    } else if let Some(items) = result.as_array() {
        for item in items {
            if let Some(method) = item["method"].as_str() {
                writeln!(
                    output,
                    "{method}  {}",
                    item["description"].as_str().unwrap_or("")
                )?;
                continue;
            }
            let id = item["id"].as_str().unwrap_or("?");
            let focus = if item["focused"] == true { "*" } else { " " };
            let description = item["number"]
                .as_str()
                .or_else(|| item["app_id"].as_str())
                .or_else(|| item["tab"].as_str())
                .unwrap_or("");
            // Wayland clients supply their own app IDs.
            writeln!(
                output,
                "{focus} {id} {}",
                description.replace(char::is_control, "")
            )?;
        }
    }
    Ok(())
}

fn request(
    mut stream: UnixStream,
    method: &str,
    params: &Value,
) -> Result<(Value, BufReader<UnixStream>)> {
    stream.set_read_timeout(Some(super::REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(super::REQUEST_TIMEOUT))?;
    let mut request =
        serde_json::to_vec(&json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params}))?;
    request.push(b'\n');
    if request.len() > super::MAX_REQUEST {
        bail!("API request exceeds 64 KiB");
    }
    stream.write_all(&request)?;
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    if reader.read_line(&mut line)? == 0 {
        bail!("Ratspace closed the connection without a response");
    }
    let mut response: Value =
        serde_json::from_str(&line).context("invalid response from Ratspace")?;
    if response["jsonrpc"] != "2.0" || response["id"] != 1 {
        bail!("unexpected response from Ratspace");
    }
    if let Some(error) = response.get("error") {
        bail!(
            "{}",
            error["message"].as_str().unwrap_or("API request failed")
        );
    }
    let result = response
        .get_mut("result")
        .context("missing result from Ratspace")?
        .take();
    Ok((result, reader))
}

fn discover_socket() -> Result<UnixStream> {
    let root = super::runtime_dir();
    let mut socket = None;
    for entry in std::fs::read_dir(&root).with_context(|| format!("read {}", root.display()))? {
        let Ok(entry) = entry else { continue };
        if !entry.file_name().to_string_lossy().starts_with("ratspace-") {
            continue;
        }
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !metadata.is_dir()
            || metadata.uid() != smithay::reexports::rustix::process::geteuid().as_raw()
            || metadata.mode() & 0o777 != 0o700
        {
            continue;
        }
        let path = entry.path().join("api.sock");
        if let Ok(stream) = UnixStream::connect(&path) {
            if socket.is_some() {
                bail!("multiple Ratspace instances found; set RATSPACE_SOCKET or use --socket");
            }
            socket = Some(stream);
        }
    }
    socket.context("no running Ratspace found; set RATSPACE_SOCKET or use --socket")
}
