import csv
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).parent
ACCOUNT = "bank_account_token"

TABLES = {
    "employees": [dict(employee_id="E1", approval_limit="100.00")],
    "purchase_orders": [dict(po_id="O1", po_date="2026-01-01", vendor_id="V1")],
    "po_lines": [dict(po_id="O1", po_line_id="L1", quantity="2", unit_price="5.00", line_amount="10.00")],
    "invoices": [
        dict(invoice_id="I1", created_at="2026-01-05T08:00:00", status="received", po_id="O1", vendor_id="V1",
             invoice_number="inv-00/1", currency="USD", invoice_total="10.00", duplicate_reference="SECRET"),
        dict(invoice_id="I2", created_at="2026-01-06T08:00:00", status="canceled", po_id="", vendor_id="V1",
             invoice_number="INV2", currency="USD", invoice_total="20.00", duplicate_reference=""),
    ],
    "invoice_lines": [dict(invoice_id="I1", po_line_id="L1", invoice_line_id="IL1", quantity="2",
                           unit_price="5.00", line_amount="10.00")],
    "approval_events": [
        dict(approval_event_id="A0", event_timestamp="2026-01-05T09:00:00", action="submitted", invoice_id="I1",
             approver_id="SYSTEM", comments="SECRET"),
        dict(approval_event_id="A1", event_timestamp="2026-01-06T09:00:00", action="approved", invoice_id="I1",
             approver_id="E1", comments="SECRET"),
    ],
    "payments": [dict(payment_id="P1", created_at="2026-02-01T08:00:00", payment_date="2026-02-01", vendor_id="V1",
                      bank_account_id="B1", payment_currency="USD", payment_amount="10.00", reference_number="R1",
                      payment_status="completed", payment_method="ACH", settlement_status="failed")],
    "payment_allocations": [dict(payment_id="P1", invoice_id="I1", allocation_date="2026-02-01",
                                 allocated_amount="10.00")],
    "bank_transactions": [dict(bank_transaction_id="T1", posted_date="2026-02-04", transaction_type="ACH debit",
                               payment_reference="R1", counterparty_token="B1", currency="USD", amount="10.00",
                               status="returned")],
    "gl_entries": [
        dict(journal_id="J1", source_transaction_id="PAY_1", posting_date="2026-02-01", transaction_type="payment",
             accounting_period="2026-02", currency="USD", debit=debit, credit="0.00", memo="SECRET")
        for debit in ("0.10", "0.20", "9.70")
    ],
    "vendor_change_log": [
        dict(change_id="C1", changed_at="2026-01-02T08:00:00", field_changed=ACCOUNT, vendor_id="V1", old_value="B0",
             new_value="B1", reason="SECRET"),
        dict(change_id="C2", changed_at="2026-01-02T08:00:00", field_changed="payment_terms", vendor_id="V1",
             old_value="30", new_value="60", reason="SECRET"),
    ],
}


def run(script, *arguments):
    command = [sys.executable, "-I", SCRIPTS / script, *arguments]
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


class ConversionTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as folder:
            for name, rows in TABLES.items():
                with open(Path(folder, f"{name}.csv"), "w", newline="") as file:
                    writer = csv.DictWriter(file, rows[0])
                    writer.writeheader()
                    writer.writerows(rows)
            cls.text = run("finrca.py", folder)
        cls.events = {event["id"]: event for event in map(json.loads, cls.text.splitlines())}

    def test_each_record_is_one_event(self):
        kinds = {id: event["kind"] for id, event in self.events.items()}
        expected = {
            "O1": "order", "L1": "order_line", "I1": "invoice", "I1:status": "invoice_status", "I2": "invoice",
            "I2:status": "invoice_status", "IL1": "invoice_line", "A1": "approval", "P1": "payment",
            "P1:I1:0": "allocation", "T1": "bank_debit", "J1": "payment_journal", "C1": "account_replaced",
        }
        self.assertEqual(kinds, expected)

    def test_records_that_state_the_cause_are_not_converted(self):
        for text in ("SECRET", "received", "failed", "returned"):
            self.assertNotIn(text, self.text)

    def test_values(self):
        self.assertEqual(self.events["I1"]["values"]["number"], "INV001")
        self.assertEqual(self.events["I1"]["tags"], ["payable"])
        self.assertNotIn("tags", self.events["I2"])
        self.assertEqual(self.events["I1:status"]["tags"], ["open"])
        self.assertEqual(self.events["A1"]["values"]["limit"], 100)
        self.assertEqual(self.events["J1"]["values"]["amount"], 10)
        self.assertEqual(self.events["P1"]["tags"], ["completed", "ach"])


class ScoreTest(unittest.TestCase):
    def score(self, created, provisional=()):
        def results(entries):
            return [{"event": {"entity": entity, "kind": kind}} for entity, kind in entries]

        cases = [("I1", "F03_QUANTITY"), ("P1", "NO_FAILURE"), ("P2", "F12_MISSING")]
        with tempfile.TemporaryDirectory() as folder:
            cases_file, report = Path(folder, "cases"), Path(folder, "report")
            cases_file.write_text("".join(
                json.dumps(dict(case_id=id, primary_entity=dict(id=id), failure_type=cause, scenario_variant="")) + "\n"
                for id, cause in cases
            ))
            report.write_text(json.dumps(dict(
                created=results(created), provisional=results(provisional), pending=[], skipped=[])))
            return run("score_finrca.py", cases_file, report).splitlines()[0]

    def test_an_entity_without_a_result_is_a_correct_record(self):
        self.assertEqual(self.score([]), "correct 1 of 3 (33.33%), several results 0")
        created = [("I1", "quantity_mismatch"), ("P2", "missing_bank_debit")]
        self.assertEqual(self.score(created), "correct 3 of 3 (100.00%), several results 0")
        created.append(("P1", "missing_approval"))
        self.assertEqual(self.score(created), "correct 2 of 3 (66.67%), several results 0")

    def test_only_the_first_of_several_results_counts(self):
        created = [("I1", "price_mismatch"), ("I1", "quantity_mismatch")]
        self.assertEqual(self.score(created), "correct 2 of 3 (66.67%), several results 1")

    def test_a_decided_result_replaces_a_provisional_result(self):
        provisional = [("P2", "missing_bank_debit")]
        self.assertEqual(self.score([], provisional), "correct 2 of 3 (66.67%), several results 0")
        created = [("P2", "missing_approval")]
        self.assertEqual(self.score(created, provisional), "correct 1 of 3 (33.33%), several results 0")


if __name__ == "__main__":
    unittest.main()
