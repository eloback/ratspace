# Ratspace fork

Upstream [Ratspace](https://github.com/orhun/ratspace) plus a few patches, one
commit each, so each can be dropped when upstream has it.

- **Branch:** `fork`
- **Based on:** upstream `main` at `4755881` (v0.6.0)
- **Patches:** 15 kept, 7 dropped
- **Upstream status checked:** 2026-12-31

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

### Space

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Move and resize panes from the API**<br>`feat(space)` | `ratspace place` and `pane.place` set the position and size of one or more panes in one step. Snapshots report the tiled layout's size as `space_grid`. On `feat/space-layout` | To propose | +432 −1 |
| **Picture of all of Space**<br>`feat(capture)` | `ratspace screenshot space` saves every pane in one PNG, also outside the view and without a display. `--no-copy` keeps screenshots out of the clipboard. On `feat/space-layout`, where it applies without the JPEG patch | To propose | +464 −15 |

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
| Screen lock, idle and display power (swaylock, swayidle, wlopm) | v0.6.0 has its own lock, Spacelock. Not covered: a playing video doesn't hold off the lock, the display isn't turned off, and suspending without <kbd>Super</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> doesn't lock. The old patch is on `session-lock-idle` |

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
   they need `/usr/bin/sh` and `/usr/bin/cat`. Check failures against upstream.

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
