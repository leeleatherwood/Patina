# Command line

The `patina` command: every subcommand and option, the interfaces it reads and writes
through, and its flash methods. The listings on this page are generated from the code.

To build and install `patina` from the repository:

```sh
cargo install --locked --path crates/patina-cli
```

## Commands and options

This is what `patina help` prints.

{{#include generated/cli-help.md}}

The help lists only a few channel URIs. All of them are in [Channel URIs](channel-uris.md).

## Interfaces

`patina interfaces` lists what `patina read` and `patina write` can use: hardware on the
vehicle's bus, or another tool's files. The same list is the desktop app's
**Flash › Read Vehicle…** picker.

{{#include generated/interfaces.md}}

## Flash methods

`patina flash` with no arguments lists the flash methods in this build and the controllers
whose definitions name one.

> [!WARNING]
> No flash method has written to a real controller yet. The one below has been run only
> against an emulated controller.

{{#include generated/flash-methods.md}}
