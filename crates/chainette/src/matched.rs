use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

/// The indices of the events that a match contains for a pattern, sorted by time.
///
/// Several matches can refer to parts of one list, so that the memory for `n` matches with the
/// same events does not grow with the square of `n`.
#[derive(Debug, Clone)]
pub(crate) struct Matched {
    list: Arc<[usize]>,
    range: Range<usize>,
    /// The sorted positions within the range that are not part of the match.
    without: Vec<usize>,
    is_shared: bool,
}

impl Matched {
    /// Creates a part of a list that other matches use as well.
    pub(crate) fn part_of(list: &Arc<[usize]>, range: Range<usize>, without: Vec<usize>) -> Self {
        Self {
            list: Arc::clone(list),
            range,
            without,
            is_shared: true,
        }
    }

    /// Returns `true` if other matches can use the same list.
    pub(crate) fn is_shared(&self) -> bool {
        self.is_shared
    }

    pub(crate) fn len(&self) -> usize {
        self.range.len() - self.without.len()
    }

    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = usize> {
        let positions = self.range.clone();
        let positions = positions.filter(|position| self.without.binary_search(position).is_err());
        positions.map(|position| self.list[position])
    }

    pub(crate) fn first(&self) -> Option<usize> {
        self.iter().next()
    }

    pub(crate) fn last(&self) -> Option<usize> {
        self.iter().next_back()
    }

    pub(crate) fn contains(&self, event: usize) -> bool {
        self.iter().any(|one| one == event)
    }

    /// Returns the parts of the list that contain exactly the events of the match.
    fn ranges(&self) -> impl Iterator<Item = Range<usize>> {
        let ends = self.without.iter().copied().chain([self.range.end]);
        let mut start = self.range.start;
        let ranges = ends.map(move |end| {
            let range = start..end;
            start = end + 1;
            range
        });
        ranges.filter(|range| !range.is_empty())
    }

    fn slices(&self) -> impl Iterator<Item = &[usize]> {
        self.ranges().map(|range| &self.list[range])
    }
}

impl From<Vec<usize>> for Matched {
    fn from(events: Vec<usize>) -> Self {
        Self {
            range: 0..events.len(),
            list: events.into(),
            without: Vec::new(),
            is_shared: false,
        }
    }
}

/// Compares the events of both matches. Common parts of one list are not compared.
impl Ord for Matched {
    fn cmp(&self, other: &Self) -> Ordering {
        let (mut ones, mut others) = (self.slices(), other.slices());
        let (mut one, mut other): (&[usize], &[usize]) = (&[], &[]);
        loop {
            if one.is_empty() {
                one = ones.next().unwrap_or_default();
            }
            if other.is_empty() {
                other = others.next().unwrap_or_default();
            }
            let length = one.len().min(other.len());
            if length == 0 {
                return one.len().cmp(&other.len());
            }
            let (compared, rest) = one.split_at(length);
            let (with, other_rest) = other.split_at(length);
            if !std::ptr::eq(compared, with) {
                let order = compared.cmp(with);
                if order.is_ne() {
                    return order;
                }
            }
            (one, other) = (rest, other_rest);
        }
    }
}

impl PartialOrd for Matched {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Matched {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.cmp(other).is_eq()
    }
}

impl Eq for Matched {}

/// Returns the events of all patterns.
pub(crate) fn all(of: &[Matched]) -> impl Iterator<Item = usize> {
    of.iter().flat_map(Matched::iter)
}

/// Returns `true` if both matches contain the same events, regardless of the patterns.
pub(crate) fn has_same_events(one: &[Matched], other: &[Matched]) -> bool {
    let number = |of: &[Matched]| of.iter().map(Matched::len).sum::<usize>();
    if number(one) != number(other) {
        return false;
    }
    let sorted = |of: &[Matched]| {
        let mut events: Vec<usize> = all(of).collect();
        events.sort_unstable();
        events
    };
    one == other || sorted(one) == sorted(other)
}

