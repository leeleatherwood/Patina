# Build and run Patina

**Status:** Works

In this tutorial you build Patina from its source code, check that it finds its definitions,
and open the desktop app. Most of the time goes into compiling.

Patina has no installers yet. It is developed and tested on Windows. Building on Linux or
macOS has not been tried.

## Before you start

- **Rust**, installed with [rustup](https://rustup.rs). Patina builds with the current
  stable toolchain.
- **Git**, to get the source code.

## 1. Get the source code

Clone the repository and go into its folder:

```sh
git clone REPOSITORY_URL patina
cd patina
```

Run every command in these tutorials from this folder. Patina looks for its definitions in
the `defs/` folder here.

## 2. Build and install the command

```sh
cargo install --locked --path crates/patina-cli
```

This compiles Patina and puts the `patina` command in Cargo's `bin` folder, which rustup has
already added to your `PATH`. The first build takes several minutes.

## 3. Check the definitions

```sh
patina defs
```

Patina loads every definition file, checks them all, and lists what they describe:

```text
Definitions in …\patina\defs — all valid
22 standard tables, 3 message sets, 9 controllers, 2 engines, 5 transmissions, 3 vehicles, 1 patches

Message sets
  fca-8hp-pt                     64 messages @ 500000 bit/s  FCA CAN-C as the ZF 8HP Gen 1 TCU (1034420267) sees it
…
```

The numbers grow as definitions are added. If you see
`no definitions directory found`, you are not inside the repository folder. Go back to it,
or set the `PATINA_DEFS` environment variable to the full path of its `defs` folder.

## 4. Install and open the desktop app

```sh
cargo install --locked --path crates/patina-gui
```

```sh
patina-gui
```

The window opens with an empty editor that says **No table open**. Along the top are the
menus **File**, **Flash**, **Diagnostics**, **Edit**, **View** and **Help**.

The app also starts Patina's MCP server on `127.0.0.1:7878`, for your AI client. Start it
with `--no-mcp` if you do not want that.

## What you have now

- The `patina` command, for scripts and quick jobs. `patina help` lists everything it does;
  see also [Command line](../reference/command-line.md).
- The desktop app, `patina-gui`.

## Next

[Your first tune project](first-tune-project.md): read a demo image, edit a table, save
versions and build a new image.
