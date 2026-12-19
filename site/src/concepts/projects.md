# Projects and where Patina keeps things

Patina is the tool; a **project** is what you use it on: one vehicle or one controller, with
its images, its builds and what you found. Keeping the two apart means Patina can be updated
without touching your work, and your images stay out of Patina's own folders.

## Patina's folders and yours

The Patina repository holds the tool and what anyone with the same hardware can use:

- `crates/`: the code;
- `vendors/`: the vendor crates that ship with Patina;
- `defs/`: [definitions](definitions.md) of hardware anyone may own;
- `site/`: the documentation (built into `docs/` for the web); `notes/`: the full research log
  and open work.

Your work goes in a project. Projects live in the repository's `projects/` folder, and Patina's
repository tracks them; a project's own `.gitignore` keeps out what it should not hold:

```text
projects/
  README.md        what goes where
  demo/            the demo controller's image and tables, invented, used by the tutorials
  my-truck/        yours
    patina.toml    the tune project, once a controller has been read into it
    defs/          definitions of your build, loaded over Patina's
    images/        stock reads and other images (found here by their software)
    ecm/           a tune project's controller slot
    scripts/       programs written for this project: a Cargo crate of its own
    captures/      bus logs (.mf4, candump), bench recordings
    notes/         what the build is and what was found
    .patina/       Patina's state for this project
```

Only what a project uses needs to exist. A project can also live anywhere else on disk.

Patina finds an image by the software it holds (`patina_re::rig::find_image`, matching the
`[[sim.software]]` signatures in the definitions), looking in the active project's `images/`
and then every project's. Its tests that need an image that cannot be redistributed find it
that way, and skip without it.

Rust in a project (`scripts/`, or a vendor crate only this project needs) is a Cargo crate of
its own: a `[workspace]` table of its own, since Patina's workspace does not include projects;
Patina's crates as path dependencies; and, to build into Patina's `target/` rather than compile
Patina a second time, a `.cargo/config.toml` with `[build] target-dir` pointing there. A
project's vendor crate implements `patina_vendor::Vendor`, and the project builds its own
program with it: `patina_cli::run(&[&patina_nissan::Nissan, &my_vendor::Mine])`.

To decide where something goes, ask whether it would help someone with the same hardware but a
different build. A fact about a controller, or code that understands a family of controllers,
belongs to Patina. Your vehicle build, your images and the scripts written for them belong to
the project.

Controller images are their makers' copyright. Keep them in projects, and decide for yourself
before you publish a repository that holds them.

## A project's definitions

A project's `defs/` has the same folders as Patina's `defs/`: your vehicle build, a controller
nobody else has, definitions you may not publish. While the project is active, Patina loads
them over its own library, `patina defs` marks them with `*`, and a vehicle of the project's
is the one Patina picks for its controller when you do not name one. An id defined in both is
an error. See [Definition files](../reference/definitions/index.md#your-own-definitions-a-projects-defs).

## The active project

Patina works in one project at a time. It is, in order:

1. the folder given with `--project` (`patina engine`, `patina mcp`, `patina-gui`,
   `patina-bench`);
2. the folder in the `PATINA_PROJECT` environment variable;
3. the nearest folder at or above the current folder that holds a `patina.toml`, or that sits
   directly in a `projects/` folder beside `defs/`.

So starting Patina from inside `projects/my-truck/` works in that project, with no option
needed. A `--project` given to a program holds for everything in it: the definitions it loads
and the state it keeps. `patina engine` prints the state folder it uses when it starts.

## The state folder

What Patina keeps between runs goes in the active project's `.patina/` folder:

| In `.patina/` | What |
|---|---|
| `session.jsonl` | the session journal: the engine carries on from it when it starts again |
| `session.jsonl.lock` | held by the engine keeping the journal, so a second one is refused |
| `backups/` | the image a flash reads from the controller and keeps before writing |
| `ecus/NAME/` | a simulated controller's EEPROM and RAM between runs |
| `captures/` | the virtual car's saved captures |
| `pages.json` | the desktop app's pages: the tabs on each and how they are arranged |

Git ignores `.patina/` everywhere. With no active project, the state goes in a folder of your
own instead: `%LOCALAPPDATA%\Patina` on Windows, `~/Library/Application Support/Patina` on
macOS, and `$XDG_STATE_HOME/patina` (or `~/.local/state/patina`) elsewhere.

## Related

- [Concept: Tune projects](tune-projects.md)
- [Concept: Definitions and vendor crates](definitions.md)
- [Tutorial: Your first tune project](../tutorials/first-tune-project.md)