/// Returns the address of the list, which identifies it as long as the list exists.
fn address(list: &Arc<[usize]>) -> *const usize {
    list.as_ptr()
}

/// Visits the events of several matches. An event of a shared list is visited once.
#[derive(Default)]
pub(crate) struct Visited {
    /// For each list, the next position that can be unvisited. The list is included, so that its
    /// address remains unique.
    lists: BTreeMap<*const usize, (Arc<[usize]>, Vec<usize>)>,
}

impl Visited {
    pub(crate) fn visit(&mut self, of: &Matched, mut take: impl FnMut(usize)) {
        if !of.is_shared {
            of.iter().for_each(take);
            return;
        }
        let new = || (Arc::clone(&of.list), (0..=of.list.len()).collect());
        let (_, next) = self.lists.entry(address(&of.list)).or_insert_with(new);
        let mut position = unvisited(next, of.range.start);
        while position < of.range.end {
            if of.without.binary_search(&position).is_err() {
                take(of.list[position]);
                next[position] = position + 1;
            }
            position = unvisited(next, position + 1);
        }
    }
}

/// Returns the first unvisited position from `position` on, and shortens the path to it.
fn unvisited(next: &mut [usize], position: usize) -> usize {
    let mut found = position;
    while next[found] != found {
        found = next[found];
    }
    let mut passed = position;
    while next[passed] != found {
        passed = std::mem::replace(&mut next[passed], found);
    }
    found
}

/// Finds the last event of a match that satisfies a condition.
#[derive(Default)]
pub(crate) struct LastWith {
    /// For each list, the number of positions up to the last event that satisfies the condition.
    lists: BTreeMap<*const usize, (Arc<[usize]>, Vec<usize>)>,
}

impl LastWith {
    /// `accepts` must be the same condition in each call.
    pub(crate) fn find(&mut self, of: &Matched, accepts: impl Fn(usize) -> bool) -> Option<usize> {
        if !of.is_shared {
            return of.iter().rev().find(|&event| accepts(event));
        }
        let new = || {
            let events = of.list.iter().enumerate();
            let last = events.scan(0, |last, (position, &event)| {
                if accepts(event) {
                    *last = position + 1;
                }
                Some(*last)
            });
            (Arc::clone(&of.list), last.collect())
        };
        let (_, last) = self.lists.entry(address(&of.list)).or_insert_with(new);
        let mut end = of.range.end;
        loop {
            let position = last[end.checked_sub(1)?].checked_sub(1)?;
            if position < of.range.start {
                return None;
            }
            if of.without.binary_search(&position).is_err() {
                return Some(of.list[position]);
            }
            end = position;
        }
    }
}

/// Divides the parts of shared lists into common parts. A list with `n` events has less than `n`
/// parts with several events, and each range consists of few parts.
#[derive(Default)]
pub(crate) struct Parts {
    /// The number of the first part of each list.
    lists: BTreeMap<*const usize, usize>,
}

/// A part of a shared list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    Event(usize),
    /// The number of a part with several events.
    Several(usize),
}

