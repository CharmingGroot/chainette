use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chainette::{Event, Report, Value};

use crate::case::{Case, Fault};

/// Events that a method assigns to one cause.
pub struct Group {
    pub events: BTreeSet<String>,
    /// The locations of the possible causes, sorted by rank.
    pub causes: Vec<String>,
    /// The number of locations with the highest rank.
    pub tied: usize,
    /// Whether the method found no cause, so that the location of the event is used.
    pub is_unexplained: bool,
}

impl Group {
    fn shared(&self, fault: &Fault) -> usize {
        let events = fault.events.iter();
        events.filter(|id| self.events.contains(*id)).count()
    }
}

/// Returns the incidents of a report. Each event without an incident forms a group of its own,
/// because the report lists it as unexplained.
pub fn incidents(case: &Case, report: &Report) -> Vec<Group> {
    let input: BTreeSet<&str> = case.events.iter().map(Event::id).collect();
    let mut groups: Vec<Group> = Vec::new();
    groups.extend(report.incidents().iter().map(|incident| {
        let selected = incident.selected();
        let ids = selected.iter().map(|cause| cause.id());
        let ids = ids.chain(incident.events().iter().map(String::as_str));
        let causes = incident.causes().iter().map(|cause| cause.entity());
        let tied = selected.iter().map(|cause| case.location(cause.entity()));
        Group {
            events: ids
                .filter(|id| input.contains(id))
                .map(str::to_owned)
                .collect(),
            causes: distinct(causes.map(|entity| case.location(entity))),
            tied: distinct(tied).len(),
            is_unexplained: false,
        }
    }));
    let grouped: BTreeSet<&String> = groups.iter().flat_map(|group| &group.events).collect();
    let events = case.events.iter();
    let single = events.filter(|event| !grouped.contains(&event.id().to_owned()));
    let single: Vec<Group> = single
        .map(|event| Group {
            events: BTreeSet::from([event.id().to_owned()]),
            causes: vec![case.location(event.entity()).to_owned()],
            tied: 1,
            is_unexplained: true,
        })
        .collect();
    groups.extend(single);
    groups
}

/// Replaces the causes of each group by the location of its first event.
pub fn first_events(case: &Case, groups: &[Group]) -> Vec<Group> {
    let groups = groups.iter().map(|group| {
        let mut events = case.events.iter();
        let first = events.find(|event| group.events.contains(event.id()));
        let causes = distinct(first.map(|event| case.location(event.entity())));
        Group {
            events: group.events.clone(),
            tied: causes.len(),
            causes,
            is_unexplained: group.is_unexplained,
        }
    });
    groups.collect()
}

/// Returns groups of events in which the time between two consecutive events does not exceed
/// `gap` milliseconds. The cause is the location of the first event.
pub fn by_time(case: &Case, ignored: &BTreeSet<&str>, gap: i64) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut last = None;
    let events = case.events.iter();
    for event in events.filter(|event| !ignored.contains(event.kind())) {
        let at = event.at().as_millis();
        let is_new = last.is_none_or(|last| at - last > gap);
        last = Some(at);
        if is_new {
            groups.push(Group {
                events: BTreeSet::new(),
                causes: vec![case.location(event.entity()).to_owned()],
                tied: 1,
                is_unexplained: false,
            });
        }
        if let Some(group) = groups.last_mut() {
            group.events.insert(event.id().to_owned());
        }
    }
    groups
}

/// Returns the incident that the report lists first. It does not depend on the known fault.
pub fn first_incident(groups: &[Group]) -> Option<&Group> {
    groups.first().filter(|group| !group.is_unexplained)
}

/// Returns the incident that the report lists first, or the first unexplained event if the report
/// has no incident.
pub fn first_result<'a>(groups: &'a [Group], report: &Report) -> Option<&'a Group> {
    let unexplained = report.unexplained().first();
    let is_result = |group: &&Group| {
        !group.is_unexplained || unexplained.is_some_and(|id| group.events.contains(id))
    };
    groups.iter().find(is_result)
}

