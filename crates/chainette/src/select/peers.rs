use std::collections::{BTreeMap, BTreeSet};

use super::number;
use crate::rules::Peers;
use crate::{Event, Limit, Timestamp, Topology};

/// The numbers of one entity with their times. Of several numbers with the same
/// time, only the first one is included.
type Series = Vec<(Timestamp, f64)>;

/// The numbers of the other members of a group at the time of an event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Others {
    pub(super) median: f64,
    pub(super) members: usize,
}

/// The other members for the kind, the entity and the time of an event. An event
/// without other members has no entry.
pub(super) type OthersOf<'a> = BTreeMap<(&'a str, &'a str, Timestamp), Others>;

/// Returns the numbers of the other members for each event with a number. Each
/// member is represented by its number that is closest in time. Of two equally
/// close numbers, the earlier one is used.
pub(super) fn others<'a>(
    events: impl Iterator<Item = &'a Event>,
    limit: &Limit,
    peers: &Peers,
    topology: &'a Topology,
) -> OthersOf<'a> {
    let mut of_kinds: BTreeMap<&str, BTreeMap<&str, Series>> = BTreeMap::new();
    for event in events {
        if let Some(number) = number(limit, event) {
            let of_kind = of_kinds.entry(event.kind()).or_default();
            let series = of_kind.entry(event.entity()).or_default();
            series.push((event.at(), number));
        }
    }
    let mut others = OthersOf::new();
    for (kind, mut of_kind) in of_kinds {
        let mut members: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut entities: BTreeMap<Vec<&str>, Vec<&str>> = BTreeMap::new();
        for (&entity, series) in &mut of_kind {
            series.sort_by_key(|&(at, _)| at);
            series.dedup_by_key(|&mut (at, _)| at);
            let groups: Vec<&str> = topology.groups_of(entity, &peers.group).collect();
            for &group in &groups {
                members.entry(group).or_default().push(entity);
            }
            if !groups.is_empty() {
                entities.entry(groups).or_default().push(entity);
            }
        }
        for (groups, entities) in entities {
            let groups = groups.iter().filter_map(|group| members.get(group));
            let members: BTreeSet<&str> = groups.flatten().copied().collect();
            let members = members.iter().map(|entity| &of_kind[entity]).collect();
            let mut queries: Vec<(Timestamp, f64, &str)> = Vec::new();
            for entity in entities {
                let series = of_kind[entity].iter();
                queries.extend(series.map(|&(at, number)| (at, number, entity)));
            }
            queries.sort_by_key(|&(at, _, entity)| (at, entity));
            compare(&queries, members, peers, |at, entity, found| {
                others.insert((kind, entity, at), found);
            });
        }
    }
    others
}

/// Calls `found` for each query with other members. `members` contains the series
/// of the queried entities.
fn compare<'a>(
    queries: &[(Timestamp, f64, &'a str)],
    members: Vec<&Series>,
    peers: &Peers,
    mut found: impl FnMut(Timestamp, &'a str, Others),
) {
    let mut numbers: Vec<Period> = Vec::new();
    for series in members {
        numbers.extend(periods(series, queries, peers));
    }
    let mut ranks: Vec<f64> = numbers.iter().map(|period| period.number).collect();
    ranks.sort_by(f64::total_cmp);
    ranks.dedup_by(|a, b| a.total_cmp(b).is_eq());
    let rank = |number: f64| ranks.partition_point(|other| other.total_cmp(&number).is_lt());

    let mut starts: Vec<(i64, usize)> = Vec::with_capacity(numbers.len());
    let mut ends: Vec<(i64, usize)> = Vec::with_capacity(numbers.len());
    for period in numbers {
        let rank = rank(period.number);
        starts.push((period.first, rank));
        ends.push((period.last, rank));
    }
    starts.sort_unstable();
    ends.sort_unstable();
    let (mut starts, mut ends) = (starts.iter().peekable(), ends.iter().peekable());
    let mut current = Ranks::new(ranks.len());
    for &(at, number, entity) in queries {
        while let Some(&(_, rank)) = starts.next_if(|(first, _)| *first <= at.as_millis()) {
            current.add(rank);
        }
        while let Some(&(_, rank)) = ends.next_if(|(last, _)| *last < at.as_millis()) {
            current.remove(rank);
        }
        let own = rank(number);
        current.remove(own);
        let members = current.len;
        if members > 0 {
            let middle = members / 2;
            let upper = ranks[current.at(middle)];
            let median = if members % 2 == 1 {
                upper
            } else {
                f64::midpoint(ranks[current.at(middle - 1)], upper)
            };
            found(at, entity, Others { median, members });
        }
        current.add(own);
    }
}

/// The times for which a number represents its member.
struct Period {
    first: i64,
    last: i64,
    number: f64,
}

/// Returns the periods of the numbers. Numbers that no query requires are omitted if
/// this is faster.
fn periods<'s>(
    series: &'s Series,
    queries: &'s [(Timestamp, f64, &str)],
    peers: &Peers,
) -> impl Iterator<Item = Period> + use<'s> {
    let within = peers.within.as_millis();
    let required: BTreeSet<usize> = if queries.len() < series.len() {
        let next = |&(at, ..): &(Timestamp, f64, &str)| series.partition_point(|one| one.0 < at);
        let near = queries.iter().map(next);
        let near = near.flat_map(|next| next.saturating_sub(1)..=next);
        near.filter(|&i| i < series.len()).collect()
    } else {
        (0..series.len()).collect()
    };
    required.into_iter().map(move |i| {
        let (at, number) = series[i];
        let at = at.as_millis();
        let before = i.checked_sub(1).map(|i| series[i].0.as_millis());
        let after = series.get(i + 1).map(|(after, _)| after.as_millis());
        let first = before.map_or(i64::MIN, |before| middle(before, at) + 1);
        let last = after.map_or(i64::MAX, |after| middle(at, after));
        Period {
            first: first.max(at.saturating_sub(within)),
            last: last.min(at.saturating_add(within)),
            number,
        }
    })
}

