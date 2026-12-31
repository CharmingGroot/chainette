"""Compare the rules with the methods without rules on recordings of OpenRCA 2.0.

Usage: python3 compare_openrca2.py <dataset> <result>...

Each result is the output of `chainette-eval application` for the recordings of one application that
were converted by `openrca2.py`. The README of the crate describes the criteria.
"""

import json
import random
import re
import sys
from collections import defaultdict
from pathlib import Path
from typing import NamedTuple

METHODS = ("first incident", "first of all events", "largest change", "largest weight")
# The kinds of faults that stop a container.
STOPPED = {"ContainerKill", "PodFailure", "PodKill"}
SAMPLES = 10_000


class Recording(NamedTuple):
    application: str
    # The services and the kinds of the correct causes.
    group: str
    kinds: frozenset
    # Whether the cause of each method is correct.
    hits: tuple
    # The services that are correct for each fault.
    faults: tuple
    # The services with a fault that is neither correct nor incorrect.
    optional: frozenset
    # The causes of all incidents.
    causes: frozenset

    def is_stopped(self):
        return not self.kinds.isdisjoint(STOPPED)

    def has_other_causes(self):
        return not self.causes <= self.optional.union(*self.faults)

    def has_all_causes(self):
        return all(not self.causes.isdisjoint(services) for services in self.faults)


def recordings(text, labels):
    """Return the recordings of a result. `labels` returns the answer for a name."""
    found = []
    for part in text.split("\nall datasets")[0].split("\ndataset ")[1:]:
        application, group, name = part.split(",")[0].split("/")
        hits = (re.search(rf"^ +{method} +(\d)/1 ", part, re.M)[1] for method in METHODS)
        causes = re.search(r"^  causes of all incidents: (.*)$", part, re.M)[1]
        faults = labels(name)["faults"]
        required = [fault for fault in faults if fault["role"] == "required"]
        found.append(
            Recording(
                application,
                group,
                frozenset(fault["chaos_type"] for fault in required),
                tuple(int(hit) for hit in hits),
                tuple(
                    frozenset([fault["service"], *(fault.get("also_accept") or [])])
                    for fault in required
                ),
                frozenset(fault["service"] for fault in faults if fault["role"] == "optional"),
                frozenset(cause for cause in causes.split(", ") if cause),
            )
        )
    return found


def correct(found):
    """Return the number of correct causes of each method."""
    return [sum(recording.hits[i] for recording in found) for i in range(len(METHODS))]


def average_of_kinds(found):
    """Return the average share of each method, in which each kind of fault has the same weight."""
    kinds = sorted({kind for recording in found for kind in recording.kinds})
    shares = []
    for kind in kinds:
        part = [recording for recording in found if kind in recording.kinds]
        shares.append([number / len(part) for number in correct(part)])
    return [sum(share) / len(kinds) for share in zip(*shares)]


def intervals(found):
    """Return the 95% intervals of the share of the rules and of the differences to the others.

    The pairs of service and fault are selected again, because their recordings are similar.
    """
    groups = defaultdict(list)
    for recording in found:
        groups[recording.application, recording.group].append(recording)
    groups = [(len(part), correct(part)) for part in groups.values()]
    generator = random.Random(1)
    samples = []
    for _ in range(SAMPLES):
        selected = generator.choices(groups, k=len(groups))
        number = sum(size for size, _ in selected)
        rules, *others = (sum(hits) / number for hits in zip(*(hits for _, hits in selected)))
        samples.append([rules] + [rules - other for other in others])
    bounds = []
    for values in zip(*samples):
        values = sorted(values)
        bounds.append((values[SAMPLES // 40], values[-SAMPLES // 40 - 1]))
    return bounds


def criteria(found):
    """Return whether each of the three criteria is met."""
    rules, *_ = correct(found)
    differences = intervals(found)[1:]
    rules_of_others, *others = correct([one for one in found if not one.is_stopped()])
    return [
        rules >= 0.8 * len(found),
        all(low > 0 for low, _ in differences),
        all(rules_of_others > other for other in others),
    ]


def report(found):
    def row(title, part):
        numbers = (f"{number} ({100 * number / len(part):.1f}%)" for number in correct(part))
        return f"| {title} | {len(part)} | {' | '.join(numbers)} |"

    def rows(titles):
        for title, use in titles:
            part = [recording for recording in found if use(recording)]
            if part:
                yield row(title, part)

    several = [recording for recording in found if len(recording.faults) > 1]
    applications = sorted({recording.application for recording in found})
    kinds = sorted({kind for recording in found for kind in recording.kinds})
    shares = " | ".join(f"{100 * share:.1f}%" for share in average_of_kinds(found))
    lines = [
        f"| Recordings | Number | {' | '.join(METHODS)} |",
        "|---" * (len(METHODS) + 2) + "|",
        *rows(
            [
                ("all", lambda one: True),
                ("stopped container", Recording.is_stopped),
                ("other faults", lambda one: not one.is_stopped()),
                ("one fault", lambda one: len(one.faults) == 1),
                ("several faults", lambda one: len(one.faults) > 1),
            ]
        ),
        *rows((name, lambda one, name=name: one.application == name) for name in applications),
        *rows((kind, lambda one, kind=kind: kind in one.kinds) for kind in kinds),
        f"| average of the kinds | {len(kinds)} kinds | {shares} |",
        "",
    ]
    for title, (low, high) in zip(["share of the rules", *METHODS[1:]], intervals(found)):
        title = title if title.startswith("share") else f"difference to {title}"
        lines.append(f"{title}: 95% interval {100 * low:.1f} to {100 * high:.1f} points")
    all_found = sum(recording.has_all_causes() for recording in several)
    lines.append(f"several faults, all of them are causes of incidents: {all_found}/{len(several)}")
    others = sum(recording.has_other_causes() for recording in found)
    lines.append(f"recordings with an incident of another cause: {others}/{len(found)}")
    for number, is_met in enumerate(criteria(found), 1):
        lines.append(f"criterion {number}: {'met' if is_met else 'not met'}")
    return "\n".join(lines)


def main():
    if len(sys.argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    answers = Path(sys.argv[1]) / "answers"
    found = []
    for path in sys.argv[2:]:
        text = Path(path).read_text()
        found += recordings(
            text, lambda name: json.loads((answers / name / "label.json").read_text())
        )
    print(report(found))
    return 0


if __name__ == "__main__":
    sys.exit(main())
