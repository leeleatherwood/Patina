"""Builds the documentation site and publishes it to GitHub Pages as static files.

Builds site/ with mdBook, adds llms.txt and llms-full.txt (llms.py, links absolute), and pushes
the HTML as a single commit to the repository's gh-pages branch, replacing what was there: the
branch holds only the current site, never its history. GitHub Pages serves that branch as it is
(Settings > Pages > Source: Deploy from a branch, gh-pages, / (root)); mdBook's .nojekyll keeps
Jekyll out of it.

    python -X utf8 site/publish.py

Needs mdbook on PATH and push access to the repository's origin remote.
"""

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SITE = Path(__file__).resolve().parent
ROOT = SITE.parent
HTML = SITE / "book" / "html"
URL = "https://leeleatherwood.github.io/Patina/"
BRANCH = "gh-pages"


def run(*args, cwd=ROOT):
    return subprocess.run(args, cwd=cwd, check=True, capture_output=True, text=True, encoding="utf-8").stdout.strip()


def main():
    subprocess.run(["mdbook", "build", str(SITE)], check=True)
    subprocess.run([sys.executable, "-X", "utf8", str(SITE / "llms.py"), "--base-url", URL], check=True)

    remote = run("git", "remote", "get-url", "origin")
    fmt = run("git", "rev-parse", "--show-object-format")
    source = run("git", "rev-parse", "--short", "HEAD")
    if run("git", "status", "--porcelain", "--", "site", "crates", "vendors", "defs"):
        source += " with uncommitted changes"

    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        shutil.copytree(HTML, tmp, dirs_exist_ok=True)
        run("git", "init", "-q", f"--object-format={fmt}", "-b", BRANCH, cwd=tmp)
        run("git", "add", "-A", cwd=tmp)
        run("git", "commit", "-q", "-m", f"Documentation site, built from {source}", cwd=tmp)
        subprocess.run(["git", "push", "--force", remote, f"HEAD:refs/heads/{BRANCH}"], cwd=tmp, check=True)
    print(f"Published to {BRANCH}: {URL}")


if __name__ == "__main__":
    main()
