"""Convert recordings of RCABench for `chainette-eval application`.

Usage: python3 rcabench.py --part <writing|check|evaluation> [--jobs <number>] <archive> <output>

The archive is `rcabench-absolute_anomaly.tar.gz` from https://doi.org/10.5281/zenodo.17105974.
The script requires pyarrow and was tested with version 25.0.1. The README of the crate
describes the parts and the conversion.
"""

import argparse
import hashlib
import io
import json
import sys
import tarfile
from collections import Counter, defaultdict
from concurrent.futures import FIRST_COMPLETED, ProcessPoolExecutor, wait
from pathlib import Path
from typing import NamedTuple, Optional

PARTS = ("writing", "check", "evaluation")
# This recording was used to write the conversion before the parts were defined.
FIRST_RECORDING = "ts5-ts-order-service-stress-svfvxk"
FILES = {
    "env.json",
    "injection.json",
    "normal_metrics.parquet",
    "abnormal_metrics.parquet",
    "normal_traces.parquet",
    "abnormal_traces.parquet",
}

# The program that sends the test requests is not part of the application.
LOAD = {"loadgenerator", "loadgenerator-service"}
# The seconds at the start of a recording that define the usual calls.
USUAL = 180
# The seconds between two rows of the metrics.
STEP = 5
# The seconds for which the durations and the errors of the requests are combined.
PERIOD = 15
# The seconds in which the first containers of a service appear.
FIRST_CONTAINERS = 30

# The name of each metric in the output, and its factor.
METRICS = {
    "container.cpu.usage": ("cpu", 100.0),
    "container.memory.working_set": ("mem", 1.0),
    "k8s.pod.cpu_limit_utilization": ("cpu-limit", 100.0),
}
RESTARTS = "k8s.container.restarts"


class Metric(NamedTuple):
    at: int
    name: str
    value: Optional[float]
    service: Optional[str]
    machine: Optional[str]
    pod: Optional[str]
    container: Optional[str]


class Span(NamedTuple):
    at: int
    id: str
    parent: Optional[str]
    kind: str
    service: str
    duration: int
    status: Optional[str]
    http: Optional[int]
    operation: str

    def has_failed(self):
        return self.status == "Error" and (self.http is None or self.http >= 500)

    def has_error_status(self):
        return self.status == "Error" or (self.http or 0) >= 400


METRIC_COLUMNS = (
    "time",
    "metric",
    "value",
    "service_name",
    "attr.k8s.node.name",
    "attr.k8s.pod.name",
    "attr.k8s.container.name",
)
SPAN_COLUMNS = (
    "time",
    "span_id",
    "parent_span_id",
    "attr.span_kind",
    "service_name",
    "duration",
    "attr.status_code",
    "attr.http.response.status_code",
    "span_name",
)


def part_of(name):
    """Return the part of a recording, which depends only on its name."""
    share = int(hashlib.sha256(name.encode()).hexdigest()[:8], 16) / 2**32
    if name == FIRST_RECORDING or share < 0.1:
        return "writing"
    return "check" if share < 0.3 else "evaluation"


def read(data, columns, row):
    """Read the columns of a Parquet file as rows. Times are integers in nanoseconds."""
    import pyarrow
    from pyarrow import parquet

    table = parquet.read_table(io.BytesIO(data), columns=list(columns))
    values = []
    for column in columns:
        column = table[column]
        if pyarrow.types.is_timestamp(column.type):
            column = column.cast(pyarrow.int64())
        values.append(column.to_pylist())
    return [row(*cells) for cells in zip(*values)]


