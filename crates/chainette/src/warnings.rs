use std::collections::{BTreeMap, BTreeSet};

use crate::indexed::{IndexedEvents, ValueType};
use crate::select::{contains_alone, has_kind_and_tag};
use crate::{
    Event, Field, Outcome, Pattern, Quantity, Relation, Rule, RuleSet, Topology, Value, Warning,
    WarningKind, Weight,
};

/// Returns the warnings for a rule. The rule was applied to the first `applied_to` events and
/// created the others. A rule does not select the events that it creates.
pub(crate) fn warnings(
    rules: &RuleSet,
    rule: &Rule,
    events: &IndexedEvents,
    applied_to: usize,
    topology: &Topology,
) -> Vec<Warning> {
    let mut found = Vec::new();
    let of_pattern = |pattern: &Pattern| -> Vec<usize> {
        let period = rule.period_of(pattern);
        let positions = events.positions(pattern);
        let is_exact = pattern.kinds.is_empty() || pattern.tags.is_empty();
        let selects = |&event: &usize| {
            let event = &events[event];
            period.contains(event.at()) && (is_exact || has_kind_and_tag(pattern, event))
        };
        positions.iter().copied().filter(selects).collect()
    };
    for pattern in &rule.patterns {
        let selected = of_pattern(pattern);
        let mut add = |warning: Option<(WarningKind, Affected<'_>)>| {
            if let Some((kind, of)) = warning {
                let warning = of.warning(rule, Some(pattern), kind);
                if !found.contains(&warning) {
                    found.push(warning);
                }
            }
        };
        for limit in &pattern.limits {
            add(text_value(events, &selected, &limit.value));
            add(missing(
                events,
                &selected,
                &Field::value(&limit.value),
                topology,
            ));
        }
        let selected = with_limits(pattern, selected, events);
        if requires_link(rule, pattern) {
            add(unknown_entity(events, &selected, topology));
        }
        if let Quantity::Many(count) = &pattern.quantity {
            for sum in &count.sums {
                add(text_value(events, &selected, &sum.value));
                add(missing(
                    events,
                    &selected,
                    &Field::value(&sum.value),
                    topology,
                ));
            }
        }
        if let Some(name) = &rule.prefer_largest
            && pattern.name == *rule.base()
        {
            add(text_value(events, &selected, name));
            add(missing(events, &selected, &Field::value(name), topology));
        }
        if let Outcome::Cause(_) = rule.outcome {
            let mut by_value: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
            for &event in &selected {
                if let Some(Weight::Value(name)) = rules.weights.get(events[event].kind()) {
                    by_value.entry(name).or_default().push(event);
                }
            }
            for (name, of) in by_value {
                add(text_value(events, &of, name));
                add(missing(events, &of, &Field::value(name), topology));
            }
        }
        for limit in &pattern.limits {
            if let Some(peers) = &limit.peers {
                add(missing(
                    events,
                    &selected,
                    &Field::group(&peers.group),
                    topology,
                ));
            }
        }
        for relation in &rule.relations {
            let numbers = match relation {
                Relation::Value { first, second, .. } => {
                    [(&first.value, &first.of), (&second.value, &second.of)]
                }
                Relation::Sum { first, second, .. } => {
                    [(&first.value, &first.of), (&second.value, &second.of)]
                }
                _ => continue,
            };
            for (value, _) in numbers.into_iter().filter(|(_, of)| **of == pattern.name) {
                add(text_value(events, &selected, value));
                add(missing(events, &selected, &Field::value(value), topology));
            }
        }
        for field in fields(rule, pattern) {
            add(missing(events, &selected, field, topology));
        }
    }
    for relation in &rule.relations {
        if let Relation::Same { field, of }
        | Relation::Different { field, of }
        | Relation::Shared { field, of } = relation
            && let Field::Value(name) = field
            && let Some((kind, of)) = mixed_types(rule, of, events, of_pattern, name)
        {
            found.push(of.warning(rule, None, kind));
        }
    }
    if let Outcome::Emit { keep, .. } = &rule.outcome {
        let created: Vec<usize> = (applied_to..events.len()).collect();
        let missing = keep
            .iter()
            .filter_map(|name| missing(events, &created, &Field::value(name), topology));
        found.extend(missing.map(|(kind, of)| of.warning(rule, None, kind)));
    }
    found
}

/// Returns a warning for each combination of rules of the group that have a result for the same
/// base event. `bases` returns the base events with a result of a rule.
pub(crate) fn multiple_matches<'a>(
    group: &[&Rule],
    bases: impl Fn(&Rule) -> Vec<&'a Event>,
) -> Vec<Warning> {
    let mut rules_by_event: BTreeMap<&str, (&Event, Vec<usize>)> = BTreeMap::new();
    for (position, rule) in group.iter().enumerate() {
        for event in bases(rule) {
            let (_, rules) = rules_by_event
                .entry(event.id())
                .or_insert((event, Vec::new()));
            rules.push(position);
        }
    }
    let mut events_by_rules: BTreeMap<Vec<usize>, Vec<&Event>> = BTreeMap::new();
    for (event, rules) in rules_by_event
        .into_values()
        .filter(|(_, rules)| rules.len() > 1)
    {
        events_by_rules.entry(rules).or_default().push(event);
    }
    let warnings = events_by_rules.into_iter().filter_map(|(rules, events)| {
        let ids = rules.iter().map(|&rule| group[rule].id.clone()).collect();
        let of = Affected::of(events.into_iter())?;
        Some(of.warning(group[rules[0]], None, WarningKind::MultipleMatches(ids)))
    });
    warnings.collect()
}

