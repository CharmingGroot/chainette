"""Measure the time and the peak memory of `chainette run`.

Usage: python3 scripts/timing.py [--runs <number>] [--keep <directory>] <group>...

The groups are `examples`, `events`, `entities`, `rules`, `number-of-rules`, `dense` and `threads`.
All groups except `threads` use one thread. The script
creates the same synthetic events for each call. It requires the release build of
`chainette-cli`.
"""

import argparse
import json
import os
import random
import re
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
COMMAND = ROOT / "target/release/chainette"
START = datetime(2026, 1, 5, tzinfo=timezone.utc)
DAY = 24 * 3600
RACK = 25

RULES = {
    "restart-loop": """
    events: [{ as: r, kind: restart, count: { gte: 3 }, span: 15m }]
    relate: [{ same: entity, of: [r] }]
    emit: { kind: restart_loop, entity: r }""",
    "disk-peak-without-batch": """
    events: [{ as: peak, kind: disk_peak }, { as: batch, kind: batch_start, count: 0 }]
    relate: [{ same: entity, of: [batch, peak] }]
    time: [{ from: batch, to: peak, max: 30m }]
    emit: { kind: disk_load, entity: peak }""",
    "disk-peak-slows-users": """
    events:
      - { as: peak, kind: disk_peak }
      - { as: slow, kind: slow_response, count: { gte: 2, distinct: entity } }
    relate: [{ linked: uses, from: slow, to: peak, hops: 2 }]
    time: [{ from: peak, to: slow, max: 10m }]
    cause: peak""",
    "change-causes-errors": """
    events:
      - { as: change, kind: config_change }
      - { as: errors, kind: errors, count: { gte: 1 } }
    relate: [{ same: entity, of: [change, errors] }]
    time: [{ from: change, to: errors, max: 15m }]
    cause: change""",
    "errors-spread-to-users": """
    events:
      - { as: first, kind: errors }
      - { as: next, kind: errors, count: { gte: 1 } }
    relate: [{ linked: uses, from: next, to: first }]
    time: [{ from: first, to: next, max: 5m }]
    cause: first""",
    "errors-in-rack": """
    events: [{ as: e, kind: errors, count: { gte: 5, distinct: entity }, span: 5m }]
    relate: [{ same: { group: rack }, of: [e] }]
    emit: { kind: rack_errors, entity: e }""",
    "failure-cuts-off": """
    events:
      - { as: failure, kind: port_down, silent: allowed }
      - { as: lost, kind: unreachable, count: { gte: 3, distinct: entity } }
    relate: [{ cut_off: connected, from: failure, to: lost }]
    time: [{ from: failure, to: lost, min: -1m, max: 10m }]
    cause: failure""",
    "load-stands-out": """
    events:
      - as: load
        kind: load
        value:
          percent:
            gte: 80
            peers: { group: rack, ratio: { gte: 2 }, count: { gte: 3 }, within: 10m }
    emit: { kind: load_outlier, entity: load }""",
    "large-transfer": """
    events: [{ as: t, kind: transfer, sum: { gigabytes: { gte: 150 } }, span: 1h }]
    relate: [{ same: entity, of: [t] }]
    emit: { kind: transfer_peak, entity: t }""",
    "change-spreads-in-rack": """
    events:
      - { as: change, kind: config_change }
      - { as: restart, kind: restart, count: { gte: 2 } }
    relate:
      - { same: { group: rack }, of: [change, restart] }
      - { different: entity, of: [change, restart] }
    time: [{ from: change, to: restart, max: 10m }]
    cause: change""",
}

KINDS = {
    "slow_response": 30,
    "errors": 20,
    "load": 15,
    "transfer": 10,
    "restart": 5,
    "disk_peak": 5,
    "batch_start": 5,
    "config_change": 5,
    "unreachable": 4,
    "port_down": 1,
}

# The time with this rule is the time for reading the files and printing the report.
UNUSED_RULE = """
    events: [{ as: e, kind: other_kind }]
    emit: { kind: other_result, entity: e }"""

# The kinds do not occur in the events.
OTHER_RULE = """
    events: [{ as: a, kind: cause_# }, { as: b, kind: effect_#, count: { gte: 1 } }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 10m }]
    cause: a"""

DENSE_RULE = """
    events:
      - { as: one, kind: errors }
      - { as: other, kind: errors, count: { gte: 100 } }
    relate: [{ same: entity, of: [one, other] }]
    time: [{ from: one, to: other, min: -10m, max: 10m }]
    emit: { kind: many_errors, entity: one }"""


def rule_file(rules: dict[str, str]) -> str:
    return "rules:\n" + "\n".join(f"  - id: {name}{rule}" for name, rule in rules.items()) + "\n"


