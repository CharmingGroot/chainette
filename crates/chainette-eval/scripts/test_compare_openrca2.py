import unittest

import compare_openrca2 as compare


def block(name, hits, causes="", application="shop", group="a_PodKill"):
    lines = [f"\ndataset {application}/{group}/{name}, 3 events, 1 incidents, 00"]
    for method, hit in zip(compare.METHODS, hits):
        lines.append(f"    {method:<20} {hit}/1 (0.0%), tied 0")
    return "\n".join([*lines, f"  causes of all incidents: {causes}", ""])


def fault(service, kind, role="required", **others):
    return {"service": service, "chaos_type": kind, "role": role, **others}


def found(*blocks):
    """Return the recordings of blocks with their faults."""
    text = "rules 00\n" + "".join(text for text, _ in blocks) + "\nall datasets\n"
    answers = {str(number): faults for number, (_, faults) in enumerate(blocks)}
    return compare.recordings(text, lambda name: {"faults": answers[name]})


def many(*groups):
    """Return recordings from the number, the kind and the hits of each group."""
    blocks = []
    for number, kind, hits in groups:
        for _ in range(number):
            name = str(len(blocks))
            blocks.append((block(name, hits, group=f"s{name}_{kind}"), [fault("a", kind)]))
    return found(*blocks)


class CompareTest(unittest.TestCase):
    def test_reads_the_causes_and_the_answers(self):
        faults = [
            fault("a", "PodKill", also_accept=["b"]),
            fault("c", "Delay"),
            fault("d", "Stress", role="optional"),
            fault("e", "Stress", role="not_effective"),
        ]
        first, second = found((block("0", "1010", "b, c"), faults), (block("1", "0001"), faults))
        self.assertEqual(first.hits, (1, 0, 1, 0))
        self.assertEqual(first.kinds, {"PodKill", "Delay"})
        self.assertEqual(first.application, "shop")
        self.assertTrue(first.is_stopped() and first.has_all_causes())
        self.assertEqual(second.causes, frozenset())
        self.assertFalse(second.has_all_causes())
        self.assertFalse(first._replace(causes=frozenset("ab")).has_all_causes())
        self.assertFalse(first._replace(causes=frozenset("abcd")).has_other_causes())
        self.assertTrue(first._replace(causes=frozenset("abcde")).has_other_causes())

    def test_each_kind_has_the_same_weight(self):
        recordings = many((9, "PodKill", "1111"), (1, "Delay", "0100"))
        self.assertEqual(compare.average_of_kinds(recordings), [0.5, 1.0, 0.5, 0.5])

    def test_all_criteria_can_be_met(self):
        recordings = many((50, "PodKill", "1000"), (10, "Delay", "1000"))
        self.assertEqual(compare.criteria(recordings), [True, True, True])

    def test_the_share_must_be_80_percent(self):
        limit = many((16, "Delay", "1000"), (4, "Delay", "0000"))
        self.assertEqual(compare.criteria(limit), [True, True, True])
        below = many((15, "Delay", "1000"), (5, "Delay", "0000"))
        self.assertEqual(compare.criteria(below), [False, True, True])

    def test_the_difference_to_each_method_must_be_certain(self):
        recordings = many((50, "PodKill", "1001"), (5, "Delay", "1000"), (4, "PodKill", "0001"))
        self.assertEqual(compare.criteria(recordings), [True, False, True])

    def test_other_faults_are_compared_separately(self):
        recordings = many((50, "PodKill", "1000"), (5, "Delay", "1001"))
        self.assertEqual(compare.criteria(recordings), [True, True, False])

    def test_the_report_contains_each_part(self):
        recordings = many((3, "PodKill", "1000"), (1, "Delay", "0000"))
        lines = compare.report(recordings).splitlines()
        self.assertIn("| all | 4 | 3 (75.0%) | 0 (0.0%) | 0 (0.0%) | 0 (0.0%) |", lines)
        self.assertIn("| other faults | 1 | 0 (0.0%) | 0 (0.0%) | 0 (0.0%) | 0 (0.0%) |", lines)
        self.assertIn("| average of the kinds | 2 kinds | 50.0% | 0.0% | 0.0% | 0.0% |", lines)
        self.assertIn("criterion 1: not met", lines)


if __name__ == "__main__":
    unittest.main()
