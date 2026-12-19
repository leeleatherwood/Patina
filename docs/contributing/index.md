# Contributing

Patina is developed in the open. This section is for people who want to change Patina or its
documentation.

## The documentation

This site is built with [mdBook](https://rust-lang.github.io/mdBook/) from the `site/` folder
of the repository. A change is checked by the `docs` workflow: the generated pages are
current, the book builds, and its internal links resolve.

To preview it while you write:

1. Install mdBook:

   ```sh
   cargo install --locked mdbook
   ```

2. From the repository root, serve the site:

   ```sh
   mdbook serve site --open
   ```

   The page in your browser reloads each time you save a file.

3. Before you open a pull request, build it once and fix any warnings:

   ```sh
   mdbook build site
   ```

4. After your change is merged, publish the site. The script builds it into `docs/` and
   commits it there; GitHub Pages serves `docs/` from `main` once it is pushed:

   ```sh
   python -X utf8 site/publish.py
   ```

Every page follows the [documentation style guide](style-guide.md). The most important rule:
**the code is the source of truth.** A page that disagrees with the code is wrong, however old
or careful it is.

After each commit that changes the code or the definitions, a check lists the pages that likely
describe the change and any page that still names a file the commit removed. It reports and
never blocks. Turn it on once in your clone:

```sh
git config core.hooksPath .githooks
```

The same setting turns on a second hook: on a push, once `target/` is over 10 GB, it clears
the Rust build cache (`cargo clean`) in the background, without delaying the push. Cargo keeps
every old build of a crate, so `target/` otherwise grows by gigabytes a day. After a clean, the
next build compiles from scratch.

The commit check runs `.claude/hooks/docs_check.py`; `python .claude/hooks/docs_check.py --rev COMMIT` checks
an earlier commit. In Claude Code the repository's own hook runs the same check and hands the
result to the AI.

## The code

The [crate map](crate-map.md) says which crate and module to open. [Adding an MCP
tool](mcp-tools.md) has the conventions every tool follows. A few rules hold everywhere:

- **Code knows families; data knows members.** Facts about one engine, controller or vehicle
  go in `defs/`; behaviour that must run goes in a vendor crate. See
  [Definitions and vendor crates](../concepts/definitions.md).
- **Every fact carries an [evidence grade](../concepts/evidence-grades.md)**, in definitions
  and in code comments. A grade is never raised without new evidence.
- **Code that runs inside a controller is C or assembly**, built with a SuperH cross-compiler
  (`sh-elf-gcc`). Rust has no practical SuperH target. Exploratory scripts may start in
  Python and move to Rust once they settle.
- **A patch never carries over code that writes a controller's adaptations, its non-volatile
  memory or its event log** without an explicit decision written down with it.
- **A flash method's recovery path is written down before it is used on a real controller**:
  how to bring the controller back after a failed write. The `nissan-ncs-can` method's is
  not written yet.
- **Tests that need an image that cannot be redistributed** find it by its software
  (`patina_re::rig::find_image`, which looks in the projects' `images/` folders) and skip
  without it.
- The emulator crate, `patina-re`, is optimized even in debug builds: unoptimized it runs at
  about a tenth of real time.
- `cargo clippy --all-targets` stays clean, and the generated reference pages stay current
  (`PATINA_BLESS=1 cargo test -p patina-cli docs` regenerates them).
