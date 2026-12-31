use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use super::{Explained, Graph};
use crate::matched::{Part, Parts};

/// Returns the causes that no other cause explains, with the events that each of
/// them explains. Causes that explain each other are included.
///
/// A cause explains an event directly or over other events. A created event is
/// explained if all its events are explained, and an explained created event
/// explains its events.
pub(super) fn first_causes(graph: &Graph) -> Explained {
    let nodes = Nodes::new(graph);
    let sets = Sets::new(&nodes);
    let causes: BTreeSet<usize> = graph.effects.keys().map(|&cause| sets.of[cause]).collect();
    let reached = sets.reached(&nodes, &causes);

    let mut is_explained = vec![false; sets.members.len()];
    for &set in &causes {
        for &node in &reached[set] {
            let other = sets.of[node];
            if !causes.contains(&other) {
                continue;
            }
            let is_mutual = || {
                let mut members = sets.members[set].iter();
                sets.together[other] == sets.together[set]
                    && members.any(|member| reached[other].binary_search(member).is_ok())
            };
            if other != set && !is_explained[other] && !is_mutual() {
                is_explained[other] = true;
            }
        }
    }
    let first = graph.effects.keys();
    first
        .filter(|&&cause| !is_explained[sets.of[cause]])
        .map(|&cause| {
            let events = reached[sets.of[cause]].iter().copied();
            (
                cause,
                events.take_while(|&node| node < nodes.events).collect(),
            )
        })
        .collect()
}

/// The conditions under which an event is explained. A created event has a second
/// node after the events. It is reached if a cause explains the created event
/// directly, and leads to the events that the created event was created from.
///
/// Created events can refer to common parts of a list of events. Each part has two further nodes:
/// the first one is reached if all events of the part are reached, and the second one leads to
/// all events of the part.
struct Nodes {
    events: usize,
    /// The nodes that are reached from each node.
    next: Vec<Vec<usize>>,
    /// The created events that are reached only from several nodes together, for
    /// each of these nodes.
    part_of: Vec<Vec<usize>>,
    /// The number of nodes that such a created event requires.
    parts: BTreeMap<usize, usize>,
}

impl Nodes {
    fn new(graph: &Graph) -> Self {
        let created = graph.input..graph.input + graph.created.len();
        let last = graph.effects.last_key_value();
        let events = last.map_or(0, |(&last, _)| last + 1).max(created.end);
        let mut nodes = Self {
            events,
            next: vec![Vec::new(); events + created.len()],
            part_of: vec![Vec::new(); events + created.len()],
            parts: BTreeMap::new(),
        };
        let as_effect = |event: usize| {
            if created.contains(&event) {
                events + event - created.start
            } else {
                event
            }
        };
        let mut is_relevant = vec![false; events];
        for (&cause, effects) in &graph.effects {
            is_relevant[cause] = true;
            for &effect in effects {
                is_relevant[effect] = true;
                nodes.next[cause].push(as_effect(effect));
            }
        }
        let mut parts = Parts::default();
        let first_part = nodes.next.len();
        let nodes_of = |part: Part| match part {
            Part::Event(source) => [source, as_effect(source)],
            Part::Several(number) => [0, 1].map(|node| first_part + 2 * number + node),
        };
        for (event, of) in created.clone().zip(&graph.created).rev() {
            if !is_relevant[event] {
                continue;
            }
            let (shared, single): (Vec<_>, Vec<_>) = of.iter().partition(|of| of.is_shared());
            let single = single.into_iter().flat_map(|of| of.iter());
            let mut sources: BTreeSet<Part> = single.map(Part::Event).collect();
            for of in shared {
                sources.extend(parts.of(of, |halves| {
                    let node = nodes.next.len();
                    nodes.next.extend([Vec::new(), Vec::new()]);
                    nodes.part_of.extend([Vec::new(), Vec::new()]);
                    nodes.parts.insert(node, halves.len());
                    for half in halves {
                        let [reached, effect] = nodes_of(half);
                        nodes.part_of[reached].push(node);
                        nodes.next[node + 1].push(effect);
                        if let Part::Event(source) = half {
                            is_relevant[source] = true;
                        }
                    }
                    (node - first_part) / 2
                }));
            }
            nodes.next[as_effect(event)].push(event);
            nodes.parts.insert(event, sources.len());
            let has_one = sources.len() == 1;
            for source in sources {
                let [reached, effect] = nodes_of(source);
                nodes.next[as_effect(event)].push(effect);
                if has_one {
                    nodes.next[reached].push(event);
                } else {
                    nodes.part_of[reached].push(event);
                }
                if let Part::Event(source) = source {
                    is_relevant[source] = true;
                }
            }
        }
        nodes
    }
}

/// Sets of nodes that reach each other. A set precedes the sets that lead to it.
struct Sets {
    /// The set of each node.
    of: Vec<usize>,
    members: Vec<Vec<usize>>,
    /// Sets with the same number can also reach each other over created events
    /// that require several nodes.
    together: Vec<usize>,
}

