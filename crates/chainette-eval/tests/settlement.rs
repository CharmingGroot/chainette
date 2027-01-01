use std::collections::BTreeSet;

use chainette::{Correlator, Event, Number, RuleSet, Timestamp, Topology};

const RULES: &str = include_str!("../rules/settlement.yaml");
const DAY: i64 = 86_400_000;

/// An event in the form `day kind entity name=value #tag`.
fn event(id: usize, text: &str) -> Event {
    let mut parts = text.split_whitespace();
    let day: i64 = parts.next().unwrap().parse().unwrap();
    let (kind, entity) = (parts.next().unwrap(), parts.next().unwrap());
    let at = Timestamp::from_millis(1_767_225_600_000 + day * DAY);
    parts.fold(
        Event::new(format!("e{id}"), kind, entity, at),
        |event, part| match part.split_once('=') {
            None => event.with_tag(part.trim_start_matches('#')),
            Some((name, value)) => match value.parse::<f64>() {
                Ok(number) => event.with_value(name, Number::new(number).unwrap()),
                Err(_) => event.with_value(name, value),
            },
        },
    )
}

/// An order, its invoice and its payment without a problem.
const USUAL: [&str; 14] = [
    "0 order o vendor=v order=o",
    "0 order_line o order_line=l quantity=10 price=5 amount=50",
    "10 invoice i vendor=v order=o invoice=i number=N1 currency=USD amount=50 #payable",
    "10 invoice_line i order_line=l quantity=10 price=5 amount=50",
    "11 approval i invoice=i limit=100",
    "30 payment p payment=p vendor=v account=a currency=USD amount=50 reference=r period=m1 #completed #ach",
    "30 allocation i payment=p invoice=i amount=50 #completed",
    "30 payment_journal j payment=p period=m1 currency=USD amount=50",
    "33 bank_debit b bank_transaction=b reference=r account=a currency=USD amount=50",
    "90 invoice_status i invoice=i amount=50 #paid",
    "5 account_replaced w vendor=w account=a new_account=c",
    "31 bank_fee f bank_transaction=f reference=r currency=USD amount=35",
    "31 bank_fee_journal g bank_transaction=f period=m1 currency=USD amount=35",
    "12 invoice_journal h invoice=i period=m1 currency=USD amount=50",
];

/// Returns the kind and the entity of each result for the usual events, without the events that
/// start with `removed` and with the events `added`.
fn results(removed: &[&str], added: &[&str]) -> BTreeSet<String> {
    for start in removed {
        assert!(USUAL.iter().any(|text| text.starts_with(start)), "{start}");
    }
    let usual = USUAL.iter();
    let usual = usual.filter(|text| !removed.iter().any(|start| text.starts_with(start)));
    let events = usual.chain(added).enumerate();
    let events: Vec<_> = events.map(|(id, text)| event(id, text)).collect();
    let rules = RuleSet::from_yaml(RULES).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let as_of = Timestamp::from_millis(1_767_225_600_000 + 200 * DAY);
    let report = correlator.run(events, as_of).unwrap();
    assert!(report.skipped().is_empty() && report.pending().is_empty());
    let created = report.created().iter();
    created
        .map(|one| format!("{} {}", one.event().kind(), one.event().entity()))
        .collect()
}

#[test]
fn records_without_a_problem_have_no_result() {
    assert_eq!(results(&[], &[]), BTreeSet::new());
    let allowed = [
        "10 invoice_line i order_line=l quantity=10 price=5.1 amount=51",
        "33 bank_debit b bank_transaction=b reference=r currency=EUR amount=46",
        "11 automatic_approval i invoice=i",
    ];
    let removed = ["10 invoice_line", "33 bank_debit", "11 approval"];
    assert_eq!(results(&removed, &allowed), BTreeSet::new());
    let with_fee = [
        "33 bank_debit b bank_transaction=b reference=r currency=USD amount=25",
        "33 bank_fee_journal k bank_transaction=b period=m1 currency=USD amount=25",
    ];
    assert_eq!(results(&["33 bank_debit"], &with_fee), BTreeSet::new());
}

