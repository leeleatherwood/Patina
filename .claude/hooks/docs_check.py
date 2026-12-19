"""After a commit: does the documentation need updating?

Run by the PostToolUse hook in .claude/settings.json after `git commit` (prints hook JSON that
hands Claude the findings) and by .githooks/post-commit (`--git`: prints them for a person).
It reads the commit at HEAD and says nothing unless it changed Patina's code or definitions
(crates/, vendors/, defs/, Cargo files). Then it lists:

- the doc pages that likely describe what changed, and whether the commit touched them;
- docs that still name a path the commit deleted or renamed;
- docs that name a folder or file under one the commit removed or moved.

`--rev REV` checks an earlier commit instead (any age), printing like `--git`.

It never fails a commit and never edits anything: deciding what to write stays with whoever
committed.
"""

import json
import os
import re
import subprocess
import sys
import time

CODE = ("crates/", "vendors/", "defs/")
CODE_FILES = ("Cargo.toml", "Cargo.lock")
DOC_FILES = ("README.md", "AGENTS.md", "CLAUDE.md", "defs/README.md", "projects/README.md")
DOC_DIRS = ("site/src/", "notes/")
# Pages that describe an area, beyond the crate map and the pages naming the crate.
AREAS = [
    ("crates/patina-cli/", ["site/src/reference/command-line.md"]),
    ("crates/patina-engine/src/tools", ["site/src/contributing/mcp-tools.md"]),
    ("crates/patina-engine/src/mcp", ["site/src/contributing/mcp-tools.md", "site/src/concepts/permissions.md"]),
    ("crates/patina-defs/", ["site/src/reference/definitions/index.md", "site/src/concepts/definitions.md"]),
    ("crates/patina-defs/src/place", ["site/src/concepts/projects.md", "projects/README.md"]),
    ("crates/patina-transport/", ["site/src/reference/channel-uris.md"]),
    ("crates/patina-flash/", ["site/src/howto/reflash.md", "site/src/start/safety.md"]),
    ("crates/patina-sim/", ["site/src/concepts/simulator.md", "site/src/tutorials/simulator.md"]),
    ("crates/patina-virtual/", ["site/src/howto/virtual-car.md"]),
    ("crates/patina-bench/", ["site/src/howto/virtual-car.md"]),
    ("crates/patina-re/", ["site/src/howto/bring-up.md", "site/src/howto/decipher-image.md"]),
    ("crates/patina-obd/", ["site/src/howto/scan-vehicle.md", "site/src/howto/diagnostics.md"]),
    ("crates/patina-cal/", ["site/src/howto/build-image.md", "site/src/concepts/standard-tables.md"]),
    ("crates/patina-project/", ["site/src/concepts/tune-projects.md", "site/src/howto/versions.md"]),
    ("crates/patina-gui/", ["site/src/tutorials/first-tune-project.md", "site/src/howto/edit-tables.md"]),
    ("crates/patina-romraider/", ["site/src/howto/read-romraider.md"]),
    ("crates/patina-tunerpro/", ["site/src/howto/read-tunerpro.md"]),
    ("vendors/", ["site/src/concepts/definitions.md", "site/src/howto/extending.md"]),
    ("defs/controllers/", ["site/src/reference/definitions/controllers.md", "notes/KNOWLEDGE.md"]),
    ("defs/messages/", ["site/src/reference/definitions/messages.md", "notes/KNOWLEDGE.md"]),
    ("defs/tables/", ["site/src/reference/definitions/tables.md"]),
    ("defs/engines/", ["site/src/reference/definitions/engines.md"]),
    ("defs/transmissions/", ["site/src/reference/definitions/transmissions.md"]),
    ("defs/vehicles/", ["site/src/reference/definitions/vehicles.md"]),
    ("defs/patches/", ["site/src/reference/definitions/patches.md", "site/src/howto/apply-patch.md"]),
]
MAX_COMMIT_AGE_S = 600
# Dated records: an old name there is history, not a mistake.
HISTORY = ("notes/KNOWLEDGE.md",)


def git(root, *args):
    out = subprocess.run(["git", "-C", root, *args], capture_output=True, text=True,
                         encoding="utf-8", errors="replace")
    return out.stdout if out.returncode == 0 else ""


