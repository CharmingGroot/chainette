"""Check that each module of the library uses only modules above it (#6).

The order is the table under "## Modules" in docs/PLAN.md. A name re-exported
by the crate root counts as the module it comes from.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "crates/chainette/src"


def without_comments(text: str) -> str:
    return re.sub(r"//[^\n]*", "", text)


def names(tree: str) -> list[str]:
    """The first name of each path in `a::{b, c}` or `{a::b, c}`."""
    tree = tree.strip()
    if not tree.startswith("{"):
        return [re.match(r"\w+", tree).group()]
    depth, start, parts = 0, 1, []
    for i, char in enumerate(tree):
        depth += (char == "{") - (char == "}")
        if (char == "," and depth == 1) or (char == "}" and depth == 0):
            parts.append(tree[start:i].strip())
            start = i + 1
    return [re.match(r"\w+", part).group() for part in parts if part]


def problems(plan: str, sources: dict[str, str]) -> list[str]:
    section = plan.split("## Modules", 1)[1].split("\n## ", 1)[0]
    order = re.findall(r"^\| `(\w+)` \|", section, re.MULTILINE)
    root = without_comments(sources["lib"])
    exported = {
        name.split(" as ")[-1].strip(): module
        for module, listed in re.findall(r"pub use (\w+)::([^;]+);", root)
        for name in listed.strip("{}\n ").split(",")
        if name.strip()
    }
    found = []
    for module in re.findall(r"^mod (\w+);", root, re.MULTILINE):
        if module not in order:
            found.append(f"`{module}` is not in the table of docs/PLAN.md")
    for path, text in sorted(sources.items()):
        module = path.split("/")[0]
        if module == "lib" or module not in order:
            continue
        text = without_comments(text)
        used = [name for tree in re.findall(r"use crate::([^;]+);", text) for name in names(tree)]
        used += re.findall(r"(?<!use )\bcrate::(\w+)", text)
        for name in sorted(set(used)):
            other = exported.get(name, name)
            if other not in order:
                found.append(f"{path}.rs uses `crate::{name}`, which belongs to no module")
            elif other != module and order.index(other) > order.index(module):
                found.append(f"{path}.rs uses `{other}`, which is below `{module}`")
    return found


def main() -> int:
    sources = {
        path.relative_to(SOURCE).with_suffix("").as_posix(): path.read_text(encoding="utf-8")
        for path in SOURCE.rglob("*.rs")
    }
    found = problems((ROOT / "docs/PLAN.md").read_text(encoding="utf-8"), sources)
    print("\n".join(found) or "every module uses only modules above it")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