impl Parts {
    /// Returns the parts of a match with a shared list. `add` receives the two halves of each new
    /// part with several events and returns the number of the part. The numbers must be
    /// consecutive.
    pub(crate) fn of(
        &mut self,
        of: &Matched,
        mut add: impl FnMut([Part; 2]) -> usize,
    ) -> BTreeSet<Part> {
        let length = of.list.len();
        let part = |first: usize, position: usize| match position.checked_sub(length) {
            Some(position) => Part::Event(of.list[position]),
            None => Part::Several(first + (length - 1 - position)),
        };
        let first = *self.lists.entry(address(&of.list)).or_insert_with(|| {
            let mut first = None;
            for position in (1..length).rev() {
                let of_first = first.unwrap_or_default();
                let halves = [2 * position, 2 * position + 1];
                let number = add(halves.map(|half| part(of_first, half)));
                first.get_or_insert(number);
            }
            first.unwrap_or_default()
        });
        let mut parts = BTreeSet::new();
        for range in of.ranges() {
            let (mut start, mut end) = (range.start + length, range.end + length);
            while start < end {
                if start % 2 == 1 {
                    parts.insert(part(first, start));
                    start += 1;
                }
                if end % 2 == 1 {
                    end -= 1;
                    parts.insert(part(first, end));
                }
                start /= 2;
                end /= 2;
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists() -> (Vec<Matched>, Vec<Vec<usize>>) {
        let list: Arc<[usize]> = [4, 2, 9, 7, 5, 11, 3].into();
        let mut parts = Vec::new();
        for start in 0..=list.len() {
            for end in start..=list.len() {
                for removed in 0..1 << (end - start) {
                    let without =
                        (start..end).filter(|position| removed >> (position - start) & 1 == 1);
                    parts.push(Matched::part_of(&list, start..end, without.collect()));
                }
            }
        }
        let events = parts.iter().map(|part| part.iter().collect()).collect();
        (parts, events)
    }

    #[test]
    fn a_part_of_a_list_is_equal_to_its_events() {
        let (parts, events) = lists();
        for (part, events) in parts.iter().zip(&events) {
            let copy = Matched::from(events.clone());
            assert_eq!(*part, copy);
            assert_eq!(part.len(), events.len());
            assert_eq!(part.first(), events.first().copied());
            assert_eq!(part.last(), events.last().copied());
        }
        let all_events = events.clone();
        for (part, events) in parts.iter().zip(&events).step_by(3) {
            for (other, other_events) in parts.iter().zip(&all_events) {
                assert_eq!(part.cmp(other), events.cmp(other_events));
                let sorted = |events: &[usize]| events.iter().copied().collect::<BTreeSet<_>>();
                let is_same = sorted(events) == sorted(other_events);
                let [one, other] = [part, other].map(|part| [part.clone()]);
                assert_eq!(has_same_events(&one, &other), is_same);
            }
        }
    }

    #[test]
    fn the_last_event_with_a_condition_is_found_in_each_part() {
        let (parts, events) = lists();
        let mut last = LastWith::default();
        let accepts = |event: usize| event % 2 == 1;
        for (part, events) in parts.iter().zip(&events) {
            let expected = events.iter().copied().rfind(|&event| accepts(event));
            assert_eq!(last.find(part, accepts), expected);
        }
    }

    #[test]
    fn each_event_of_a_list_is_visited_once() {
        let (parts, events) = lists();
        for step in [1, 7, 50] {
            let (mut visited, mut found) = (Visited::default(), Vec::new());
            let mut expected = BTreeSet::new();
            for (part, events) in parts.iter().zip(&events).rev().step_by(step) {
                visited.visit(part, |event| found.push(event));
                expected.extend(events.iter().copied());
                assert_eq!(found.iter().copied().collect::<BTreeSet<_>>(), expected);
                assert_eq!(found.len(), expected.len());
            }
        }
    }

    #[test]
    fn the_common_parts_contain_the_events_of_each_match() {
        fn collect(part: Part, halves: &[[Part; 2]], found: &mut Vec<usize>) {
            match part {
                Part::Event(event) => found.push(event),
                Part::Several(number) => {
                    for half in halves[number - 100] {
                        collect(half, halves, found);
                    }
                }
            }
        }
        let (matches, events) = lists();
        let mut halves = Vec::new();
        let mut parts = Parts::default();
        for (of, events) in matches.iter().zip(events) {
            let parts = parts.of(of, |of_part| {
                halves.push(of_part);
                99 + halves.len()
            });
            let mut found = Vec::new();
            for part in parts {
                collect(part, &halves, &mut found);
            }
            found.sort_unstable();
            let mut events = events;
            events.sort_unstable();
            assert_eq!(found, events);
        }
        assert_eq!(halves.len(), 6);
    }
}