impl Sets {
    fn new(nodes: &Nodes) -> Self {
        let wide = components(&nodes.next, Some(&nodes.part_of));
        let narrow = components(&nodes.next, None);
        let mut members: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
        for (node, set) in wide.into_iter().zip(narrow).enumerate() {
            members.entry(set).or_default().push(node);
        }
        let mut of = vec![0; nodes.next.len()];
        for (set, members) in members.values().enumerate() {
            for &member in members {
                of[member] = set;
            }
        }
        Self {
            of,
            together: members.keys().map(|&(wide, _)| wide).collect(),
            members: members.into_values().collect(),
        }
    }

    /// Returns the sorted nodes that each of the sets in `from` reaches. The lists of the other
    /// sets are empty.
    fn reached(&self, nodes: &Nodes, from: &BTreeSet<usize>) -> Vec<Vec<usize>> {
        let mut known: Vec<Vec<usize>> = vec![Vec::new(); self.members.len()];
        let mut walk = Walk::new(nodes, self);
        for &set in from {
            known[set] = walk.from(set, &known);
        }
        known
    }
}

/// The search for the nodes that a set reaches. An entry of a list is valid if it
/// contains the current set.
struct Walk<'a> {
    nodes: &'a Nodes,
    sets: &'a Sets,
    set: usize,
    is_counted: Vec<Option<usize>>,
    is_reached: Vec<Option<usize>>,
    is_expanded: Vec<Option<usize>>,
    /// The number of nodes that a created event still requires.
    missing: BTreeMap<usize, usize>,
    /// The sets to expand. The last set reaches the largest number of other sets.
    waiting: BinaryHeap<usize>,
    reached: Vec<usize>,
}

impl<'a> Walk<'a> {
    fn new(nodes: &'a Nodes, sets: &'a Sets) -> Self {
        Self {
            nodes,
            sets,
            set: 0,
            is_counted: vec![None; nodes.next.len()],
            is_reached: vec![None; nodes.next.len()],
            is_expanded: vec![None; sets.members.len()],
            missing: BTreeMap::new(),
            waiting: BinaryHeap::new(),
            reached: Vec::new(),
        }
    }

    /// `known` contains the results of the previous sets, or an empty list for a set without a
    /// result.
    fn from(&mut self, set: usize, known: &[Vec<usize>]) -> Vec<usize> {
        let (nodes, sets) = (self.nodes, self.sets);
        self.set = set;
        self.missing.clear();
        for &member in &sets.members[set] {
            self.count(member);
        }
        self.waiting.push(set);
        while let Some(set) = self.waiting.pop() {
            if self.is_expanded[set].replace(self.set) == Some(self.set) {
                continue;
            }
            if !known[set].is_empty() {
                for &node in &known[set] {
                    self.is_expanded[sets.of[node]] = Some(self.set);
                    self.reach(node);
                }
                continue;
            }
            for &next in sets.members[set].iter().flat_map(|&node| &nodes.next[node]) {
                self.waiting.push(sets.of[next]);
                self.reach(next);
            }
        }
        self.reached.sort_unstable();
        std::mem::take(&mut self.reached)
    }

    fn reach(&mut self, node: usize) {
        if self.is_reached[node].replace(self.set) != Some(self.set) {
            self.reached.push(node);
            self.count(node);
        }
    }

    /// Reaches the created events for which `node` was the last missing node.
    fn count(&mut self, node: usize) {
        if self.is_counted[node].replace(self.set) == Some(self.set) {
            return;
        }
        for &created in &self.nodes.part_of[node] {
            let missing = self
                .missing
                .entry(created)
                .or_insert_with(|| self.nodes.parts[&created]);
            *missing -= 1;
            if *missing == 0 {
                self.waiting.push(self.sets.of[created]);
                self.reach(created);
            }
        }
    }
}

