"""Check that docs/NAMES.md lists the names of the formats and interfaces.

The names are read from the source code. An option such as `--max-comparisons` is
listed as `max_comparisons`, together with the key and the parameter of this name.
"""

import re
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIBRARY = "crates/chainette/src"
COMMAND = "crates/chainette-cli/src"
SERVICE = "crates/chainette-server/src"

NAME = r"[a-z][a-z0-9_]*"
OUTPUTS = {
    **dict.fromkeys(("Explanation", "Condition"), "explain"),
    **dict.fromkeys(("Diff", "Differences", "Changed", "Removed"), "diff"),
}
ENTRY = re.compile(
    r"#\[derive\([^)]*[Ss]erialize[^)]*\)\]\n((?:#\[[^\n]*\n)*)"
    r"(?:pub(?:\(super\))? )?(struct|enum) (\w+) \{\n(.*?)\n\}",
    re.DOTALL,
)


def source(path: str) -> str:
    """The code of a file or directory without comments and tests."""
    path = ROOT / path
    files = sorted(path.rglob("*.rs")) if path.is_dir() else [path]
    texts = (file.read_text(encoding="utf-8").split("#[cfg(test)]\nmod ")[0] for file in files)
    return re.sub(r"//[^\n]*", "", "\n".join(texts))


def snake_case(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def keys(text: str) -> dict[str, set[str]]:
    """The keys and values of each type that is read or written with serde."""
    found = {}
    for attributes, form, name, body in ENTRY.findall(text):
        if form == "enum":
            variants = re.findall(r"^    (\w+)(?:\(\w+\))?,", body, re.MULTILINE)
            is_named = "rename_all" in attributes
            found[name] = {snake_case(variant) for variant in variants} if is_named else set()
            continue
        found[name] = set()
        renamed = None
        for line in body.splitlines():
            rename = re.search(r'rename = "(\w+)"', line)
            field = re.match(r"    (?:pub(?:\(super\))? )?(\w+): ", line)
            if rename:
                renamed = rename.group(1)
            elif field:
                found[name].add(renamed or field.group(1))
                renamed = None
    return found


def used() -> dict[str, set[str]]:
    """The names with the places in which they are used."""
    places = defaultdict(set)

    def add(place: str, names) -> None:
        for name in names:
            places[name].add(place)

    form = source(f"{LIBRARY}/file/format.rs")
    for name, names in keys(form).items():
        add("topology file" if name in ("TopologyFile", "LinkEndEntry") else "rule file", names)
    add("rule file", re.findall(rf'const \w+: &str = "({NAME})";', form))
    add("rule file", re.findall(rf'"({NAME})" => Field::', form))
    add("event file", keys(source(f"{LIBRARY}/event_file.rs"))["EventEntry"])

    json = source(f"{LIBRARY}/json.rs")
    objects = rf"object!\((\w+)[^|]*\|\w+\| \{{(.*?)\n\}}(?:, ({NAME}): [^\n]*)?\);"
    for name, body, optional in re.findall(objects, json, re.DOTALL):
        place = OUTPUTS.get(name, "report")
        add(place, [optional] if optional else [])
        add(place, re.findall(rf"^    ({NAME}):", body, re.MULTILINE))
        add(place, re.findall(rf'=> "({NAME})"', body))
    add("explain", keys(source(f"{COMMAND}/evaluation.rs"))["Explained"])
    explain = source(f"{LIBRARY}/explain")
    add("explain", re.findall(rf'Self::\w+ => "({NAME})"', explain))
    add("explain", re.findall(rf'\(\s*"({NAME})",', explain))

    add("diff", re.findall(rf'Self::\w+ => "({NAME})"', source(f"{LIBRARY}/diff")))

    command = source(f"{COMMAND}/arguments.rs")
    add("command", re.findall(rf'"({NAME})" => Command::', command))
    for place, text in (
        ("option", command),
        ("service option", source(f"{SERVICE}/arguments.rs")),
    ):
        add(place, (name.replace("-", "_") for name in re.findall(r'"--([a-z-]+)"', text)))
    parameters = source(f"{SERVICE}/parameters.rs")
    add("parameter", re.findall(rf'^ +"({NAME})"(?: if explains)? =>', parameters, re.MULTILINE))
    server = source(f"{SERVICE}/server.rs")
    add("path", re.findall(rf'"/({NAME})"', server))
    for names in re.findall(r"Some\(([^()]*)\) => \(Method", server):
        add("path", re.findall(rf'"({NAME})"', names))
    add("path", re.findall(rf'starts_with\("({NAME})/"\)', server))
    add("header", re.findall(r'"(chainette-[a-z-]+)"', server))
    for name, names in keys(source(f"{SERVICE}/evaluate.rs")).items():
        add("diff" if name == "Reports" else "error", names)
    return places


def types() -> set[str]:
    """The public types of the library."""
    exported = re.findall(r"pub use \w+::([^;]+);", source(f"{LIBRARY}/lib.rs"))
    return {name for names in exported for name in re.findall(r"\w+", names)}


def problems(document: str) -> list[str]:
    section = r"^## ([^\n]+)\n(.*?)(?=^## |\Z)"
    sections = dict(re.findall(section, document, re.MULTILINE | re.DOTALL))
    row = r"^\| `([^`]+)` \| ([^|]+) \| ([^|]+) \|$"
    rows = re.findall(row, sections["Names"], re.MULTILINE)
    names = [name for name, _, _ in rows]
    found = []
    if names != sorted(set(names)):
        found.append("the names are not sorted, or a name is listed twice")
    listed = {name: set(places.split(", ")) for name, places, _ in rows}
    expected = used()
    for name in sorted(listed.keys() | expected.keys()):
        if listed.get(name) != expected.get(name):
            places = ", ".join(sorted(expected.get(name, ()))) or "no place"
            found.append(f"`{name}` is used in: {places}")
    listed_types = set(re.findall(r"`(\w+)`", sections["Types"]))
    for name in sorted(listed_types ^ types()):
        state = "does not exist" if name in listed_types else "is not listed"
        found.append(f"the type `{name}` {state}")
    return found


def main() -> int:
    found = problems((ROOT / "docs/NAMES.md").read_text(encoding="utf-8"))
    print("\n".join(found) or "docs/NAMES.md lists every name")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
