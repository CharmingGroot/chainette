use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{Content, Event, Timestamp, Value};

/// Creates events that share the texts of their kinds and of the names of their values.
#[derive(Default)]
pub(crate) struct SharedNames(BTreeSet<Arc<str>>);

impl SharedNames {
    fn get(&mut self, name: String) -> Arc<str> {
        if let Some(known) = self.0.get(name.as_str()) {
            return Arc::clone(known);
        }
        let name = Arc::from(name);
        self.0.insert(Arc::clone(&name));
        name
    }

    /// Creates an event with these values. The names of the values are unique.
    pub(crate) fn event(
        &mut self,
        [id, kind, entity]: [String; 3],
        at: Timestamp,
        values: BTreeMap<String, Value>,
    ) -> Event {
        let values = values.into_iter();
        let content = Content {
            id,
            kind: self.get(kind),
            entity,
            tags: BTreeSet::new(),
            values: values
                .map(|(name, value)| (self.get(name), value))
                .collect(),
            source: None,
        };
        Event {
            at,
            content: Arc::new(content),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_of_a_file_share_their_names() {
        let mut names = SharedNames::default();
        let mut event = |id: &str| {
            let values = BTreeMap::from([("size".to_owned(), "s".into())]);
            let texts = [id, "down", "db"].map(str::to_owned);
            names.event(texts, Timestamp::from_millis(0), values)
        };
        let events = [event("1"), event("2")];
        let [one, other] = events.each_ref().map(|event| &*event.content);
        assert!(Arc::ptr_eq(&one.kind, &other.kind));
        assert!(Arc::ptr_eq(&one.values[0].0, &other.values[0].0));
        let same = Event::new("1", "down", "db", Timestamp::from_millis(0));
        assert_eq!(events[0], same.with_value("size", "s"));
    }
}