/// Returns the location of the earliest of the events. The first of several events at the same time
/// is used.
pub fn earliest<'a>(case: &Case, events: impl IntoIterator<Item = &'a Event>) -> Group {
    let first = events.into_iter().min_by_key(|event| event.at());
    alone(first.map(|event| case.location(event.entity())))
}

/// Returns the location with the most events. The first of several locations with the same number is
/// used.
pub fn most_events<'a>(case: &Case, events: impl IntoIterator<Item = &'a Event>) -> Group {
    let mut numbers: Vec<(&str, usize)> = Vec::new();
    for event in events {
        let location = case.location(event.entity());
        match numbers.iter_mut().find(|(name, _)| *name == location) {
            Some((_, number)) => *number += 1,
            None => numbers.push((location, 1)),
        }
    }
    let most = numbers.iter().min_by_key(|(_, number)| Reverse(*number));
    alone(most.map(|(location, _)| *location))
}

/// Returns the location of the first event.
pub fn first_event(case: &Case) -> Group {
    alone(
        case.events
            .first()
            .map(|event| case.location(event.entity())),
    )
}

/// Returns the location with the event that has the largest value.
pub fn largest_change(case: &Case, value: &str) -> Group {
    largest(case, value, |all, one| all.max(one))
}

/// Returns the location with the largest total weight of its events. The weight of an event is
/// log2(1 + value), as in the key `weights` of a rule file.
pub fn largest_weight(case: &Case, value: &str) -> Group {
    largest(case, value, |all, one| all + (1.0 + one).log2())
}

fn largest(case: &Case, value: &str, add: impl Fn(f64, f64) -> f64) -> Group {
    let mut totals: BTreeMap<&str, f64> = BTreeMap::new();
    for event in &case.events {
        if let Some(Value::Number(number)) = event.value(value) {
            let total = totals.entry(case.location(event.entity())).or_default();
            *total = add(*total, number.get().max(0.0));
        }
    }
    let largest = totals.values().copied().fold(0.0, f64::max);
    let equal = totals.iter().filter(|(_, total)| **total >= largest);
    alone(equal.map(|(location, _)| *location))
}

/// Returns a result that consists only of equal causes.
fn alone<'a>(locations: impl IntoIterator<Item = &'a str>) -> Group {
    let causes = distinct(locations);
    Group {
        events: BTreeSet::new(),
        tied: causes.len(),
        causes,
        is_unexplained: false,
    }
}

/// Returns the group with the most events of the fault. If several groups have the same number,
/// the group with the earliest event is returned.
pub fn group_of<'a>(fault: &Fault, groups: &'a [Group]) -> Option<&'a Group> {
    let groups = groups.iter().filter(|group| group.shared(fault) > 0);
    groups.max_by_key(|group| (group.shared(fault), Reverse(group.events.first())))
}

fn distinct<'a>(locations: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for location in locations {
        if !found.iter().any(|other| other == location) {
            found.push(location.to_owned());
        }
    }
    found
}

/// The number of faults with a correct cause.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Hits {
    /// The faults with at least one event.
    pub faults: u64,
    /// The faults for which each selected cause is correct.
    pub first: u64,
    /// The faults for which only some of the selected causes are correct.
    pub tied: u64,
    /// The faults with a correct cause among the first three locations.
    pub first_three: u64,
    /// The faults in `first` for which the method found no cause and the location of the event
    /// is correct.
    pub unexplained: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Score {
    pub all: Hits,
    pub kinds: BTreeMap<String, Hits>,
    pub without_events: u64,
    /// The pairs of events in the same group and with the same fault.
    pub correct_pairs: u64,
    pub group_pairs: u64,
    pub fault_pairs: u64,
}

