import unittest

import rcabench
from rcabench import Metric, Span, Trace

SECOND = 10**9
START = 1000


def at(second):
    return (START + second) * SECOND


def server(second, id, parent, service, operation="GET /", status=None, http=200):
    return Span(at(second), id, parent, "Server", service, SECOND, status, http, operation)


def client(second, id, parent, service, status=None, http=200):
    return Span(at(second), id, parent, "Client", service, SECOND, status, http, "GET")


def usual(second, id):
    """Return a request to `shop`, which calls `stock` and then `price`."""
    return [
        server(second, f"{id}", None, "shop"),
        client(second, f"{id}a", f"{id}", "shop"),
        server(second, f"{id}b", f"{id}a", "stock"),
        client(second + 1, f"{id}c", f"{id}", "shop"),
        server(second + 1, f"{id}d", f"{id}c", "price"),
    ]


def inferred(spans):
    """Return the services of the rows for calls without an answer."""
    lines, _, _ = Trace(spans, START).rows()
    rows = [line.split(",") for line in lines]
    return [(row[2], row[6]) for row in rows if row[5] == "0"]


class TraceTest(unittest.TestCase):
    def test_finds_the_service_that_did_not_answer(self):
        failed = [
            server(300, "x", None, "shop", status="Error", http=500),
            client(300, "xa", "x", "shop"),
            server(300, "xb", "xa", "stock"),
            client(301, "xc", "x", "shop", status="Error", http=None),
        ]
        self.assertEqual(inferred(usual(10, "u") + failed), [("price", "503")])

    def test_a_failure_of_the_called_service_is_not_a_missing_answer(self):
        failed = [
            server(300, "x", None, "shop", status="Error", http=500),
            client(300, "xa", "x", "shop", status="Error", http=500),
            server(300, "xb", "xa", "stock", status="Error", http=500),
            client(301, "xc", "x", "shop", status="Error", http=None),
        ]
        self.assertEqual(inferred(usual(10, "u") + failed), [])

    def test_the_first_call_without_an_answer_counts(self):
        failed = [
            server(300, "x", None, "shop", status="Error", http=500),
            client(300, "xa", "x", "shop", status="Error", http=None),
        ]
        self.assertEqual(inferred(usual(10, "u") + failed), [("stock", "503")])

    def test_a_service_does_not_require_spans_of_its_calls(self):
        spans = [
            server(10, "u", None, "shop"),
            server(10, "ua", "u", "stock"),
            server(300, "x", None, "shop", status="Error", http=500),
        ]
        self.assertEqual(inferred(spans), [("stock", "503")])

    def test_a_request_to_the_same_service_is_not_a_call(self):
        spans = [
            server(10, "u", None, "shop"),
            server(10, "ua", "u", "shop", "GET /internal"),
            server(300, "x", None, "shop", status="Error", http=500),
        ]
        self.assertEqual(inferred(spans), [])

    def test_requests_before_the_start_are_not_used(self):
        lines, durations, _ = Trace(usual(-10, "u"), START).rows()
        self.assertEqual((lines, durations), ([], {}))

    def test_a_failure_without_a_failed_call_is_a_failure_of_the_service(self):
        failed = [server(300, "x", None, "shop", status="Error", http=500)]
        self.assertEqual(inferred(usual(10, "u") + failed), [])

    def test_calls_after_the_start_do_not_define_the_usual_calls(self):
        failed = [
            server(300, "x", None, "shop", status="Error", http=500),
            client(300, "xa", "x", "shop", status="Error", http=None),
        ]
        self.assertEqual(inferred(usual(200, "u") + failed), [])

    def test_a_gateway_error_belongs_to_the_service_behind_the_gateway(self):
        load = "loadgenerator"
        spans = [
            Span(at(10), "l", None, "Client", load, SECOND, None, 200, "POST /order"),
            server(10, "s", "l", "shop"),
            Span(at(300), "m", None, "Client", load, SECOND, "Error", 503, "POST /order"),
        ]
        self.assertEqual(inferred(spans), [("shop", "503")])

    def test_spans_that_call_each_other_end(self):
        spans = [
            server(10, "a", "b", "shop"),
            Span(at(10), "b", "c", "Internal", "shop", SECOND, None, None, "x"),
            Span(at(10), "c", "b", "Internal", "shop", SECOND, None, None, "x"),
        ]
        self.assertIsNone(Trace(spans, START).callers[0])


class MetricTest(unittest.TestCase):
    def restarts(self, *values):
        metrics = [
            Metric(at(second), rcabench.RESTARTS, value, None, None, pod, "shop")
            for second, pod, value in values
        ]
        rows = rcabench.restarts(metrics, START)
        return {second: row["shop_restarts"] for second, row in rows.items()}

    def test_counts_restarts_since_the_start(self):
        found = self.restarts((0, "a", 3.0), (10, "a", 3.0), (20, "a", 4.0))
        self.assertEqual(found, {0: 0.0, 10: 0.0, 20: 1.0})

    def test_a_new_pod_is_a_restart(self):
        found = self.restarts((0, "a", 0.0), (30, "a", 1.0), (60, "b", 0.0), (70, "b", 1.0))
        self.assertEqual(found, {0: 0.0, 30: 1.0, 60: 2.0, 70: 3.0})

    def test_the_use_relative_to_the_limit_replaces_the_absolute_use(self):
        metrics = [
            Metric(at(0), "container.cpu.usage", 0.5, "shop", "m", "a", None),
            Metric(at(0), "container.cpu.usage", 0.2, "price", "m", "b", None),
            Metric(at(1), "container.cpu.usage", 0.4, "price", "m", "b", None),
            Metric(at(1), "container.cpu.usage", 0.1, "price", "m", "c", None),
            Metric(at(2), "k8s.pod.cpu_limit_utilization", 0.7, "shop", "m", "a", None),
        ]
        row = rcabench.resources(metrics, START)[0]
        self.assertEqual(sorted(row), ["price_cpu", "shop_cpu-limit"])
        self.assertAlmostEqual(row["price_cpu"], 40.0)
        self.assertEqual(rcabench.machines(metrics), {"a": "m", "b": "m", "c": "m"})


class PartTest(unittest.TestCase):
    def test_the_first_recording_belongs_to_the_part_for_writing(self):
        self.assertEqual(rcabench.part_of(rcabench.FIRST_RECORDING), "writing")

    def test_the_parts_depend_on_the_name(self):
        parts = [rcabench.part_of(f"recording-{number}") for number in range(1000)]
        shares = [parts.count(part) / 1000 for part in rcabench.PARTS]
        for share, expected in zip(shares, (0.1, 0.2, 0.7)):
            self.assertAlmostEqual(share, expected, delta=0.05)


if __name__ == "__main__":
    unittest.main()