def topology(entities: int) -> tuple[list[str], list[str], str]:
    """The entities with their switches, and the topology file."""
    databases = [f"db-{n}" for n in range(entities // 10)]
    services = [f"service-{n}" for n in range(entities * 3 // 10)]
    webs = [f"web-{n}" for n in range(entities - len(databases) - len(services))]
    machines = webs + services + databases
    links = []
    for users, used in ((webs, services), (services, databases)):
        for n, user in enumerate(users):
            links += [(user, "uses", used[(n + step) % len(used)]) for step in (0, 7)]
    racks: dict[str, list[str]] = {}
    for n, machine in enumerate(machines):
        # The members of a rack are distributed over the three types of machines.
        racks.setdefault(f"rack-{n % -(-entities // RACK)}", []).append(machine)
    switches = []
    for rack, members in racks.items():
        switch = f"switch-{rack}"
        switches.append(switch)
        links += [("core-a", "connected", switch), ("core-b", "connected", switch)]
        links += [(switch, "connected", member) for member in members]
    links += [("gateway", "connected", "core-a"), ("gateway", "connected", "core-b")]
    lines = ["undirected: [connected]", "origins: [gateway]", "dependent: { uses: from }", "links:"]
    lines += [f"  - [{', '.join(link)}]" for link in links]
    lines += ["groups:", "  rack:"]
    lines += [f"    {rack}: [{', '.join(members)}]" for rack, members in racks.items()]
    return machines, switches, "\n".join(lines) + "\n"


def event(number: int, second: float, kind: str, entity: str, **values: float) -> dict:
    at = (START + timedelta(milliseconds=round(second * 1000))).isoformat(timespec="milliseconds")
    return {
        "id": f"e{number}",
        "at": at.replace("+00:00", "Z"),
        "kind": kind,
        "entity": entity,
        **({"values": values} if values else {}),
    }


def workload(directory: Path, events: int, entities: int, rules: dict[str, str]) -> Path:
    directory.mkdir(parents=True)
    machines, switches, text = topology(entities)
    (directory / "topology.yaml").write_text(text)
    (directory / "rules.yaml").write_text(rule_file(rules))
    numbers = random.Random(1)
    kinds = [kind for kind, share in KINDS.items() for _ in range(share)]
    seconds = sorted(numbers.random() * DAY for _ in range(events))
    with (directory / "events.jsonl").open("w") as file:
        for number, second in enumerate(seconds):
            kind = kinds[int(numbers.random() * len(kinds))]
            places = switches if kind == "port_down" else machines
            entity = places[int(numbers.random() * len(places))]
            size = round(numbers.random() * 100, 1)
            name = {"load": "percent", "transfer": "gigabytes"}.get(kind)
            values = {name: size} if name else {}
            file.write(json.dumps(event(number, second, kind, entity, **values)) + "\n")
    return directory


def dense(directory: Path, events: int, key: str = "") -> Path:
    """Events of one kind at one entity within 20 minutes. `key` is added to the count."""
    directory.mkdir(parents=True)
    rule = DENSE_RULE.replace("{ gte: 100 }", "{ gte: 100 }" + key)
    (directory / "rules.yaml").write_text(rule_file({"many-errors": rule}))
    with (directory / "events.jsonl").open("w") as file:
        for number in range(events):
            second = number * 20 * 60 / events
            file.write(json.dumps(event(number, second, "errors", "web-0")) + "\n")
    return directory


def copies(number: int) -> dict[str, str]:
    """Copies of the rules. Each copy uses the events that its own rules create."""
    created = set(re.findall(r"emit: { kind: (\w+)", "".join(RULES.values())))
    pattern = re.compile(rf"\b({'|'.join(sorted(created))})\b")
    return {
        f"{name}-{copy}": pattern.sub(rf"\1_{copy}", rule)
        for copy in range(number)
        for name, rule in RULES.items()
    }


def run(directory: Path, threads: int = 1, as_of: str | None = None) -> tuple[float, float, dict]:
    """The seconds, the peak memory in megabytes and the report of one run."""
    rules = directory / "rules.yaml"
    arguments = [COMMAND, "run", "--json", f"--threads={threads}"]
    if as_of:
        arguments += ["--as-of", as_of]
    arguments += ["--rules", rules if rules.exists() else directory / "rules"]
    if (directory / "topology.yaml").exists():
        arguments += ["--topology", directory / "topology.yaml"]
    arguments.append(directory / "events.jsonl")
    with tempfile.TemporaryFile() as output:
        start = time.perf_counter()
        process = subprocess.Popen(arguments, stdout=output)
        _, status, usage = os.wait4(process.pid, 0)
        seconds = time.perf_counter() - start
        process.returncode = os.waitstatus_to_exitcode(status)
        if process.returncode:
            sys.exit(f"{directory}: exit code {process.returncode}")
        output.seek(0)
        report = json.load(output)
    unit = 1 if sys.platform == "darwin" else 1024
    return seconds, usage.ru_maxrss * unit / 1e6, report


def measure_check(name: str, directory: Path, runs: int) -> None:
    """The time for reading the rules and the time of the complete run."""
    arguments = [COMMAND, "check", "--rules", directory / "rules.yaml"]
    arguments += ["--topology", directory / "topology.yaml"]
    checks, results = [], []
    for _ in range(runs + 1):
        start = time.perf_counter()
        subprocess.run(arguments, stdout=subprocess.DEVNULL, check=True)
        checks.append(time.perf_counter() - start)
        results.append(run(directory)[:2])
    seconds, memory = zip(*results[1:])
    print(
        f"| {name} | {statistics.median(checks[1:]):.3f} s | {statistics.median(seconds):.3f} s "
        f"| {min(seconds):.3f} to {max(seconds):.3f} s | {statistics.median(memory):.0f} MB |",
        flush=True,
    )


def measure(name: str, directory: Path, runs: int) -> None:
    run(directory)
    results = [run(directory) for _ in range(runs)]
    seconds = [result[0] for result in results]
    memory = statistics.median(result[1] for result in results)
    report = results[0][2]
    events = sum(1 for _ in (directory / "events.jsonl").open())
    skipped = [rule["rule"] for rule in report["skipped"]]
    print(
        f"| {name} | {events:,} | {statistics.median(seconds):.3f} s "
        f"({min(seconds):.3f} to {max(seconds):.3f}) | {memory:.0f} MB "
        f"| {len(report['incidents']):,} | {len(report['created']):,} "
        f"| {', '.join(skipped) or 'none'} |",
        flush=True,
    )


def measure_threads(name: str, directory: Path, runs: int) -> None:
    """The time for different numbers of threads, which alternate. The reports have to be equal."""
    numbers = (1, 2, 4, 8)
    results = {threads: [] for threads in numbers}
    expected = run(directory)[2]
    for _ in range(runs):
        for threads in numbers:
            seconds, memory, report = run(directory, threads)
            if report != expected:
                sys.exit(f"{directory}: the report differs with {threads} threads")
            results[threads].append((seconds, memory))
    for threads, measured in results.items():
        seconds, memory = zip(*measured)
        print(
            f"| {name} | {threads} | {statistics.median(seconds):.3f} s "
            f"| {min(seconds):.3f} to {max(seconds):.3f} s | {statistics.median(memory):.0f} MB |",
            flush=True,
        )


def main() -> None:
    parser = argparse.ArgumentParser(description="Measure the time and the peak memory of `chainette run`.")
    parser.add_argument("--runs", type=int, default=11)
    parser.add_argument("--keep", type=Path, help="new directory for the created files")
    groups = ["examples", "events", "entities", "rules", "number-of-rules", "dense", "threads"]
    parser.add_argument("groups", nargs="+", choices=groups)
    arguments = parser.parse_args()
    with tempfile.TemporaryDirectory() as temporary:
        base = arguments.keep or Path(temporary)
        for group in arguments.groups:
            print(f"\n{group}\n")
            if group == "number-of-rules":
                print("| Rules | `check` | `run` | Range | Peak memory |")
                print("|---|---|---|---|---|")
                for number in (0, 1_000, 3_000):
                    others = {f"other-{n}": OTHER_RULE.replace("#", str(n)) for n in range(number)}
                    directory = workload(base / f"others-{number}", 20_000, 500, {**RULES, **others})
                    measure_check(f"{len(RULES) + number:,}", directory, arguments.runs)
                continue
            if group == "threads":
                print("| Rules | Threads | Time | Range | Peak memory |")
                print("|---|---|---|---|---|")
                for number, events in ((1, 100_000), (20, 20_000), (100, 20_000)):
                    directory = workload(base / f"threads-{number}", events, 500, copies(number))
                    measure_threads(f"{number * len(RULES):,}", directory, arguments.runs)
                continue
            print("| Workload | Events | Time (range) | Peak memory | Incidents | Created events | Skipped rules |")
            print("|---|---|---|---|---|---|---|")
            cases = []
            if group == "examples":
                cases = [(path.parent.name, path.parent) for path in sorted(ROOT.glob("examples/*/events.jsonl"))]
            elif group == "events":
                for events in (10_000, 25_000, 50_000, 100_000):
                    cases.append(("500 entities", workload(base / f"events-{events}", events, 500, RULES)))
            elif group == "entities":
                for entities in (100, 500, 2_000, 10_000):
                    directory = base / f"entities-{entities}"
                    cases.append((f"{entities:,} entities", workload(directory, 100_000, entities, RULES)))
            elif group == "rules":
                for name, rule in {"no-matching-event": UNUSED_RULE, **RULES}.items():
                    directory = base / f"rule-{name}"
                    cases.append((f"`{name}`", workload(directory, 100_000, 500, {name: rule})))
            else:
                for events in (500, 1_000, 2_000, 8_000):
                    cases.append(("1 entity", dense(base / f"dense-{events}", events)))
                for events in (500, 1_000, 2_000, 8_000):
                    directory = base / f"dense-listed-{events}"
                    directory = dense(directory, events, ", max_listed_events: 10")
                    cases.append(("1 entity, `max_listed_events`", directory))
            for name, directory in cases:
                measure(name, directory, arguments.runs)


if __name__ == "__main__":
    main()
