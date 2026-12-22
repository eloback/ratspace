# ratspace 🐀🌌

_Your terminals and apps, together in one space 🌌_

Ratspace is a terminal-first desktop environment with a built-in multiplexer.

https://github.com/user-attachments/assets/17322a24-44d2-4594-90d7-ee144d222495

![Ratspace switching between layouts](https://raw.githubusercontent.com/orhun/ratspace/main/assets/cycle.png)

## Try it out

Build from the workspace root with Rust 1.95 or newer on Linux. You'll need
`pkg-config` and the development files for Wayland, libxkbcommon and Fontconfig.

To run inside an existing Wayland session, use

```sh
cargo run
```

To run directly from a TTY, also install the development files for libinput,
libseat, libudev and GBM, then run

```sh
cargo run --features tty -- --tty
```

To install from a checkout, run `cargo install --locked --path crates/ratspace`.
Add `--features tty` to include TTY support.

## Configuration

The default configuration lives in [crates/ratspace/config/ratspace.toml](crates/ratspace/config/ratspace.toml).
The default status bar uses `i3status`. Set `command = []` under `[bar]` to disable it.

## License

Ratspace is licensed under either the [MIT license](https://github.com/orhun/ratspace/blob/main/LICENSE-MIT)
or the [Apache License, Version 2.0](https://github.com/orhun/ratspace/blob/main/LICENSE-APACHE),
at your option.

## Note

I'm building this live:

- https://www.youtube.com/@orhundev
- https://www.twitch.tv/orhundev
