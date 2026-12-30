# Patches on top of Ratspace

The `fork` branch is upstream `main` at **d8a62c6** (v0.5.0 plus 60 commits)
and the commits below, one per fix, so each can be dropped when upstream has it.
`git log d8a62c6..fork` explains each one. The old fork, `old-fork` (desks, host
daemon, web app), is no longer developed.

| Commit | Without it | Upstream |
| --- | --- | --- |
| `fix(session)`: render on the GPU with NVIDIA | Sessions on NVIDIA render in software | to propose |
| `fix(render)`: wait for the GPU before showing a window | Apps can flicker or show half-drawn frames on NVIDIA | to propose |
| `feat(input)`: `zwp_virtual_keyboard_v1` | `wtype` and `pass-menu` can't type into apps | to propose |
| `feat(config)`: a flat mouse acceleration profile | No flat mouse acceleration | open as [#55](https://github.com/orhun/ratspace/pull/55), for [#49](https://github.com/orhun/ratspace/issues/49) |
| `fix(input)`: event times in milliseconds | Timestamps jump, which can confuse double clicks and scrolling | to propose |
| `fix(input)`: drag and drop coordinates | Drops miss windows away from the top left | to propose |
| `fix(input)`: no pointer motion before each scroll | Steam and other Chromium apps on X11 ignore scrolling | to propose |
| `fix(costs)`: find agents run through Nix wrappers | Costs and session resume miss Claude Code and Codex | to propose |
| `feat(input)`: relative motion and pointer constraints | Games can't capture the mouse | to propose |
| `fix(session)`: keep modifiers held across a switch | A held leader stops working after switching sessions | to propose |
| `feat(session)`: screen lockers, idle daemons and display power | swaylock, swayidle and wlopm don't work, so the screen never locks or turns off | to propose, from the `session-lock-idle` branch |

Dropped because upstream has them: the SSH installer test in the Nix sandbox
([#41](https://github.com/orhun/ratspace/pull/41)), sampling the front DMA-BUF
via a texture ([#48](https://github.com/orhun/ratspace/pull/48)) and letting
`[env]` set `DISPLAY` ([#52](https://github.com/orhun/ratspace/pull/52)).

## Known limits

- Mouse capture needs Ratspace on its own TTY, not in a window. It covers the
  whole window, even if an app asks for a smaller region.
- On NVIDIA, screen sharing copies through shared memory, which is slower than
  the GPU path other cards use.

## Update to a newer upstream

```sh
git fetch upstream
git rebase --onto upstream/main d8a62c6 fork # skip commits upstream merged
nix build .#ratspace                         # runs the tests
# In `nix develop`, on a machine with a GPU:
cargo test --features tty --test sessions -- --ignored gpu_session
```

Then update the base commit above.

A few upstream session tests are flaky. Rerun before looking for a cause.
