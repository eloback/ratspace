use std::collections::HashMap;

use serde::Deserialize;

use crate::multiplexer::MultiplexerAction;

mod load;

/// Name of the Wayland display environment variable.
pub(crate) const WAYLAND_DISPLAY: &str = "WAYLAND_DISPLAY";

/// Application settings loaded from the TOML configuration file.
#[derive(Debug, Deserialize)]
pub(crate) struct Config {
    /// Font settings for the terminal renderer.
    pub(crate) font: FontConfig,
    /// Keyboard repeat behavior.
    #[serde(default)]
    pub(crate) keyboard: KeyboardConfig,
    /// Cursor theme and libinput acceleration settings for TTY sessions.
    #[serde(default)]
    #[cfg_attr(not(feature = "tty"), allow(dead_code))]
    pub(crate) pointer: PointerConfig,
    /// Environment variables passed to shell processes.
    #[serde(default)]
    pub(crate) env: HashMap<String, String>,
    /// Settings for the Wayland compositor and its output.
    #[serde(default)]
    pub(crate) compositor: CompositorConfig,
    /// Default and ANSI terminal colors.
    pub(crate) theme: ThemeConfig,
    /// Shortcuts and per-mode leader modifiers.
    #[serde(default)]
    pub(crate) bindings: BindingsConfig,
    /// Command providing status blocks for the leader overlay.
    #[serde(default)]
    pub(crate) bar: BarConfig,
    /// Desks, and the machines and projects they can be opened for.
    #[serde(default)]
    pub(crate) desks: DesksConfig,
    /// Other machines that desks can run on.
    #[serde(default)]
    pub(crate) machines: Vec<MachineConfig>,
    /// Projects offered by the desk switcher.
    #[serde(default)]
    pub(crate) projects: Vec<ProjectConfig>,
    /// Keeping terminals and layouts across restarts.
    #[serde(default)]
    pub(crate) session: SessionConfig,
    /// Desktop notifications for program status, such as an agent that
    /// waits for input.
    #[serde(default)]
    pub(crate) notifications: NotificationsConfig,
    /// The web app for phones (`ratspace web`).
    #[serde(default)]
    pub(crate) web: WebConfig,
    /// The layouts new tabs start with.
    #[serde(default)]
    pub(crate) layout: crate::multiplexer::LayoutDefaults,
}

/// The web app for phones.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct WebConfig {
    /// Serve it while Ratspace runs.
    pub(crate) enabled: bool,
    /// One address, such as a Tailscale address, or loopback behind
    /// `tailscale serve`.
    pub(crate) listen: std::net::SocketAddr,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            listen: ([127, 0, 0, 1], 7681).into(),
        }
    }
}

/// Desktop notifications for program status.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct NotificationsConfig {
    pub(crate) enabled: bool,
    /// The command that shows a notification; its title and body are
    /// appended (end it with `--` if it takes options). If it prints
    /// `focus` (as `notify-send --action=focus=… --wait` does when that
    /// action is picked), the pane is focused.
    pub(crate) command: Vec<String>,
    /// The statuses that notify: "blocked", "done", "error", "working", "idle".
    pub(crate) states: Vec<crate::terminal::status::State>,
    /// Notify for the pane you are looking at too.
    pub(crate) focused: bool,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        use crate::terminal::status::State;
        Self {
            enabled: true,
            command: [
                "notify-send",
                "--app-name=Ratspace",
                "--action=focus=Focus",
                "--wait",
                "--",
            ]
            .map(String::from)
            .to_vec(),
            states: vec![State::Blocked, State::Done, State::Error],
            focused: false,
        }
    }
}

/// Keeping terminals and layouts across restarts.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SessionConfig {
    /// Run terminals in the host daemon (`ratspace host`), so they keep
    /// running when the compositor stops.
    pub(crate) host: bool,
    /// Save desks, tabs and layouts, and restore them at startup: terminals
    /// the host daemon still runs are attached again, the others start
    /// over in their directories.
    pub(crate) restore: bool,
    /// Graphical apps to start again when a session is restored, by the
    /// app ID of their windows: their windows can't outlive Ratspace.
    pub(crate) apps: Vec<AppRule>,
}

/// A graphical app a restored session starts again.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppRule {
    /// The app ID of its windows, such as "org.mozilla.firefox".
    pub(crate) app_id: String,
    /// What starts it, for the pane it belonged to (on that desk's machine).
    pub(crate) command: Vec<String>,
}

/// How desks open terminals.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DesksConfig {
    /// New tabs and splits start in the active pane's directory (on local
    /// desks), else in the desk's directory.
    pub(crate) inherit_cwd: bool,
    /// Directories whose subdirectories are offered as projects on the local
    /// machine, such as "~/src". A subdirectory counts when it has a .git.
    pub(crate) project_roots: Vec<String>,
    /// Name of the home desk: the local desk with no directory, for what
    /// all desks share (a browser, games).
    pub(crate) home_name: String,
}