def is_code(path):
    return path.startswith(CODE) or path in CODE_FILES or path.endswith("/Cargo.toml")


def is_doc(path):
    return path.startswith(DOC_DIRS) or path in DOC_FILES


def doc_files(root):
    files = [f for f in DOC_FILES if os.path.exists(os.path.join(root, f))]
    for d in DOC_DIRS:
        for dirpath, _, names in os.walk(os.path.join(root, d)):
            for n in names:
                if n.endswith(".md"):
                    rel = os.path.relpath(os.path.join(dirpath, n), root).replace("\\", "/")
                    if "/generated/" not in rel:
                        files.append(rel)
    return sorted(files)


def read(root, rel):
    try:
        with open(os.path.join(root, rel), encoding="utf-8") as f:
            return f.read()
    except OSError:
        return ""


def is_test(path):
    return "/tests/" in path or "/benches/" in path


def crate_of(path):
    parts = path.split("/")
    if parts[0] in ("crates", "vendors") and len(parts) > 1:
        return parts[1]
    return None


def findings(root, rev=None):
    head = git(root, "log", "-1", "--format=%h %ct %s", rev or "HEAD").strip()
    if not head:
        return None
    short, ts, subject = head.split(" ", 2)
    if rev is None and time.time() - int(ts) > MAX_COMMIT_AGE_S:
        return None
    status = git(root, "diff-tree", "--no-commit-id", "--root", "-r", "-M", "--name-status", rev or "HEAD")
    changes = []  # (status, old, new)
    for line in status.splitlines():
        cols = line.split("\t")
        if len(cols) == 2:
            changes.append((cols[0][0], cols[1], cols[1]))
        elif len(cols) == 3:
            changes.append((cols[0][0], cols[1], cols[2]))
    code = [c for c in changes if is_code(c[1]) or is_code(c[2])]
    if not code:
        return None
    touched = {c[2] for c in changes if is_doc(c[2])}
    docs = doc_files(root)
    texts = {d: read(root, d) for d in docs}

    # Pages likely describing what changed.
    pages = {}
    shipped = [c for c in code if not (is_test(c[1]) and is_test(c[2]))]
    crates = sorted({crate_of(p) for _, o, n in shipped for p in (o, n) if crate_of(p)})
    for c in crates:
        pages.setdefault("site/src/contributing/crate-map.md", set()).add(f"## {c}")
        names = (c, c.replace("-", "_"))
        for d, t in texts.items():
            if any(n in t for n in names) and d not in HISTORY:
                pages.setdefault(d, set()).add(f"names {c}")
    for _, o, n in shipped:
        for prefix, targets in AREAS:
            if o.startswith(prefix) or n.startswith(prefix):
                for t in targets:
                    if os.path.exists(os.path.join(root, t)):
                        pages.setdefault(t, set()).add(f"covers {prefix}")
    added = [n for s, _, n in code if s == "A" and n.endswith(".rs") and "/src/" in n]
    if added:
        pages.setdefault("site/src/contributing/crate-map.md", set()).add(
            "new modules: " + ", ".join(sorted(added)))
    if any(n.endswith("Cargo.toml") and n.count("/") == 2 and s == "A" for s, _, n in code):
        pages.setdefault("AGENTS.md", set()).add("new crate: the crates table")

    # Docs still naming what this commit deleted or renamed.
    gone = []
    for s, o, n in code:
        if s == "D" or (s == "R" and o != n):
            needles = [f"`{o}`", f"({o})", f" {o} "]
            stem = os.path.splitext(os.path.basename(o))[0]
            if "/examples/" in o or "/bin/" in o:
                needles += [f"example {stem}", f"example `{stem}`", f"`{stem}` example",
                            f"--bin {stem}"]
            hits = sorted(d for d, t in texts.items()
                          if d not in HISTORY and any(x in t for x in needles))
            if hits:
                gone.append(f"{o} ({'renamed to ' + n if s == 'R' else 'deleted'}) is still named in: "
                            + ", ".join(hits))

    # Paths in the docs under a folder this commit emptied (a whole crate or folder moved).
    removed = [o for st, o, n in code if st == "D" or (st == "R" and o != n)]
    missing = {}
    path_re = re.compile(r"`((?:crates|vendors|defs|examples)/[A-Za-z0-9_./-]+)`")
    for d, t in texts.items():
        if d in HISTORY:
            continue
        for m in path_re.findall(t):
            p = m.rstrip("/.")
            if (any(r.startswith(p + "/") or p.startswith(r + "/") for r in removed)
                    and not os.path.exists(os.path.join(root, p))):
                missing.setdefault(p, set()).add(d)

    lines = [f"Commit {short} \"{subject}\" changed Patina's code or definitions:"]
    for s, o, n in code[:40]:
        lines.append(f"  {s} {o}" + (f" -> {n}" if o != n else ""))
    if len(code) > 40:
        lines.append(f"  ... and {len(code) - 40} more")
    lines.append("Doc pages this commit touched: " + (", ".join(sorted(touched)) or "none"))
    if pages:
        lines.append("Pages that likely describe the change (check each; '*' = untouched by this commit):")
        for p in sorted(pages):
            mark = " " if p in touched else "*"
            why = sorted(pages[p])
            named = [w[6:] for w in why if w.startswith("names ")]
            rest = [w for w in why if not w.startswith("names ")]
            if named:
                rest.append("names " + ", ".join(named))
            lines.append(f"  {mark} {p} — {'; '.join(rest)}")
    for g in gone:
        lines.append("Stale: " + g)
    for p in sorted(missing):
        lines.append(f"Stale: {p} does not exist but is named in " + ", ".join(sorted(missing[p])))
    lines.append(
        "Check whether the documentation needs updating (AGENTS.md rule 9): read the diff "
        f"(git show {short}) against those pages and fix what is now untrue, in a follow-up commit. "
        "Commands, MCP tools, adapters and known hardware come from the code: run "
        "`cargo test -p patina-cli docs` and regenerate with `PATINA_BLESS=1 cargo test -p patina-cli docs` "
        "when it fails. New controller facts go to notes/KNOWLEDGE.md with a grade first. "
        "If nothing needs to change, say so in one line.")
    return short, bool(gone or missing), "\n".join(lines)