/// The events that a warning refers to.
struct Affected<'a> {
    first: &'a Event,
    number: usize,
}

impl<'a> Affected<'a> {
    /// Returns `None` if there are no events.
    fn of(events: impl Iterator<Item = &'a Event> + Clone) -> Option<Self> {
        let first = events
            .clone()
            .min_by_key(|event| (event.at(), event.id()))?;
        Some(Self {
            first,
            number: events.count(),
        })
    }

    fn warning(self, rule: &Rule, pattern: Option<&Pattern>, kind: WarningKind) -> Warning {
        Warning {
            rule: rule.id.clone(),
            version: rule.version,
            pattern: pattern.map(|pattern| pattern.name.clone()),
            kind,
            events: self.number,
            first_event: self.first.id().to_owned(),
        }
    }
}

type Found<'a> = Option<(WarningKind, Affected<'a>)>;

/// Returns the events that satisfy the limits of the pattern.
fn with_limits(pattern: &Pattern, mut selected: Vec<usize>, events: &[Event]) -> Vec<usize> {
    if !pattern.limits.is_empty() {
        selected.retain(|&event| contains_alone(pattern, &events[event]));
    }
    selected
}

fn unknown_entity<'a>(
    events: &'a IndexedEvents,
    selected: &[usize],
    topology: &Topology,
) -> Found<'a> {
    let selected = selected.iter().map(|&event| &events[event]);
    let is_unknown = |event: &&Event| topology.index(event.entity()).is_none();
    let of = Affected::of(selected.filter(is_unknown))?;
    let entity = of.first.entity().to_owned();
    Some((WarningKind::UnknownEntity(entity), of))
}

fn text_value<'a>(events: &'a IndexedEvents, selected: &[usize], name: &str) -> Found<'a> {
    let is_text = |event: &&usize| events.type_of(**event, name) == Some(ValueType::Text);
    let of = selected.iter().filter(is_text).map(|&event| &events[event]);
    Some((WarningKind::TextValue(name.to_owned()), Affected::of(of)?))
}

/// Returns a warning if none of the events has a value for the field. An entity without a
/// group is only reported in this case, because not every entity belongs to a group.
fn missing<'a>(
    events: &'a IndexedEvents,
    selected: &[usize],
    field: &Field,
    topology: &Topology,
) -> Found<'a> {
    let has_field = |&event: &usize| match field {
        Field::Entity | Field::Kind => true,
        Field::Tag => !events[event].tags().is_empty(),
        Field::Group(kind) => {
            let mut groups = topology.groups_of(events[event].entity(), kind);
            groups.next().is_some()
        }
        Field::Value(name) => events.type_of(event, name).is_some(),
    };
    if selected.iter().any(has_field) {
        return None;
    }
    let of = Affected::of(selected.iter().map(|&event| &events[event]))?;
    Some((WarningKind::MissingField(field.clone()), of))
}

/// Returns a warning if a relation compares a number with a text of the same form, such
/// as `7` and `"7"`.
fn mixed_types<'a>(
    rule: &Rule,
    of: &[String],
    events: &'a IndexedEvents,
    of_pattern: impl Fn(&Pattern) -> Vec<usize>,
    name: &str,
) -> Found<'a> {
    let patterns = of.iter().filter_map(|name| rule.pattern(name));
    let selected = patterns.flat_map(|pattern| with_limits(pattern, of_pattern(pattern), events));
    let selected: Vec<usize> = selected.collect();
    let has = |of: ValueType| {
        let mut types = selected.iter().map(|&event| events.type_of(event, name));
        types.any(|found| found == Some(of))
    };
    if !has(ValueType::Text) || !has(ValueType::Number) {
        return None;
    }
    let selected = selected.into_iter().map(|event| &events[event]);
    let selected: BTreeMap<&str, &Event> = selected.map(|event| (event.id(), event)).collect();
    let mut texts = BTreeSet::new();
    let mut numbers = Vec::new();
    for event in selected.into_values() {
        match event.value(name) {
            Some(Value::Text(text)) => {
                texts.insert(text.as_str());
            }
            Some(number) => numbers.push((event, number)),
            None => {}
        }
    }
    if texts.is_empty() {
        return None;
    }
    let numbers = numbers.into_iter();
    let mixed: Vec<&Event> = numbers
        .filter(|(_, number)| texts.contains(number.to_string().as_str()))
        .map(|(event, _)| event)
        .collect();
    let of = Affected::of(mixed.into_iter())?;
    let value = of.first.value(name)?.to_string();
    let name = name.to_owned();
    Some((WarningKind::MixedTypes { name, value }, of))
}

/// Returns `true` if a condition of the pattern refers to the links of its entity.
fn requires_link(rule: &Rule, pattern: &Pattern) -> bool {
    rule.relations.iter().any(|relation| match relation {
        Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. } => {
            [from, to].contains(&&pattern.name)
        }
        _ => false,
    })
}

/// Returns the fields that the pattern is compared or counted by.
fn fields<'a>(rule: &'a Rule, pattern: &'a Pattern) -> impl Iterator<Item = &'a Field> {
    let compared = rule.relations.iter().filter_map(|relation| match relation {
        Relation::Same { field, of }
        | Relation::Different { field, of }
        | Relation::Shared { field, of } => of.contains(&pattern.name).then_some(field),
        _ => None,
    });
    let distinct = match &pattern.quantity {
        Quantity::Many(count) => count.distinct.as_ref(),
        _ => None,
    };
    compared.chain(distinct)
}
