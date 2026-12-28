//! The time between a created event and the decision to create it.

use std::collections::BTreeMap;

use crate::{Event, Outcome, Pattern, Quantity, Rule, TimeSpan, Timestamp};

/// The delays of the created events. An event without `at` in its rule has the time of
/// the decision and no delay.
#[derive(Debug, Clone, Default)]
pub(crate) struct Delays {
    /// The longest possible delay for each kind.
    kinds: BTreeMap<String, TimeSpan>,
    /// The time of the decision for each event with an earlier time, by id.
    decided: BTreeMap<String, Timestamp>,
}

impl Delays {
    /// Adds the longest delay of the events that the rule creates. The rules that create
    /// events for `rule` must have been added before.
    pub(crate) fn add_rule(&mut self, rule: &Rule) {
        let Outcome::Emit {
            kind, at: Some(at), ..
        } = &rule.outcome
        else {
            return;
        };
        let latest = latest_after(rule, at);
        let ends = rule.patterns.iter().map(|pattern| {
            let after = latest.get(pattern.name.as_str()).copied();
            let after = after.unwrap_or(TimeSpan::from_millis(i64::MAX));
            sum(after, self.of(pattern))
        });
        let delay = ends.max().unwrap_or(TimeSpan::ZERO).max(TimeSpan::ZERO);
        let longest = self.kinds.entry(kind.clone()).or_insert(delay);
        *longest = delay.max(*longest);
    }

    /// Adds the time of the decision for a created event.
    pub(crate) fn add_event(&mut self, event: &Event, decided_at: Timestamp) {
        if decided_at != event.at() {
            self.decided.insert(event.id().to_owned(), decided_at);
        }
    }

    /// Returns the longest time from an event to the final decision whether the pattern
    /// selects the event.
    pub(crate) fn of(&self, pattern: &Pattern) -> TimeSpan {
        let created = pattern.kinds.iter().filter_map(|kind| self.kinds.get(kind));
        let peers = pattern.limits.iter().filter_map(|of| of.peers.as_ref());
        sum(
            created.max().copied().unwrap_or(TimeSpan::ZERO),
            peers.map(|of| of.within).max().unwrap_or(TimeSpan::ZERO),
        )
    }

    /// Returns the time at which the pattern selects the event.
    pub(crate) fn decided_at(&self, pattern: &Pattern, event: &Event) -> Timestamp {
        let known = self.decided.get(event.id()).copied().unwrap_or(event.at());
        if pattern.limits.iter().any(|limit| limit.peers.is_some()) {
            known.max(later(event.at(), self.of(pattern)))
        } else {
            known
        }
    }
}

/// Returns the latest time of each pattern relative to the event of the pattern `start`.
fn latest_after<'a>(rule: &'a Rule, start: &'a str) -> BTreeMap<&'a str, TimeSpan> {
    let mut latest = BTreeMap::from([(start, TimeSpan::ZERO)]);
    let occurs = |name: &str| {
        let pattern = rule.pattern(name);
        pattern.is_some_and(|pattern| pattern.quantity != Quantity::None)
    };
    for _ in &rule.patterns {
        for limit in &rule.times {
            let before = TimeSpan::from_millis(limit.min.as_millis().saturating_neg());
            for (near, far, span) in [
                (&limit.from, &limit.to, limit.max),
                (&limit.to, &limit.from, before),
            ] {
                let Some(&near) = latest.get(near.as_str()).filter(|_| occurs(near)) else {
                    continue;
                };
                let end = sum(near, span);
                let known = latest.entry(far).or_insert(end);
                *known = end.min(*known);
            }
        }
    }
    latest
}

pub(crate) fn later(at: Timestamp, by: TimeSpan) -> Timestamp {
    Timestamp::from_millis(at.as_millis().saturating_add(by.as_millis()))
}

fn sum(one: TimeSpan, other: TimeSpan) -> TimeSpan {
    TimeSpan::from_millis(one.as_millis().saturating_add(other.as_millis()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Count, TimeLimit};

    fn minutes(minutes: i64) -> TimeSpan {
        TimeSpan::from_mins(minutes)
    }

    #[test]
    fn the_delay_includes_all_limits_and_the_delay_of_the_sources() {
        let first = Rule::new("first", Outcome::emit("one", "a").at("a"))
            .event(Pattern::one("a").kind("a"))
            .event(Pattern::many("b", Count::at_least(2)).kind("b"))
            .event(Pattern::one("c").kind("c"))
            .event(Pattern::none("d").kind("d"))
            .time(TimeLimit::new("a", "b", minutes(5)))
            .time(TimeLimit::new("c", "b", minutes(9)).min(minutes(-2)))
            .time(TimeLimit::new("c", "d", minutes(10)))
            .time(TimeLimit::new("a", "d", minutes(30)));
        let second = Rule::new("second", Outcome::emit("two", "e").at("e"))
            .event(Pattern::one("e").kind("e"))
            .event(Pattern::one("one").kind("one"))
            .time(TimeLimit::new("one", "e", minutes(20)).min(minutes(3)));
        let mut delays = Delays::default();
        delays.add_rule(&first);
        delays.add_rule(&second);
        assert_eq!(delays.kinds["one"], minutes(17));
        assert_eq!(delays.kinds["two"], minutes(14));
    }
}
