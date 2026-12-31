# Ratspace fork

Upstream [Ratspace](https://github.com/orhun/ratspace) plus a few patches, one
commit each, so each can be dropped when upstream has it.

- **Branch:** `fork`
- **Based on:** upstream `main` at `6700968` (v0.5.0 plus 83 commits)
- **Patches:** 14 kept, 5 dropped
- **Upstream status checked:** 2026-12-31

## Patches

Find a patch's commit with `git log --oneline 6700968..fork`. Lines are those
added and removed: the bigger the patch, the likelier a conflict when updating.

### Input

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **Mouse capture**<br>`feat(input)` | Relative motion and pointer constraints, so games can capture the mouse | To propose | +473 −24 |
| **Virtual keyboard**<br>`feat(input)` | `zwp_virtual_keyboard_v1`, so `wtype` and `pass-menu` can type into apps | To propose | +17 |
| **Event times**<br>`fix(input)` | Sends milliseconds. Timestamps jumped, which can confuse double clicks and scrolling | To propose | +20 −20 |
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
| **Screen lock, idle and display power**<br>`feat(session)` | Makes swaylock, swayidle and wlopm work | To propose, from the `session-lock-idle` branch | +1272 −43 |
| **Held modifiers**<br>`fix(session)` | A held leader keeps working after switching sessions | To propose | +47 −21 |
| **Agents in Nix wrappers**<br>`fix(costs)` | Costs and session resume find Claude Code and Codex | To propose | +2 −2 |

The screen lock patch also changes code from the mouse capture patch, so keep
their order.

### Remote viewers

| Patch | What it does | Upstream | Lines |
| --- | --- | --- | --- |
| **JPEG app frames**<br>`feat(protocol)`, `feat(stream)`, `docs`, merged from `feat/stream-quality` | Remote apps arrive as JPEG, about 25 times smaller than raw pixels, rendered at the viewer's size on the GPU. `[stream]` sets the frame rate, quality and size (up to 2560 x 1600) | To propose | +419 −28 |
| **Follow the viewer's size**<br>`feat(stream)`, merged from `feat/follow-viewer-size` | With `stream.follow_viewer_size`, a session no local screen shows takes the screen size of the remote desktop viewing it. Builds on the JPEG patch | To propose | +193 −2 |
| **Copy the captured image**<br>`feat(capture)`, merged from `feat/copy-capture` | <kbd>y</kbd> in Window Capture copies the last capture, for pasting into any app. `clipboard.copy` accepts an image `path` | To propose: the branch is on upstream `main`, ready for a PR | +99 −3 |
| **Images in the clipboard history**<br>`feat(clipboard)`, merged from `feat/clipboard-history-images` | <kbd>Super</kbd>+<kbd>Y</kbd> also keeps copied images, with a preview. Builds on the capture patch. The history database gets a new version, which an unpatched Ratspace can't open: it then keeps its history in memory | To propose, after the capture patch | +463 −74 |

## Dropped

| Patch | Now in upstream |
| --- | --- |
| SSH installer test in the Nix sandbox | [#41](https://github.com/orhun/ratspace/pull/41) |
| Screen sharing turning black (sample the front DMA-BUF via a texture) | [#48](https://github.com/orhun/ratspace/pull/48) |
| `[env]` can set `DISPLAY` | [#52](https://github.com/orhun/ratspace/pull/52), as part of its own X11 support |
| Flat mouse acceleration (`pointer.mouse_acceleration_profile = "flat"`) | [#55](https://github.com/orhun/ratspace/pull/55), merged from our PR |
| Copy the pairing invitation from Remotes (`clipboard.copy`) | [#60](https://github.com/orhun/ratspace/pull/60), merged from our PR |

## Known limits

- Mouse capture needs Ratspace on its own TTY, not in a window. It covers the
  whole window, even if an app asks for a smaller region.
- On NVIDIA, screen sharing copies through shared memory, which is slower than
  the GPU path other cards use.

## Update to a newer upstream

1. Rebase. Git skips patches that upstream merged unchanged; skip any others
   it now covers with `git rebase --skip`.

   ```sh
   git fetch upstream
   git rebase --rebase-merges --onto upstream/main 6700968 fork
   ```

2. Build, which also runs the tests. A few upstream session tests are flaky, so
   rerun before looking for a cause.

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
