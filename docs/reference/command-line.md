# Command line

The `patina` command: every subcommand and option, the interfaces it reads and writes
through, and its flash methods. The listings on this page are generated from the code.

To build and install `patina` from the repository:

```sh
cargo install --locked --path crates/patina-cli
```

## Commands and options

This is what `patina help` prints.

```text
patina - open powertrain tuning and integration

USAGE:
    patina <COMMAND> [OPTIONS]

COMMANDS:
    monitor <URI>   watch a CAN channel, decode known frames, optionally log
    sim             run the launch-and-cruise drive in the simulator and report
    defs            check the definitions and list what they describe
    interfaces      list what controllers are read through and written with: hardware on
                    the bus, or another tool's files (an image file, RomRaider, TunerPro)
    read <INTERFACE> --project <DIR>
                    read a controller through an interface and start a tune project from it
    write <INTERFACE> --project <DIR>
                    build a saved version and write it through an interface
    patch <ID> --file <IMAGE> --out <FILE>
                    apply a patch (defs/patches) to a stock image file, its checksums
                    fixed; refused unless the image is the software it is for
    flash read <URI> --out <FILE>
                    read a controller's whole image over the bus with its flash method
    flash write <URI> --file <IMAGE> --confirm <SHA-256> --backup <FILE>
                    reprogram a controller: its image read and kept first, every check made
    flash recover <URI> --controller <ID> --file <IMAGE> --backup <FILE> --confirm <SHA-256>
                    finish a write that stopped after the erase: the controller, left in its
                    loader, cannot be read, so the backup that write kept stands for it
    flash           list the flash methods and the controllers that have one
    engine          run the engine: the shared session, served to AI clients (MCP) and the GUI
    permissions     print a recommended Claude Code permission profile for Patina's tools
    mcp             stdio MCP server for clients that start one: relays to a running
                    engine, or hosts one while the client is connected
    ports           list serial ports and what they look like
    adapters        list interface drivers and the networks they reach
    networks        list vehicle networks and their OBD-II pins

MONITOR OPTIONS:
    --raw              print every frame (default: a per-ID summary each second)
    --log <FILE>       write every frame to FILE: MDF 4 for a .mf4 file, with the
                       decoded signals; candump -l format otherwise
    --seconds <N>      stop after N seconds
    --count <N>        stop after N frames
    --messages <SET>   decode with this message set only (default: all)
    --quiet            print nothing but the final totals

SIM OPTIONS:
    --vehicle <ID>         vehicle definition (default: the first whose transmission has its
                           own controller)
    --trans <ID>           transmission id (re5r05a, re7r01b, jr913e, ...)
    --true-gears           report real gear numbers on the bus
    --virtual-cap <N>      report gears above N as N
    --plausibility         enable the ECM's hypothetical ratio-plausibility monitor
    --trace <FILE>         write every bus frame to FILE in candump format

ENGINE OPTIONS:
    --port <N>             listen on 127.0.0.1:N (default 7878)
    --project <DIR>        the project to work in (default: $PATINA_PROJECT, else the project
                           the current folder is in); journal, backups and saved state go in
                           its .patina/, or with no project in a folder of your own
    --journal <FILE>       session journal (default session.jsonl in that .patina/; resumed if
                           present)
    --no-journal           keep the session in memory only
    --tables <FILE>        load calibration tables (JSON array) into the draft
    --demo                 load projects/demo/demo-calibration.json (invented values)

READ AND WRITE OPTIONS:
    --project <DIR>        the tune project (read: a new or empty folder)
    --file <FILE>          for another tool's files: the file to read or write
    --setting <S>          the interface's setting: its port, or its definitions folder
                           (RomRaider: e.g. the NissanDefinitions folder; TunerPro:
                           a folder of XDF files)
    --name <TEXT>          read: the project's name (default: the folder's)
    --vehicle <TEXT>       read: the vehicle, as free text (year, model, engine)
    --definition <N>       read: which identifying definition, when several do (default 1)
    --version <N>          write: the version (0 is stock; default the latest save)
    --slot <SLOT>          write: the controller (default the first)

FLASH OPTIONS:
    --controller <ID>      the controller definition (default: the one whose software the
                           controller on the channel holds)
    --confirm <SHA-256>    write: the image's SHA-256, as `patina flash write` without it
                           prints; anything else is refused before a frame is sent

MCP OPTIONS:
    --port <N>             the engine's port (default 7878)
    --no-start             only relay; never host an engine
    --project, --journal, --no-journal, --tables, --demo
                           as for engine, when hosting one

CHANNEL URIS:
    slcan:COM5                       CANable on COM5, 500 kbit/s, listen-only
    slcan:COM5?bitrate=125k          other bit rate
    slcan:COM5?mode=normal           allow transmitting (bench only)
    drive:jr913e                     a simulated drive; no hardware
    drive:jr913e?gears=true&speed=4  9AT reporting true gears, 4x speed

Channels open listen-only unless mode=normal is given. Definitions are read from the
nearest defs/ directory, or from $PATINA_DEFS.
```

