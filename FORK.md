# Ratspace fork

Upstream [Ratspace](https://github.com/orhun/ratspace) plus a few patches, one
commit each, so each can be dropped when upstream has it.

- **Branch:** `fork`
- **Based on:** upstream `main` at `4755881` (v0.6.0)
- **Patches:** 23 kept, 7 dropped
- **Upstream status checked:** 2027-01-01

## Patches

Find a patch's commit with `git log --oneline 4755881..fork`. Lines are those
added and removed: the bigger the patch, the likelier a conflict when updating.

### Input

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Mouse capture**<br>`feat(input)` | Relative motion and pointer constraints, so games can capture the mouse | To propose | +473 −24 |
| **Virtual keyboard**<br>`feat(input)` | `zwp_virtual_keyboard_v1`, so `wtype` and `pass-menu` can type into apps | To propose | +17 |
| **Event times**<br>`fix(input)` | Sends milliseconds. Timestamps jumped, which can confuse double clicks and scrolling | To propose | +21 −21 |
| **Drag and drop position**<br>`fix(input)` | Drops land in windows away from the top left | To propose | +5 −2 |
| **Scrolling in X11 apps**<br>`fix(input)` | No pointer motion before each scroll, which made Steam and other Chromium apps ignore it | To propose | +8 −1 |

### Rendering

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **NVIDIA GPU rendering**<br>`fix(session)` | Sessions on NVIDIA render on the GPU instead of in software | To propose | +75 −17 |
| **Wait for the GPU**<br>`fix(render)` | No flicker or half-drawn windows on NVIDIA | To propose | +134 |

### Sessions and agents

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Held modifiers**<br>`fix(session)` | A held leader keeps working after switching sessions | To propose | +47 −21 |
| **Agents in Nix wrappers**<br>`fix(costs)` | Costs and session resume find Claude Code and Codex | To propose | +2 −2 |
| **Open panes without focus**<br>`feat(api)` | `--no-focus` on `run`, `spawn` and `component run` (`focus: false` in the API) leaves the focused pane, tab, fullscreen window and Space camera alone. On `feat/open-without-focus` | To propose | +394 −18 |
| **Popups from scripts**<br>`feat(api)` | `ratspace run --popup --width 50 --height 40` opens a command in a floating pane, as `ExecPopup` shortcuts do. On `feat/run-popup` | To propose | +177 −19 |
| **Workflow warnings**<br>`feat(snapshots)` | `snapshot import` points out misspelled settings and missing directories, which restoring skips. On `feat/snapshot-warnings` | To propose | +233 −6 |

For whoever maintains them:

- **Without focus:** `state/background.rs` adds the pane without focusing it, rather
  than going back afterwards, so nothing flickers and menus stay open.
- **Popups:** conflicts with the patch above in `cli.rs`, `control.rs` and
  `protocol.md`. Keep both, and refuse `--popup` with `--no-focus`, as components do.
- **Warnings:** `multiplexer/snapshot/warnings.rs` lists the settings of each
  component. Update it when a component's `restore_config` changes, or import
  warns about a setting that works.

### Screen lock

All three add to upstream's own lock, Spacelock. The last two conflict with each
other and with the first in `locker.rs` and the docs: keep both sides.

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Lock before sleep**<br>`feat(lock)` | Locks when the lid closes or anything else suspends the machine, and holds sleep back until the lock shows. Only on a TTY. `spacelock.lock_on_sleep = false` turns it off. On `feat/lock-before-sleep` | To propose | +223 −6 |
| **Videos hold off the lock**<br>`feat(lock)` | `idle-inhibit-unstable-v1`: a visible app, such as a video, holds off the idle lock. Time asleep still counts. On `feat/idle-inhibit` | To propose | +268 −7 |
| **Display off**<br>`feat(lock)` | `spacelock.display_off_seconds` turns the display off behind the lock. Only on a TTY, off by default. On `feat/lock-display-off` | To propose | +124 −1 |

**Not tested on real hardware (2027-01-01):** an actual suspend, and the display
turning off and on again. The logic has unit tests, and sleep ran against a fake
logind. Before proposing the display patch, try it on NVIDIA.

### Space

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Move and resize panes from the API**<br>`feat(space)`, `docs(space)` | `ratspace place` and `pane.place` set the position and size of one or more panes in one step. Snapshots report the tiled layout's size as `space_grid`. On `feat/space-layout` | To propose | +471 −8 |
| **Picture of all of Space**<br>`feat(capture)` | `ratspace screenshot space` saves every pane in one PNG, also outside the view and without a display. `--no-copy` keeps screenshots out of the clipboard. On `feat/space-layout`, where it applies without the JPEG patch | To propose | +464 −15 |
| **Camera after closing a pane**<br>`fix(space)` | Centers the pane that gets focus unless all of it is already on screen. Upstream stays put if even one column of it shows. A close during an animation is followed when it ends On `fix/space-close-camera` | To propose | +92 −5 |
| **Undo placements**<br>`feat(space)` | `ratspace place --undo` puts back the panes moved by the last `place`, up to 32 times. On `feat/place-undo`, which builds on `feat/space-layout` | To propose | +131 −15 |

Try placing and the picture in a scratch session, not on your desktop:

```sh
ratspace session create demo
ratspace -s demo spawn
ratspace -s demo mode space
ratspace -s demo place pane-1 --x 0 --y 0 --width 120 --height 40
ratspace -s demo screenshot space --no-copy
ratspace session stop demo
```

Usage is in [api.md](website/docs/api.md#arrange-space-from-a-script), and every
field, limit and error in [protocol.md](website/docs/protocol.md#place-panes).
For whoever maintains the patches:

- **Placing** is in `state/space/arrange.rs`. It only does what it's told:
  collisions and half or full size belong in the calling script, which can
  read `space_grid` and the positions. It moves panes in Space and never changes
  the splits of the tiled view.
- **Undo** keeps the previous positions in memory, until the session stops. It
  covers `pane.place` only, not panes moved by mouse or keyboard.
- **The picture** is drawn from each pane, not from the screen, so it works
  without a display. `state/api/capture/space.rs` collects the panes and renders
  one app at a time. `api/server/screenshot/space.rs` scales and labels them
  away from the display thread.
- **Conflict to expect:** the picture and the JPEG patch both change `Reply` in
  `state/api/capture.rs`. Keep both variants: `Viewer` with its `limit`, and
  `Space`, which has no limit.
- **Tests:** `cargo test --features tty --test sessions -- viewer::space::`. Not
  tested yet on a real screen or with GPU apps.

### Components

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Window Capture: crop, copy and save**<br>`feat(capture)` | <kbd>r</kbd> crops the capture on display instead of a new one, <kbd>c</kbd> copies it and <kbd>s</kbd> saves it to `window_capture.save_directory`. On `feat/capture-crop-save` | To propose | +171 −16 |

### Remote viewers

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **JPEG app frames**<br>`feat(protocol)`, `feat(stream)`, `docs` | Remote apps arrive as JPEG, about 25 times smaller than raw pixels, rendered at the viewer's size on the GPU. Uses capability bit 30 and packet kind 200, clear of upstream's own numbers. `[stream]` sets the frame rate, quality and size (up to 2560 x 1600) | To propose | +419 −28 |
| **Follow the viewer's size**<br>`feat(stream)` | With `stream.follow_viewer_size`, a session no local screen shows takes the screen size of the remote desktop viewing it. Builds on the JPEG patch | To propose | +193 −2 |
| **Images in the clipboard history**<br>`feat(clipboard)` | <kbd>Super</kbd>+<kbd>Y</kbd> also keeps copied images and screenshots, with a preview. `clipboard.read` returns one. The history database gets a new version, which an unpatched Ratspace can't open: it then keeps its history in memory | To propose | +461 −63 |

## Dropped

| Patch | Now in upstream |
| --- | --- |
| SSH installer test in the Nix sandbox | [#41](https://github.com/orhun/ratspace/pull/41) |
| Screen sharing turning black (sample the front DMA-BUF via a texture) | [#48](https://github.com/orhun/ratspace/pull/48) |
| `[env]` can set `DISPLAY` | [#52](https://github.com/orhun/ratspace/pull/52), as part of its own X11 support |
| Flat mouse acceleration (`pointer.mouse_acceleration_profile = "flat"`) | [#55](https://github.com/orhun/ratspace/pull/55), merged from our PR |
| Copy the pairing invitation from Remotes (`clipboard.copy`) | [#60](https://github.com/orhun/ratspace/pull/60), merged from our PR |
| Copy the captured image | v0.6.0 copies captures as they are taken, and `clipboard.image` copies a PNG file |
| Screen lock, idle and display power (swaylock, swayidle, wlopm) | v0.6.0 has its own lock, Spacelock. The three patches under [Screen lock](#screen-lock) add what it was missing. The old patch is on `session-lock-idle` |

## Known limits

- Update every machine together. Before v0.6.0 the JPEG patch used numbers that
  upstream has since given another meaning, so old and new builds can misread
  each other's sessions.
- Mouse capture needs Ratspace on its own TTY, not in a window. It covers the
  whole window, even if an app asks for a smaller region.
- On NVIDIA, screen sharing copies through shared memory, which is slower than
  the GPU path other cards use.

## Update to a newer upstream

1. Rebase. Git skips patches that upstream merged unchanged; skip any others
   it now covers with `git rebase --skip`.

   ```sh
   git fetch upstream
   git rebase --onto upstream/main 4755881 fork
   ```

2. Build, which also runs the tests. A few upstream session tests are flaky, so
   rerun before looking for a cause.
   Some (`sources::*`, `ports::voice_selects…` at v0.6.0) always fail on NixOS:
   they need `/usr/bin/sh` and `/usr/bin/cat`. In `nix develop` these failed too,
   with and without the patches (2026-12-31):
   - `clipboard::tests::failed_delete…` and `held_keys…`
   - `recovery::recognizes_active_agents…`
   - `viewer::dragging_capture…`, `remotes_browses…`, `spacebar_hover…` and
     `remote::voice_and_quick_dictation…`

   For other failures, rerun with `--test-threads 4` and compare with upstream.

   ```sh
   nix build .#ratspace
   ```

3. Test GPU sessions, on a machine with a GPU:

   ```sh
   nix develop -c cargo test --features tty --test sessions -- --ignored gpu_session
   ```

4. Update this file: the base commit (also in the commands), the patches and
   their upstream status.

The old fork (desks, host daemon, web app) is on `old-fork` and no longer
developed.
