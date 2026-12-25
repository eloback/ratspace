//! Human and script friendly client for the local workspace API.
mod component;

use component::ComponentCommand;
use ratspace_component::workspace::request;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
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
    Builtin { name: crate::components::Builtin },
    /// Serve the web app for phones, or print its pairing link.
    Web {
        #[command(subcommand)]
        command: crate::web::WebCommand,
    },
    /// Run or query the host daemon that keeps terminals running.
    Host {
        #[command(subcommand)]
        command: crate::host::HostCommand,
    },
    /// Run a command in a new terminal tab. Pass argv after --.
    Run {
        #[arg(long)]
        label: Option<String>,
        /// Run it in this desk (ID or name), on the desk's machine, without
        /// switching to it; --cwd is then a directory there.
        #[arg(long)]
        desk: Option<String>,
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Give the tab this number (as Leader+N), unless a tab has it.
        #[arg(long)]
        tab: Option<u32>,
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
    /// Read the visible screen of a pane or labeled command.
    Capture {
        #[arg(short = 'b', long)]
        pane: String,
    },
    /// Type a single line, submit it or send a key such as Ctrl+C.
    Send {
        #[arg(short = 'b', long)]
        pane: String,
        #[arg(long)]
        submit: bool,
        #[arg(long,conflicts_with_all=["text","submit"])]
        key: Option<String>,
        #[arg(value_name = "TEXT")]
        text: Option<String>,
    },
    /// Wait for a labeled command or pane ID and return its exit code.
    Wait {
        id: String,
        #[arg(long)]
        timeout: Option<u64>,
    },
    /// Close a pane by ID or label.
    Close { id: String },
    /// Change the desktop view.
    Mode {
        #[arg(value_parser=["space","multiplexer"])]
        mode: String,
        /// Center the active tab and fit all of its panes in Space.
        #[arg(long)]
        fit: bool,
    },
    /// Create, launch and inspect native Ratatui panes.
    #[command(
        after_help = "Try `ratspace component new my-panel`, edit my-panel/src/main.rs, then run `ratspace component run my-panel --json`. Use the returned pane ID with `ratspace component inspect ID`."
    )]
    Component {
        #[command(subcommand)]
        command: ComponentCommand,
    },
    /// List, open, switch and close desks.
    Desk {
        #[command(subcommand)]
        command: DeskCommand,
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
    /// Read or report cumulative session costs.
    Cost {
        #[command(subcommand)]
        command: super::cost::Command,
    },
    /// List recent workspace events, newest first.
    Timeline {
        #[arg(long)]
        pane: Option<String>,
    },
    /// Report program status in the calling terminal.
    Status {
        /// Target a specific pane instead of RATSPACE_PANE.
        #[arg(long)]
        pane: Option<String>,
        #[command(flatten)]
        report: crate::terminal::status::Report,
    },
    /// Start a graphical app where the desk lives: on a remote desk's
    /// machine (shown here through waypipe), else here. Pass argv after --.
    Launch {
        /// Run it on this machine even on a remote desk.
        #[arg(long)]
        local: bool,
        /// Target a specific pane's desk instead of RATSPACE_PANE's.
        #[arg(long)]
        pane: Option<String>,
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
    /// Report an agent's hook events as pane status, from the agent's hook
    /// configuration. Never fails the agent.
    Hook {
        agent: super::hook::Agent,
        /// The event, for agents that pass it as an argument.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Set what a restored session runs in this pane once its terminal is
    /// gone, such as a command that resumes an agent. Pass argv after --.
    Restore {
        /// Target a specific pane instead of RATSPACE_PANE.
        #[arg(long)]
        pane: Option<String>,
        /// Start a shell again, as without a restore command.
        #[arg(long, conflicts_with = "argv")]
        clear: bool,
        #[arg(last = true, required_unless_present = "clear")]
        argv: Vec<String>,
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
    /// Reload key bindings and the bar command from the config.
    Reload,
    /// Write the screen, or a region of it, to a PAM image.
    Screenshot {
        /// The image to write.
        path: PathBuf,
        /// Only this region, in logical pixels.
        #[arg(long, num_args = 4, value_names = ["X", "Y", "WIDTH", "HEIGHT"])]
        region: Option<Vec<i32>>,
    },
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
pub(crate) enum DeskCommand {
    /// List desks.
    List,
    /// Inspect a desk by ID or name, the active one by default.
    Inspect { id: Option<String> },
    /// Switch to a desk by ID or name.
    Focus { id: String },
    /// Open a desk and switch to it.
    Open {
        /// Open it for a project from the config or the project roots.
        #[arg(long)]
        project: Option<String>,
        /// Run its terminals on this machine.
        #[arg(long)]
        machine: Option<String>,
        /// Directory its terminals start in.
        #[arg(long)]
        cwd: Option<String>,
        /// Desk name; defaults to the project, machine or directory.
        #[arg(long)]
        name: Option<String>,
        /// Open (or switch to) the home desk.
        #[arg(long, conflicts_with_all = ["project", "machine", "cwd"])]
        home: bool,
        /// Open it behind the active desk, without switching to it.
        #[arg(long)]
        background: bool,
    },
    /// Rename a desk.
    Rename { id: String, name: String },
    /// Set a desk's directory (where new terminals start) or name; the
    /// active desk by default.
    Set {
        id: Option<String>,
        /// Directory on the desk's machine.
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        name: Option<String>,
    },
    /// Close every pane of a desk.
    Close { id: String },
    /// Set (key=JSON or key=text) or unset (key) plugin metadata.
    Meta {
        id: String,
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        #[arg(long = "unset", value_name = "KEY")]
        unset: Vec<String>,
    },
    /// Archive a desk: keep its layout, metadata and agent sessions, and
    /// close its terminals.
    Archive { id: String },
    /// List archived desks.
    Archived,
    /// Open an archived desk again, resuming its agents.
    Unarchive {
        archive: String,
        /// Keep the archive after opening it.
        #[arg(long)]
        keep: bool,
    },
    /// Delete an archived desk.
    Discard { archive: String },
    /// List projects that desks can be opened for.
    Projects,
    /// List the machines desks can run on.
    Machines,
}

#[derive(Subcommand)]
pub(crate) enum WorkspaceCommand {
    /// Show the current workspace state.
    Snapshot {
        /// Limit the snapshot to this pane and its graphical apps.
        #[arg(long)]
        pane: Option<String>,
    },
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
    let mut wait_timeout = None;
    let command = command.context("API command is required")?;
    // A shell on another machine, shown by a Ratspace elsewhere: the
    // Ratspace running here (if any) isn't the one it belongs to.
    if let Some(machine) = std::env::var("RATSPACE_REMOTE")
        .ok()
        .filter(|m| !m.is_empty())
        && socket.is_none()
        && inherited_socket.is_none()
        && !matches!(
            command,
            Command::Builtin { .. }
                | Command::Host { .. }
                | Command::Web { .. }
                | Command::Launch { .. }
                | Command::Hook { .. }
        )
    {
        bail!(
            "this shell runs on {machine}, in a desk of a Ratspace on another machine, which its commands can't reach: use that Ratspace's keys (desks, the desk's directory, the home desk), or --socket for a Ratspace running here"
        );
    }
    let (method, target) = match command {
        Command::Builtin { name } => return name.run(),
        Command::Host { command } => return command.run(json_output),
        Command::Web { command } => return command.run(),
        Command::Launch { local, pane, argv } => {
            let cwd = std::env::current_dir()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default();
            // On another machine there is no API: ask its host daemon,
            // which asks the Ratspace showing this terminal.
            if inherited_socket.is_none()
                && socket.is_none()
                && let Some(term) = std::env::var("RATSPACE_HOST_TERM")
                    .ok()
                    .and_then(|term| term.parse().ok())
                && std::env::var_os("RATSPACE_REMOTE").is_some()
            {
                if local || pane.is_some() {
                    bail!(
                        "--local and --pane work only on the machine Ratspace runs on: another machine's programs can't start apps there"
                    );
                }
                return crate::host::client::request_launch(term, argv, cwd);
            }
            // This directory is the pane's only when run in that pane; from
            // a launcher, the pane's own directory is used.
            let in_pane = pane.is_none() && pane_context.is_some();
            params = json!({"argv": argv, "local": local});
            if in_pane {
                params["cwd"] = json!(cwd);
            }
            ("app.launch".into(), pane.or(pane_context))
        }
        Command::Hook { agent, args } => {
            super::hook::run(agent, &args);
            return Ok(());
        }
        Command::Run {
            argv,
            label,
            desk: Some(desk),
            cwd,
            tab,
        } => {
            params = json!({"argv":argv,"label":label,"desk":desk,"cwd":cwd,"tab":tab});
            ("pane.run".into(), None)
        }
        Command::Run {
            argv,
            label,
            desk: None,
            cwd,
            tab,
        } => {
            let cwd = cwd
                .unwrap_or(std::env::current_dir()?)
                .canonicalize()
                .context("resolve command directory")?;
            params = json!({"argv":argv,"label":label,"cwd":cwd,"tab":tab});
            ("pane.run".into(), None)
        }
        Command::Capture { pane } => ("pane.capture".into(), Some(pane)),
        Command::Send {
            pane,
            text,
            submit,
            key,
        } => {
            params = json!({"text":text,"submit":submit,"key":key});
            ("pane.send".into(), Some(pane))
        }
        Command::Wait { id, timeout } => {
            wait_timeout = timeout;
            ("pane.wait".into(), Some(id))
        }
        Command::Close { id } => ("pane.close".into(), Some(id)),
        Command::Mode { mode, fit } => {
            params = json!({"mode":mode,"fit":fit});
            ("workspace.mode".into(), None)
        }

        Command::Component {
            command: ComponentCommand::Connect { source, component },
        } => {
            params["source"] = json!(source);
            ("component.connect".into(), Some(component))
        }
        Command::Component {
            command: ComponentCommand::Disconnect { source, component },
        } => {
            params["source"] = json!(source);
            ("component.disconnect".into(), Some(component))
        }
        Command::Component {
            command: ComponentCommand::Inputs { component },
        } => ("component.inputs".into(), Some(component)),
        Command::Component {
            command: ComponentCommand::List,
        } => ("component.list".into(), None),
        Command::Component {
            command: ComponentCommand::Pick { pane },
        } => {
            params = json!({"component":"picker"});
            ("component.open".into(), pane.or(pane_context))
        }
        Command::Component {
            command: ComponentCommand::New { path, sdk },
        } => {
            return component::new(path, sdk, json_output);
        }
        Command::Component {
            command:
                ComponentCommand::Run {
                    path,
                    bin,
                    file,
                    pane,
                    scope,
                },
        } => {
            if let Some(file) = file {
                params["file"] = json!(
                    std::path::absolute(file)?
                        .to_str()
                        .context("preview path must be UTF-8")?
                );
            }
            params["scope"] = json!(scope);
            params["component"] = json!(component::executable(&path, bin.as_deref())?);
            ("component.open".into(), pane.or(pane_context))
        }
        Command::Component {
            command: ComponentCommand::Inspect { id },
        } => {
            params["text"] = json!(true);
            ("component.get".into(), Some(id))
        }
        Command::Desk { command } => match command {
            DeskCommand::List => ("desk.list".into(), None),
            DeskCommand::Inspect { id } => ("desk.get".into(), id),
            DeskCommand::Focus { id } => ("desk.focus".into(), Some(id)),
            DeskCommand::Open {
                project,
                machine,
                cwd,
                name,
                home,
                background,
            } => {
                let cwd = match cwd {
                    // A local directory may be relative to where the CLI runs.
                    Some(dir) if machine.is_none() && !dir.starts_with('~') => Some(
                        std::path::absolute(&dir)?
                            .to_str()
                            .context("directory must be UTF-8")?
                            .to_owned(),
                    ),
                    other => other,
                };
                params = json!({"project": project, "machine": machine, "cwd": cwd, "name": name, "home": home, "background": background});
                ("desk.open".into(), None)
            }
            DeskCommand::Rename { id, name } => {
                params["name"] = json!(name);
                ("desk.rename".into(), Some(id))
            }
            DeskCommand::Set { id, cwd, name } => {
                params = json!({"cwd": cwd, "name": name});
                ("desk.set".into(), id)
            }
            DeskCommand::Close { id } => ("desk.close".into(), Some(id)),
            DeskCommand::Meta { id, set, unset } => {
                let mut values = serde_json::Map::new();
                for pair in set {
                    let (key, value) = pair.split_once('=').context("use --set KEY=VALUE")?;
                    let value = serde_json::from_str(value).unwrap_or_else(|_| json!(value));
                    values.insert(key.to_owned(), value);
                }
                params = json!({"set": values, "unset": unset});
                ("desk.meta".into(), Some(id))
            }
            DeskCommand::Archive { id } => ("desk.archive".into(), Some(id)),
            DeskCommand::Archived => ("desk.archived".into(), None),
            DeskCommand::Unarchive { archive, keep } => {
                params = json!({"archive": archive, "keep": keep});
                ("desk.unarchive".into(), None)
            }
            DeskCommand::Discard { archive } => {
                params = json!({"archive": archive});
                ("desk.discard".into(), None)
            }
            DeskCommand::Projects => ("desk.projects".into(), None),
            DeskCommand::Machines => ("desk.machines".into(), None),
        },
        Command::Tab { command } => command.request("tab", None),
        Command::Pane { command } => command.request("pane", pane_context),
        Command::App { command } => command.request("app", None),
        Command::Cost { command } => match command {
            super::cost::Command::List { pane } => ("cost.list".into(), pane),
            super::cost::Command::Report { pane, usage } => {
                let pane = pane
                    .or(pane_context)
                    .context("use --pane outside Ratspace")?;
                params = serde_json::to_value(usage)?;
                ("cost.report".into(), Some(pane))
            }
        },
        Command::Timeline { pane } => ("timeline.list".into(), pane),
        Command::Status { pane, report } => {
            let pane = pane
                .or(pane_context)
                .context("use --pane pane-N when reporting outside a Ratspace shell")?;
            report.validate().map_err(anyhow::Error::msg)?;
            params["status"] = json!(report);
            ("pane.status".into(), Some(pane))
        }
        Command::Restore { pane, clear, argv } => {
            let pane = pane
                .or(pane_context)
                .context("use --pane pane-N outside a Ratspace shell")?;
            params["argv"] = if clear { json!(null) } else { json!(argv) };
            ("pane.restore".into(), Some(pane))
        }
        Command::Workspace {
            command: WorkspaceCommand::Snapshot { pane },
        } => ("workspace.snapshot".into(), pane),
        Command::Api {
            command: ApiCommand::List,
        } => ("api.list".into(), None),
        Command::Ping => ("ping".into(), None),
        Command::Reload => ("config.reload".into(), None),
        Command::Screenshot { path, region } => {
            params = json!({"path": std::env::current_dir()?.join(path), "region": region});
            ("screenshot".into(), None)
        }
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
    if method == "pane.wait" {
        let start = std::time::Instant::now();
        let addr = reader.get_ref().peer_addr()?;
        params["id"] = result["id"].clone();
        while result["done"] != true {
            if wait_timeout.is_some_and(|s| start.elapsed().as_secs() >= s) {
                bail!("command still running")
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
            result = request(UnixStream::connect_addr(&addr)?, &method, &params)?.0;
        }
        let code = result["exit_code"].as_u64().context("missing exit code")?;
        if json_output {
            println!("{result}");
        }
        std::process::exit(code.min(255) as i32);
    }
    if !json_output {
        match method.as_str() {
            "pane.capture" => {
                println!("{}", result["text"].as_str().unwrap_or_default());
                return Ok(());
            }
            "pane.run" => {
                println!("{}", result["id"].as_str().unwrap_or_default());
                return Ok(());
            }
            "pane.send" | "pane.close" | "workspace.mode" => return Ok(()),
            _ => {}
        }
    }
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
    if matches!(method.as_str(), "pane.status" | "cost.report") && !json_output {
        return Ok(());
    }
    if json_output || method == "component.inputs" || !result.is_array() {
        writeln!(output, "{result:#}")?;
    } else if let Some(items) = result.as_array() {
        for item in items {
            if method == "timeline.list" {
                writeln!(
                    output,
                    "{}  {}  {}  {}",
                    item["time"],
                    item["pane"].as_str().unwrap_or(""),
                    item["label"].as_str().unwrap_or(""),
                    item["detail"].as_str().unwrap_or("")
                )?;
                continue;
            }
            if method == "desk.list" {
                let mut detail = Vec::new();
                if let Some(machine) = item["machine"].as_str() {
                    detail.push(format!("@{machine}"));
                }
                if let Some(project) = item["project"].as_str() {
                    detail.push(project.to_owned());
                }
                if let Some(status) = item["status"].as_str() {
                    detail.push(status.to_owned());
                }
                writeln!(
                    output,
                    "{} {} {}  {}",
                    if item["active"] == true { "*" } else { " " },
                    item["id"].as_str().unwrap_or("?"),
                    item["name"]
                        .as_str()
                        .unwrap_or("")
                        .replace(char::is_control, ""),
                    detail.join("  ").replace(char::is_control, "")
                )?;
                continue;
            }
            if method == "desk.archived" {
                let machine = item["machine"].as_str().map(|m| format!("  @{m}"));
                writeln!(
                    output,
                    "{}  {}{}  {} panes, {} resume",
                    item["id"].as_str().unwrap_or("?"),
                    item["name"]
                        .as_str()
                        .unwrap_or("")
                        .replace(char::is_control, ""),
                    machine.unwrap_or_default().replace(char::is_control, ""),
                    item["panes"],
                    item["resumes"],
                )?;
                continue;
            }
            if matches!(method.as_str(), "desk.projects" | "desk.machines") {
                let where_ = item["path"].as_str().or_else(|| item["ssh"].as_str());
                let machine = item["machine"].as_str().map(|m| format!("  @{m}"));
                writeln!(
                    output,
                    "{}  {}{}",
                    item["name"].as_str().unwrap_or(""),
                    where_.unwrap_or(""),
                    machine.unwrap_or_default()
                )?;
                continue;
            }
            if let Some(method) = item["method"].as_str().or_else(|| item["name"].as_str()) {
                writeln!(
                    output,
                    "{method}  {}",
                    item["description"].as_str().unwrap_or("")
                )?;
                continue;
            }
            let id = item["id"].as_str().unwrap_or("?");
            let focus = if item["focused"] == true { "*" } else { " " };
            let description = item["label"]
                .as_str()
                .or_else(|| item["component"].as_str())
                .or_else(|| item["number"].as_str())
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
