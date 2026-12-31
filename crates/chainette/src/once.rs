use std::collections::BTreeMap;

use crate::matched::Matched;
use crate::matching::Match;
use crate::{Event, Rule, TimeSpan, Timestamp, ids};

/// The events of patterns with [`Pattern::once`](crate::Pattern::once) that are part of a match
/// of the rule.
#[derive(Clone, Default)]
pub(crate) struct Once {
    /// The match by the position of the pattern and the event.
    used: BTreeMap<(usize, usize), Used>,
}

#[derive(Clone)]
pub(crate) struct Used {
    /// The events of the match for each pattern.
    pub(crate) events: Vec<Matched>,
    /// The created event, or `None` for an excluded result and for a cause.
    pub(crate) created: Option<usize>,
}

impl Once {
    /// Returns an event that is already part of a different match, and this match.
    pub(crate) fn conflict(&self, rule: &Rule, of: &[Matched]) -> Option<(usize, &Used)> {
        events(rule, of).find_map(|(pattern, event)| {
            let used = self.used.get(&(pattern, event))?;
            (used.events != of).then_some((event, used))
        })
    }

    pub(crate) fn add(&mut self, rule: &Rule, of: &[Matched], created: Option<usize>) {
        for key in events(rule, of) {
            let events = of.to_vec();
            self.used.insert(key, Used { events, created });
        }
    }
}

/// Returns the events of the patterns with `once`, with the position of the pattern.
fn events<'a>(rule: &'a Rule, of: &'a [Matched]) -> impl Iterator<Item = (usize, usize)> + 'a {
    let patterns = rule.patterns.iter().zip(of).enumerate();
    let patterns = patterns.filter(|(_, (pattern, _))| pattern.once);
    patterns.flat_map(|(position, (_, of))| of.iter().map(move |event| (position, event)))
}

/// Sorts the matches by priority if the rule has a pattern with `once`.
///
/// The priority depends only on the events that identify a match, because a later event can be
/// added to the events of a count.
pub(crate) fn sort<T>(rule: &Rule, found: &mut [T], of: impl Fn(&T) -> &Match, events: &[Event]) {
    if !rule.patterns.iter().any(|pattern| pattern.once) {
        return;
    }
    found.sort_by_cached_key(|found| {
        let found = of(found);
        let identifying = ids::identifying(rule, &found.events);
        let order = identifying.iter().map(|&event| (events[event].at(), event));
        let order: Vec<_> = order.collect();
        (found.at, duration(&identifying, events), order)
    });
}

/// Returns the time between the first and the last of the events.
fn duration(of: &[usize], events: &[Event]) -> TimeSpan {
    let times = of.iter().map(|&event| events[event].at());
    let first = times.clone().min().unwrap_or(Timestamp::from_millis(0));
    let last = times.max().unwrap_or(first);
    TimeSpan::from_millis(last.as_millis().saturating_sub(first.as_millis()))
}
