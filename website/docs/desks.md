# Desks

A desk is a set of tabs with its own panes and windows. Ratspace starts on
the **home** desk. Open a desk for each thing you work on and switch
between them: each desk keeps its own tabs, layout, focus and apps.

A desk can be opened for a **project** (a directory), and on another
**machine**. New terminals in that desk start in the project's directory, on
that machine. A project can have several desks, for example one per task.

| Key | Action |
| --- | --- |
| <kbd>Leader</kbd>+<kbd>D</kbd> | Switch desks, or open one for a project |
| <kbd>Leader</kbd>+<kbd>Tab</kbd> | Go back to the previous desk |
| <kbd>Leader</kbd>+<kbd>.</kbd> / <kbd>,</kbd> | Next or previous desk |
| <kbd>Leader</kbd>+<kbd>`</kbd> | The home desk |

<kbd>Leader</kbd>+<kbd>1</kbd> to <kbd>9</kbd>, new tabs and the tab bar work
within the active desk. Once there's more than one desk, the bar shows the
desk's name before its tabs.

When a desk's last pane closes, the desk closes and Ratspace returns to the
desk you used before it. The home desk can be closed too; <kbd>Leader</kbd>+<kbd>`</kbd>
opens it again.

## Projects and machines

The switcher lists open desks first, the most recently used at the top, then
projects. Picking a project opens a new desk for it, even if one is open.

```toml
[desks]
inherit_cwd = true          # new tabs and splits start where the active pane is
project_roots = ["~/src"]   # every Git checkout in ~/src is a project

[[machines]]
name = "server"
ssh = "me@server.example"   # defaults to the name
ssh_args = ["-p", "2222"]

[[projects]]
name = "website"
path = "~/src/website"      # "~/" is the home directory on that machine
machine = "server"          # omit for this machine
```

Terminals in a desk on another machine are SSH sessions (`ssh -t`), started
in the project's directory. Set up keys and host keys so `ssh <destination>`
works without prompts.

## From the CLI

```sh
ratspace desk list
ratspace desk open --project website
ratspace desk open --machine server --cwd '~/scratch' --name experiments
ratspace desk open --cwd .            # a desk for the current directory
ratspace desk focus website
ratspace desk rename desk-3 review
ratspace desk close review
ratspace desk projects
```

Desks accept names wherever they accept IDs. `ratspace desk meta` stores
small JSON values on a desk for scripts and plugins:

```sh
ratspace desk meta website --set task=42 --set note='"draft"'
ratspace desk meta website --unset note
```
