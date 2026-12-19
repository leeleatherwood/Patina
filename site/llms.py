"""Adds the AI-reader files to a built site (run after `mdbook build site`).

- `llms.txt`: the site's map (https://llmstxt.org): title, summary, and one link per page
  under the menu's section headings.
- `llms-full.txt`: every page's markdown in menu order, in one file.
- `<page>.md` next to each `<page>.html`: the page as markdown, which `llms.txt` links to.

Pages come from mdBook's markdown output (book/markdown/, includes resolved) in the order of
src/SUMMARY.md; draft chapters (no file yet) are left out.

    python -X utf8 site/llms.py [--base-url https://example.github.io/patina/]
"""

import argparse
import re
from pathlib import Path

SITE = Path(__file__).resolve().parent
MARKDOWN = SITE / "book" / "markdown"
HTML = SITE / "book" / "html"

TITLE = "Patina"
SUMMARY = (
    "Open-source, AI-first suite for tuning engine and transmission controllers and for "
    "making controllers from different vehicles work together. It has not written to a real "
    "controller yet: reading and reflashing work only against simulated controllers."
)


def pages():
    """(section, title, path) for every written page in src/SUMMARY.md, in order."""
    section = None
    for line in (SITE / "src" / "SUMMARY.md").read_text(encoding="utf-8").splitlines():
        if line.startswith("# ") and line.strip() != "# Summary":
            section = line[2:].strip()
            continue
        m = re.search(r"\[([^\]]+)\]\(([^)]+\.md)\)", line)
        if m:
            yield section, m.group(1), m.group(2)


def without_comments(text):
    return re.sub(r"<!--.*?-->\n*", "", text, flags=re.S)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base-url", default="", help="the site's URL; links are relative without it")
    base = parser.parse_args().base_url
    if base and not base.endswith("/"):
        base += "/"

    index = [f"# {TITLE}", "", f"> {SUMMARY}"]
    full = [f"# {TITLE}", "", f"> {SUMMARY}", ""]
    current = object()
    for section, title, path in pages():
        source = MARKDOWN / path
        if not source.exists():
            raise SystemExit(f"{path} is in SUMMARY.md but not in {MARKDOWN}: build the site first")
        text = without_comments(source.read_text(encoding="utf-8")).strip()
        target = HTML / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text + "\n", encoding="utf-8")
        if section != current:
            index += ["", f"## {section or 'Overview'}", ""]
            current = section
        index.append(f"- [{title}]({base}{path})")
        full += ["", "---", "", f"<!-- {base}{path} -->", "", text]
    index.append("")
    (HTML / "llms.txt").write_text("\n".join(index), encoding="utf-8")
    (HTML / "llms-full.txt").write_text("\n".join(full) + "\n", encoding="utf-8")
    print(f"llms.txt and llms-full.txt written to {HTML}")


if __name__ == "__main__":
    main()
