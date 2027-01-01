//! Events with their positions by kind and by tag, and with numbers for their values.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Deref;

use crate::{Event, Field, Pattern, Rule, Value};

/// Events in a fixed order. A pattern reads only the events of its kinds.
///
/// Equal values have equal numbers, so that each rule compares numbers instead of texts.
#[derive(Debug, Default)]
pub(crate) struct IndexedEvents {
    all: Vec<Event>,
    of_kind: BTreeMap<String, Vec<usize>>,
    of_tag: BTreeMap<String, Vec<usize>>,
    entities: BTreeMap<String, usize>,
    /// The number of the entity of each event.
    entity_of: Vec<usize>,
    /// The position of the first event for each source.
    sources: BTreeMap<String, usize>,
    /// The number of the original record of each event.
    record_of: Vec<usize>,
    columns: BTreeMap<String, Column>,
    /// The type of the value of each event, by the name of the value.
    types: BTreeMap<String, Vec<Option<ValueType>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValueType {
    Text,
    Number,
}

impl ValueType {
    fn of(event: &Event, name: &str) -> Option<Self> {
        Some(match event.value(name)? {
            Value::Text(_) => Self::Text,
            Value::Number(_) => Self::Number,
        })
    }
}

const NO_VALUE: usize = usize::MAX;

/// The values with one name.
#[derive(Debug, Default)]
pub(crate) struct Column {
    numbers: BTreeMap<Value, usize>,
    /// The number of the value of each event, or [`NO_VALUE`].
    of_event: Vec<usize>,
}

impl Column {
    fn add(&mut self, value: Option<&Value>) {
        let number = value.map_or(NO_VALUE, |value| {
            self.number(value).unwrap_or_else(|| {
                let next = self.numbers.len();
                self.numbers.insert(value.clone(), next);
                next
            })
        });
        self.of_event.push(number);
    }

    /// Returns the number of a value that an event has.
    pub(crate) fn number(&self, value: &Value) -> Option<usize> {
        self.numbers.get(value).copied()
    }

    /// Returns the number of the value of the event.
    pub(crate) fn number_of(&self, event: usize) -> Option<usize> {
        Some(self.of_event[event]).filter(|&number| number != NO_VALUE)
    }
}

impl IndexedEvents {
    /// Creates an index for the values that the rules refer to.
    pub(crate) fn new(events: Vec<Event>, rules: &[Rule]) -> Self {
        let compared = rules.iter().flat_map(Rule::compared_fields);
        let columns = compared.filter_map(|field| match field {
            Field::Value(name) => Some((name.clone(), Column::default())),
            _ => None,
        });
        let columns: BTreeMap<String, Column> = columns.collect();
        let numeric = rules.iter().flat_map(Rule::numeric_values);
        let names = numeric.map(str::to_owned).chain(columns.keys().cloned());
        let mut indexed = Self {
            types: names.map(|name| (name, Vec::new())).collect(),
            columns,
            ..Self::default()
        };
        for (position, event) in events.iter().enumerate() {
            indexed.add(position, event);
        }
        indexed.all = events;
        indexed
    }

    /// Returns the type of the value that the event has with this name.
    pub(crate) fn type_of(&self, event: usize, name: &str) -> Option<ValueType> {
        match self.types.get(name) {
            Some(types) => types[event],
            None => ValueType::of(&self.all[event], name),
        }
    }

    /// Returns the numbers for a value that a rule compares, or `None` for another field.
    pub(crate) fn column_of(&self, field: &Field) -> Option<&Column> {
        match field {
            Field::Value(name) => self.columns.get(name),
            _ => None,
        }
    }

    /// Returns the number of the entity of the event.
    pub(crate) fn entity_of(&self, event: usize) -> usize {
        self.entity_of[event]
    }

    pub(crate) fn number_of_entities(&self) -> usize {
        self.entities.len()
    }

    /// Returns the number of the original record. Events with the same source have the same
    /// number.
    pub(crate) fn record_of(&self, event: usize) -> usize {
        self.record_of[event]
    }

    pub(crate) fn push(&mut self, event: Event) {
        self.add(self.all.len(), &event);
        self.all.push(event);
    }

    fn add(&mut self, position: usize, event: &Event) {
        add(&mut self.of_kind, event.kind(), position);
        for tag in event.tags() {
            add(&mut self.of_tag, tag, position);
        }
        let next = self.entities.len();
        let entity = number(&mut self.entities, event.entity(), next);
        self.entity_of.push(entity);
        let record = match event.source() {
            Some(source) => number(&mut self.sources, source, position),
            None => position,
        };
        self.record_of.push(record);
        for (name, column) in &mut self.columns {
            column.add(event.value(name));
        }
        for (name, types) in &mut self.types {
            types.push(ValueType::of(event, name));
        }
    }

