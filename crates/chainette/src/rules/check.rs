use std::collections::{BTreeMap, BTreeSet};

use super::{
    Count, Field, Functions, Limit, Operator, Outcome, Pattern, Quantity, Range, Relation, Rule,
    RuleError, RuleProblem, Tolerance, Weight,
};
use crate::{TimeSpan, Topology, Value};

pub(super) fn rule(rule: &Rule, functions: &Functions) -> Vec<RuleError> {
    let mut found = Vec::new();
    empty_names(rule, &mut found);
    patterns(rule, &mut found);
    relations(rule, functions, &mut found);
    shares(rule, &mut found);
    times(rule, &mut found);
    outcome(rule, &mut found);
    if rule.valid.is_empty() {
        found.push(RuleProblem::ReversedPeriod);
    }
    silent(rule, &mut found);
    once(rule, &mut found);
    max_listed_events(rule, &mut found);
    errors(rule, found)
}

pub(super) fn topology(rule: &Rule, topology: &Topology) -> Vec<RuleError> {
    let mut found = Vec::new();
    for relation in &rule.relations {
        match relation {
            Relation::Same { field, .. }
            | Relation::Different { field, .. }
            | Relation::Shared { field, .. } => {
                group_kind(field, topology, &mut found);
            }
            Relation::Linked { kind, .. } | Relation::CutOff { kind, .. }
                if !topology.has_link_kind(kind) =>
            {
                found.push(RuleProblem::UnknownLinkKind(kind.clone()));
            }
            Relation::Linked { .. }
            | Relation::Value { .. }
            | Relation::Sum { .. }
            | Relation::Function { .. } => {}
            Relation::CutOff { kind, .. } => {
                if !topology.has_paths(kind) {
                    found.push(RuleProblem::NoPaths(kind.clone()));
                }
            }
        }
    }
    for pattern in &rule.patterns {
        if let Quantity::Many(Count {
            distinct: Some(field),
            ..
        }) = &pattern.quantity
        {
            group_kind(field, topology, &mut found);
        }
        for peers in pattern
            .limits
            .iter()
            .filter_map(|limit| limit.peers.as_ref())
        {
            group_kind(&Field::group(&peers.group), topology, &mut found);
        }
    }
    errors(rule, found)
}

/// Returns the errors of a rule that is part of a group.
pub(super) fn group(rule: &Rule) -> Vec<RuleError> {
    let problem = match &rule.outcome {
        Outcome::Cause(_) => Some(RuleProblem::CauseInGroup),
        Outcome::Emit { entity, .. } => {
            let pattern = rule.pattern(entity);
            let is_several =
                pattern.is_some_and(|pattern| matches!(pattern.quantity, Quantity::Many(_)));
            is_several.then(|| RuleProblem::BaseNotSingle(entity.clone()))
        }
    };
    errors(rule, problem.into_iter().collect())
}

pub(super) fn ignored(
    rules: &[Rule],
    values: &BTreeMap<Field, BTreeSet<Value>>,
    above: &BTreeMap<Field, u32>,
) -> Vec<RuleError> {
    let compared: BTreeSet<&Field> = rules
        .iter()
        .flat_map(|rule| &rule.relations)
        .filter_map(|relation| match relation {
            Relation::Same { field, .. } | Relation::Shared { field, .. } => Some(field),
            _ => None,
        })
        .collect();
    let fields: BTreeSet<&Field> = values.keys().chain(above.keys()).collect();
    let unused = fields
        .difference(&compared)
        .map(|&field| RuleProblem::UnusedIgnore(field.clone()));
    let numbers = values
        .iter()
        .filter(|(field, values)| {
            !matches!(field, Field::Value(_))
                && values.iter().any(|value| matches!(value, Value::Number(_)))
        })
        .map(|(field, _)| RuleProblem::IgnoredNumber(field.clone()));
    unused.chain(numbers).map(RuleError::of_all).collect()
}

