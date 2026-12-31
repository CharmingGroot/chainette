"""Convert recordings of OpenRCA 2.0 for `chainette-eval application`.

Usage: python3 openrca2.py --part <conversion|evaluation> [--before-fault] [--jobs <number>]
                           <dataset> <output>

The dataset is a directory with the directories `cases` and `answers`. `cases/<name>` contains
`env.json` and the Parquet files of a recording, and `answers/<name>` contains `label.json`. The
script requires pyarrow and was tested with version 25.0.1. The README of the crate describes the
source, the parts and the conversion.
"""

import argparse
import hashlib
import json
import sys
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor, as_completed
from pathlib import Path

from rcabench import (
    METRIC_COLUMNS,
    SPAN_COLUMNS,
    STEP,
    USUAL,
    Metric,
    Span,
    Trace,
    machines,
    read,
    requests,
    resources,
    restarts,
    write,
)

PARTS = ("conversion", "evaluation")
# The name of the program that sends the test requests, and its name in RCABench.
LOAD = ("load-generator", "loadgenerator")
RESTARTS = "_restarts"
# The names of the applications in the dataset, and the names of their topologies.
APPLICATIONS = {"hs": "hotel-reservation", "otel-demo": "opentelemetry-demo"}


def part_of(name):
    """Return the part of a recording, which depends only on its name."""
    share = int(hashlib.sha256(name.encode()).hexdigest()[:8], 16) / 2**32
    return "conversion" if share < 0.1 else "evaluation"


def causes(label):
    """Return the correct services and the kinds of their faults."""
    required = [fault for fault in label["faults"] if fault["role"] == "required"]
    services = {fault["service"] for fault in required}
    for fault in required:
        services.update(fault.get("also_accept") or [])
    kinds = {fault["chaos_type"] for fault in required}
    return sorted(services) or ["none"], sorted(kinds) or ["none"]


def restarts_of_services(metrics, start, end):
    """Return the restarts since the start for each time and service.

    The metric contains only the container. It is measured at irregular times, and its value is
    valid until the next measurement.
    """
    services = {
        metric.container: metric.service
        for metric in metrics
        if metric.container and metric.service
    }
    measured = defaultdict(dict)
    for at, row in restarts(metrics, start).items():
        for name, value in row.items():
            container = name[: -len(RESTARTS)]
            values = measured[services.get(container, container)]
            values[at] = max(values.get(at, 0.0), value)
    rows = defaultdict(dict)
    for service, values in measured.items():
        value = 0.0
        for at in range(0, end - start, STEP):
            value = values.get(at, value)
            rows[at][service + RESTARTS] = value
    return rows


def with_failed_answers(spans):
    """Mark the requests that were answered with an error.

    The status of a called service can be unset although its caller received an error of gRPC.
    """
    failed = {
        span.id
        for span in spans
        if span.kind == "Client" and span.status == "Error" and span.http is None
    }
    return [
        span._replace(status="Error") if span.kind == "Server" and span.parent in failed else span
        for span in spans
    ]


class NamedCalls(Trace):
    """The calls of a recording in which the name of a call can identify the called service."""

    def __init__(self, spans, start):
        super().__init__(with_failed_answers(spans), start)
        answering = defaultdict(set)
        for i, caller in self.callers.items():
            if caller is None or self.second(i) >= USUAL:
                continue
            if self.spans[i].kind == "Server" and self.spans[caller].kind == "Client":
                answering[self.operation(caller)].add(self.spans[i].service)
        self.answering = {
            operation: next(iter(services))
            for operation, services in answering.items()
            if len(services) == 1
        }

    def unanswered(self, i):
        """Return the called service if `i` is a failed call without an answer."""
        span = self.spans[i]
        if span.kind != "Client" or span.status != "Error" or i in self.answered:
            return None
        return self.answering.get(self.operation(i))

    def without_answer(self, i):
        if any(self.unanswered(child) for child in self.children[i]):
            return None
        return super().without_answer(i)

    def rows(self):
        lines, durations, errors = super().rows()
        for i, caller in self.callers.items():
            service = self.unanswered(i)
            if service is not None and self.second(i) >= 0:
                parent = "" if caller is None else caller
                at = self.spans[i].at // 10**6
                lines.append(f"{i},{parent},{service},,{at},0,503")
        return lines, durations, errors


def convert(name, dataset, output, before_fault):
    recording = dataset / "cases" / name
    env = json.loads((recording / "env.json").read_text())
    start = int(env["NORMAL_START"])
    parts = ("normal",) if before_fault else ("normal", "abnormal")
    end = int(env["ABNORMAL_START" if before_fault else "ABNORMAL_END"])
    metrics = []
    spans = []
    for part in parts:
        data = (recording / f"{part}_metrics.parquet").read_bytes()
        metrics += sorted(read(data, METRIC_COLUMNS, Metric), key=lambda metric: metric.at)
        data = (recording / f"{part}_traces.parquet").read_bytes()
        spans += read(data, SPAN_COLUMNS, Span)
    spans = [span._replace(service=LOAD[1]) if span.service == LOAD[0] else span for span in spans]
    lines, durations, errors = NamedCalls(spans, start).rows()

    values = defaultdict(dict)
    for rows in (
        resources(metrics, start),
        restarts_of_services(metrics, start, end),
        requests(durations, errors),
    ):
        for at, row in rows.items():
            values[at].update(row)
    # The first row defines the start of the recording.
    values[0].update({})
    columns = sorted({name for row in values.values() for name in row})
    table = (
        ",".join(
            [str(start + at)] + [f"{row[name]:.9g}" if name in row else "" for name in columns]
        )
        for at, row in sorted(values.items())
    )

    # The answer is used only for the name of the directory, and the time only for the metrics.
    label = json.loads((dataset / "answers" / name / "label.json").read_text())
    services, kinds = causes(label)
    group = f"{'+'.join(services)}_{'+'.join(kinds)}"
    directory = output / APPLICATIONS[label["system"]] / group / name
    directory.mkdir(parents=True)
    write(directory / "data.csv", ",".join(["time", *columns]), table)
    header = "spanID,parentSpanID,serviceName,operationName,startTimeMillis,duration,statusCode"
    write(directory / "traces.csv", header, lines)
    pods = (f"{pod},{machine}" for pod, machine in sorted(machines(metrics).items()))
    write(directory / "pod-node-1.csv", "pod,node", pods)
    write(directory / "inject_time.txt", int(env["ABNORMAL_START"]), [])


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--part", choices=PARTS, required=True)
    parser.add_argument(
        "--before-fault", action="store_true", help="convert only the time before the fault"
    )
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("dataset", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    options.output.mkdir(parents=True)

    names = sorted(path.name for path in (options.dataset / "cases").iterdir())
    names = [name for name in names if part_of(name) == options.part]
    failed = 0
    with ProcessPoolExecutor(options.jobs) as pool:
        arguments = (options.dataset, options.output, options.before_fault)
        running = {pool.submit(convert, name, *arguments): name for name in names}
        for future in as_completed(running):
            if future.exception() is not None:
                failed += 1
                print(f"{running[future]}: {future.exception()!r}", file=sys.stderr)
    print(f"{len(names) - failed} recordings converted, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