/// Returns the last time that is not closer to `after` than to `before`.
fn middle(before: i64, after: i64) -> i64 {
    (before & after) + ((before ^ after) >> 1)
}

/// The number of occurrences of each rank, stored as a binary indexed tree.
struct Ranks {
    tree: Vec<usize>,
    len: usize,
}

impl Ranks {
    fn new(ranks: usize) -> Self {
        Self {
            tree: vec![0; ranks + 1],
            len: 0,
        }
    }

    fn add(&mut self, rank: usize) {
        self.change(rank, |count| *count += 1);
        self.len += 1;
    }

    fn remove(&mut self, rank: usize) {
        self.change(rank, |count| *count -= 1);
        self.len -= 1;
    }

    fn change(&mut self, rank: usize, change: impl Fn(&mut usize)) {
        let mut node = rank + 1;
        while let Some(count) = self.tree.get_mut(node) {
            change(count);
            node += node & node.wrapping_neg();
        }
    }

    /// Returns the rank at this position of the sorted ranks.
    fn at(&self, position: usize) -> usize {
        let mut before = position;
        let mut node = 0;
        let mut step = self.tree.len().next_power_of_two();
        while step > 0 {
            if let Some(&count) = self.tree.get(node + step)
                && count <= before
            {
                node += step;
                before -= count;
            }
            step /= 2;
        }
        node
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Number, TimeSpan};

    /// Applies the definition to one event.
    fn direct(events: &[Event], event: &Event, peers: &Peers, topology: &Topology) -> Vec<f64> {
        let groups: Vec<&str> = topology.groups_of(event.entity(), &peers.group).collect();
        let is_member = |other: &Event| {
            let mut of = topology.groups_of(other.entity(), &peers.group);
            other.entity() != event.entity() && of.any(|group| groups.contains(&group))
        };
        let mut closest: BTreeMap<&str, (u64, Timestamp, f64)> = BTreeMap::new();
        for other in events.iter().filter(|other| is_member(other)) {
            let distance = other.at().as_millis().abs_diff(event.at().as_millis());
            let Some(number) = number(&Limit::on("v"), other) else {
                continue;
            };
            if other.kind() != event.kind() || distance > peers.within.as_millis() as u64 {
                continue;
            }
            let known = closest.entry(other.entity());
            let known = known.or_insert((distance, other.at(), number));
            if (distance, other.at()) < (known.0, known.1) {
                *known = (distance, other.at(), number);
            }
        }
        let mut numbers: Vec<f64> = closest.into_values().map(|(.., number)| number).collect();
        numbers.sort_by(f64::total_cmp);
        numbers
    }

    #[test]
    fn the_other_members_agree_with_the_definition() {
        let mut seed: u64 = 7;
        let mut random = |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit
        };
        let entities = ["a", "b", "c", "d", "e", "f"];
        let (mut even, mut odd, mut few) = (0, 0, 0);
        for round in 0..1500 {
            let topology = (0..random(20)).fold(Topology::builder(), |topology, _| {
                topology.member("g", ["r", "s", "t"][random(3)], entities[random(6)])
            });
            let topology = topology.member("other", "r", "a").build().unwrap();
            let start = [0, -20, i64::MAX - 20, i64::MIN][round % 4];
            let times = 1 + random(40);
            let events: Vec<Event> = (0..random(40))
                .map(|i| {
                    let at = Timestamp::from_millis(start.saturating_add(random(times) as i64));
                    let entity = entities[random(6).min(random(6))];
                    let event = Event::new(format!("{i}"), ["k", "k", "l"][random(3)], entity, at);
                    let number = Number::new(random(9) as f64 / 4.0 - 1.0).unwrap();
                    match random(8) {
                        0 => event,
                        _ => event.with_value("v", number),
                    }
                })
                .collect();
            let peers = Peers::new("g", 1, TimeSpan::from_millis(1 + random(12) as i64));
            let found = others(events.iter(), &Limit::on("v"), &peers, &topology);
            for event in events.iter().filter(|one| one.value("v").is_some()) {
                let numbers = direct(&events, event, &peers, &topology);
                let n = numbers.len();
                let expected = (n > 0).then(|| Others {
                    median: f64::midpoint(numbers[(n - 1) / 2], numbers[n / 2]),
                    members: n,
                });
                let key = (event.kind(), event.entity(), event.at());
                assert_eq!(found.get(&key).copied(), expected, "{event:?}");
                *[&mut few, &mut odd, &mut even][if n < 2 { 0 } else { 1 + (n + 1) % 2 }] += 1;
            }
        }
        assert!(
            even > 1000 && odd > 1000 && few > 1000,
            "{even} {odd} {few}"
        );
    }
}