pub(super) fn weights(rules: &[Rule], weights: &[(String, Weight)]) -> Vec<RuleError> {
    let patterns = rules.iter().flat_map(|rule| &rule.patterns);
    let selects_any_kind = patterns.clone().any(|pattern| pattern.kinds.is_empty());
    let mut found = Vec::new();
    for (position, (kind, weight)) in weights.iter().enumerate() {
        if !weight.is_valid() {
            found.push(RuleProblem::InvalidWeight(kind.clone()));
        }
        if weights[..position].iter().any(|(other, _)| other == kind) {
            found.push(RuleProblem::DuplicateWeight(kind.clone()));
        } else if !selects_any_kind && !patterns.clone().any(|pattern| pattern.kinds.contains(kind))
        {
            found.push(RuleProblem::UnusedWeight(kind.clone()));
        }
    }
    found.into_iter().map(RuleError::of_all).collect()
}

fn group_kind(field: &Field, topology: &Topology, found: &mut Vec<RuleProblem>) {
    if let Field::Group(kind) = field
        && !topology.has_group_kind(kind)
    {
        found.push(RuleProblem::UnknownGroupKind(kind.clone()));
    }
}

fn errors(rule: &Rule, found: Vec<RuleProblem>) -> Vec<RuleError> {
    let mut errors: Vec<RuleError> = Vec::new();
    for problem in found {
        if errors.iter().all(|error| *error.problem() != problem) {
            errors.push(RuleError::new(rule, problem));
        }
    }
    errors
}

fn empty_names(rule: &Rule, found: &mut Vec<RuleProblem>) {
    let mut check = |name: &str, key: &'static str, pattern: Option<&Pattern>| {
        if name.trim().is_empty() {
            let event = pattern.map(|pattern| pattern.name.clone());
            found.push(RuleProblem::EmptyName { key, event });
        }
    };
    check(&rule.id, "id", None);
    if let Some(name) = &rule.prefer_largest {
        check(name, "prefer_largest", None);
    }
    for pattern in &rule.patterns {
        check(&pattern.name, "as", None);
        let of = Some(pattern);
        for kind in &pattern.kinds {
            check(kind, "kind", of);
        }
        for tag in &pattern.tags {
            check(tag, "tag", of);
        }
        for limit in &pattern.limits {
            check(&limit.value, "value", of);
            if let Some(peers) = &limit.peers {
                check(&peers.group, "peers", of);
            }
        }
        if let Quantity::Many(count) = &pattern.quantity {
            if let Some(Field::Group(name) | Field::Value(name)) = &count.distinct {
                check(name, "distinct", of);
            }
            for sum in &count.sums {
                check(&sum.value, "sum", of);
            }
        }
    }
    for relation in &rule.relations {
        match relation {
            Relation::Same { field, .. }
            | Relation::Different { field, .. }
            | Relation::Shared { field, .. } => {
                let key = match relation {
                    Relation::Same { .. } => "same",
                    Relation::Shared { .. } => "shared",
                    _ => "different",
                };
                if let Field::Group(name) | Field::Value(name) = field {
                    check(name, key, None);
                }
            }
            Relation::Linked { kind, .. } => check(kind, "linked", None),
            Relation::CutOff { kind, .. } => check(kind, "cut_off", None),
            Relation::Value { first, second, .. } => {
                for number in [first, second] {
                    check(&number.value, "value", rule.pattern(&number.of));
                }
            }
            Relation::Sum { first, second, .. } => {
                check(&first.value, "sum", rule.pattern(&first.of));
                check(&second.value, "value", rule.pattern(&second.of));
            }
            Relation::Function { name, .. } => check(name, "function", None),
        }
    }
    if let Outcome::Emit { kind, keep, .. } = &rule.outcome {
        check(kind, "emit", None);
        for name in keep {
            check(name, "keep", None);
        }
    }
}