impl Default for DesksConfig {
    fn default() -> Self {
        Self {
            inherit_cwd: true,
            project_roots: Vec::new(),
            home_name: "home".into(),
        }
    }
}

/// A machine reached over SSH.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MachineConfig {
    /// Name shown in the desk switcher and the bar.
    pub(crate) name: String,
    /// SSH destination; defaults to the name.
    #[serde(default)]
    pub(crate) ssh: Option<String>,
    /// Extra arguments for ssh, such as ["-p", "2222"].
    #[serde(default)]
    pub(crate) ssh_args: Vec<String>,
    /// How terminals reach the machine.
    #[serde(default)]
    pub(crate) transport: Transport,
    /// The Ratspace command on the machine, for its host daemon.
    #[serde(default)]
    pub(crate) ratspace: Option<String>,
    /// Graphical apps launched on the machine's desks (`ratspace launch`)
    /// show here through waypipe, which both machines need.
    #[serde(default)]
    pub(crate) gui: bool,
}

/// How terminals reach a machine.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Transport {
    /// The machine's host daemon when it answers, else plain SSH.
    #[default]
    Auto,
    /// The machine's host daemon, over SSH: terminals keep running there
    /// while the connection is down, and report their directory and program.
    Host,
    /// A plain `ssh -t` per terminal.
    Ssh,
}

impl MachineConfig {
    pub(crate) fn destination(&self) -> &str {
        self.ssh.as_deref().unwrap_or(&self.name)
    }

    pub(crate) fn remote_command(&self) -> &str {
        self.ratspace.as_deref().unwrap_or("ratspace")
    }
}

