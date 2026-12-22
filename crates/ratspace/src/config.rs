use std::{collections::HashMap, fs};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::multiplexer::MultiplexerAction;

/// Path to the editable configuration file in the project checkout.
const CONFIG_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/config/ratspace.toml");
/// Embedded fallback configuration used when the editable file is missing.
const DEFAULT_CONFIG: &str = include_str!("../config/ratspace.toml");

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
    /// Shell pane behavior and key bindings.
    #[serde(default)]
    pub(crate) multiplexer: MultiplexerConfig,
    /// Shared leader and view-specific shortcuts.
    #[serde(default)]
    pub(crate) bindings: Option<BindingsConfig>,
    /// Command providing status blocks for the leader overlay.
    #[serde(default)]
    pub(crate) bar: BarConfig,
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
}

impl Default for PointerConfig {
    fn default() -> Self {
        Self {
            cursor_theme: None,
            cursor_size: None,
            touchpad_acceleration: 0.3,
            mouse_acceleration: 0.0,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct BindingsConfig {
    #[serde(default = "default_multiplexer_leader")]
    pub(crate) leader: String,
    #[serde(default)]
    pub(crate) multiplexer: BindingList,
    #[serde(default)]
    pub(crate) terminal: Option<BindingList>,
    #[serde(default)]
    pub(crate) space: BindingList,
    #[serde(default)]
    pub(crate) resize: BindingList,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BindingList {
    #[serde(default)]
    pub(crate) keys: Vec<MultiplexerBinding>,
}

impl Config {
    /// Loads the project configuration, falling back to its embedded copy.
    pub(crate) fn load() -> Result<Self> {
        let contents = match fs::read_to_string(CONFIG_PATH) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
            Err(error) => return Err(error).with_context(|| format!("read {CONFIG_PATH}")),
        };

        toml::from_str(&contents).with_context(|| format!("parse {CONFIG_PATH}"))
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

/// Shell pane settings and configured key bindings.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct MultiplexerConfig {
    /// Key bindings for multiplexer actions.
    #[serde(default)]
    pub(crate) bindings: MultiplexerBindings,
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

/// Configured multiplexer key bindings.
#[derive(Debug, Deserialize)]
pub(crate) struct MultiplexerBindings {
    /// Modifier that prefixes every multiplexer binding.
    #[serde(default = "default_multiplexer_leader")]
    pub(crate) leader: String,
    /// Key to action mappings activated by the leader modifier.
    #[serde(default)]
    pub(crate) keys: Vec<MultiplexerBinding>,
}

fn default_multiplexer_leader() -> String {
    "Super".to_owned()
}

impl Default for MultiplexerBindings {
    fn default() -> Self {
        Self {
            leader: default_multiplexer_leader(),
            keys: Vec::new(),
        }
    }
}

/// A key assigned to a multiplexer action.
#[derive(Debug, Deserialize)]
pub(crate) struct MultiplexerBinding {
    /// Key that triggers the configured action.
    pub(crate) key: String,
    /// Additional modifiers required for this binding.
    #[serde(default)]
    pub(crate) with: String,
    /// Action to invoke when this key combination is pressed.
    pub(crate) action: MultiplexerAction,
}
