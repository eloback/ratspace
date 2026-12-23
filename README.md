# ratspace 🐀🌌

_Your terminals and apps, together in one space 🌌_

Ratspace is a terminal-first desktop environment with a built-in multiplexer.

https://github.com/user-attachments/assets/17322a24-44d2-4594-90d7-ee144d222495

## Try it out

Under Linux/Wayland:

```
cargo run
```

From TTY:

```
cargo run --features tty -- --tty
```

## Components

Press **Alt+E** to [browse the focused pane’s project and review Git diffs](docs/components.md#explore-a-project).

[Build your own Ratatui pane](docs/components.md#create-a-component) and open it
in a running Ratspace session.

```sh
ratspace component new my-panel
ratspace component run my-panel
```

## Configuration

See [crates/ratspace/config/ratspace.toml](crates/ratspace/config/ratspace.toml).

## License

Ratspace is licensed under either the [MIT license](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.

## Note

I'm building this live:

- https://www.youtube.com/@orhundev
- https://www.twitch.tv/orhundev
