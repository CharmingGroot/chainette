"""Check that docs/INDEX.md lists every operation and that the links in docs/ exist.

The operations are the keys of the rule files and the topology files, the commands and the
options, as read from the source code by names.py.
"""

import re
import sys

from names import ROOT, used

PLACES = {"rule file", "topology file", "command", "option"}


def anchors(document: str) -> set[str]:
    """The anchors of the headings, as GitHub creates them."""
    text = re.sub(r"^```.*?^```", "", document, flags=re.MULTILINE | re.DOTALL)
    found = {}
    for heading in re.findall(r"^#+ (.+)$", text, re.MULTILINE):
        anchor = re.sub(r"[^\w\- ]", "", heading.lower()).replace(" ", "-")
        found[anchor] = found.get(anchor, -1) + 1
    return {name if i == 0 else f"{name}-{i}" for name, n in found.items() for i in range(n + 1)}


def broken_links(documents: dict[str, str]) -> list[str]:
    known = {name: anchors(text) for name, text in documents.items()}
    found = []
    for name, text in documents.items():
        for path, anchor in re.findall(r"\]\((\w+\.md)?(?:#([^)]+))?\)", text):
            target = path or name
            if target not in known or (anchor and anchor not in known[target]):
                found.append(f"{name} has a link to the unknown section `{target}#{anchor}`")
    return found


def problems(index: str, version: str) -> list[str]:
    found = []
    rows = [line for line in index.splitlines() if line.startswith("| ")]
    code = re.findall(r"`([^`]+)`", "\n".join(rows))
    options = {name[2:].replace("-", "_") for name in code if name.startswith("--")}
    words = {word for text in code for word in re.findall(r"[a-z][a-z0-9_]*", text)}
    for name, places in sorted(used().items()):
        for place in sorted(places & PLACES):
            if name not in (options if place == "option" else words):
                found.append(f"`{name}` ({place}) is not listed")
    major, minor = map(int, version.split(".")[:2])
    since = None
    for line in index.splitlines():
        if not line.startswith("|"):
            since = None
            continue
        cells = [cell.strip() for cell in line.strip("|").split("|")]
        if "Since" in cells:
            since = cells.index("Since")
        elif since is not None and not line.startswith("|---"):
            value = re.fullmatch(r"(\d+)\.(\d+)", cells[since])
            if not value or (int(value[1]), int(value[2])) > (major, minor + 1):
                found.append(f"{cells[0]} has the invalid version `{cells[since]}`")
    return found


def main() -> int:
    files = sorted((ROOT / "docs").glob("*.md"))
    documents = {file.name: file.read_text(encoding="utf-8") for file in files}
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    version = re.search(r'^version = "([^"]+)"', manifest, re.MULTILINE)[1]
    found = problems(documents["INDEX.md"], version) + broken_links(documents)
    print("\n".join(found) or "docs/INDEX.md lists every operation")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