#[test]
fn each_cause_has_a_result_at_its_record() {
    let cases: [(&str, &[&str], &[&str]); 17] = [
        (
            "duplicate_invoice i, duplicate_invoice i2",
            &[],
            &["20 invoice i2 vendor=v invoice=i2 number=N1 amount=50 #payable"],
        ),
        (
            "wrong_vendor i",
            &["0 order o"],
            &["0 order o vendor=x order=o"],
        ),
        (
            "quantity_mismatch i",
            &["10 invoice_line"],
            &["10 invoice_line i order_line=l quantity=8 price=6.25 amount=50"],
        ),
        (
            "quantity_mismatch i",
            &["10 invoice_line"],
            &["10 invoice_line i order_line=l quantity=12 price=4.17 amount=50"],
        ),
        (
            "price_mismatch i",
            &["10 invoice_line"],
            &["10 invoice_line i order_line=l quantity=10 price=5.2 amount=52"],
        ),
        (
            "paid_twice i",
            &[],
            &["40 allocation i payment=p2 invoice=i amount=50 #completed"],
        ),
        (
            "partial_payment i",
            &["30 allocation"],
            &["30 allocation i payment=p invoice=i amount=30 #completed"],
        ),
        ("payment_without_invoice p", &["30 allocation"], &[]),
        (
            "replaced_account p",
            &["5 account_replaced"],
            &["5 account_replaced v vendor=v account=a new_account=c"],
        ),
        ("missing_bank_debit p", &["33 bank_debit"], &[]),
        (
            "bank_amount_mismatch p",
            &["33 bank_debit"],
            &["33 bank_debit b bank_transaction=b reference=r currency=USD amount=15"],
        ),
        (
            "bank_amount_mismatch p",
            &["33 bank_debit"],
            &["33 bank_debit b bank_transaction=b reference=r currency=USD amount=65"],
        ),
        (
            "wrong_bank_match p, wrong_bank_match q",
            &["33 bank_debit"],
            &[
                "33 bank_debit b bank_transaction=b reference=r currency=USD amount=70",
                "32 payment q payment=q vendor=v currency=USD amount=70 reference=s #completed #ach",
                "32 allocation i3 payment=q invoice=i3 amount=70 #completed",
                "35 bank_debit d bank_transaction=d reference=s currency=USD amount=50",
            ],
        ),
        (
            "journal_mismatch p",
            &["30 payment_journal"],
            &["30 payment_journal j payment=p period=m1 currency=USD amount=45"],
        ),
        (
            "missing_approval p",
            &["11 approval"],
            &["11 approval i invoice=i limit=40"],
        ),
        (
            "wrong_period j",
            &["30 payment_journal"],
            &["35 payment_journal j payment=p period=m2 currency=USD amount=50"],
        ),
        (
            "missing_payment z",
            &[],
            &["40 bank_debit z bank_transaction=z reference=t currency=USD amount=9"],
        ),
    ];
    for (expected, removed, added) in cases {
        let found: Vec<_> = results(removed, added).into_iter().collect();
        assert_eq!(found.join(", "), expected, "{added:?}");
    }
}

#[test]
fn each_payment_method_requires_a_bank_debit() {
    for method in ["ach", "virtual_card", "wire", "check"] {
        let payment = format!(
            "30 payment p payment=p vendor=v currency=USD amount=50 reference=r period=m1 #completed #{method}"
        );
        let removed = ["30 payment p", "33 bank_debit"];
        let missing = results(&removed, &[&payment]);
        assert_eq!(
            Vec::from_iter(missing),
            ["missing_bank_debit p"],
            "{method}"
        );
        assert_eq!(results(&removed[..1], &[&payment]), BTreeSet::new());
    }
}
