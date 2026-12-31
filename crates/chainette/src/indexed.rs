//! Events with their positions by kind and by tag.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Deref;

use crate::{Event, Pattern};

/// Events in a fixed order. A pattern reads only the events of its kinds.
#[derive(Debug, Default)]
pub(crate) struct IndexedEvents {
    all: Vec<Event>,
    of_kind: BTreeMap<String, Vec<usize>>,
    of_tag: BTreeMap<String, Vec<usize>>,
}

impl IndexedEvents {
    pub(crate) fn push(&mut self, event: Event) {
        self.add(self.all.len(), &event);
        self.all.push(event);
    }

    fn add(&mut self, position: usize, event: &Event) {
        add(&mut self.of_kind, event.kind(), position);
        for tag in event.tags() {
            add(&mut self.of_tag, tag, position);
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

impl From<Vec<Event>> for IndexedEvents {
    fn from(events: Vec<Event>) -> Self {
        let mut indexed = Self::default();
        for (position, event) in events.iter().enumerate() {
            indexed.add(position, event);
        }
        indexed.all = events;
        indexed
    }
}

impl Deref for IndexedEvents {
    type Target = [Event];

    fn deref(&self) -> &[Event] {
        &self.all
    }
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
    use crate::Timestamp;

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
        let mut events = IndexedEvents::from(given);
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