    /// Returns the sorted positions of all events that can satisfy the conditions of the pattern
    /// for the kind and the tag.
    pub(crate) fn positions(&self, pattern: &Pattern) -> Cow<'_, [usize]> {
        let (names, index) = if !pattern.kinds.is_empty() {
            (&pattern.kinds, &self.of_kind)
        } else if !pattern.tags.is_empty() {
            (&pattern.tags, &self.of_tag)
        } else {
            return (0..self.all.len()).collect();
        };
        let mut found = names.iter().filter_map(|name| index.get(name));
        let Some(first) = found.next() else {
            return Cow::default();
        };
        let mut positions = Cow::from(first);
        for more in found {
            positions.to_mut().extend(more);
        }
        if let Cow::Owned(positions) = &mut positions {
            positions.sort();
            positions.dedup();
        }
        positions
    }
}

impl Deref for IndexedEvents {
    type Target = [Event];

    fn deref(&self) -> &[Event] {
        &self.all
    }
}

/// Returns the number of the text. A new text has the number `next`.
fn number(numbers: &mut BTreeMap<String, usize>, text: &str, next: usize) -> usize {
    if let Some(&known) = numbers.get(text) {
        return known;
    }
    numbers.insert(text.to_owned(), next);
    next
}

fn add(index: &mut BTreeMap<String, Vec<usize>>, name: &str, position: usize) {
    match index.get_mut(name) {
        Some(positions) => positions.push(position),
        None => {
            index.insert(name.to_owned(), vec![position]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Number, Outcome, Relation, Timestamp};

    #[test]
    fn equal_values_entities_and_sources_have_equal_numbers() {
        let fields = [Field::Value("v".to_owned())];
        let relation = fields.map(|field| Relation::same(field, ["a", "b"]));
        let mut rule = Rule::new("r", Outcome::Cause("a".to_owned()));
        rule.relations = relation.into();
        let values = ["7", "x", "7", "", "x", "7"];
        let create = |i: usize| {
            let entity = ["p", "q"][i % 2];
            let event = Event::new(format!("e{i}"), "k", entity, Timestamp::from_millis(0));
            let event = match values[i % 6] {
                "" => event,
                text if i.is_multiple_of(5) => event.with_value("v", text),
                "7" => event.with_value("v", Number::new(7.0).unwrap()),
                text => event.with_value("v", text),
            };
            if i.is_multiple_of(3) {
                event.with_source(format!("s{}", i % 4))
            } else {
                event
            }
        };
        let mut events = IndexedEvents::new((0..20).map(create).collect(), &[rule]);
        for i in 20..30 {
            events.push(create(i));
        }
        let column = events.column_of(&Field::Value("v".to_owned())).unwrap();
        for one in 0..30 {
            let value = events[one].value("v");
            assert_eq!(
                column.number_of(one),
                value.and_then(|value| column.number(value))
            );
            assert_eq!(column.number_of(one).is_none(), value.is_none());
            assert_eq!(events.type_of(one, "v"), ValueType::of(&events[one], "v"));
            for other in 0..30 {
                let (a, b) = (&events[one], &events[other]);
                let has_same = |number: fn(&IndexedEvents, usize) -> usize| {
                    number(&events, one) == number(&events, other)
                };
                let is_same_value = column.number_of(one) == column.number_of(other);
                assert_eq!(is_same_value, a.value("v") == b.value("v"));
                assert_eq!(has_same(IndexedEvents::entity_of), a.entity() == b.entity());
                let is_same_record =
                    one == other || (a.source().is_some() && a.source() == b.source());
                assert_eq!(has_same(IndexedEvents::record_of), is_same_record);
            }
        }
    }

    #[test]
    fn a_pattern_reads_all_of_its_events_in_their_order() {
        let mut given = Vec::new();
        for i in 0..60_usize {
            let kind = ["a", "b", "c"][i * i % 7 % 3];
            let event = Event::new(format!("e{i}"), kind, "x", Timestamp::from_millis(0));
            let tags = ["t", "u", "v"].into_iter().zip([2, 3, 5]);
            let tags = tags.filter(|(_, step)| i % step == 0);
            given.push(tags.fold(event, |event, (tag, _)| event.with_tag(tag)));
        }
        let created = given.split_off(40);
        let mut events = IndexedEvents::new(given, &[]);
        for event in created {
            events.push(event);
        }
        for kinds in [vec![], vec!["b"], vec!["c", "a"], vec!["d"], vec!["d", "b"]] {
            for tags in [vec![], vec!["u"], vec!["v", "t"], vec!["w"]] {
                let mut pattern = Pattern::one("p");
                pattern.kinds = kinds.iter().map(ToString::to_string).collect();
                pattern.tags = tags.iter().map(ToString::to_string).collect();
                let selects = |&position: &usize| {
                    let event = &events[position];
                    (kinds.is_empty() || kinds.contains(&event.kind()))
                        && (tags.is_empty() || tags.iter().any(|tag| event.tags().contains(*tag)))
                };
                let expected: Vec<usize> = (0..events.len()).filter(selects).collect();
                let positions = events.positions(&pattern);
                assert!(positions.is_sorted_by(|one, next| one < next));
                let read: Vec<usize> = positions.iter().copied().filter(selects).collect();
                assert_eq!(read, expected, "{kinds:?} {tags:?}");
                if tags.is_empty() || kinds.is_empty() {
                    assert_eq!(positions.len(), expected.len(), "{kinds:?} {tags:?}");
                }
            }
        }
    }
}
