use std::collections::{BTreeMap, BTreeSet};

/// The causal links between events, which are represented by their indices. The
/// input events come first, followed by the created events and the silent causes.
#[derive(Debug, Default)]
pub(crate) struct Graph {
    pub(crate) input: usize,
    /// The events that each created event was created from.
    pub(crate) created: Vec<BTreeSet<usize>>,
    /// The effects of each cause.
    pub(crate) effects: BTreeMap<usize, BTreeSet<usize>>,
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
}

type Explained = BTreeMap<usize, BTreeSet<usize>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    Start,
    /// All events of a created event are reached.
    Created,
    Effect,
}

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

    /// Divides all explained events into groups. Each event belongs to one group.
    pub(crate) fn groups(&self) -> Vec<Group> {
        let mut used_by: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (created, sources) in self.created.iter().enumerate() {
            for &source in sources {
                let users = used_by.entry(source).or_default();
                users.push(self.input + created);
            }
        }
        let explained: Explained = self
            .effects
            .keys()
            .map(|&cause| (cause, self.explained_by(cause, &used_by)))
            .collect();
        let mut groups = Vec::new();
        for connected in connected(first_causes(explained)) {
            self.divide(&connected, &mut groups);
        }
        groups
    }

    /// Returns the events that are explained by `cause`, directly or over other
    /// events. A created event is explained if all its events are explained, and
    /// an explained created event explains its events.
    fn explained_by(&self, cause: usize, used_by: &BTreeMap<usize, Vec<usize>>) -> BTreeSet<usize> {
        let mut explained = BTreeSet::new();
        let mut reached = BTreeSet::new();
        let mut expanded = BTreeSet::new();
        let mut missing: BTreeMap<usize, usize> = BTreeMap::new();
        let mut waiting = vec![(cause, Reach::Start)];
        while let Some((event, reach)) = waiting.pop() {
            if reach != Reach::Start {
                explained.insert(event);
            }
            if reach == Reach::Effect && expanded.insert(event) {
                waiting.extend(self.sources(event).map(|source| (source, Reach::Effect)));
            }
            if !reached.insert(event) {
                continue;
            }
            let effects = self.effects.get(&event).into_iter().flatten();
            waiting.extend(effects.map(|&effect| (effect, Reach::Effect)));
            for &created in used_by.get(&event).into_iter().flatten() {
                let missing = missing
                    .entry(created)
                    .or_insert_with(|| self.sources(created).count());
                *missing -= 1;
                if *missing == 0 {
                    waiting.push((created, Reach::Created));
                }
            }
        }
        explained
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
            let Some(selected) = connected(equal).into_iter().next() else {
                break;
            };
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

/// Excludes the causes that are explained by another cause. Causes that explain
/// each other are kept.
fn first_causes(mut explained: Explained) -> Explained {
    let mut explained_by: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (&cause, events) in &explained {
        for &event in events.iter().filter(|event| explained.contains_key(event)) {
            explained_by.entry(event).or_default().push(cause);
        }
    }
    let first: BTreeSet<usize> = explained
        .iter()
        .filter(|(cause, events)| {
            let others = explained_by.get(cause).into_iter().flatten();
            others
                .into_iter()
                .all(|other| other == *cause || events.contains(other))
        })
        .map(|(&cause, _)| cause)
        .collect();
    explained.retain(|cause, _| first.contains(cause));
    explained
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