def main():
    git_mode = "--git" in sys.argv
    rev = sys.argv[sys.argv.index("--rev") + 1] if "--rev" in sys.argv else None
    git_mode = git_mode or rev is not None
    root = os.getcwd()
    if not git_mode:  # as a Claude Code hook: the hook input on stdin
        try:
            data = json.load(sys.stdin)
            root = data.get("cwd") or os.environ.get("CLAUDE_PROJECT_DIR") or root
            command = (data.get("tool_input") or {}).get("command", "")
        except (ValueError, OSError):
            root = os.environ.get("CLAUDE_PROJECT_DIR") or root
            command = ""
        # The hook's `if` filter lets through commands it cannot parse; only a commit counts.
        if not re.search(r"\bgit\b[^;&|\n]*\bcommit\b", command):
            return
    top = git(root, "rev-parse", "--show-toplevel").strip()
    if not top:
        return
    if not git_mode:  # report each commit once
        head = git(top, "rev-parse", "HEAD").strip()
        seen = os.path.join(top, git(top, "rev-parse", "--git-dir").strip(), "patina-docs-checked")
        try:
            if open(seen, encoding="utf-8").read().strip() == head:
                return
        except OSError:
            pass
        try:
            with open(seen, "w", encoding="utf-8") as f:
                f.write(head)
        except OSError:
            pass
    result = findings(top, rev)
    if not result:
        return
    short, stale, text = result
    if git_mode:
        print("\n[docs check] " + text.replace("\n", "\n[docs check] "), file=sys.stderr)
        return
    summary = f"Docs check for {short}: code changed" + ("; stale references found" if stale else "")
    print(json.dumps({
        "systemMessage": summary,
        "hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": text},
    }))


if __name__ == "__main__":
    try:
        main()
    except Exception as e:  # a docs check must never get in the way of a commit
        print(json.dumps({"systemMessage": f"docs check failed: {e}"}))
