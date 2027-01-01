"""Converts the tables of FinRCA-Bench into events, one event for each record.

Only the fields of a record, and the limit of an approver or the status of a payment that the record
names, are used. Records that state the cause are not converted: the audit log, comments, memos,
change reasons, source systems, `duplicate_reference`, the invoice status `received`, the settlement
status `failed` and the bank status `returned`.
"""

import csv
import json
import re
import sys
from collections import defaultdict
from decimal import Decimal

CLOSING = "2026-06-30T23:59:59Z"
TABLES = sys.argv[1]


def read(table):
    with open(f"{TABLES}/{table}.csv", newline="") as file:
        return list(csv.DictReader(file))


def event(id, at, kind, entity, tags=(), **values):
    at = at if "T" in at else f"{at}T00:00:00"
    values = {name: value for name, value in values.items() if value not in ("", None)}
    for name, value in values.items():
        if isinstance(value, Decimal):
            values[name] = float(value)
    line = dict(id=id, at=at.rstrip("Z") + "Z", kind=kind, entity=entity, values=values)
    print(json.dumps(line | ({"tags": list(tags)} if tags else {})))


number = Decimal
limits = {one["employee_id"]: one["approval_limit"] for one in read("employees")}
payments = {one["payment_id"]: one for one in read("payments")}
invoices = {one["invoice_id"]: one for one in read("invoices")}

orders = {one["po_id"]: one for one in read("purchase_orders")}
for one in orders.values():
    event(one["po_id"], one["po_date"], "order", one["po_id"], order=one["po_id"], vendor=one["vendor_id"])
for one in read("po_lines"):
    event(
        one["po_line_id"],
        orders[one["po_id"]]["po_date"],
        "order_line",
        one["po_id"],
        order_line=one["po_line_id"],
        quantity=number(one["quantity"]),
        price=number(one["unit_price"]),
        amount=number(one["line_amount"]),
    )

for one in invoices.values():
    id, status = one["invoice_id"], one["status"]
    is_payable = status not in ("canceled", "credit_applied")
    event(
        id,
        one["created_at"],
        "invoice",
        id,
        ["payable"] if is_payable else [],
        invoice=id,
        order=one["po_id"],
        vendor=one["vendor_id"],
        number=re.sub(r"[^A-Z0-9]", "", one["invoice_number"].upper()),
        currency=one["currency"],
        amount=number(one["invoice_total"]),
    )
    # The status of an invoice is the status at the time of the export.
    tag = status if status in ("paid", "canceled", "credit_applied") else "open"
    event(f"{id}:status", CLOSING, "invoice_status", id, [tag], invoice=id, amount=number(one["invoice_total"]))
for one in read("invoice_lines"):
    event(
        one["invoice_line_id"],
        invoices[one["invoice_id"]]["created_at"],
        "invoice_line",
        one["invoice_id"],
        order_line=one["po_line_id"],
        quantity=number(one["quantity"]),
        price=number(one["unit_price"]),
        amount=number(one["line_amount"]),
    )

for one in read("approval_events"):
    if one["action"] == "submitted":
        continue
    is_automatic = one["action"] == "auto_approved"
    event(
        one["approval_event_id"],
        one["event_timestamp"],
        "automatic_approval" if is_automatic else "approval",
        one["invoice_id"],
        invoice=one["invoice_id"],
        limit=None if is_automatic else number(limits[one["approver_id"]]),
    )

for one in payments.values():
    id = one["payment_id"]
    event(
        id,
        one["created_at"],
        "payment",
        id,
        [one["payment_status"], one["payment_method"].lower()],
        payment=id,
        vendor=one["vendor_id"],
        account=one["bank_account_id"],
        currency=one["payment_currency"],
        amount=number(one["payment_amount"]),
        reference=one["reference_number"],
        period=one["payment_date"][:7],
    )
for position, one in enumerate(read("payment_allocations")):
    event(
        f"{one['payment_id']}:{one['invoice_id']}:{position}",
        one["allocation_date"],
        "allocation",
        one["invoice_id"],
        [payments[one["payment_id"]]["payment_status"]],
        payment=one["payment_id"],
        invoice=one["invoice_id"],
        amount=number(one["allocated_amount"]),
    )

KINDS = {"bank fee": "bank_fee", "payment reversal": "bank_reversal"}
for one in read("bank_transactions"):
    id = one["bank_transaction_id"]
    event(
        id,
        one["posted_date"],
        KINDS.get(one["transaction_type"], "bank_debit"),
        id,
        bank_transaction=id,
        reference=one["payment_reference"],
        account=one["counterparty_token"],
        currency=one["currency"],
        amount=number(one["amount"]),
    )

journals = defaultdict(list)
for one in read("gl_entries"):
    journals[one["journal_id"]].append(one)
SOURCES = {"PAY": "payment", "INV": "invoice", "BT": "bank_transaction"}
for id, lines in journals.items():
    one = lines[0]
    source = one["source_transaction_id"]
    event(
        id,
        one["posting_date"],
        f"{one['transaction_type']}_journal",
        id,
        period=one["accounting_period"],
        currency=one["currency"],
        amount=sum(number(line["debit"]) for line in lines),
        **{SOURCES[source.split("_")[0]]: source},
    )

for one in read("vendor_change_log"):
    if one["field_changed"] == "bank_account_token":
        event(
            one["change_id"],
            one["changed_at"],
            "account_replaced",
            one["vendor_id"],
            vendor=one["vendor_id"],
            account=one["old_value"],
            new_account=one["new_value"],
        )