The help lists only a few channel URIs. All of them are in [Channel URIs](channel-uris.md).

## Interfaces

`patina interfaces` lists what `patina read` and `patina write` can use: hardware on the
vehicle's bus, or another tool's files. The same list is the desktop app's
**Flash › Read Vehicle…** picker.

| Interface | Name | Kind | Ready | What it is | Setting |
|---|---|---|---|---|---|
| `slcan` | SLCAN serial (CANable, CANable 2.0 / PRO, clones) | on the vehicle | yes | Opens listen-only unless mode=normal. Classic CAN only (FD frames skipped). Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `COM5`) |
| `tcp` | SLCAN over TCP (a simulator's wire, or a network CAN bridge) | on the vehicle | yes | Connects and talks SLCAN as to a CANable; opens listen-only unless mode=normal. With ?serve it listens and plays the adapter (patina-bench's harness). Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `127.0.0.1:35000`) |
| `vpw` | J1850 VPW over TCP (a simulator's wire) | on the vehicle | not yet: No flash method reads or writes a controller over this network yet (they talk CAN). | Whole J1850 frames (no CRC) as hex lines on a socket; opens listen-only unless mode=normal. With ?serve it listens and plays the bus's other end (patina-bench's harness for a J1850 controller). | Port (e.g. `127.0.0.1:35000`) |
| `gsusb` | candleLight / gs_usb (CANable with candleLight firmware) | on the vehicle | not yet: Patina cannot drive this adapter yet. | Native USB, no serial port. Needs a libusb / WinUSB backend. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `0`) |
| `socketcan` | Linux SocketCAN | on the vehicle | not yet: Patina cannot drive this adapter yet. | Any adapter Linux supports, including the CANable in either firmware. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `can0`) |
| `j2534` | SAE J2534 pass-thru (Tactrix OpenPort 2.0, Drew, Mongoose, VCX) | on the vehicle | not yet: Patina cannot drive this adapter yet. | Windows DLL interface; the route to K-line and J1850 for GM, Ford and older Nissan. 32-bit DLLs need a helper process. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `op20pt32`) |
| `m2` | Macchina M2 (GVRET / SavvyCAN firmware) | on the vehicle | not yet: Patina cannot drive this adapter yet. | Arduino Due based: two CAN channels, single-wire CAN, K-line / LIN and J1850 on the board; its firmware decides which a driver can reach. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `COM8`) |
| `elm` | ELM327 / OBDLink (STN11xx/STN2xxx) scan tools | on the vehicle | not yet: Patina cannot drive this adapter yet. | Request/response diagnostics and slow monitoring; not fast enough for flashing or full-bus capture on ELM clones. STN chips do better. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `COM6`) |
| `kline` | FTDI "dumb" K-line cable (KKL / VAG-COM style) | on the vehicle | not yet: Patina cannot drive this adapter yet. | Bit-banged timing for 5-baud and fast init; what nisprog uses for pre-CAN Nissan. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `COM7`) |
| `image` | Image file | another tool's files | yes | A controller's whole image as a plain file (.bin), from any tool that reads or flashes one. Patina's own definitions describe it. | — |
| `romraider` | RomRaider | another tool's files | yes | RomRaider's image files (.bin), described by RomRaider's own definitions (XML), e.g. NissanDefinitions for Nissan. Patina converts the definition that identifies the image and keeps that copy in the project. | Definitions folder (e.g. `NissanDefinitions`) |
| `tunerpro` | TunerPro | another tool's files | yes | TunerPro's image files (.bin), described by TunerPro definitions (XDF), e.g. the community definitions for GM's LS engine controllers. Patina converts the definition that fits the image and keeps that copy in the project. | Definitions folder (e.g. `XDF`) |
| `lockstep` | Virtual controller in lockstep (emulated image, for reading and reprogramming) | on the vehicle | yes | Runs the controller image on its board alone on the diagnostic wire, key on and engine stopped; its time passes only while Patina waits for it, so a whole read or reflash runs as fast as the emulator and never late. What it is written to stays in memory: the file is never changed. Reads and writes a controller whose definition names a flash method, found on the bus by its software. | Port (e.g. `/path/to/rom.bin`) |

## Flash methods

`patina flash` with no arguments lists the flash methods in this build and the controllers
whose definitions name one.

> [!WARNING]
> No flash method has written to a real controller yet. The one below has been run only
> against an emulated controller.

Flash methods in this build: `nissan-ncs-can`.

| Controller | Method | Evidence | Writes |
|---|---|---|---|
| `nissan-ecm-vk56de-armada-2011` | `nissan-ncs-can` | [O] | `0x8200`–`0x100000` |