/// A directory that desks can be opened for.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectConfig {
    pub(crate) name: String,
    /// Directory on the machine; "~/" is the home directory there.
    pub(crate) path: String,
    /// Machine name from [[machines]]; the local machine when unset.
    #[serde(default)]
    pub(crate) machine: Option<String>,
    /// The layouts its desks' new tabs start with.
    #[serde(default)]
    pub(crate) layout: crate::multiplexer::LayoutDefaults,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub(crate) struct BarConfig {
    /// An empty command disables the status provider.
    pub(crate) command: Vec<String>,
    /// Screen edge used by the overlay.
    pub(crate) position: BarPosition,
    /// Font size in pixels; defaults to the terminal font size.
    pub(crate) font_size: Option<f32>,
    /// Choose between status-provider colors and the bar theme.
    pub(crate) status_colors: StatusColors,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StatusColors {
    #[default]
    Theme,
    Provider,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BarPosition {
    Top,
    #[default]
    Bottom,
}

impl Default for BarConfig {
    fn default() -> Self {
        Self {
            command: vec!["i3status".into()],
            position: BarPosition::default(),
            font_size: None,
            status_colors: StatusColors::default(),
        }
    }
}

/// Cursor and pointer settings for the TTY backend.
#[derive(Debug, Deserialize)]
#[serde(default)]
#[cfg_attr(not(feature = "tty"), allow(dead_code))]
pub(crate) struct PointerConfig {
    /// Cursor theme; defaults to XCURSOR_THEME or the system default.
    pub(crate) cursor_theme: Option<String>,
    /// Cursor size in pixels; defaults to XCURSOR_SIZE or 32.
    pub(crate) cursor_size: Option<u32>,
    /// Libinput acceleration in the range -1.0 to 1.0.
    pub(crate) touchpad_acceleration: f64,
    pub(crate) mouse_acceleration: f64,
    /// Libinput acceleration profile for mice: adaptive (libinput's default)
    /// or flat, where the pointer moves the same distance at every speed.
    pub(crate) mouse_acceleration_profile: AccelerationProfile,
}

/// Libinput pointer acceleration profile.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(not(feature = "tty"), allow(dead_code))]
pub(crate) enum AccelerationProfile {
    #[default]
    Adaptive,
    Flat,
}

impl Default for PointerConfig {
    fn default() -> Self {
        Self {
            cursor_theme: None,
            cursor_size: None,
            touchpad_acceleration: 0.3,
            mouse_acceleration: 0.0,
            mouse_acceleration_profile: AccelerationProfile::Adaptive,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct BindingsConfig {
    pub(crate) terminal: Option<BindingList>,
    pub(crate) multiplexer: LeaderBindings,
    pub(crate) space: LeaderBindings,
    pub(crate) resize: LeaderBindings,
    #[serde(rename = "move")]
    pub(crate) movement: LeaderBindings,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct BindingList {
    pub(crate) keys: Vec<MultiplexerBinding>,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LeaderBindings {
    pub(crate) leader: String,
    pub(crate) keys: Vec<MultiplexerBinding>,
}

impl Default for LeaderBindings {
    fn default() -> Self {
        Self {
            leader: "alt".to_owned(),
            keys: Vec::new(),
        }
    }
}

/// Font settings for the terminal renderer.
#[derive(Debug, Deserialize)]
pub(crate) struct FontConfig {
    /// Preferred font family, with a system monospace fallback.
    pub(crate) family: String,
    /// Font size in logical pixels.
    pub(crate) size: f32,
}

/// Keyboard key-repeat settings.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub(crate) struct KeyboardConfig {
    /// Delay in milliseconds before a held key begins repeating.
    pub(crate) repeat_delay: i32,
    /// Repeated key events per second; zero disables key repeat.
    pub(crate) repeat_rate: i32,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        Self {
            repeat_delay: 200,
            repeat_rate: 25,
        }
    }
}

/// Default and ANSI terminal colors.
#[derive(Debug, Deserialize)]
pub(crate) struct ThemeConfig {
    /// Default terminal foreground as a hex color.
    pub(crate) foreground: String,
    /// Default terminal background as a hex color.
    pub(crate) background: String,
    /// Standard ANSI colors.
    pub(crate) normal: AnsiColors,
    /// Bright ANSI colors.
    pub(crate) bright: AnsiColors,
    /// Colors for workspace indicators, notices, and status blocks.
    #[serde(default)]
    pub(crate) bar: UiThemeConfig,
    #[serde(default)]
    pub(crate) ui: UiThemeConfig,
    #[serde(default)]
    pub(crate) space: SpaceThemeConfig,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub(crate) struct UiThemeConfig {
    pub(crate) text: String,
    pub(crate) muted: String,
    pub(crate) active: String,
    pub(crate) selected: String,
    pub(crate) inactive: String,
}

impl Default for UiThemeConfig {
    fn default() -> Self {
        Self {
            text: "#cbd5e1".into(),
            muted: "#8a9aaa".into(),
            active: "#27384d".into(),
            selected: "#273344".into(),
            inactive: "#1b2534".into(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub(crate) struct SpaceThemeConfig {
    pub(crate) background: String,
    pub(crate) star_dim: String,
    pub(crate) star_medium: String,
    pub(crate) star_bright: String,
    pub(crate) twinkle_strength: u8,
    pub(crate) twinkle_interval_ms: u64,
}

impl Default for SpaceThemeConfig {
    fn default() -> Self {
        Self {
            background: "#111827".into(),
            star_dim: "#39485b".into(),
            star_medium: "#58697e".into(),
            star_bright: "#8292a5".into(),
            twinkle_strength: 64,
            twinkle_interval_ms: 150,
        }
    }
}

/// Named ANSI colors from one half of the terminal palette.
#[derive(Debug, Deserialize)]
pub(crate) struct AnsiColors {
    /// ANSI black.
    pub(crate) black: String,
    /// ANSI red.
    pub(crate) red: String,
    /// ANSI green.
    pub(crate) green: String,
    /// ANSI yellow.
    pub(crate) yellow: String,
    /// ANSI blue.
    pub(crate) blue: String,
    /// ANSI magenta.
    pub(crate) magenta: String,
    /// ANSI cyan.
    pub(crate) cyan: String,
    /// ANSI white.
    pub(crate) white: String,
}

/// Visual settings for compositor-rendered panes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct CompositorConfig {
    /// Pane borders and focus colors.
    pub(crate) style: PaneStyleConfig,
}

/// Configurable pane appearance.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub(crate) struct PaneStyleConfig {
    /// Border drawn around each pane.
    pub(crate) border: PaneBorder,
    /// Border color for the active pane.
    pub(crate) active_border_color: String,
    /// Border color for inactive panes.
    pub(crate) inactive_border_color: String,
}

impl Default for PaneStyleConfig {
    fn default() -> Self {
        Self {
            border: PaneBorder::Rounded,
            active_border_color: "#74879a".to_owned(),
            inactive_border_color: "#465363".to_owned(),
        }
    }
}

/// Border styles supported by Ratatui's pane frame.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PaneBorder {
    /// Draw no pane border.
    None,
    /// Draw plain box-drawing characters.
    Plain,
    /// Draw rounded box-drawing characters.
    #[default]
    Rounded,
    /// Draw double box-drawing characters.
    Double,
    /// Draw thick box-drawing characters.
    Thick,
}

/// A key assigned to a multiplexer action.
#[derive(Debug, Deserialize)]
pub(crate) struct MultiplexerBinding {
    /// Built-in component name or executable for ToggleComponent.
    #[serde(default)]
    pub(crate) component: Option<String>,
    /// Key that triggers the configured action.
    pub(crate) key: String,
    /// Additional modifiers required for this binding.
    #[serde(default)]
    pub(crate) with: String,
    /// Action to invoke when this key combination is pressed.
    pub(crate) action: MultiplexerAction,
}
