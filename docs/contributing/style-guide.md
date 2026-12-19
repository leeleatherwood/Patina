# Documentation style guide

How pages on this site are written. Follow it for every new or changed page.

## Who we write for

1. **People using Patina**: tuners, builders and mechanics. They know vehicles. They may not
   know Rust, git or reverse engineering.
2. **AI agents using Patina** on someone's behalf. They read one page at a time, often
   without the pages around it.
3. **Developers changing Patina.** They get the *Reference* section and the *Contributing*
   pages. Everything else is written for the first two readers.

## The code is the source of truth

The docs describe what the code does today, not what it did or will do.

- **Check every claim against the code** before you publish it: commands, flags, tool names,
  file paths, menu items, defaults and what a feature can do.
- **Run every command** you show, and copy its output from the run.
- **Generate rather than copy.** If a list exists in the code (MCP tools, CLI commands,
  definitions), the page is generated from it or links to the generated page.
- **Say how far each feature works.** Put a status line under the title of every page about a
  feature:

  | Status | Meaning |
  |---|---|
  | **Works** | used on real files or hardware |
  | **Simulator only** | works against Patina's simulated controllers or adapters, never tried on real hardware |
  | **Planned** | designed, not built. Say so in the first sentence |

  ```markdown
  # Clear trouble codes

  **Status:** Simulator only
  ```

## One fact, one place

Each fact lives on exactly one page. Other pages link to it instead of repeating it. Before
you write a definition, a list of steps or a table, search the site for it. If it exists,
link to it. If it is wrong, fix it where it is.

## Page types

Every page is one of four types. Do not mix them: a how-to does not stop to explain the
design, and a concept page has no numbered steps.

| Type | Section | Answers | Shape |
|---|---|---|---|
| Tutorial | Tutorials | "Teach me" | one guided path from nothing to a result, every step shown |
| How-to | How-to guides | "How do I…?" | a goal, prerequisites, numbered steps, the result, troubleshooting |
| Concept | Concepts | "Why does it work this way?" | prose and diagrams, no steps |
| Reference | Reference | "What exactly is…?" | complete, consistent tables and lists, little prose |

The knowledge base is a fifth kind: research notes on specific controllers, with an
[evidence grade](#evidence-grades) on every fact.

### How-to template

````markdown
# Read an image through TunerPro

**Status:** Works

Use this to start a tune project from an image file that a TunerPro XDF definition describes.

## Before you start

- An image file (`.bin`) read from the controller.
- A folder of XDF files, one of which fits the image.

## Steps

1. Open **Flash › Read Vehicle…**.
2. …

## Result

A new tune project with the image as its stock version.

## If it goes wrong

| What you see | What to do |
|---|---|
| "No definition fits this image" | … |
````

### Tutorial template

Like a how-to, with three differences: it starts from a fresh install, it uses files that ship
with Patina (`projects/demo/images/demo-ecm.bin`), and every step shows what the reader should now see.

### Concept template

````markdown
# Tune projects

One or two sentences: what this is and why it matters to the reader.

## (Sections that build the idea step by step)

## Related

- [How-to: Save, compare and restore versions](…)
- [Reference: Command line](…)
````

## Writing

- **Short sentences**: one idea each, rarely more than 25 words. Split long ones.
- **Lead with the point.** The first sentence of a page says what it is for. The first
  sentence of a section says what the section says.
- **Talk to the reader.** "You", present tense, active voice: "Patina refuses the write", not
  "the write is refused".
- **Every page stands alone.** An AI agent may land on it from search. No "as above", no
  "see the previous section" without a link.
- **Define a term the first time a page uses it**, or link to the glossary.
- **No code identifiers in user pages.** Rust types, functions and crate internals belong in
  the *Reference* developer pages and *Contributing*. A user page names what the user sees:
  a menu item, a command, a tool, a file.
- **Plain words for hard things.** Say "the controller's own boot loader" before you say
  "NCS". Keep jargon a tuner would not know to the pages that need it.
- **No filler**: no "simply", "just", "easily", "note that", "it should be noted".

## Formatting

| Thing | How |
|---|---|
| Page and section titles | Sentence case: "Read an image through TunerPro" |
| Menu items and buttons | Bold, with › between levels: **Flash › Read Vehicle…** |
| Keys | **Ctrl+S** |
| Commands, file names, paths, tool names, values you type | `code` |
| Placeholders in commands | upper case: `--file IMAGE.bin` |
| Units | the value, a space, the unit: `5 V`, `800 rpm`, `0.5 ms`. State canonical units (kPa absolute, °C, lambda) |
| Warnings and notes | GitHub-style alerts (below). At most one per section |

Alerts:

```markdown
> [!WARNING]
> Clearing codes also erases the freeze frame and the readiness monitors.
```

Use `NOTE`, `TIP` and `WARNING`. Use `CAUTION` only for things that can damage a controller,
a vehicle or a person.

### Commands

Show the command alone in a fenced block tagged `sh`, one command per block, with no prompt
character. Show its output in a separate block tagged `text`, trimmed to what matters, with
`…` where lines were cut.

````markdown
```sh
patina defs
```

```text
…
```
````

Commands run from the repository root unless the page says otherwise. Use the installed
`patina` command in user pages. Use `cargo run -p …` only on developer pages.

### Links

- Link to other pages by their relative `.md` path: `[Tune projects](../concepts/tune-projects.md)`.
- Link text says where it goes: `see [Tune projects](…)`, never `click [here](…)`.
- Link to the code on GitHub only from developer pages.

## Evidence grades

Every fact about a specific controller, engine, transmission or vehicle carries a grade, in
the knowledge base and in definition files alike:

| Grade | Meaning |
|---|---|
| **[M]** | manual or factory documentation |
| **[O]** | observed: bus capture, bench read, running the controller's firmware |
| **[I]** | inferred |
| **[D]** | derived (computed from other facts) |
| **[W]** | web source, not independently verified |

Never raise a grade without new evidence. A correction is a new statement that says what it
corrects, not a silent edit.

## What never goes on this site

- Paths, names or details from anyone's own computer, vehicle or account.
- VINs, immobilizer data, or keys and seeds for security access.
- Where to find images, definitions or tools that are not licensed for redistribution.
- Instructions for defeating an immobilizer or emissions equipment.
- Internal working notes: how the project is run, which AI session did what.

## Before you publish a page

- [ ] It is one page type and follows its template.
- [ ] Every claim was checked against the current code, and every command was run.
- [ ] It has a status line if it is about a feature.
- [ ] It repeats nothing another page already says.
- [ ] It builds without warnings (`mdbook build site`).
