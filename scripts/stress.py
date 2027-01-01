"""Measure `chainette run` for processes with many steps and branches, and check each result.

Usage: python3 scripts/stress.py [--runs <number>] [--threads <number>] [--seed <number>]
       [--keep <directory>] <group>...

The groups are `steps`, `branches`, `orders` and `largest`. An order passes through all steps. In each
step, one of several branches applies, which depends on the branch of the previous step and on the
records of the order. Each branch is a rule. The script calculates the expected branches from the
records without the rules, and compares them with the events that the rules create. It requires the
release build of `chainette-cli`.
"""

import argparse
import json
import random
import statistics
import sys
import tempfile
from collections import Counter, defaultdict
from datetime import datetime, timedelta, timezone
from pathlib import Path

import timing

START = datetime(2025, 1, 1, tzinfo=timezone.utc)
AS_OF = "2040-01-01T00:00:00Z"
STEP_HOURS = 240
NAMES = ["absent", "below", "above", "late", "party", "repeated", "score", "many", "parties"]
PERCENTAGES = [0, 1, 2, 5, 10, 20]

# The steps, the levels, the conditions of each level and the orders. A step has levels x conditions
# branches.
GROUPS = {
    "steps": [(steps, 4, 5, 1_000) for steps in (5, 10, 20, 40, 80)],
    "branches": [(6, 4, 5, 1_000), (6, 5, 10, 1_000), (6, 10, 10, 1_000), (6, 20, 10, 1_000), (6, 50, 10, 1_000)],
    "orders": [(6, 4, 5, orders) for orders in (1_000, 2_000, 5_000, 10_000, 20_000)],
    "largest": [(20, 10, 10, 2_000), (30, 20, 10, 1_000)],
}


def limit(name: str, level: int, number: int) -> int | None:
    """The limit of a condition. The levels have different limits."""
    return {
        "below": PERCENTAGES[(level + number) % 6],
        "above": PERCENTAGES[(level * 5 + number) % 6],
        "late": 48 + 12 * ((level + number) % 10),
        "repeated": [1, 2, 6, 12, 24][(level + number) % 5],
        "score": 10 + 7 * ((level * 3 + number) % 12),
        "many": 4 + (level + number) % 4,
        "parties": 3 + (level + number) % 2,
    }.get(name)


def holds(name: str, number: int | None, records: list[dict], order: dict, step: int) -> bool:
    """Evaluates a condition for the records of one step. Amounts are integers in hundredths."""
    amount = sum(record["amount"] for record in records)
    expected = order["expected"][step]
    if name == "absent":
        return not records
    if name == "below":
        return bool(records) and (expected - amount) * 100 > number * expected
    if name == "above":
        return bool(records) and (amount - expected) * 100 > number * expected
    if name == "late":
        return any(record["hour"] >= step * STEP_HOURS + number for record in records)
    if name == "party":
        return any(record["party"] != order["party"] for record in records)
    if name == "repeated":
        return any(
            a is not b and a["number"] == b["number"] and abs(a["hour"] - b["hour"]) <= number
            for a in records
            for b in records
        )
    if name == "score":
        return any(record["score"] < number for record in records)
    if name == "many":
        return len(records) >= number
    if name == "parties":
        return len({record["party"] for record in records}) >= number
    return True