fn patterns(rule: &Rule, found: &mut Vec<RuleProblem>) {
    let occurs = |pattern: &Pattern| pattern.quantity != Quantity::None;
    if !rule.patterns.iter().any(occurs) {
        found.push(RuleProblem::NoEvent);
    }
    let alone = rule.patterns.len() == 1;
    let mut names = BTreeSet::new();
    for pattern in &rule.patterns {
        let name = || pattern.name.clone();
        if !names.insert(pattern.name.as_str()) {
            found.push(RuleProblem::DuplicateEvent(name()));
        }
        if pattern.kinds.is_empty() && pattern.tags.is_empty() {
            found.push(RuleProblem::NoKindOrTag(name()));
        }
        for limit in &pattern.limits {
            if !is_valid(limit) {
                found.push(RuleProblem::ImpossibleLimit {
                    event: name(),
                    value: limit.value.clone(),
                });
            }
            if limit.peers.as_ref().is_some_and(|peers| {
                peers.at_least == 0
                    || peers.within <= TimeSpan::ZERO
                    || !is_possible(peers.ratio)
                    || [peers.ratio.above, peers.ratio.below]
                        .iter()
                        .flatten()
                        .any(|&(bound, _)| bound <= 0.0)
            }) {
                found.push(RuleProblem::InvalidPeers {
                    event: name(),
                    value: limit.value.clone(),
                });
            }
        }
        if let Quantity::Many(count) = &pattern.quantity {
            if count.at_least == 0 {
                found.push(RuleProblem::ZeroCount(name()));
            }
            for sum in &count.sums {
                if !(sum.at_least.is_finite() && sum.at_least > 0.0) {
                    found.push(RuleProblem::InvalidSum {
                        event: name(),
                        value: sum.value.clone(),
                    });
                }
            }
            match count.within {
                Some(span) if span <= TimeSpan::ZERO => {
                    found.push(RuleProblem::EmptySpan(name()));
                }
                None if alone => found.push(RuleProblem::NoSpan(name())),
                _ => {}
            }
        }
    }
}

/// A limit with `peers` does not require bounds.
fn is_valid(limit: &Limit) -> bool {
    (limit.peers.is_some() && limit.range == Range::default()) || is_possible(limit.range)
}

fn is_possible(range: Range) -> bool {
    let finite = |bound: Option<(f64, bool)>| bound.is_none_or(|(bound, _)| bound.is_finite());
    if !finite(range.above) || !finite(range.below) {
        return false;
    }
    match (range.above, range.below) {
        (None, None) => false,
        (Some((above, above_itself)), Some((below, below_itself))) => {
            above < below || (above == below && above_itself && below_itself)
        }
        _ => true,
    }
}

fn relations(rule: &Rule, functions: &Functions, found: &mut Vec<RuleProblem>) {
    for relation in &rule.relations {
        match relation {
            Relation::Same { of, .. } => {
                if of.is_empty() {
                    found.push(RuleProblem::EmptyRelation);
                }
                compared(rule, of, found);
            }
            Relation::Different { field, of } | Relation::Shared { field, of } => {
                let is_shared = matches!(relation, Relation::Shared { .. });
                match of.as_slice() {
                    [] => found.push(RuleProblem::EmptyRelation),
                    [one] if is_shared => found.push(RuleProblem::SharedAlone(one.clone())),
                    [one] => found.push(RuleProblem::DifferentAlone(one.clone())),
                    _ => {}
                }
                let known = named(rule, of, found);
                if known.iter().filter(|pattern| !is_single(pattern)).count() > 1 {
                    let field = field.clone();
                    found.push(if is_shared {
                        RuleProblem::SharedCounts(field)
                    } else {
                        RuleProblem::DifferentCounts(field)
                    });
                }
            }
            Relation::Linked {
                kind,
                from,
                to,
                hops,
            } => {
                if *hops == 0 {
                    found.push(RuleProblem::ZeroHops(kind.clone()));
                }
                compared(rule, &[from.clone(), to.clone()], found);
            }
            Relation::CutOff { from, to, .. } => {
                compared(rule, &[from.clone(), to.clone()], found);
            }
            Relation::Value {
                first,
                operator,
                second,
                tolerance,
            } => {
                found.extend(tolerance.and_then(|of| unsuitable(of, *operator)));
                let names = [first.of.clone(), second.of.clone()];
                compared(rule, &names, found);
                let is_silent = |name: &&String| rule.pattern(name).is_some_and(|of| of.silent);
                let silent = names.iter().filter(is_silent).cloned();
                found.extend(silent.map(RuleProblem::SilentInValue));
            }
            Relation::Sum {
                first,
                operator,
                second,
                tolerance,
            } => {
                found.extend(tolerance.and_then(|of| unsuitable(of, *operator)));
                compared(rule, &[first.of.clone(), second.of.clone()], found);
                match rule.pattern(&first.of).map(|of| &of.quantity) {
                    Some(Quantity::Many(count)) if count.within.is_some() => {
                        found.push(RuleProblem::SumWithSpan(first.of.clone()));
                    }
                    None | Some(Quantity::Many(_)) => {}
                    _ => found.push(RuleProblem::SumWithoutCount(first.of.clone())),
                }
                if rule.pattern(&second.of).is_some_and(|of| of.silent) {
                    found.push(RuleProblem::SilentInValue(second.of.clone()));
                }
            }
            Relation::Function { name, of } => {
                if !functions.contains(name) {
                    found.push(RuleProblem::UnknownFunction(name.clone()));
                }
                if of.is_empty() {
                    found.push(RuleProblem::EmptyRelation);
                }
                let known = named(rule, of, found);
                if known.iter().filter(|pattern| !is_single(pattern)).count() > 1 {
                    found.push(RuleProblem::SeveralCounts(name.clone()));
                }
                let silent = known.iter().filter(|pattern| pattern.silent);
                found.extend(silent.map(|pattern| RuleProblem::SilentInFunction {
                    function: name.clone(),
                    event: pattern.name.clone(),
                }));
            }
        }
    }
}

