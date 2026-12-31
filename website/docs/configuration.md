# Configuration

Edit `~/.config/ratspace/ratspace.toml`, then run `ratspace reload`. If you set `XDG_CONFIG_HOME`, use `$XDG_CONFIG_HOME/ratspace/ratspace.toml`.

<details>
<summary>Download the default config</summary>

[View defaults](../../crates/ratspace/config/ratspace.toml) or create a config without overwriting an existing file.

```sh
config="${XDG_CONFIG_HOME:-$HOME/.config}/ratspace/ratspace.toml"
test -e "$config" || curl -fsSL --create-dirs --remove-on-error \
  https://ratspace.io/ratspace.toml -o "$config"
```

</details>

## Key bindings

Hold <kbd>Super</kbd> and press a key below. To change the modifier, edit `leader` in each mode's bindings, starting with `[bindings.multiplexer]`.

The [terminal viewer](remotes.md#from-an-ssh-terminal) uses <kbd>Alt</kbd> by default. Change `tui_leader` under `[keyboard]` to `"alt"`, `"ctrl"` or `"super"`.

| Key | Action |
| --- | --- |
| <kbd>N</kbd> or <kbd>Enter</kbd> | Open a terminal in the current tab. On the welcome screen, <kbd>Enter</kbd> alone works too. |
| <kbd>Q</kbd> or <kbd>Shift</kbd> + <kbd>Q</kbd> | Close the pane |
| <kbd>H</kbd> / <kbd>L</kbd> | Previous or next pane. In Space, cycle across tabs. |
| <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> <kbd>↓</kbd> | Focus the pane in that direction. In Space, pan the view. |
| <kbd>A</kbd> / <kbd>Shift</kbd> + <kbd>A</kbd> | [Jump to an alert](api.md#program-status) or return |
| <kbd>M</kbd> / <kbd>R</kbd> | Move or resize with arrows. <kbd>Enter</kbd> finishes. |
| <kbd>Z</kbd> | Toggle fullscreen for the focused pane in either view |
| <kbd>E</kbd> | Open scrollback in your editor |
| <kbd>P</kbd> | [Pin or unpin a pane across tabs](api.md#sticky-panes) |
| <kbd>T</kbd> / <kbd>X</kbd> | Open or close a tab |
| <kbd>1</kbd> to <kbd>9</kbd> | Switch to a tab or create an empty one |
| <kbd>Shift</kbd> + <kbd>1</kbd> to <kbd>9</kbd> | Move the pane to a tab and follow it |
| <kbd>Shift</kbd> + <kbd>Enter</kbd> | Switch between an app and its shell |
| <kbd>W</kbd> | Close the app |
| <kbd>C</kbd> | Open the [component picker](components.md#open-a-component) |
| <kbd>Y</kbd> | Open the [clipboard history](components.md#clipboard) |
| <kbd>Space</kbd> | Toggle Space |
| <kbd>S</kbd> in Space | [Draw a snapshot](snapshots.md) |
| <kbd>D</kbd> | Detach from your [session](sessions.md) |

New panes and tabs inherit the current directory. Add <kbd>Shift</kbd> to <kbd>Super</kbd>+<kbd>N</kbd> or <kbd>Super</kbd>+<kbd>T</kbd> to start in your home directory.

To choose a split direction, add these bindings to `[bindings.multiplexer].keys`. They apply to the Split layout. In Space, Super+S still selects a snapshot.

```toml
{ key = "v", action = "SplitRight" },
{ key = "s", action = "SplitDown" },
```

In a terminal, use <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>C</kbd> to copy and <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>V</kbd> to paste. Change these shortcuts under `[bindings.terminal]`. The focused terminal can also copy text using OSC 52, including over SSH. Clipboard reads are ignored.

Hover over an underlined link to highlight it. <kbd>Shift</kbd>+click to open it, or drag to select text. <kbd>Ctrl</kbd>+click also opens links and jumps to paths like `src/main.rs:42:7` in [Explorer](components.md#explorer).

<details id="vi-mode">
<summary>Vi mode shortcuts</summary>

Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Space</kbd> to navigate scrollback. Press <kbd>i</kbd> to return to the prompt.

| Key | Action |
| --- | --- |
| <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> or arrow keys | Move the cursor |
| <kbd>w</kbd> <kbd>b</kbd> <kbd>e</kbd> | Jump by word |
| <kbd>0</kbd> <kbd>^</kbd> <kbd>$</kbd> | Line start, first nonblank or end |
| <kbd>g</kbd> <kbd>G</kbd> | Oldest or newest row |
| <kbd>H</kbd> <kbd>M</kbd> <kbd>L</kbd> | Top, middle or bottom of the screen |
| <kbd>Ctrl</kbd>+<kbd>U</kbd> / <kbd>Ctrl</kbd>+<kbd>D</kbd> | Scroll half a page |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> / <kbd>Ctrl</kbd>+<kbd>F</kbd> | Scroll a page |
| <kbd>v</kbd> / <kbd>V</kbd> / <kbd>Ctrl</kbd>+<kbd>V</kbd> | Select characters, lines or a block |
| <kbd>y</kbd> / <kbd>Y</kbd> | Copy the selection or copy to the end of the line |
| <kbd>/</kbd> or <kbd>?</kbd> | Search forward or backward (regex) |
| <kbd>n</kbd> / <kbd>N</kbd> | Next or previous match |
| <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> | Next or previous link |
| <kbd>Enter</kbd> | Confirm search or open link |
| <kbd>Esc</kbd> | Cancel search or clear selection |

</details>

## Run a command

Add a shortcut to `[bindings.multiplexer].keys` and run `ratspace reload`. `Exec` runs in the background in the active pane's directory. Each argument is passed literally.

```toml
{ key = "v", action = "Exec", command = ["vpn.sh", "select"] },
```

For interactive programs, use `ExecPopup` in the multiplexer. Press the shortcut again or quit the program to close the floating pane. Width and height are percentages from 10 to 100 and default to 80.

```toml
{ key = "g", with = "alt", action = "ExecPopup", command = ["lazygit"] },
{ key = "s", with = "alt", action = "ExecPopup", command = ["systemctl-tui"], width = 90, height = 90 },
```

## Lock the screen

Ratspace works with Wayland screen lockers such as [swaylock](https://github.com/swaywm/swaylock) and idle daemons such as [swayidle](https://github.com/swaywm/swayidle). Add a shortcut to lock the session:

```toml
{ key = "escape", action = "Exec", command = ["swaylock", "-f"] },
```

Run swayidle inside the session to lock it after 10 minutes and turn the display off a minute later with [wlopm](https://sr.ht/~leon_plickat/wlopm/):

```sh
swayidle -w timeout 600 'swaylock -f' timeout 660 'wlopm --off "*"' resume 'wlopm --on "*"'
```

- Any key or mouse movement turns the display on again. Only sessions on a [TTY](README.md) can turn it off.
- Apps such as video players keep the session awake while their window is visible.
- A lock covers one session and stays after detaching. A detached session never becomes idle. Run swayidle in each session you use.
- If the locker crashes, the screen stays black. Start it again from another TTY with the session's `WAYLAND_DISPLAY`, shown by `ratspace session inspect NAME`.
- A lock protects the display, keyboard and mouse. [Remote viewers](remotes.md) and the [API](api.md) keep working.

## Keyboard layout and options

Set an XKB layout or options and run `ratspace reload`. Omit them to use the XKB defaults.

```toml
[keyboard]
layout = "fr" # or "de", "us(dvorak)"
options = "caps:escape" # map Caps Lock to Escape, or e.g. "ctrl:nocaps,compose:ralt"
```

Shortcuts use unshifted characters. On AZERTY, rebind the tab shortcuts to the symbols on the number row.

## Mouse and touchpad

Mouse acceleration defaults to `"adaptive"`. Choose `"flat"` for a constant speed. Touchpads always use adaptive acceleration.

To focus a pane by hovering over it, enable `hover_focus` (off by default). Set a delay from 0 to 5000 milliseconds. Zero focuses immediately.

```toml
[pointer]
mouse_acceleration = -0.2 # -1.0 to 1.0
mouse_acceleration_profile = "flat"
touchpad_acceleration = 0.3
hover_focus = true
hover_focus_delay_ms = 250
```

## Status bar

Hold <kbd>Super</kbd> for tab numbers or <kbd>Super</kbd>+<kbd>Shift</kbd> for the full bar.
Use [i3status](https://i3wm.org/docs/i3status.html) or any [i3bar-compatible](https://i3wm.org/docs/i3bar-protocol.html) command.

```toml
[bar]
command = ["i3status"]
position = "bottom"
font_size = 18.0
```

## Clipboard history

Sessions share clipboard history until logout by default. It keeps up to 16 MiB of text and 64 MiB of PNG, JPEG and WebP images.

```toml
[clipboard]
history_entries = 100 # 0 disables the history
persist = false       # true stores the history unencrypted in ~/.local/state/ratspace/clipboard.db
```

Restart the session after changing `persist`. Turning it off leaves saved entries on disk.
To clear them first, set `history_entries = 0` with `persist = true` and run `ratspace reload`.

## Animations

Under `[compositor.animations]`, set durations in milliseconds, such as `tab_ms = 140`. Use `0` to skip one animation or `enabled = false` to disable all.

Session rendering follows the display refresh rate up to 60 FPS. Change `max_fps` under `[output]` to set a different limit. Check it with `ratspace workspace stats`.

## Remote apps

`[stream]` sets how this session sends graphical apps to [remote and terminal viewers](remotes.md). Viewers that support it get JPEG frames, about 25 times smaller than raw pixels. Older viewers get raw pixels.

```toml
[stream]
max_fps = 30 # app frames per second for each viewer, 5 to 240
jpeg_quality = 85 # 1 to 100, or 0 to always send raw pixels
max_width = 1600 # largest app frame to ask of a remote session
max_height = 960
follow_viewer_size = false # resize to a remote desktop viewer while no local screen shows the session
```

`max_fps` and `jpeg_quality` apply on the machine running the apps. `max_width` and `max_height` apply on the machine viewing them. They go up to 2560 x 1600 for JPEG; raw pixels stop at 1600 x 960. Each frame waits for the viewer to receive the previous one, so a slow link still lowers the frame rate and then the size.

With `follow_viewer_size = true` on the machine running the apps, a session that no local screen shows takes the screen size of the remote desktop viewing it, such as `ratspace attach server:work` from a 16:10 laptop. Apps lay out for that screen and its display scale. Raise `max_width` and `max_height` on the viewer to at least its screen size to get app frames unscaled. Attaching a local screen gives the session that screen's size again, and detaching it hands the size back to the remote viewer. Importing panes leaves the size alone.

## Wallpaper

Use a center-cropped PNG, JPEG, or WebP. Set the multiplexer and Space wallpapers independently:

```toml
[theme]
background_image = "~/Pictures/wallpaper.jpg"
pane_opacity = 0.8

[theme.space]
background_image = "~/Pictures/space.jpg"
```

`pane_opacity` ranges from `0.0` (transparent) to `1.0` (opaque) and only affects the multiplexer. Space shows its starfield when `theme.space.background_image` is unset or the image can't be loaded on attach. The splash and session picker are unchanged.

Relative paths start at the config directory. Run `ratspace reload` to apply changes; if an image can't be loaded during reload, the current settings stay in effect.

## X11 applications

Install `xwayland-satellite` with `-listenfd` support and restart your session. Each session gets its own X11 display, including `ratspace --headless`. XWayland starts when the first X11 app connects.

Apps that pass a launch token open in the pane that started them. Other X11 apps use the focused pane. For GPU acceleration, attach a graphical viewer before starting your first X11 app.

Set `DISPLAY` in `[env]` to use an existing X server instead. Restart the session after changing this setting.