def percentile(values, percentage):
    return sorted(values)[(len(values) - 1) * percentage // 100]


def most_frequent(counts):
    return max(counts.items(), key=lambda item: (item[1], item[0]))[0]


def resources(metrics, start):
    """Return the use of the processor and the memory for each time and service.

    The value of a service is the sum of its pods.
    """
    measured = defaultdict(dict)
    for metric in metrics:
        if metric.name not in METRICS or not metric.service or metric.value is None:
            continue
        second = metric.at // 10**9 - start
        if metric.service in LOAD or second < 0:
            continue
        name, factor = METRICS[metric.name]
        pods = measured[second // STEP * STEP].setdefault(f"{metric.service}_{name}", {})
        pods.setdefault(metric.pod, []).append(metric.value * factor)
    rows = {
        at: {
            name: sum(sum(values) / len(values) for values in pods.values())
            for name, pods in row.items()
        }
        for at, row in measured.items()
    }
    # The use relative to the limit replaces the absolute use.
    limit = "_cpu-limit"
    limited = {name[: -len(limit)] for row in rows.values() for name in row if name.endswith(limit)}
    for row in rows.values():
        for service in limited:
            row.pop(f"{service}_cpu", None)
    return rows


def machines(metrics):
    """Return the machine of each pod, which is the machine of its first measurement."""
    found = {}
    for metric in metrics:
        used = metric.name in METRICS and metric.service and metric.value is not None
        if used and metric.service not in LOAD and metric.pod and metric.machine:
            found.setdefault(metric.pod, metric.machine)
    return found


def restarts(metrics, start):
    """Return the number of restarts since the start for each time and service.

    A container that replaces another container of the same service is also a restart.
    """
    counts = defaultdict(lambda: defaultdict(list))
    for metric in metrics:
        if metric.name == RESTARTS and metric.container and metric.pod and metric.value is not None:
            second = metric.at // 10**9 - start
            counts[metric.container][metric.pod].append((second, metric.value))
    rows = defaultdict(dict)
    for service, pods in counts.items():
        pods = sorted(pods.values(), key=lambda pod: pod[0][0])
        first = pods[0][0][0]
        previous = 0
        for pod in pods:
            at, initial = pod[0]
            before = initial if at < first + FIRST_CONTAINERS else -1.0
            for second, value in pod:
                row = rows[max(second, 0) // STEP * STEP]
                name = f"{service}_restarts"
                row[name] = max(row.get(name, 0.0), previous + value - before)
            previous += pod[-1][1] - before
    return rows


class Trace:
    """The calls of one recording. A span is identified by its index in `spans`."""

    def __init__(self, spans, start):
        by_id = {}
        for span in spans:
            by_id.setdefault(span.id, span)
        self.spans = list(by_id.values())
        self.start = start
        index = {span.id: i for i, span in enumerate(self.spans)}
        self.parents = [index.get(span.parent) for span in self.spans]
        self.callers = {
            i: self.caller(i) for i in range(len(self.spans)) if self.is_request(i)
        }
        self.children = defaultdict(list)
        for i, caller in self.callers.items():
            if caller is not None:
                self.children[caller].append(i)
        self.answered = {
            caller
            for i, caller in self.callers.items()
            if caller is not None and self.spans[i].kind == "Server"
        }
        self.failed_below = {
            caller
            for i, caller in self.callers.items()
            if caller is not None
            and self.spans[i].has_error_status()
            and (self.spans[i].kind == "Server" or i in self.answered)
        }
        self.with_clients = {
            self.spans[i].service for i in self.callers if self.spans[i].kind == "Client"
        }
        self.called = self.called_services()
        self.usual = self.usual_calls()
        self.behind = self.services_behind_load()

    def is_request(self, i):
        return self.spans[i].kind in ("Server", "Client")

    def caller(self, i):
        """Return the nearest span above that is a request."""
        parent = self.parents[i]
        visited = {i}
        while parent is not None and not self.is_request(parent):
            if parent in visited:
                return None
            visited.add(parent)
            parent = self.parents[parent]
        return parent

    def second(self, i):
        return self.spans[i].at / 1e9 - self.start

    def operation(self, i):
        return self.spans[i].service, self.spans[i].operation

    def called_services(self):
        """Return the services that each request called, in the order of the calls."""
        called = defaultdict(list)
        for i, caller in self.callers.items():
            span = self.spans[i]
            if span.kind != "Server" or caller is None:
                continue
            if self.spans[caller].kind == "Client":
                caller = self.callers[caller]
            if caller is not None and self.spans[caller].service != span.service:
                called[caller].append((span.at, span.service))
        return {
            i: tuple(dict.fromkeys(service for _, service in sorted(calls)))
            for i, calls in called.items()
        }

    def usual_calls(self):
        """Return the services that each operation called most often at the start."""
        counts = defaultdict(Counter)
        for i in self.callers:
            span = self.spans[i]
            if span.kind == "Server" and self.second(i) < USUAL and not span.has_error_status():
                counts[self.operation(i)][self.called.get(i, ())] += 1
        return {operation: most_frequent(found) for operation, found in counts.items()}

    def services_behind_load(self):
        """Return the service that answers each kind of test request.

        A gateway without spans of its own answers 502 or 504 if this service does not answer.
        """
        counts = defaultdict(Counter)
        for i, caller in self.callers.items():
            span = self.spans[i]
            if span.kind != "Server" or caller is None or self.second(i) >= USUAL:
                continue
            if self.spans[caller].service in LOAD:
                calls = self.usual.get(self.operation(i)) or (span.service,)
                counts[self.spans[caller].operation][calls[0]] += 1
        return {operation: most_frequent(found) for operation, found in counts.items()}

    def without_answer(self, i):
        """Return the service that did not answer a call of the failed request `i`.

        The recording does not contain the called service of a call without an answer. The
        service is the first one that the operation usually calls and that did not answer.
        """
        if i in self.failed_below or any(child in self.failed_below for child in self.children[i]):
            return None
        span = self.spans[i]
        unanswered = any(
            self.spans[child].kind == "Client"
            and child not in self.answered
            and self.spans[child].status == "Error"
            for child in self.children[i]
        )
        if not unanswered and span.service in self.with_clients:
            return None
        called = self.called.get(i, ())
        usual = self.usual.get(self.operation(i), ())
        return next((service for service in usual if service not in called), None)

    def rows(self):
        """Return the rows of `traces.csv`, and the durations and errors of the requests."""
        lines = []
        durations = defaultdict(list)
        errors = Counter()
        for i, caller in self.callers.items():
            span = self.spans[i]
            if self.second(i) < 0:
                continue
            period = int(self.second(i)) // PERIOD * PERIOD
            at = span.at // 10**6
            failed = span.has_failed()
            if span.service in LOAD:
                service = self.behind.get(span.operation)
                if failed and i not in self.answered and span.http in (502, 503, 504) and service:
                    lines.append(f"{i},,{service},,{at},0,{span.http}")
                continue
            if span.kind == "Server":
                durations[period, span.service].append(span.duration / 1e9)
                if failed or (span.http or 0) >= 500:
                    errors[period, span.service] += 1
                    service = self.without_answer(i)
                    if service is not None:
                        lines.append(f"{len(self.spans) + i},{i},{service},,{at},0,503")
            elif i not in self.answered:
                continue
            parent = "" if caller is None else caller
            status = span.http or (500 if failed else 200)
            lines.append(f"{i},{parent},{span.service},,{at},{span.duration // 1000},{status}")
        return lines, durations, errors


def requests(durations, errors):
    """Return the duration and the errors per second for each period and service."""
    rows = defaultdict(dict)
    services = {service for _, service in durations}
    for (period, service), values in durations.items():
        rows[period][f"{service}_latency-50"] = percentile(values, 50)
        rows[period][f"{service}_latency-90"] = percentile(values, 90)
    for period, row in rows.items():
        for service in services:
            row[f"{service}_error"] = errors[period, service] / PERIOD
    return rows


def write(path, header, lines):
    path.write_text("".join(f"{line}\n" for line in [header, *lines]))


def convert(name, files, output):
    env = json.loads(files["env.json"])
    injection = json.loads(files["injection.json"])
    start = int(env["NORMAL_START"])
    metrics = []
    spans = []
    for part in ("normal", "abnormal"):
        rows = read(files[f"{part}_metrics.parquet"], METRIC_COLUMNS, Metric)
        metrics += sorted(rows, key=lambda metric: metric.at)
        spans += read(files[f"{part}_traces.parquet"], SPAN_COLUMNS, Span)
    lines, durations, errors = Trace(spans, start).rows()

    values = defaultdict(dict)
    for rows in (resources(metrics, start), restarts(metrics, start), requests(durations, errors)):
        for at, row in rows.items():
            values[at].update(row)
    # The first row defines the start of the recording.
    values[0].update({})
    columns = sorted({name for row in values.values() for name in row})
    table = (
        ",".join(
            [str(start + at)]
            + [f"{row[name]:.9g}" if name in row else "" for name in columns]
        )
        for at, row in sorted(values.items())
    )

    # The names of the directory and the time of the injection are used only for the metrics.
    services = "+".join(injection["ground_truth"].get("service") or ["none"])
    directory = output / f"{services}_t{injection['fault_type']}" / name
    directory.mkdir(parents=True)
    write(directory / "data.csv", ",".join(["time", *columns]), table)
    header = "spanID,parentSpanID,serviceName,operationName,startTimeMillis,duration,statusCode"
    write(directory / "traces.csv", header, lines)
    pods = (f"{pod},{machine}" for pod, machine in sorted(machines(metrics).items()))
    write(directory / "pod-node-1.csv", "pod,node", pods)
    write(directory / "inject_time.txt", int(env["ABNORMAL_START"]), [])


def recordings(archive, part):
    """Yield the names and the files of the recordings in one part of the archive.

    The files of the other parts are not read.
    """
    current = None
    files = {}
    with tarfile.open(archive, "r|*") as tar:
        for member in tar:
            name, _, file = member.name.removeprefix("./").partition("/")
            if name != current:
                if files:
                    yield current, files
                current, files = name, {}
            if file in FILES and part_of(name) == part:
                files[file] = tar.extractfile(member).read()
    if files:
        yield current, files


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--part", choices=PARTS, required=True)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("archive", type=Path)
    parser.add_argument("output", type=Path)
    options = parser.parse_args()
    options.output.mkdir(parents=True)

    converted = 0
    failed = 0
    running = {}

    def finish(done):
        nonlocal converted, failed
        for future in done:
            name = running.pop(future)
            if future.exception() is None:
                converted += 1
            else:
                failed += 1
                print(f"{name}: {future.exception()!r}", file=sys.stderr)

    with ProcessPoolExecutor(options.jobs) as pool:
        for name, files in recordings(options.archive, options.part):
            if len(running) >= 2 * options.jobs:
                finish(wait(running, return_when=FIRST_COMPLETED).done)
            running[pool.submit(convert, name, files, options.output)] = name
        finish(wait(running).done)
    print(f"{converted} recordings converted, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
