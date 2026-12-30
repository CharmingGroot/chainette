use std::collections::{BTreeMap, BTreeSet};

use crate::Number;

mod explained;

/// The causal links between events, which are represented by their indices. The
/// input events come first, followed by the created events and the silent causes.
#[derive(Debug, Default)]
pub(crate) struct Graph {
    pub(crate) input: usize,
    /// The events that each created event was created from.
    pub(crate) created: Vec<BTreeSet<usize>>,
    /// The effects of each cause.
    pub(crate) effects: BTreeMap<usize, BTreeSet<usize>>,
    /// The name and the number of the value that is compared if causes are equal.
    pub(crate) preferences: BTreeMap<usize, (String, Number)>,
}

/// The events explained by one cause, or by several tied causes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Group {
    /// The causes with the input events of the group that they explain. The
    /// tied causes come first.
    pub(crate) causes: Vec<(usize, Vec<usize>)>,
    pub(crate) tied: usize,
    pub(crate) events: BTreeSet<usize>,
    pub(crate) created: BTreeSet<usize>,
    pub(crate) compared: Option<Compared>,
}

/// The equal causes of which those with the largest value were selected.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Compared {
    pub(crate) value: String,
    pub(crate) causes: BTreeMap<usize, Number>,
}

type Explained = BTreeMap<usize, BTreeSet<usize>>;

impl Graph {
    fn is_silent(&self, event: usize) -> bool {
        event >= self.input + self.created.len()
    }

    fn sources(&self, event: usize) -> impl Iterator<Item = usize> {
        let created = event.checked_sub(self.input);
        created
            .and_then(|created| self.created.get(created))
            .into_iter()
            .flatten()
            .copied()
    }

    /// Compares the values of equal causes. The result is `None` if a cause has no value, if the
    /// values have different names or if all numbers are equal.
    fn compared(&self, causes: &Explained) -> Option<Compared> {
        let mut numbers = BTreeMap::new();
        let mut names = BTreeSet::new();
        for cause in causes.keys() {
            let (name, number) = self.preferences.get(cause)?;
            names.insert(name);
            numbers.insert(*cause, *number);
        }
        let value = names.pop_first().filter(|_| names.is_empty())?;
        let is_decisive = numbers.values().min() < numbers.values().max();
        is_decisive.then(|| Compared {
            value: value.clone(),
            causes: numbers,
        })
    }

    /// Divides all explained events into groups. Each event belongs to one group.
    pub(crate) fn groups(&self) -> Vec<Group> {
        let mut groups = Vec::new();
        for connected in connected(explained::first_causes(self)) {
            self.divide(&connected, &mut groups);
        }
        groups
    }

    /// Selects the cause that explains the most events, and repeats the
    /// selection for the remaining events.
    fn divide(&self, explained: &Explained, groups: &mut Vec<Group>) {
        let start = groups.len();
        let is_input = |event: &&usize| **event < self.input;
        let mut left = explained.clone();
        loop {
            left.retain(|_, events| !events.is_empty());
            let rank = |cause: usize, events: &BTreeSet<usize>| {
                (
                    events.iter().filter(is_input).count(),
                    !self.is_silent(cause),
                )
            };
            let Some(best) = left
                .iter()
                .map(|(&cause, events)| rank(cause, events))
                .max()
            else {
                break;
            };
            if best.0 == 0 {
                break;
            }
            let equal: Explained = left
                .iter()
                .filter(|&(&cause, events)| rank(cause, events) == best)
                .map(|(&cause, events)| (cause, events.clone()))
                .collect();
            let Some(mut selected) = connected(equal).into_iter().next() else {
                break;
            };
            let compared = self.compared(&selected);
            if let Some(compared) = &compared {
                let largest = compared.causes.values().max();
                selected.retain(|cause, _| compared.causes.get(cause) == largest);
                selected = connected(selected).into_iter().next().unwrap_or_default();
                if let [only] = selected.keys().copied().collect::<Vec<_>>()[..] {
                    for events in left.values_mut().chain(selected.values_mut()) {
                        events.remove(&only);
                    }
                }
            }
            let all: BTreeSet<usize> = selected.values().flatten().copied().collect();
            for events in left.values_mut() {
                events.retain(|event| !all.contains(event));
            }
            let (events, created) = all.into_iter().partition(|event| *event < self.input);
            let mut causes: Vec<(usize, Vec<usize>)> = explained
                .iter()
                .map(|(&cause, of)| (cause, of.intersection(&events).copied().collect()))
                .filter(|(_, of): &(usize, Vec<usize>)| !of.is_empty())
                .collect();
            causes.sort_by_key(|(cause, of)| {
                let is_other = !selected.contains_key(cause);
                (is_other, usize::MAX - of.len(), self.is_silent(*cause))
            });
            groups.push(Group {
                causes,
                tied: selected.len(),
                events,
                created,
                compared,
            });
        }
        for event in left.into_values().flatten().collect::<BTreeSet<_>>() {
            let last = self.sources(event).last();
            let group = groups[start..]
                .iter_mut()
                .find(|group| last.is_some_and(|last| group.contains(last)));
            if let Some(group) = group {
                group.created.insert(event);
            }
        }
    }
}

impl Group {
    pub(crate) fn contains(&self, event: usize) -> bool {
        self.events.contains(&event) || self.created.contains(&event)
    }
}

/// Divides the causes into sets that have no common events.
fn connected(mut causes: Explained) -> Vec<Explained> {
    let mut causes_of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (&cause, events) in &causes {
        for &event in events {
            causes_of.entry(event).or_default().push(cause);
        }
    }
    let mut found = Vec::new();
    while let Some(&start) = causes.keys().next() {
        let mut together = Explained::new();
        let mut waiting = vec![start];
        while let Some(cause) = waiting.pop() {
            let Some(events) = causes.remove(&cause) else {
                continue;
            };
            for event in &events {
                waiting.extend(causes_of.remove(event).into_iter().flatten());
            }
            together.insert(cause, events);
        }
        found.push(together);
    }
    found
}
