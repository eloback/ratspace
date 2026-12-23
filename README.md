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

**Leader** is the [modifier key you hold for shortcuts](website/docs/README.md#configure-the-leader-key).

Use **Leader+E** to [browse files and Git diffs](website/docs/components.md#explore-a-project),
**Leader+A** to [check activity](website/docs/components.md#activity), or **Leader+P** to
[inspect ports and connections](website/docs/components.md#ports). Press **Tab** in
Activity or Ports to switch between the source pane and the whole workspace.

[Build your own Ratatui pane](website/docs/components.md#create-a-component) and open it
in a running Ratspace session.

```sh
ratspace component new my-panel
ratspace component run my-panel
```

## Documentation

Read the [getting started guide](website/docs/README.md), explore
[native components](website/docs/components.md), or use the
[workspace API and CLI](website/docs/api.md) to automate Ratspace.

## Configuration

See [crates/ratspace/config/ratspace.toml](crates/ratspace/config/ratspace.toml).

## License

Ratspace is licensed under either the [MIT license](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.

## Note

I'm building this live:

- https://www.youtube.com/@orhundev
- https://www.twitch.tv/orhundev
