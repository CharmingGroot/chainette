"""Scores the results: python3 -I score.py <cases.jsonl> <result.json> [<answers.jsonl>]"""

import json
import sys
from collections import Counter, defaultdict

# The cause of a case with several results is the first one of this order.
CAUSES = {
    "duplicate_invoice": "F01",
    "wrong_vendor": "F04",
    "quantity_mismatch": "F03",
    "price_mismatch": "F02",
    "paid_twice": "F06",
    "partial_payment": "F07",
    "payment_without_invoice": "F05",
    "replaced_account": "F11",
    "missing_bank_debit": "F12",
    "wrong_bank_match": "F15",
    "bank_amount_mismatch": "F14",
    "journal_mismatch": "F09",
    "missing_approval": "F08",
    "wrong_period": "F10",
    "missing_payment": "F13",
}
ORDER = list(CAUSES.values())

cases = [json.loads(line) for line in open(sys.argv[1])]
report = json.load(open(sys.argv[2]))
found = defaultdict(set)
# At the closing date, a provisional result is an answer for an entity without a decided result.
for one in report["created"]:
    found[one["event"]["entity"]].add(CAUSES[one["event"]["kind"]])
for one in report["provisional"]:
    entity = one["event"]["entity"]
    if entity not in found:
        found[entity].add(CAUSES[one["event"]["kind"]])


table, several, wrong = defaultdict(Counter), 0, []
with open(sys.argv[3], "w") if len(sys.argv) > 3 else open("/dev/null", "w") as answers:
    for case in cases:
        entity = case["primary_entity"]["id"]
        causes = sorted(found[entity], key=ORDER.index)
        answer = causes[0] if causes else "none"
        expected = case["failure_type"][:3].replace("NO_", "none")
        several += len(causes) > 1
        table[expected][answer] += 1
        if answer != expected:
            wrong.append((case["case_id"], case["scenario_variant"], entity, expected, causes))
        print(json.dumps({"case_id": case["case_id"], "answer": answer, "all": causes}), file=answers)
correct = sum(row[name] for name, row in table.items())
print(f"correct {correct} of {len(cases)} ({correct / len(cases):.2%}), several results {several}")
for name, row in sorted(table.items()):
    print(f"  {name} {row[name]} of {sum(row.values())}", {k: v for k, v in row.items() if k != name} or "")
targets = {case["primary_entity"]["id"] for case in cases}
print("results for other entities", Counter(c for e, all in found.items() if e not in targets for c in all))
print("provisional", len(report["provisional"]), "pending", len(report["pending"]), "skipped", report["skipped"])
for one in wrong[:40]:
    print("  wrong", *one)
