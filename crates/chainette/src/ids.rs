use std::collections::{BTreeMap, BTreeSet};

use crate::matched::Matched;
use crate::{Event, Quantity, Relation, Rule};

/// The maximum length of a list of event ids within an id.
const MAX_LENGTH: usize = 120;

/// The ids of the input events, the created events and the causes without an event.
#[derive(Default)]
pub(crate) struct Ids {
    used: BTreeSet<String>,
    repeated: BTreeMap<String, u64>,
}

impl Ids {
    /// Creates a collection with the ids of the input events.
    pub(crate) fn of(events: &[Event]) -> Self {
        Self {
            used: events.iter().map(|event| event.id().to_owned()).collect(),
            repeated: BTreeMap::new(),
        }
    }

    /// Adds an id that consists of a prefix and the ids of events, and returns it.
    /// If the id is already used, a number is appended.
    pub(crate) fn add<'a>(
        &mut self,
        prefix: &str,
        events: impl IntoIterator<Item = &'a Event>,
    ) -> String {
        let events: Vec<&str> = events.into_iter().map(Event::id).collect();
        let mut events = events.join("+");
        if events.len() > MAX_LENGTH {
            events = format!("{:016x}", hash(&events));
        }
        let id = format!("{prefix}#{events}");
        if self.used.insert(id.clone()) {
            return id;
        }
        let number = self.repeated.entry(id.clone()).or_insert(1);
        loop {
            *number += 1;
            let next = format!("{id}~{number}");
            if self.used.insert(next.clone()) {
                return next;
            }
        }
    }
}

/// Returns the FNV-1a hash of the text. The ids of a report depend on this function,
/// so its result must be the same in all versions and on all platforms.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Returns the events that identify a match: the events of the patterns with a single
/// event, and the first event of each group that these events do not determine.
pub(crate) fn identifying(rule: &Rule, of: &[Matched]) -> Vec<usize> {
    let is_single = |name: &String| {
        let pattern = rule.pattern(name);
        pattern.is_some_and(|pattern| pattern.quantity == Quantity::One)
    };
    let has_single = rule.patterns.iter().any(|one| is_single(&one.name));
    let has_own_groups = |name: &String| {
        rule.relations.iter().any(|relation| {
            matches!(relation, Relation::Same { of, .. }
                if of.contains(name) && !of.iter().any(is_single))
        })
    };
    let patterns = rule.patterns.iter().zip(of);
    patterns
        .filter(|(pattern, _)| match pattern.quantity {
            Quantity::One => true,
            Quantity::Many(_) => !has_single || has_own_groups(&pattern.name),
            Quantity::None => false,
        })
        .filter_map(|(_, of)| of.first())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timestamp;

    fn event(id: &str) -> Event {
        Event::new(id, "k", "e", Timestamp::from_millis(0))
    }

    #[test]
    fn a_used_id_is_followed_by_a_number() {
        let mut ids = Ids::of(&[event("r#a"), event("r#b~2")]);
        let [a, b] = [event("a"), event("b")];
        assert_eq!(ids.add("r", [&a]), "r#a~2");
        assert_eq!(ids.add("r", [&a]), "r#a~3");
        assert_eq!(ids.add("r", [&b]), "r#b");
        assert_eq!(ids.add("r", [&b]), "r#b~3");
        assert_eq!(ids.add("r", [&a, &b]), "r#a+b");
    }

    #[test]
    fn long_lists_are_replaced_by_a_fixed_hash() {
        let mut ids = Ids::default();
        let [short, long] = [MAX_LENGTH, MAX_LENGTH + 1].map(|length| event(&"x".repeat(length)));
        assert_eq!(ids.add("r", [&short]), format!("r#{}", short.id()));
        assert_eq!(ids.add("r", [&long]).len(), "r#".len() + 16);
        for (text, expected) in [
            ("", 0xcbf2_9ce4_8422_2325),
            ("a", 0xaf63_dc4c_8601_ec8c),
            ("foobar", 0x8594_4171_f739_67e8),
        ] {
            assert_eq!(hash(text), expected);
        }
    }
}