fn shares(rule: &Rule, found: &mut Vec<RuleProblem>) {
    for share in &rule.shares {
        if !(1..=100).contains(&share.part) {
            found.push(RuleProblem::InvalidMinPercent(share.part));
        }
        match &share.relation {
            Relation::Linked { .. }
            | Relation::Same {
                field: Field::Group(_),
                ..
            } => {}
            _ => {
                found.push(RuleProblem::MinPercentRelation);
                continue;
            }
        }
        let patterns = share.names().into_iter().filter_map(|of| rule.pattern(of));
        let counted = patterns.filter(|of| matches!(of.quantity, Quantity::Many(_)));
        if counted.count() != 1 {
            found.push(RuleProblem::MinPercentCount);
        }
    }
}

/// Reports a comparison that does not include a pattern with a single event.
/// Counted and absent events are compared only with single events.
fn compared(rule: &Rule, names: &[String], found: &mut Vec<RuleProblem>) {
    let known = named(rule, names, found);
    if known.len() > 1 && !known.iter().any(|pattern| is_single(pattern)) {
        found.push(RuleProblem::NoSingleEvent(known[0].name.clone()));
    }
}

/// Returns the patterns and reports unknown and repeated names.
fn named<'a>(rule: &'a Rule, names: &[String], found: &mut Vec<RuleProblem>) -> Vec<&'a Pattern> {
    let mut seen = BTreeSet::new();
    for name in names {
        if rule.pattern(name).is_none() {
            found.push(RuleProblem::UnknownEvent(name.clone()));
        } else if !seen.insert(name) {
            found.push(RuleProblem::SameEvent(name.clone()));
        }
    }
    seen.iter().filter_map(|name| rule.pattern(name)).collect()
}

fn is_single(pattern: &Pattern) -> bool {
    pattern.quantity == Quantity::One
}

fn times(rule: &Rule, found: &mut Vec<RuleProblem>) {
    for limit in &rule.times {
        compared(rule, &[limit.from.clone(), limit.to.clone()], found);
        if limit.min > limit.max {
            found.push(RuleProblem::ReversedTime {
                from: limit.from.clone(),
                to: limit.to.clone(),
            });
        }
    }

    let start = rule
        .patterns
        .iter()
        .find(|pattern| is_single(pattern))
        .or(rule.patterns.first());
    let occurs = |name: &str| {
        rule.pattern(name)
            .is_some_and(|pattern| pattern.quantity != Quantity::None)
    };
    let mut reached: BTreeSet<&str> = start.iter().map(|p| p.name.as_str()).collect();
    loop {
        let before = reached.len();
        for limit in &rule.times {
            for (near, far) in [(&limit.from, &limit.to), (&limit.to, &limit.from)] {
                if reached.contains(near.as_str()) && occurs(near) {
                    reached.insert(far);
                }
            }
        }
        if reached.len() == before {
            break;
        }
    }
    for pattern in &rule.patterns {
        if !reached.contains(pattern.name.as_str()) {
            found.push(RuleProblem::NoTimeLimit(pattern.name.clone()));
        }
    }
}