class Process:
    """The branches of all steps, the events of the orders and the expected branches."""

    def __init__(self, steps: int, levels: int, conditions: int, orders: int, seed: int) -> None:
        self.steps, self.levels, self.conditions = steps, levels, conditions
        self.random = random.Random(seed)
        self.plan: dict[tuple[int, int], list[tuple[str, int | None]]] = {}
        self.next_level: dict[tuple[int, int, int], int] = {}
        self.taken: Counter = Counter()
        self.several = 0
        self.events: list[str] = []
        self.expected: dict[str, list[str]] = {}
        for step in range(steps):
            self.add_step(step)
        for number in range(orders):
            self.add_order(number)
        self.random.shuffle(self.events)

    def add_step(self, step: int) -> None:
        for level in range(self.levels):
            number = self.conditions - 1
            names = self.random.sample(NAMES, min(number, len(NAMES)))
            others = ["below", "above", "late", "score"]
            names += [self.random.choice(others) for _ in range(number - len(names))]
            limited = [(name, limit(name, level, step + i)) for i, name in enumerate(names)]
            self.plan[step, level] = [*limited, ("other", None)]
        targets = [i % self.levels for i in range(self.levels * self.conditions)]
        self.random.shuffle(targets)
        for i, target in enumerate(targets):
            self.next_level[step, i // self.conditions, i % self.conditions] = target

    def records(self, conditions: list[tuple[str, int | None]], order: dict, step: int) -> list[dict]:
        """Records that are intended to satisfy the conditions, often exactly at the limits."""
        choice, limits = self.random.choice, dict(conditions)
        if conditions[0][0] == "absent":
            return []
        expected = total = order["expected"][step]
        edge = choice([0, 0, 1, -1, 500])
        for name, number in conditions:
            if name == "below":
                total = expected - expected * number // 100 - max(edge, -1)
            if name == "above":
                total = expected + expected * number // 100 + max(edge, -1)
        size = self.random.randint(1, 3)
        if "many" in limits:
            size = limits["many"] - choice([0, 0, 1])
        size = max(size, limits.get("parties", 1), 2 if "repeated" in limits else 1)
        cuts = sorted(self.random.sample(range(1, max(total, size + 1)), size - 1))
        start = step * STEP_HOURS
        records = [
            {
                "amount": end - begin,
                "party": order["party"],
                "hour": start + self.random.randint(0, 47),
                "score": self.random.randint(88, 100),
                "number": f"{order['id']}-{step}-{i}",
            }
            for i, (begin, end) in enumerate(zip([0, *cuts], [*cuts, total]))
        ]
        if "repeated" in limits:
            records[1]["number"] = records[0]["number"]
            records[1]["hour"] = records[0]["hour"] + limits["repeated"] + choice([0, 0, 1])
        if "late" in limits:
            choice(records)["hour"] = start + limits["late"] - choice([0, 0, 1]) + choice([0, 0, 20])
        if "party" in limits:
            records[0]["party"] = "x1"
        if "parties" in limits:
            for i, record in enumerate(records[1:]):
                record["party"] = f"x{i if self.random.random() < 0.8 else 0}"
        if "score" in limits:
            choice(records)["score"] = limits["score"] - choice([0, 1, 5])
        return records

    def add_event(self, id: str, hour: int, kind: str, values: dict, tags: list[str]) -> None:
        at = (START + timedelta(hours=hour)).strftime("%Y-%m-%dT%H:%M:%SZ")
        event = {"id": id, "at": at, "kind": kind, "entity": id, "values": values, "tags": tags}
        self.events.append(json.dumps(event))

    def add_order(self, number: int) -> None:
        expected = [100 * self.random.randint(20, 9000) for _ in range(self.steps)]
        order = {"id": f"o{number}", "party": f"c{number % 50}", "expected": expected}
        begin, level, path = self.random.randint(0, 2000), number % self.levels, []
        values = {"order": order["id"], "party": order["party"]}
        values |= {f"expected{i}": amount / 100 for i, amount in enumerate(expected)}
        self.add_event(order["id"], begin, "order", values, [f"level{level}"])
        for step in range(self.steps):
            plan = self.plan[step, level]
            # The branch that the fewest orders have taken is intended. Further conditions that
            # precede or follow it can also apply, so that another branch can be the result.
            wanted = min(range(self.conditions), key=lambda i: (self.taken[step, level, i], self.random.random()))
            others = plan[wanted + 1 if self.random.random() < 0.6 else 0 :]
            more = [one for one in others if one != plan[wanted] and self.random.random() < 0.4]
            records = self.records([plan[wanted], *more], order, step)
            for i, record in enumerate(records):
                values = {"order": order["id"], "party": record["party"], "number": record["number"]}
                values |= {"score": record["score"], "amount": record["amount"] / 100}
                self.add_event(f"{order['id']}-{step}-{i}", begin + record["hour"], f"record{step}", values, [])
            satisfied = [i for i, one in enumerate(plan) if holds(*one, records, order, step)]
            self.several += len(satisfied) > 2  # the last condition is always satisfied
            self.taken[step, level, satisfied[0]] += 1
            path.append(f"step{step}-{level}.{satisfied[0]}")
            level = self.next_level[step, level, satisfied[0]]
        self.expected[order["id"]] = path

    def rule(self, step: int, level: int, number: int) -> str:
        name, value = self.plan[step, level][number]
        entries, relate, time = [f"{{ as: order, kind: order, tag: level{level} }}"], [], []
        if step:
            targets = self.next_level.items()
            before = [f"step{s}-{a}.{b}" for (s, a, b), target in targets if (s, target) == (step - 1, level)]
            entries = ["{ as: order, kind: order }", f"{{ as: previous, kinds: [{', '.join(before)}] }}"]
            relate = ["{ same: order, of: [order, previous] }"]
            time = ["{ from: order, to: previous, max: 1m }"]
        if name != "other":
            quantity = {
                "absent": "count: 0",
                "many": f"count: {{ gte: {value} }}",
                "repeated": f"count: {{ gte: 2 }}, span: {value}h",
                "parties": f"count: {{ gte: {value}, distinct: party }}",
                "score": f"count: {{ gte: 1 }}, value: {{ score: {{ lt: {value} }} }}",
            }.get(name, "count: { gte: 1 }")
            entries.append(f"{{ as: record, kind: record{step}, {quantity} }}")
            relate.append("{ same: order, of: [order, record] }")
            least = f"min: {step * STEP_HOURS + value}h, " if name == "late" else ""
            time.append(f"{{ from: order, to: record, {least}max: {(step + 1) * STEP_HOURS}h }}")
        if name in ("below", "above"):
            comparison = "lt" if name == "below" else "gt"
            second = f"{{ value: expected{step}, of: order }}"
            relate.append(f"{{ sum: amount, of: record, {comparison}: {second}, tolerance_percent: {value} }}")
        if name == "party":
            relate.append("{ different: party, of: [order, record] }")
        if name == "repeated":
            relate.append("{ same: number, of: [record] }")
        text = f"      - id: step{step}-{level}-{number}-{name}\n        events:\n"
        text += "".join(f"          - {entry}\n" for entry in entries)
        for key, items in (("relate", relate), ("time", time)):
            if items:
                text += f"        {key}:\n" + "".join(f"          - {item}\n" for item in items)
        emit = f"{{ kind: step{step}-{level}.{number}, entity: order, at: order, keep: [order] }}"
        return text + f"        emit: {emit}\n"

    def write(self, directory: Path) -> None:
        directory.mkdir(parents=True)
        branches = [(level, number) for level in range(self.levels) for number in range(self.conditions)]
        with (directory / "rules.yaml").open("w") as file:
            file.write("rules:\n")
            for step in range(self.steps):
                file.write("  - first_match:\n")
                file.writelines(self.rule(step, *branch) for branch in branches)
        (directory / "events.jsonl").write_text("\n".join(self.events) + "\n")

    def correct(self, report: dict) -> int:
        """The number of orders with exactly the expected branch in each step."""
        found = defaultdict(list)
        for one in report["created"]:
            found[one["event"]["entity"]].append(one["event"]["kind"])
        return sum(sorted(found[order]) == sorted(path) for order, path in self.expected.items())


def main() -> None:
    parser = argparse.ArgumentParser(description="Measure processes with many steps and branches.")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--threads", type=int, default=1)
    parser.add_argument("--seed", type=int, default=7)
    parser.add_argument("--keep", type=Path, help="new directory for the created files")
    parser.add_argument("groups", nargs="+", choices=GROUPS)
    arguments = parser.parse_args()
    failed = False
    with tempfile.TemporaryDirectory() as temporary:
        base = arguments.keep or Path(temporary)
        for group in arguments.groups:
            print(f"\n{group}, threads: {arguments.threads}\n")
            print("| Steps | Branches per step | Rules | Orders | Events | Several conditions | Time | Range | Peak memory | Correct orders |")
            print("|---|---|---|---|---|---|---|---|---|---|")
            for steps, levels, conditions, orders in GROUPS[group]:
                branches = levels * conditions
                process = Process(steps, levels, conditions, orders, arguments.seed)
                directory = base / f"{group}-{steps}-{branches}-{orders}"
                process.write(directory)
                results = [timing.run(directory, arguments.threads, AS_OF) for _ in range(arguments.runs)]
                seconds, memory, reports = zip(*results)
                correct = min(process.correct(report) for report in reports)
                failed |= correct != orders
                print(
                    f"| {steps} | {branches} | {steps * branches:,} | {orders:,} | {len(process.events):,} "
                    f"| {process.several / (steps * orders):.0%} of steps "
                    f"| {statistics.median(seconds):.2f} s | {min(seconds):.2f} to {max(seconds):.2f} s "
                    f"| {statistics.median(memory):,.0f} MB | {correct:,} of {orders:,} |",
                    flush=True,
                )
    if failed:
        sys.exit("the result of at least one order is incorrect")


if __name__ == "__main__":
    main()