/// Returns the strongly connected component of each node. The number of a component
/// exceeds the numbers of all components that it leads to.
fn components(edges: &[Vec<usize>], more: Option<&Vec<Vec<usize>>>) -> Vec<usize> {
    const OPEN: usize = usize::MAX;
    let nodes = edges.len();
    let next = |node: usize, i: usize| {
        let first = &edges[node];
        let other = || more?[node].get(i - first.len());
        first.get(i).or_else(other).copied()
    };
    let mut component = vec![OPEN; nodes];
    let mut order: Vec<Option<usize>> = vec![None; nodes];
    let mut lowest = vec![0; nodes];
    let mut open = Vec::new();
    let (mut visited, mut found) = (0, 0);
    for start in 0..nodes {
        if order[start].is_some() {
            continue;
        }
        let mut path = vec![(start, 0)];
        while let Some((node, i)) = path.last_mut() {
            let node = *node;
            if *i == 0 {
                order[node] = Some(visited);
                lowest[node] = visited;
                visited += 1;
                open.push(node);
            }
            let other = next(node, *i);
            *i += 1;
            if let Some(other) = other {
                match order[other] {
                    None => path.push((other, 0)),
                    Some(order) if component[other] == OPEN => {
                        lowest[node] = lowest[node].min(order);
                    }
                    Some(_) => {}
                }
                continue;
            }
            path.pop();
            if let Some(&(parent, _)) = path.last() {
                lowest[parent] = lowest[parent].min(lowest[node]);
            }
            if order[node] == Some(lowest[node]) {
                while let Some(member) = open.pop() {
                    component[member] = found;
                    if member == node {
                        break;
                    }
                }
                found += 1;
            }
        }
    }
    component
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::matched::{self, Matched};

    /// Applies the definition repeatedly until no other event is explained.
    fn explained_by(graph: &Graph, cause: usize) -> BTreeSet<usize> {
        let sources = |event: usize| graph.created.get(event.checked_sub(graph.input)?);
        let (mut direct, mut all) = (BTreeSet::new(), BTreeSet::new());
        loop {
            let before = (direct.len(), all.len());
            let explains = |event: &usize| *event == cause || all.contains(event);
            let effects = graph.effects.iter().filter(|(event, _)| explains(event));
            direct.extend(effects.flat_map(|(_, effects)| effects).copied());
            let of_created = direct.iter().filter_map(|&event| sources(event));
            let of_created: Vec<usize> = of_created.flat_map(|of| matched::all(of)).collect();
            direct.extend(of_created);
            let complete = graph.created.iter().enumerate().filter(|(_, sources)| {
                matched::all(sources).all(|event| event == cause || all.contains(&event))
            });
            let complete: Vec<usize> = complete.map(|(i, _)| graph.input + i).collect();
            all.extend(complete);
            all.extend(&direct);
            if before == (direct.len(), all.len()) {
                return all;
            }
        }
    }

    #[test]
    fn first_causes_agree_with_the_definition() {
        let mut seed: u64 = 3;
        let mut random = |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit
        };
        let (mut mutual, mut over_created, mut excluded) = (0, 0, 0);
        for _ in 0..4000 {
            let input = 2 + random(6);
            let mut graph = Graph {
                input,
                ..Graph::default()
            };
            let mut lists: Vec<Arc<[usize]>> = Vec::new();
            for i in 0..random(5) {
                let mut sources = Vec::new();
                if random(2) == 0 {
                    if lists.is_empty() || random(3) == 0 {
                        let start = random(input + i);
                        let list = (0..input + i).map(|event| (event + start) % (input + i));
                        lists.push(list.collect());
                    }
                    let list = &lists[random(lists.len())];
                    let start = random(list.len());
                    let end = start + 1 + random(list.len() - start);
                    let without = (start + 1..end).filter(|_| random(4) == 0).collect();
                    sources.push(Matched::part_of(list, start..end, without));
                }
                if sources.is_empty() || random(2) == 0 {
                    let events = (0..=random(3)).map(|_| random(input + i));
                    sources.push(Matched::from(events.collect::<Vec<_>>()));
                }
                graph.created.push(sources);
            }
            let events = input + graph.created.len();
            for _ in 0..1 + random(9) {
                let cause = random(events + 2);
                let effects = graph.effects.entry(cause).or_default();
                effects.insert(random(events));
            }

            let causes = graph.effects.keys();
            let all: BTreeMap<usize, BTreeSet<usize>> = causes
                .map(|&cause| (cause, explained_by(&graph, cause)))
                .collect();
            let explains = |cause: usize, event: usize| all[&cause].contains(&event);
            let is_first = |&cause: &usize| {
                let mut others = all.keys().filter(|&&other| explains(other, cause));
                others.all(|&other| other == cause || explains(cause, other))
            };
            let created = input..events;
            let is_effect = |event| graph.effects.values().any(|of| of.contains(&event));
            let is_used = |event: usize| {
                !created.contains(&event) || graph.effects.contains_key(&event) || is_effect(event)
            };
            let expected: BTreeMap<usize, BTreeSet<usize>> = all
                .iter()
                .filter(|(cause, _)| is_first(cause))
                .map(|(&cause, events)| {
                    let events = events.iter().copied().filter(|&event| is_used(event));
                    (cause, events.collect())
                })
                .collect();
            let mut found = first_causes(&graph);
            for events in found.values_mut() {
                events.retain(|&event| is_used(event));
            }
            assert_eq!(found, expected, "{graph:?}");

            excluded += all.len() - expected.len();
            mutual += usize::from(all.keys().any(|&a| {
                all.keys()
                    .any(|&b| a < b && explains(a, b) && explains(b, a))
            }));
            over_created += usize::from(created.clone().any(|event| {
                let sources = &graph.created[event - input];
                matched::all(sources).count() > 1
                    && all.iter().any(|(_, events)| {
                        events.contains(&event) && graph.effects.contains_key(&event)
                    })
            }));
        }
        assert!(
            mutual > 100 && over_created > 100 && excluded > 100,
            "{mutual} {over_created} {excluded}"
        );
    }
}