fn outcome(rule: &Rule, found: &mut Vec<RuleProblem>) {
    let (Outcome::Cause(name) | Outcome::Emit { entity: name, .. }) = &rule.outcome;
    let Some(pattern) = rule.pattern(name) else {
        found.push(RuleProblem::UnknownEvent(name.clone()));
        return;
    };
    match rule.outcome {
        Outcome::Cause(_) => {
            if !is_single(pattern) {
                found.push(RuleProblem::CauseNotSingle(name.clone()));
            }
            let has_effect = rule
                .patterns
                .iter()
                .any(|other| other.name != *name && other.quantity != Quantity::None);
            if !has_effect {
                found.push(RuleProblem::NoEffect(name.clone()));
            }
            if rule.is_provisional {
                found.push(RuleProblem::ProvisionalCause);
            }
        }
        Outcome::Emit { ref at, .. } => {
            if rule.prefer_largest.is_some() {
                found.push(RuleProblem::PreferLargestWithoutCause);
            }
            if pattern.quantity == Quantity::None {
                found.push(RuleProblem::AbsentEntity(name.clone()));
            }
            if let Some(at) = at {
                match rule.pattern(at) {
                    None => found.push(RuleProblem::UnknownEvent(at.clone())),
                    Some(at) if !is_single(at) => {
                        found.push(RuleProblem::TimeNotSingle(at.name.clone()));
                    }
                    Some(_) => {}
                }
            }
        }
    }
}

fn silent(rule: &Rule, found: &mut Vec<RuleProblem>) {
    for pattern in rule.patterns.iter().filter(|pattern| pattern.silent) {
        let name = &pattern.name;
        if !matches!(&rule.outcome, Outcome::Cause(cause) if cause == name) {
            found.push(RuleProblem::SilentNotCause(name.clone()));
        }
        if pattern.kinds.len() != 1 || !pattern.tags.is_empty() || !pattern.limits.is_empty() {
            found.push(RuleProblem::SilentKind(name.clone()));
        }
        let occurs = |other: &str| {
            rule.pattern(other)
                .is_some_and(|other| other.quantity != Quantity::None)
        };
        let has_link = rule.relations.iter().any(|relation| match relation {
            Relation::Same { .. }
            | Relation::Different { .. }
            | Relation::Shared { .. }
            | Relation::Value { .. }
            | Relation::Sum { .. }
            | Relation::Function { .. } => false,
            Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. } => {
                (from == name && occurs(to)) || (to == name && occurs(from))
            }
        });
        if !has_link {
            found.push(RuleProblem::SilentWithoutLink(name.clone()));
        }
    }
}

fn once(rule: &Rule, found: &mut Vec<RuleProblem>) {
    let has_silent = rule.patterns.iter().any(|pattern| pattern.silent);
    for pattern in rule.patterns.iter().filter(|pattern| pattern.once) {
        if !is_single(pattern) {
            found.push(RuleProblem::OnceNotSingle(pattern.name.clone()));
        }
        if has_silent {
            found.push(RuleProblem::OnceWithSilent(pattern.name.clone()));
        }
    }
}

fn max_listed_events(rule: &Rule, found: &mut Vec<RuleProblem>) {
    for pattern in &rule.patterns {
        let Some(events) = pattern.max_listed_events else {
            continue;
        };
        let name = || pattern.name.clone();
        if events == 0 {
            found.push(RuleProblem::ZeroListedEvents(name()));
        }
        if is_single(pattern) || pattern.quantity == Quantity::None {
            found.push(RuleProblem::ListedEventsWithoutCount(name()));
        }
        if matches!(rule.outcome, Outcome::Cause(_)) {
            found.push(RuleProblem::ListedEventsWithCause(name()));
        }
    }
}

fn unsuitable(tolerance: Tolerance, operator: Operator) -> Option<RuleProblem> {
    if !matches!(operator, Operator::Gt | Operator::Lt) {
        return Some(RuleProblem::ToleranceOperator(operator));
    }
    (tolerance.number().get() < 0.0).then_some(RuleProblem::NegativeTolerance(tolerance))
}
