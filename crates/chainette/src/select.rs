use std::collections::BTreeMap;

use crate::rules::{Peers, Range};
use crate::{Event, Limit, Pattern, TimeSpan, Timestamp, Topology, Value};

/// The relative tolerance for the comparison with a multiple of the median. The
/// product of two decimal numbers such as 3 and 0.1 has a rounding error.
const TOLERANCE: f64 = 4.0 * f64::EPSILON;

/// The numbers of one entity with their times, in the order of the events.
type Series = Vec<(Timestamp, f64)>;

/// The numbers of the members, by the kind of the events and the group.
type Members<'a> = BTreeMap<(&'a str, &'a str), BTreeMap<&'a str, Series>>;

/// The conditions of a pattern for a single event, without its relations.
pub(crate) struct Selection<'a> {
    pattern: &'a Pattern,
    topology: &'a Topology,
    as_of: Timestamp,
    peers: Vec<(&'a Limit, &'a Peers, Members<'a>)>,
}

/// The result of the comparison with the other members of a group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Comparison {
    /// The time span ends after the end of the events.
    Undecided(Timestamp),
    /// Only this number of other members has a number.
    TooFew(usize),
    Median {
        median: f64,
        members: usize,
        is_met: bool,
    },
}

impl<'a> Selection<'a> {
    pub(crate) fn new(
        pattern: &'a Pattern,
        events: impl IntoIterator<Item = &'a Event>,
        topology: &'a Topology,
        as_of: Timestamp,
    ) -> Self {
        let compared = pattern.limits.iter().filter_map(|limit| {
            let peers = limit.peers.as_ref()?;
            Some((limit, peers, Members::new()))
        });
        let mut peers: Vec<_> = compared.collect();
        if !peers.is_empty() {
            let events = events.into_iter();
            for event in events.filter(|event| has_kind_and_tag(pattern, event)) {
                for (limit, peers, members) in &mut peers {
                    let Some(number) = number(limit, event) else {
                        continue;
                    };
                    for group in topology.groups_of(event.entity(), &peers.group) {
                        let of_group = members.entry((event.kind(), group)).or_default();
                        let series = of_group.entry(event.entity()).or_default();
                        series.push((event.at(), number));
                    }
                }
            }
            for (_, _, members) in &mut peers {
                for series in members.values_mut().flat_map(BTreeMap::values_mut) {
                    series.sort_by_key(|&(at, _)| at);
                }
            }
        }
        Self {
            pattern,
            topology,
            as_of,
            peers,
        }
    }

    pub(crate) fn contains(&self, event: &Event) -> bool {
        self.contains_alone(event)
            && self.comparisons(event).all(|(_, comparison)| {
                matches!(comparison, Comparison::Median { is_met: true, .. })
            })
    }

    /// Returns `true` if the event satisfies all conditions that do not depend on
    /// other events.
    pub(crate) fn contains_alone(&self, event: &Event) -> bool {
        has_kind_and_tag(self.pattern, event)
            && self.pattern.limits.iter().all(|limit| {
                number(limit, event).is_some_and(|number| is_within(limit.range, number, 1.0, 0.0))
            })
    }

    /// Returns the comparison for each limit with `peers`.
    pub(crate) fn comparisons(
        &self,
        event: &Event,
    ) -> impl Iterator<Item = (&'a Limit, Comparison)> {
        self.peers.iter().filter_map(|(limit, peers, members)| {
            let number = number(limit, event)?;
            Some((*limit, self.compare(peers, members, event, number)))
        })
    }

    fn compare(
        &self,
        peers: &Peers,
        members: &Members<'_>,
        event: &Event,
        number: f64,
    ) -> Comparison {
        let end = later(event.at(), peers.within);
        if end > self.as_of {
            return Comparison::Undecided(end);
        }
        let mut of_members: BTreeMap<&str, f64> = BTreeMap::new();
        for group in self.topology.groups_of(event.entity(), &peers.group) {
            let of_group = members.get(&(event.kind(), group)).into_iter().flatten();
            for (&entity, series) in of_group.filter(|(entity, _)| **entity != event.entity()) {
                if let Some(number) = closest(series, event.at(), peers.within) {
                    of_members.insert(entity, number);
                }
            }
        }
        let count = of_members.len();
        if u32::try_from(count).is_ok_and(|count| count < peers.at_least) {
            return Comparison::TooFew(count);
        }
        let median = median(of_members.into_values().collect());
        let is_met = if median > 0.0 {
            is_within(peers.ratio, number, median, TOLERANCE)
        } else {
            median == 0.0 && number > 0.0 && peers.ratio.below.is_none()
        };
        Comparison::Median {
            median,
            members: count,
            is_met,
        }
    }
}

/// Returns the time at which the selection of an event at `at` is final.
pub(crate) fn decided_at(pattern: &Pattern, at: Timestamp) -> Timestamp {
    let peers = pattern
        .limits
        .iter()
        .filter_map(|limit| limit.peers.as_ref());
    let within = peers.map(|peers| peers.within).max();
    within.map_or(at, |within| later(at, within))
}

fn later(at: Timestamp, by: TimeSpan) -> Timestamp {
    Timestamp::from_millis(at.as_millis().saturating_add(by.as_millis()))
}

fn has_kind_and_tag(pattern: &Pattern, event: &Event) -> bool {
    (pattern.kinds.is_empty() || pattern.kinds.contains(event.kind()))
        && (pattern.tags.is_empty() || !pattern.tags.is_disjoint(event.tags()))
}

fn number(limit: &Limit, event: &Event) -> Option<f64> {
    match event.value(&limit.value) {
        Some(Value::Number(number)) => Some(number.get()),
        _ => None,
    }
}

/// Returns `true` if the number is within the range multiplied by `unit`.
fn is_within(range: Range, number: f64, unit: f64, tolerance: f64) -> bool {
    let passes = |bound: Option<(f64, bool)>, is_past: fn(f64, f64) -> bool| {
        bound.is_none_or(|(bound, itself)| {
            let limit = bound * unit;
            if (number - limit).abs() <= tolerance * limit.abs() {
                itself
            } else {
                is_past(number, limit)
            }
        })
    };
    passes(range.above, |number, limit| number > limit)
        && passes(range.below, |number, limit| number < limit)
}

/// Returns the number closest in time to `at`. If two are equally close, the
/// earlier one is returned.
fn closest(series: &Series, at: Timestamp, within: TimeSpan) -> Option<f64> {
    let next = series.partition_point(|&(other, _)| other < at);
    let before = next.checked_sub(1).and_then(|last| {
        let (time, _) = series[last];
        series.get(series.partition_point(|&(other, _)| other < time))
    });
    [before, series.get(next)]
        .into_iter()
        .flatten()
        .map(|&(other, number)| (other.as_millis().abs_diff(at.as_millis()), number))
        .filter(|&(distance, _)| i64::try_from(distance).is_ok_and(|d| d <= within.as_millis()))
        .min_by_key(|&(distance, _)| distance)
        .map(|(_, number)| number)
}

fn median(mut numbers: Vec<f64>) -> f64 {
    numbers.sort_by(f64::total_cmp);
    let middle = numbers.len() / 2;
    if numbers.len() % 2 == 1 {
        numbers[middle]
    } else {
        f64::midpoint(numbers[middle - 1], numbers[middle])
    }
}
