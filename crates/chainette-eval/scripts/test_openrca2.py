import unittest

import openrca2
from openrca2 import NamedCalls
from rcabench import Metric, Span

SECOND = 10**9
START = 1000


def at(second):
    return (START + second) * SECOND


def server(second, id, parent, service, status=None, http=None):
    return Span(at(second), id, parent, "Server", service, SECOND, status, http, "Get")


def client(second, id, parent, service, operation, status=None):
    return Span(at(second), id, parent, "Client", service, SECOND, status, None, operation)


def usual(second, id):
    """Return a request to `shop`, which calls `stock` and then `price` by the same name."""
    return [
        server(second, f"{id}", None, "shop"),
        client(second, f"{id}a", f"{id}", "shop", "Stock/Get"),
        server(second, f"{id}b", f"{id}a", "stock"),
        client(second, f"{id}c", f"{id}", "shop", "POST"),
        server(second, f"{id}d", f"{id}c", "price"),
    ]


def rows(spans):
    """Return the service, the status and the parent of each row of the last request."""
    lines, _, _ = NamedCalls(spans, START).rows()
    lines = [line.split(",") for line in lines]
    return [(row[2], row[6], row[1]) for row in lines if row[4] >= str(at(300) // 10**6)]


class CallsTest(unittest.TestCase):
    def test_the_name_of_a_call_identifies_the_service_without_an_answer(self):
        spans = usual(10, "u") + [
            server(300, "x", None, "shop"),
            client(300, "xa", "x", "shop", "Stock/Get", "Error"),
        ]
        self.assertEqual(rows(spans), [("shop", "200", ""), ("stock", "503", "5")])

    def test_a_failed_request_has_only_one_row_for_the_call_without_an_answer(self):
        spans = usual(10, "u") + [
            server(300, "x", None, "shop", "Error", 500),
            client(300, "xa", "x", "shop", "Stock/Get", "Error"),
        ]
        self.assertEqual(rows(spans), [("shop", "500", ""), ("stock", "503", "5")])

    def test_a_call_without_an_error_is_not_a_failure(self):
        spans = usual(10, "u") + [
            server(300, "x", None, "shop"),
            client(300, "xa", "x", "shop", "Stock/Get"),
        ]
        self.assertEqual(rows(spans), [("shop", "200", "")])

    def test_a_status_code_of_http_does_not_change_the_called_service(self):
        failed = client(300, "xa", "x", "shop", "Stock/Get", "Error")._replace(http=404)
        spans = usual(10, "u") + [
            server(300, "x", None, "shop"),
            failed,
            server(300, "xb", "xa", "stock"),
        ]
        expected = [("shop", "200", ""), ("shop", "404", "5"), ("stock", "200", "6")]
        self.assertEqual(rows(spans), expected)

    def test_a_name_of_calls_to_several_services_identifies_none(self):
        other = [
            server(20, "o", None, "shop"),
            client(20, "oa", "o", "shop", "POST"),
            server(20, "ob", "oa", "stock"),
        ]
        spans = usual(10, "u") + other + [
            server(300, "x", None, "shop"),
            client(300, "xa", "x", "shop", "POST", "Error"),
        ]
        self.assertEqual(rows(spans), [("shop", "200", "")])

    def test_only_the_usual_time_defines_the_names(self):
        spans = usual(200, "u") + [
            server(300, "x", None, "shop"),
            client(300, "xa", "x", "shop", "Stock/Get", "Error"),
        ]
        self.assertEqual(rows(spans), [("shop", "200", "")])

    def test_an_error_at_the_caller_is_an_error_of_the_service_that_answered(self):
        spans = usual(10, "u") + [
            server(300, "x", None, "shop"),
            client(300, "xa", "x", "shop", "Stock/Get", "Error"),
            server(300, "xb", "xa", "stock"),
        ]
        expected = [("shop", "200", ""), ("shop", "500", "5"), ("stock", "500", "6")]
        self.assertEqual(rows(spans), expected)


class MetricsTest(unittest.TestCase):
    def test_the_number_of_restarts_is_valid_until_the_next_measurement(self):
        def restarts(second, container, value):
            name = "k8s.container.restarts"
            return Metric(at(second), name, value, None, "m", f"{container}-1", container)

        metrics = [
            Metric(at(0), "container.cpu.usage", 0.5, "shop", "m", "shop-1", "main"),
            restarts(10, "main", 2.0),
            restarts(20, "main", 3.0),
            restarts(5, "other", 0.0),
        ]
        rows = openrca2.restarts_of_services(metrics, START, START + 30)
        self.assertEqual([rows[second]["shop_restarts"] for second in rows], [0, 0, 0, 0, 1, 1])
        self.assertEqual([rows[second]["other_restarts"] for second in rows], [0] * 6)


class AnswerTest(unittest.TestCase):
    def test_only_required_faults_are_correct(self):
        faults = [
            {"service": "shop", "chaos_type": "Delay", "role": "required", "also_accept": ["web"]},
            {"service": "mail", "chaos_type": "Stress", "role": "optional"},
            {"service": "bank", "chaos_type": "Kill", "role": "not_effective"},
        ]
        self.assertEqual(openrca2.causes({"faults": faults}), (["shop", "web"], ["Delay"]))
        self.assertEqual(openrca2.causes({"faults": faults[1:]}), (["none"], ["none"]))

    def test_the_parts_depend_on_the_name(self):
        parts = [openrca2.part_of(f"recording-{number}") for number in range(1000)]
        self.assertAlmostEqual(parts.count("conversion") / 1000, 0.1, delta=0.03)


if __name__ == "__main__":
    unittest.main()
