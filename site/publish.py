"""Builds the documentation site into docs/, which GitHub Pages serves as static files.

Builds site/ with mdBook, adds llms.txt and llms-full.txt (llms.py, links absolute), replaces
docs/ with the HTML and commits it on the current branch. Pushing main publishes it: GitHub
Pages serves main's docs/ as it is (Settings > Pages > Source: Deploy from a branch, main,
/docs); mdBook's .nojekyll keeps Jekyll out of it. Never edit docs/ by hand.

    python -X utf8 site/publish.py

Needs mdbook on PATH.
"""

import shutil
import subprocess
import sys
from pathlib import Path

SITE = Path(__file__).resolve().parent
ROOT = SITE.parent
HTML = SITE / "book" / "html"
DOCS = ROOT / "docs"
URL = "https://leeleatherwood.github.io/Patina/"


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8").stdout.strip()


def main():
    subprocess.run(["mdbook", "build", str(SITE)], check=True)
    subprocess.run([sys.executable, "-X", "utf8", str(SITE / "llms.py"), "--base-url", URL], check=True)

    source = git("rev-parse", "--short", "HEAD")
    if git("status", "--porcelain", "--", "site", "crates", "vendors", "defs"):
        source += " with uncommitted changes"

    shutil.rmtree(DOCS, ignore_errors=True)
    shutil.copytree(HTML, DOCS)
    git("add", "-A", "--", "docs")
    if not git("diff", "--cached", "--name-only", "--", "docs"):
        print("docs/ is already current: nothing to commit")
        return
    git("commit", "-q", "-m", f"Documentation site, built from {source}", "--", "docs")
    print(f"Committed the site in docs/; push main to publish it at {URL}")


if __name__ == "__main__":
    main()