impl Score {
    pub fn new(case: &Case, groups: &[Group]) -> Self {
        let mut score = Self {
            group_pairs: groups.iter().map(|group| pairs(group.events.len())).sum(),
            ..Self::default()
        };
        for fault in &case.faults {
            if fault.events.is_empty() {
                score.without_events += 1;
                continue;
            }
            score.fault_pairs += pairs(fault.events.len());
            let shared = groups.iter().map(|group| pairs(group.shared(fault)));
            score.correct_pairs += shared.sum::<u64>();
            let hits = Hits::new(fault, group_of(fault, groups));
            score.all.add(hits);
            let kind = score.kinds.entry(fault.kind.clone()).or_default();
            kind.add(hits);
        }
        score
    }

    /// Compares each fault with the same group. A fault without events is included.
    pub fn of_one(case: &Case, group: Option<&Group>) -> Self {
        let mut score = Self::default();
        for fault in &case.faults {
            let hits = Hits::new(fault, group);
            score.all.add(hits);
            let kind = score.kinds.entry(fault.kind.clone()).or_default();
            kind.add(hits);
        }
        score
    }

    pub fn add(&mut self, other: &Self) {
        self.all.add(other.all);
        for (kind, hits) in &other.kinds {
            self.kinds.entry(kind.clone()).or_default().add(*hits);
        }
        self.without_events += other.without_events;
        self.correct_pairs += other.correct_pairs;
        self.group_pairs += other.group_pairs;
        self.fault_pairs += other.fault_pairs;
    }

    /// Returns the harmonic mean of the precision and the recall of the pairs.
    pub fn f1(&self) -> f64 {
        ratio(2 * self.correct_pairs, self.group_pairs + self.fault_pairs)
    }
}

impl Hits {
    pub fn new(fault: &Fault, group: Option<&Group>) -> Self {
        let causes = group.map_or(&[][..], |group| &group.causes);
        let selected = &causes[..group.map_or(0, |group| group.tied)];
        let is_correct = |cause: &String| fault.locations.contains(cause);
        let is_first = !selected.is_empty() && selected.iter().all(is_correct);
        Self {
            faults: 1,
            first: is_first.into(),
            tied: (!is_first && selected.iter().any(is_correct)).into(),
            first_three: causes.iter().take(3).any(is_correct).into(),
            unexplained: (is_first && group.is_some_and(|group| group.is_unexplained)).into(),
        }
    }

    pub fn add(&mut self, other: Self) {
        self.faults += other.faults;
        self.first += other.first;
        self.tied += other.tied;
        self.first_three += other.first_three;
        self.unexplained += other.unexplained;
    }
}

fn pairs(events: usize) -> u64 {
    let events = events as u64;
    events * events.saturating_sub(1) / 2
}

pub fn ratio(part: u64, all: u64) -> f64 {
    if all == 0 {
        return 0.0;
    }
    part as f64 / all as f64
}

#[cfg(test)]
mod tests {
    use chainette::{Correlator, Number, RuleSet, Timestamp, Topology};

    use super::*;

    fn case() -> Case {
        let events = [
            ("e1", "p", 0),
            ("e2", "b", 1),
            ("e3", "c", 2),
            ("e4", "c", 9),
        ];
        let events = events.map(|(id, entity, second)| {
            Event::new(id, "alarm", entity, Timestamp::from_millis(second * 1000))
        });
        Case {
            topology: Topology::default(),
            events: events.to_vec(),
            faults: Vec::new(),
            locations: BTreeMap::from([("p".to_owned(), "a".to_owned())]),
        }
    }

    fn fault(events: &[&str], locations: &[&str]) -> Fault {
        Fault {
            kind: "test".to_owned(),
            events: events.iter().map(|&id| id.to_owned()).collect(),
            locations: locations.iter().map(|&name| name.to_owned()).collect(),
        }
    }

    fn group(events: &[&str], causes: &[&str], tied: usize) -> Group {
        Group {
            events: events.iter().map(|&id| id.to_owned()).collect(),
            causes: causes.iter().map(|&name| name.to_owned()).collect(),
            tied,
            is_unexplained: false,
        }
    }

