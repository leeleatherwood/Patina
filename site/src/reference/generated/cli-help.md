<!-- Generated from the code by `PATINA_BLESS=1 cargo test -p patina-cli docs`. Do not edit: change the code and generate it again. -->

```text
patina - open powertrain tuning and integration

USAGE:
    patina <COMMAND> [OPTIONS]

COMMANDS:
    monitor <URI>   watch a CAN channel, decode known frames, optionally log
    identify <URI>  list the modules on a vehicle and the software each says it runs
                    (calibration IDs); asks for the VIN only with --vin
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
    flash probe <URI> --module <ID>
                    map a module's diagnostic sessions: try service 10 for each session byte
                    and report which it enters, and how it answers a memory read (service 23)
                    in each. Reads nothing from memory; only switches sessions, which lapse
    flash memory <URI> --controller <ID> --address <A> --size <N>
                    read a few bytes of whatever controller is there, the way the named one
                    is read: to find out whether an unknown controller answers as it does.
                    With --out <FILE>, read a longer stretch into a new file; run again
                    after a stop, it goes on where it was
    flash write <URI> --file <IMAGE> --confirm <SHA-256> --backup <FILE>
                    reprogram a controller: its image read and kept first, every check made
    flash recover <URI> --controller <ID> --file <IMAGE> --backup <FILE> --confirm <SHA-256>
                    finish a write that stopped after the erase: the controller, left in its
                    loader, cannot be read, so the backup that write kept stands for it
    flash           list the flash methods and the controllers that have one
    engine          run the engine: the shared session, served to AI clients (MCP) and the GUI
    permissions     print a recommended Claude Code permission profile for Patina's tools
    mcp             stdio MCP server for clients that start one: relays to the engine at
                    the port, starting one (`patina engine`) when none is there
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
    --module <ID>          memory: ask this module instead of the one the definition names,
                           by its id as `patina identify` lists it (e.g. 7E9)
    --param <KEY=VALUE>    memory: a setting of the flash method in place of the definition's
                           [flash.params] (e.g. read_address_bytes=3); may be repeated
    --address <A>          memory: the first byte, decimal or 0x hex
    --size <N>             memory: how many bytes (default 16), up to 4096, or 16 MiB with --out
    --confirm <SHA-256>    write: the image's SHA-256, as `patina flash write` without it
                           prints; anything else is refused before a frame is sent

MCP OPTIONS:
    --port <N>             the engine's port (default 7878)
    --no-start             only relay; never start an engine
    --project, --journal, --no-journal, --tables, --demo
                           passed to the engine it starts

CHANNEL URIS:
    slcan:COM5                       CANable on COM5, 500 kbit/s, listen-only
    slcan:COM5?bitrate=125k          other bit rate
    slcan:COM5?mode=normal           allow transmitting (bench only); the only way to open a
                                     CANable with its stock firmware
    drive:jr913e                     a simulated drive; no hardware
    drive:jr913e?gears=true&speed=4  9AT reporting true gears, 4x speed

Channels open listen-only unless mode=normal is given. Definitions are read from the
nearest defs/ directory, or from $PATINA_DEFS.
```
