mod peers;

use peers::{Others, OthersOf};

use crate::rules::{Peers, Range};
use crate::{Event, Limit, Pattern, TimeSpan, Timestamp, Topology, Value};

/// The relative tolerance for the comparison with a multiple of the median. The
/// product of two decimal numbers such as 3 and 0.1 has a rounding error.
const TOLERANCE: f64 = 4.0 * f64::EPSILON;

/// The conditions of a pattern for the events that it is created with, without the
/// relations of the pattern.
pub(crate) struct Selection<'a> {
    pattern: &'a Pattern,
    as_of: Timestamp,
    peers: Vec<(&'a Limit, &'a Peers, OthersOf<'a>)>,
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
        events: impl IntoIterator<Item = &'a Event, IntoIter: Clone>,
        topology: &'a Topology,
        as_of: Timestamp,
    ) -> Self {
        let events = events.into_iter();
        let compared = pattern.limits.iter().filter_map(|limit| {
            let peers = limit.peers.as_ref()?;
            let events = events
                .clone()
                .filter(|event| has_kind_and_tag(pattern, event));
            Some((limit, peers, peers::others(events, limit, peers, topology)))
        });
        Self {
            pattern,
            as_of,
            peers: compared.collect(),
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
        self.peers.iter().filter_map(|(limit, peers, others)| {
            let number = number(limit, event)?;
            let others = others.get(&(event.kind(), event.entity(), event.at()));
            Some((*limit, self.compare(peers, others, event, number)))
        })
    }

    fn compare(
        &self,
        peers: &Peers,
        others: Option<&Others>,
        event: &Event,
        number: f64,
    ) -> Comparison {
        let end = later(event.at(), peers.within);
        if end > self.as_of {
            return Comparison::Undecided(end);
        }
        let members = others.map_or(0, |others| others.members);
        let is_too_few = u32::try_from(members).is_ok_and(|members| members < peers.at_least);
        let Some(&Others { median, .. }) = others.filter(|_| !is_too_few) else {
            return Comparison::TooFew(members);
        };
        let is_met = if median > 0.0 {
            is_within(peers.ratio, number, median, TOLERANCE)
        } else {
            median == 0.0 && number > 0.0 && peers.ratio.below.is_none()
        };
        Comparison::Median {
            median,
            members,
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