    #[test]
    fn simple_methods_do_not_depend_on_the_fault() {
        let with_sizes = |sizes: &[f64]| {
            let mut case = case();
            let events = case.events.into_iter().zip(sizes);
            let events =
                events.map(|(event, &size)| event.with_value("size", Number::new(size).unwrap()));
            case.events = events.collect();
            case
        };
        let causes = |group: Group| (group.causes.join(" "), group.tied);
        let one = |name: &str| (name.to_owned(), 1);
        let case = with_sizes(&[2.0, 5.0, 3.0, 3.0]);
        assert_eq!(causes(first_event(&case)), one("a"));
        assert_eq!(causes(largest_change(&case, "size")), one("b"));
        let case = with_sizes(&[2.0, 7.0, 3.0, 3.0]);
        assert_eq!(causes(largest_weight(&case, "size")), one("c"));
        let case = with_sizes(&[3.0, 1.0, 3.0]);
        assert_eq!(causes(largest_weight(&case, "size")), ("a c".to_owned(), 2));
        let case = with_sizes(&[]);
        assert_eq!(causes(first_event(&case)), (String::new(), 0));
        assert_eq!(causes(largest_change(&case, "size")), (String::new(), 0));
    }

    #[test]
    fn the_first_result_is_an_incident_or_an_unexplained_event() {
        let rules = "
context: [note]
rules:
  - id: cause
    events: [{ as: c, kind: cause }, { as: e, kind: effect }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 1m }]
    cause: c
";
        let result = |events: &[(&str, &str)]| {
            let events = (0..).zip(events).map(|(second, (kind, entity))| {
                let at = Timestamp::from_millis(second * 1000);
                Event::new(format!("e{second}"), *kind, *entity, at)
            });
            let mut case = case();
            case.events = events.collect();
            let correlator =
                Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
            let as_of = Timestamp::from_millis(3_600_000);
            let report = correlator.unwrap().run(case.events.iter().cloned(), as_of);
            let report = report.unwrap();
            let groups = incidents(&case, &report);
            first_result(&groups, &report).map(|group| group.causes.join(" "))
        };
        let (note, single) = (("note", "x"), ("effect", "y"));
        let incident = [note, single, ("cause", "z"), ("effect", "z")];
        assert_eq!(result(&incident).as_deref(), Some("z"));
        assert_eq!(result(&incident[..2]).as_deref(), Some("y"));
        assert_eq!(result(&incident[..1]), None);
    }

    #[test]
    fn events_with_equal_times_or_numbers_are_used_in_the_given_order() {
        let mut case = case();
        let at = |event: Event, second| {
            Event::new(
                event.id(),
                "alarm",
                event.entity(),
                Timestamp::from_millis(second),
            )
        };
        let events: Vec<Event> = std::mem::take(&mut case.events);
        let events: Vec<Event> = events.into_iter().map(|event| at(event, 5)).collect();
        assert_eq!(earliest(&case, &events).causes, ["a"]);
        assert_eq!(earliest(&case, events.iter().rev()).causes, ["c"]);
        assert_eq!(most_events(&case, &events).causes, ["c"]);
        assert_eq!(most_events(&case, &events[..3]).causes, ["a"]);
        assert_eq!(most_events(&case, []).tied, 0);
    }

    #[test]
    fn one_result_is_compared_with_faults_without_events() {
        let mut case = case();
        case.faults = vec![fault(&[], &["a"]), fault(&["e1"], &["b"])];
        let all = |group: Option<&Group>| {
            let all = Score::of_one(&case, group).all;
            (all.faults, all.first)
        };
        assert_eq!(all(Some(&group(&[], &["a"], 1))), (2, 1));
        assert_eq!(all(None), (2, 0));
        let mut groups = vec![group(&["e4"], &["c"], 1), group(&["e1"], &["a"], 1)];
        assert_eq!(first_incident(&groups).unwrap().causes, ["c"]);
        groups[0].is_unexplained = true;
        assert!(first_incident(&groups).is_none());
    }

    #[test]
    fn a_tie_is_correct_only_if_all_selected_causes_are_correct() {
        let hits = |causes: &[&str], tied, correct: &[&str]| {
            let group = group(&["e1"], causes, tied);
            let hits = Hits::new(&fault(&["e1"], correct), Some(&group));
            assert_eq!(hits.unexplained, 0);
            (hits.first, hits.tied, hits.first_three)
        };
        assert_eq!(hits(&["a", "b"], 1, &["a"]), (1, 0, 1));
        assert_eq!(hits(&["a", "b"], 2, &["a"]), (0, 1, 1));
        assert_eq!(hits(&["a", "b"], 2, &["a", "b"]), (1, 0, 1));
        assert_eq!(hits(&["a", "b", "c", "d"], 1, &["c"]), (0, 0, 1));
        assert_eq!(hits(&["a", "b", "c", "d"], 1, &["d"]), (0, 0, 0));
        let mut single = group(&["e1"], &["a"], 1);
        single.is_unexplained = true;
        assert_eq!(
            Hits::new(&fault(&["e1"], &["a"]), Some(&single)).unexplained,
            1
        );
        assert_eq!(
            Hits::new(&fault(&["e1"], &["b"]), Some(&single)).unexplained,
            0
        );
        let missing = Hits::new(&fault(&["e1"], &["a"]), None);
        assert_eq!(
            (missing.faults, missing.first, missing.first_three),
            (1, 0, 0)
        );
    }

    #[test]
    fn the_score_counts_faults_and_pairs() {
        let mut case = case();
        case.faults = vec![
            fault(&["e1", "e2", "e3"], &["a"]),
            fault(&["e4"], &["c"]),
            fault(&[], &["b"]),
        ];
        let groups = [
            group(&["e1", "e2"], &["a"], 1),
            group(&["e3", "e4"], &["b"], 1),
        ];
        let score = Score::new(&case, &groups);
        assert_eq!(
            (score.all.faults, score.all.first, score.without_events),
            (2, 1, 1)
        );
        let pairs = (score.correct_pairs, score.group_pairs, score.fault_pairs);
        assert_eq!(pairs, (1, 2, 3));
        assert!((score.f1() - 0.4).abs() < 1e-9);
        let mut sum = score.clone();
        sum.add(&score);
        assert_eq!(
            (sum.all.faults, sum.kinds["test"].first, sum.fault_pairs),
            (4, 2, 6)
        );
    }

    #[test]
    fn the_group_with_the_earliest_event_is_used_if_the_numbers_are_equal() {
        let groups = [group(&["e3"], &["c"], 1), group(&["e1"], &["a"], 1)];
        let best = group_of(&fault(&["e1", "e3"], &["a"]), &groups);
        assert_eq!(best.unwrap().causes, ["a"]);
    }

    #[test]
    fn the_baselines_use_the_location_of_the_first_event() {
        let case = case();
        let groups = first_events(&case, &[group(&["e2", "e1"], &["x", "y"], 2)]);
        assert_eq!(
            (groups[0].causes.as_slice(), groups[0].tied),
            (&["a".to_owned()][..], 1)
        );
        let sizes = |gap| {
            let groups = by_time(&case, &BTreeSet::new(), gap);
            let groups = groups
                .iter()
                .map(|group| (group.events.len(), group.causes[0].clone()));
            groups.collect::<Vec<_>>()
        };
        assert_eq!(sizes(6999), [(3, "a".to_owned()), (1, "c".to_owned())]);
        assert_eq!(sizes(7000), [(4, "a".to_owned())]);
        assert!(by_time(&case, &BTreeSet::from(["alarm"]), 7000).is_empty());
    }
}
