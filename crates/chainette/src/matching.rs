use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::binary_heap::PeekMut;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::ops::{ControlFlow, Deref, Range};
use std::rc::Rc;
use std::slice;
use std::sync::Arc;

use crate::budget::Budget;
use crate::delay::Delays;
use crate::indexed::{Column, IndexedEvents};
use crate::matched::{self, Matched};
use crate::rules::{Period, Share};
use crate::select::Selection;
use crate::{
    Count, Event, EventSum, EventValue, Field, Functions, Number, Operator, Pattern, Quantity,
    Relation, Rule, TimeLimit, TimeSpan, Timestamp, Tolerance, Topology, Value,
};

/// Values excluded from [`Relation::Same`] and [`Relation::Shared`], by field.
pub(crate) type Ignored = BTreeMap<Field, BTreeSet<Value>>;

/// The settings for the evaluation of a rule.
#[derive(Clone, Copy)]
pub(crate) struct Settings<'a> {
    pub(crate) ignored: &'a Ignored,
    pub(crate) functions: &'a Functions,
    pub(crate) topology: &'a Topology,
    pub(crate) delays: &'a Delays,
    /// The time up to which the events are complete.
    pub(crate) as_of: Timestamp,
    pub(crate) budget: &'a Budget,
}

impl Settings<'_> {
    fn at_end_of_time(self) -> Self {
        Self {
            as_of: Timestamp::from_millis(i64::MAX),
            ..self
        }
    }
}

/// A set of events that satisfies a rule.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Match {
    /// The time at which all conditions were satisfied.
    pub(crate) at: Timestamp,
    /// The events for each pattern.
    pub(crate) events: Vec<Matched>,
}

/// Returns the values of a field. Tags and groups can have several values.
pub(crate) fn values(event: &Event, field: &Field, topology: &Topology) -> BTreeSet<Value> {
    match field {
        Field::Entity => BTreeSet::from([event.entity().into()]),
        Field::Kind => BTreeSet::from([event.kind().into()]),
        Field::Tag => event.tags().iter().map(|tag| tag.as_str().into()).collect(),
        Field::Group(kind) => topology
            .groups_of(event.entity(), kind)
            .map(Value::from)
            .collect(),
        Field::Value(name) => event.value(name).into_iter().cloned().collect(),
    }
}

/// Returns all matches of the rule. The order depends only on the order of `events`.
/// The result is incomplete if the budget is exceeded.
pub(crate) fn matches(
    rule: &Rule,
    events: &IndexedEvents,
    settings: Settings<'_>,
) -> BTreeSet<Match> {
    Search::new(rule, events, &[], settings).matches()
}

/// Returns the result of [`matches`] and the matches that are undecided at the time of the
/// evaluation. Undecided matches are found if no other events occur.
fn decided_and_undecided_matches(
    rule: &Rule,
    events: &IndexedEvents,
    settings: Settings<'_>,
) -> (BTreeSet<Match>, BTreeSet<Match>) {
    let search = Search::new(rule, events, &[], settings);
    let decided = search.matches();
    if !can_be_undecided(rule) {
        return (decided, BTreeSet::new());
    }
    let mut undecided = search.at_end_of_time(settings).matches();
    undecided.retain(|one| !decided.contains(one));
    (decided, undecided)
}

/// The result of a rule for the existing events.
pub(crate) struct Evaluated {
    pub(crate) decided: BTreeSet<Match>,
    pub(crate) undecided: BTreeSet<Match>,
    pub(crate) silent: Vec<SilentMatch>,
}

/// Evaluates the rule. If the rule exceeds the limit for the comparisons, the error is a minimum
/// for the number of comparisons that it requires.
pub(crate) fn evaluate(
    rule: &Rule,
    events: &IndexedEvents,
    settings: Settings<'_>,
) -> Result<Evaluated, u64> {
    let budget = settings.budget;
    let (decided, undecided) = decided_and_undecided_matches(rule, events, settings);
    let silent = silent_matches(rule, events, &decided, settings);
    if budget.is_exceeded() {
        let required = required_comparisons(rule, events, settings);
        return Err(required.max(budget.used()));
    }
    Ok(Evaluated {
        decided,
        undecided,
        silent,
    })
}

/// Returns `true` if later events can change the matches of the rule.
fn can_be_undecided(rule: &Rule) -> bool {
    let has_sum = |relation: &Relation| matches!(relation, Relation::Sum { .. });
    rule.relations.iter().any(has_sum)
        || rule
            .patterns
            .iter()
            .any(|pattern| pattern.quantity == Quantity::None || compares_with_peers(pattern))
}

fn compares_with_peers(pattern: &Pattern) -> bool {
    pattern.limits.iter().any(|limit| limit.peers.is_some())
}

/// The operator, the number of the other event and the tolerance of a compared sum.
type Compared<'a> = (Operator, &'a EventValue, Option<Tolerance>);

/// Returns the relations that compare a sum of the pattern.
fn sums_of<'a>(
    rule: &'a Rule,
    pattern: &'a Pattern,
) -> impl Iterator<Item = (&'a EventSum, Compared<'a>)> {
    rule.relations.iter().filter_map(|relation| match relation {
        Relation::Sum {
            first,
            operator,
            second,
            tolerance,
        } if first.of == pattern.name => Some((first, (*operator, second, *tolerance))),
        _ => None,
    })
}

/// Returns a minimum for the number of comparisons that [`decided_and_undecided_matches`]
/// requires.
///
/// The comparisons for the last event of a match are only counted, which requires less time
/// than an evaluation. For the decided and for the undecided matches, the limit of the
/// budget applies to the other comparisons, which are evaluated.
fn required_comparisons(rule: &Rule, events: &IndexedEvents, settings: Settings<'_>) -> u64 {
    let required = |settings: Settings<'_>| {
        let budget = Budget::new(settings.budget.limit());
        let settings = Settings {
            budget: &budget,
            ..settings
        };
        let search = Search::new(rule, events, &[], settings);
        if !search.is_possible() {
            return 0;
        }
        search.required(0, &mut vec![None; rule.patterns.len()])
    };
    let decided = required(settings);
    if can_be_undecided(rule) {
        decided.saturating_add(required(settings.at_end_of_time()))
    } else {
        decided
    }
}

/// The events and the settings for [`first_match`].
pub(crate) struct Given<'a> {
    pub(crate) events: &'a IndexedEvents,
    /// The assumed causes of a silent pattern. Their indices follow the indices of the events.
    pub(crate) assumed: &'a [Event],
    pub(crate) settings: Settings<'a>,
}

/// Returns a match that contains each event of `wanted`, which lists the index of
/// the event and the name of its pattern.
pub(crate) fn first_match(
    rule: &Rule,
    given: &Given<'_>,
    wanted: &[(usize, &str)],
) -> Option<Match> {
    first_match_where(rule, given, wanted, |_| true)
}

/// Returns the first result of [`first_match`] for which `accepts` returns `true`.
pub(crate) fn first_match_where(
    rule: &Rule,
    given: &Given<'_>,
    wanted: &[(usize, &str)],
    accepts: impl Fn(&Match) -> bool,
) -> Option<Match> {
    let Given {
        events,
        assumed,
        settings,
    } = *given;
    let mut search = Search::new(rule, events, assumed, settings);
    for &(event, name) in wanted {
        let pattern = search.position(name)?;
        if search.is_single(pattern) {
            search.candidates[pattern].retain(|candidate| candidate.index == event);
            search.positions[pattern] = search.positions_of(pattern);
        }
    }
    if !search.is_possible() {
        return None;
    }
    let mut first = None;
    let mut take = |one: Match| {
        let is_wanted = wanted.iter().all(|&(event, name)| {
            let pattern = search.position(name);
            pattern.is_some_and(|pattern| one.events[pattern].contains(event))
        });
        if is_wanted && accepts(&one) {
            first = Some(one);
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    };
    let silent = rule.patterns.iter().position(|pattern| pattern.silent);
    match silent.filter(|_| !assumed.is_empty()) {
        None => {
            let _ = search.bind(&mut vec![None; rule.patterns.len()], &mut take);
        }
        Some(silent) => {
            for cause in &search.candidates[silent] {
                let mut bound = vec![None; rule.patterns.len()];
                bound[silent] = Some(cause);
                if search.bind(&mut bound, &mut take).is_break() {
                    break;
                }
            }
        }
    }
    first
}

/// A cause without an event, with the events that it explains.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SilentMatch {
    pub(crate) kind: String,
    pub(crate) entity: String,
    /// The latest and the earliest time that satisfy the time limits.
    pub(crate) last: Timestamp,
    pub(crate) first: Timestamp,
    pub(crate) events: BTreeSet<usize>,
}

/// Returns the matches of a rule for entities without an event. Events that the
/// rule relates to an event of the same entity in `found` are excluded.
///
/// The time of a cause without an event is unknown. The search assumes the latest
/// time at which the cause can explain the first event, which includes the largest
/// number of later events. The period of the rule applies to the first event that the cause
/// explains.
pub(crate) fn silent_matches(
    rule: &Rule,
    events: &IndexedEvents,
    found: &BTreeSet<Match>,
    settings: Settings<'_>,
) -> Vec<SilentMatch> {
    let Some(silent) = rule.patterns.iter().position(|pattern| pattern.silent) else {
        return Vec::new();
    };
    let Some(kind) = rule.patterns[silent].kinds.first() else {
        return Vec::new();
    };
    let mut covered: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    let outside = if rule.valid.is_limited() {
        matches(&rule.without_period(), events, settings)
    } else {
        BTreeSet::new()
    };
    for of in found.iter().chain(&outside).map(|found| &found.events) {
        for cause in of[silent].iter() {
            let of_entity = covered.entry(events[cause].entity()).or_default();
            of_entity.extend(matched::all(of).filter(|&event| event != cause));
        }
    }

    let assumed = assumed(rule, silent, events, settings);
    if assumed.is_empty() {
        return Vec::new();
    }
    let causes: Vec<Event> = assumed
        .keys()
        .map(|&(at, entity)| Event::new("", kind, entity, at))
        .collect();
    let explained_by: Vec<&Vec<usize>> = assumed.values().collect();
    let search = Search::new(rule, events, &causes, settings);
    let mut silent_matches = Vec::new();
    if !search.is_possible() {
        return silent_matches;
    }
    for cause in &search.candidates[silent] {
        let entity = search.event(cause.index).entity();
        let covered = covered.entry(entity).or_default();
        let starts = explained_by[cause.index - events.len()];
        if starts.iter().all(|event| covered.contains(event)) {
            continue;
        }
        let mut bound = vec![None; rule.patterns.len()];
        bound[silent] = Some(cause);
        let mut found = BTreeSet::new();
        let _ = search.bind(&mut bound, &mut |one| {
            found.insert(one);
            ControlFlow::Continue(())
        });
        for Match { events: mut of, .. } in found {
            of[silent] = Matched::from(Vec::new());
            let (first, last) = possible_times(rule, silent, events, &of);
            let start = matched::all(&of).map(|event| events[event].at()).min();
            let events: BTreeSet<usize> = matched::all(&of).collect();
            covered.extend(&events);
            if !start.is_some_and(|start| rule.valid.contains(start)) {
                continue;
            }
            silent_matches.push(SilentMatch {
                kind: kind.clone(),
                entity: entity.to_owned(),
                last,
                first,
                events,
            });
        }
    }
    silent_matches
}

/// Returns the times and entities to evaluate for a cause without an event, with
/// the events that determine each time.
fn assumed<'a>(
    rule: &Rule,
    silent: usize,
    events: &'a IndexedEvents,
    settings: Settings<'a>,
) -> BTreeMap<(Timestamp, &'a str), Vec<usize>> {
    let Settings {
        topology,
        delays,
        as_of,
        budget,
        ..
    } = settings;
    let name = &rule.patterns[silent].name;
    let fitting = |pattern: &Pattern| -> Vec<usize> {
        let selection = Selection::new(pattern, events, topology, delays, as_of);
        let selects = |&event: &usize| selection.contains(&events[event]);
        let positions = events.positions(pattern);
        positions.iter().copied().filter(selects).collect()
    };
    let other_end = |from: &str, to: &str| {
        let other = if from == name { to } else { from };
        let is_named = from == name || to == name;
        rule.pattern(other)
            .filter(|other| is_named && other.quantity != Quantity::None)
    };

    let mut related = None;
    for relation in &rule.relations {
        let (Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. }) = relation
        else {
            continue;
        };
        if let Some(other) = other_end(from, to) {
            let entities = fitting(other).into_iter().map(|i| events[i].entity());
            let of = related_entities(relation, from == name, &entities.collect(), topology);
            related = Some((&other.name, of));
            break;
        }
    }
    let mut assumed: BTreeMap<(Timestamp, &str), Vec<usize>> = BTreeMap::new();
    let Some((related_name, related)) = related else {
        return assumed;
    };
    for limit in &rule.times {
        let Some(other) = other_end(&limit.from, &limit.to) else {
            continue;
        };
        let mut of_entity: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for event in fitting(other) {
            let events = of_entity.entry(events[event].entity()).or_default();
            events.push(event);
        }
        for (&entity, others) in &related {
            let starts: Vec<usize> = if other.name == *related_name {
                let starts = others.iter().filter_map(|other| of_entity.get(other));
                starts.flatten().copied().collect()
            } else {
                of_entity.values().flatten().copied().collect()
            };
            if !budget.take(starts.len() as u64) {
                return BTreeMap::new();
            }
            for start in starts {
                let (_, last) = limit_of_cause(limit, name, events[start].at());
                assumed.entry((last, entity)).or_default().push(start);
            }
        }
    }
    assumed
}

/// Returns the entities that can be a cause, with the entities that each of them
/// is related to. Origins are excluded.
fn related_entities<'a>(
    relation: &Relation,
    is_from: bool,
    others: &BTreeSet<&'a str>,
    topology: &'a Topology,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let reached = |entity: &str| match relation {
        Relation::Linked { kind, hops, .. } => topology.linked(entity, kind, *hops),
        Relation::CutOff { kind, .. } => topology.cut_off_by(entity, kind),
        Relation::Same { .. }
        | Relation::Different { .. }
        | Relation::Shared { .. }
        | Relation::Value { .. }
        | Relation::Sum { .. }
        | Relation::Function { .. } => Vec::new(),
    };
    let mut related: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    if is_from {
        let entities = match relation {
            Relation::Linked { kind, hops, .. } => topology.linked_to(others, kind, *hops),
            Relation::CutOff { kind, .. } => topology.on_paths_to(others, kind),
            Relation::Same { .. }
            | Relation::Different { .. }
            | Relation::Shared { .. }
            | Relation::Value { .. }
            | Relation::Sum { .. }
            | Relation::Function { .. } => BTreeSet::new(),
        };
        for entity in entities {
            related.insert(entity, reached(entity).into_iter().collect());
        }
    } else {
        for &other in others {
            for entity in reached(other) {
                related.entry(entity).or_default().insert(other);
            }
        }
    }
    related.retain(|entity, _| !topology.is_origin(entity));
    related
}

/// Returns the earliest and the latest time of the pattern `name` for an event of
/// the other pattern at `other`.
pub(crate) fn limit_of_cause(
    limit: &TimeLimit,
    name: &str,
    other: Timestamp,
) -> (Timestamp, Timestamp) {
    let (min, max) = (limit.min.as_millis(), limit.max.as_millis());
    let other = other.as_millis();
    let (first, last) = if limit.from == name {
        (other.saturating_sub(max), other.saturating_sub(min))
    } else {
        (other.saturating_add(min), other.saturating_add(max))
    };
    (Timestamp::from_millis(first), Timestamp::from_millis(last))
}

/// Returns the earliest and the latest time at which a cause without an event
/// satisfies the time limits to the matched events.
fn possible_times(
    rule: &Rule,
    silent: usize,
    events: &[Event],
    of: &[Matched],
) -> (Timestamp, Timestamp) {
    let name = &rule.patterns[silent].name;
    let mut first = Timestamp::from_millis(i64::MIN);
    let mut last = Timestamp::from_millis(i64::MAX);
    for limit in &rule.times {
        let other = if limit.from == *name {
            &limit.to
        } else if limit.to == *name {
            &limit.from
        } else {
            continue;
        };
        let matched = rule.patterns.iter().zip(of);
        for (_, of) in matched.filter(|(pattern, _)| pattern.name == *other) {
            for event in of.iter() {
                let (from, to) = limit_of_cause(limit, name, events[event].at());
                first = first.max(from);
                last = last.min(to);
            }
        }
    }
    (first, last)
}

/// An event that matches the selection of a pattern. Values are represented by
/// numbers for faster comparison.
struct Candidate {
    index: usize,
    at: Timestamp,
    /// The time at which the pattern selects the event.
    decided_at: Timestamp,
    entity: usize,
    record: usize,
    /// The values for each relation of the rule.
    shared: Vec<Found>,
    /// The values that the event adds to a count.
    counted: Found,
    /// The numbers that the event adds to each sum, with their keys.
    added: Vec<(usize, f64)>,
}

/// The sorted numbers of the values of an event. One number requires no allocation.
#[derive(Debug)]
enum Found {
    One(usize),
    Many(Vec<usize>),
}

impl Found {
    const NONE: Self = Self::Many(Vec::new());
}

impl Deref for Found {
    type Target = [usize];

    fn deref(&self) -> &[usize] {
        match self {
            Self::One(number) => slice::from_ref(number),
            Self::Many(numbers) => numbers,
        }
    }
}

impl From<Option<usize>> for Found {
    fn from(number: Option<usize>) -> Self {
        number.map_or(Self::NONE, Self::One)
    }
}

impl FromIterator<usize> for Found {
    fn from_iter<I: IntoIterator<Item = usize>>(numbers: I) -> Self {
        let mut numbers: Vec<usize> = numbers.into_iter().collect();
        if let [number] = numbers[..] {
            return Self::One(number);
        }
        numbers.sort_unstable();
        Self::Many(numbers)
    }
}

struct Numbers<T>(BTreeMap<T, usize>);

impl<T: Ord> Numbers<T> {
    const fn new() -> Self {
        Self(BTreeMap::new())
    }

    fn of(&mut self, value: T) -> usize {
        let next = self.0.len();
        *self.0.entry(value).or_insert(next)
    }
}

/// The positions of the candidates of a pattern for each value, sorted by time.
type Positions = BTreeMap<usize, Vec<usize>>;

/// The properties of the assigned events that determine the related events of a pattern, except
/// for their time and their source.
type Properties = Vec<Vec<usize>>;

/// The evaluation of a count for assigned events with the same properties.
enum Counting {
    /// The events are compared for each match.
    Compared {
        /// The number of events compared so far.
        compared: usize,
        /// The number of events to compare for the list.
        all: usize,
    },
    /// The events are counted by their positions in the list. [`Search::required`] creates no
    /// list.
    Listed(Option<Rc<List>>),
}

/// The next step for a count.
enum Step {
    Compare,
    CreateList,
    UseList,
}

/// All candidates of a pattern that are related to assigned events with the same properties,
/// sorted by time.
struct List {
    /// The indices of the events.
    events: Arc<[usize]>,
    /// The positions within the candidates of the pattern.
    candidates: Vec<usize>,
    /// The positions within the list for each source.
    of_record: BTreeMap<usize, Vec<usize>>,
}

struct Search<'a> {
    rule: &'a Rule,
    events: &'a IndexedEvents,
    /// The assumed causes of the silent pattern. They have no values.
    assumed: &'a [Event],
    functions: &'a Functions,
    delays: &'a Delays,
    as_of: Timestamp,
    budget: &'a Budget,
    /// The candidates of each pattern, sorted by time.
    candidates: Vec<Vec<Candidate>>,
    /// The positions of the candidates for each pattern and relation. The value is the
    /// value of [`Relation::Same`] or [`Relation::Shared`], or the entity of a link
    /// relation.
    positions: Vec<Vec<Positions>>,
    /// The reachable entities for each link relation and entity. Entities without a
    /// candidate are excluded.
    reached: Vec<Entities>,
    /// The entities from which each entity in `reached` is reachable.
    reaching: Vec<Entities>,
    /// The patterns with a single event, in the order of evaluation. A pattern for
    /// a cause without an event is excluded, because its event is given.
    singles: Vec<usize>,
    /// The number of related entities for each minimum share, by the value of the relation or
    /// by the entity of the other pattern.
    totals: Vec<BTreeMap<usize, usize>>,
    /// The patterns with a count that depends only on the positions of the events.
    is_countable: Vec<bool>,
    counting: RefCell<BTreeMap<(usize, Properties), Counting>>,
}

/// Returns the event or the assumed cause with this index.
fn event_at<'a>(events: &'a [Event], assumed: &'a [Event], index: usize) -> &'a Event {
    match index.checked_sub(events.len()) {
        Some(index) => &assumed[index],
        None => &events[index],
    }
}

/// Related entities by entity.
type Entities = BTreeMap<usize, BTreeSet<usize>>;

type OnMatch<'f> = dyn FnMut(Match) -> ControlFlow<()> + 'f;

type Bound<'s> = Vec<Option<&'s Candidate>>;

impl<'a> Search<'a> {
    /// If there are assumed causes, only they are candidates for the silent pattern.
    fn new(
        rule: &'a Rule,
        events: &'a IndexedEvents,
        assumed: &'a [Event],
        settings: Settings<'a>,
    ) -> Self {
        let Settings {
            ignored,
            functions,
            topology,
            delays,
            as_of,
            budget,
        } = settings;
        let mut records = Numbers::new();
        let mut entities = Numbers::new();
        let mut shared: Vec<Numbers<Value>> =
            rule.relations.iter().map(|_| Numbers::new()).collect();
        let columns: Vec<Option<&Column>> = rule
            .relations
            .iter()
            .map(|relation| events.column_of(relation.field()?))
            .collect();
        let excluded: Vec<BTreeSet<usize>> = rule
            .relations
            .iter()
            .zip(&columns)
            .map(|(relation, column)| match (relation, column) {
                (Relation::Same { field, .. } | Relation::Shared { field, .. }, Some(column)) => {
                    let values = ignored.get(field).into_iter().flatten();
                    values.filter_map(|value| column.number(value)).collect()
                }
                _ => BTreeSet::new(),
            })
            .collect();
        let mut candidates = Vec::with_capacity(rule.patterns.len());
        for pattern in &rule.patterns {
            let is_assumed = pattern.silent && !assumed.is_empty();
            let mut counted = Numbers::new();
            let mut summed: Vec<&str> = match &pattern.quantity {
                Quantity::Many(count) => count.sums.iter().map(|of| of.value.as_str()).collect(),
                _ => Vec::new(),
            };
            summed.extend(sums_of(rule, pattern).map(|(sum, ..)| sum.value.as_str()));
            let mut keys: Vec<Numbers<(usize, Number)>> =
                summed.iter().map(|_| Numbers::new()).collect();
            let selection = Selection::new(pattern, events, topology, delays, as_of);
            let period = if is_assumed {
                Period::default()
            } else {
                rule.period_of(pattern)
            };
            let distinct = match &pattern.quantity {
                Quantity::Many(count) => count.distinct.as_ref(),
                _ => None,
            };
            let distinct_column = distinct
                .filter(|_| !is_assumed)
                .and_then(|field| events.column_of(field));
            let mut of_pattern = Vec::new();
            let positions = if is_assumed {
                (events.len()..events.len() + assumed.len()).collect()
            } else {
                events.positions(pattern)
            };
            for &index in &*positions {
                let event = event_at(events, assumed, index);
                if !(period.contains(event.at()) && selection.contains(event)) {
                    continue;
                }
                let is_indexed = index < events.len();
                let related: Option<Vec<Found>> = rule
                    .relations
                    .iter()
                    .zip(&mut shared)
                    .zip(columns.iter().zip(&excluded))
                    .map(|((relation, numbers), (column, excluded))| {
                        let (field, ignored) = match relation {
                            Relation::Same { field, of } | Relation::Shared { field, of }
                                if of.contains(&pattern.name) =>
                            {
                                (field, ignored.get(field))
                            }
                            Relation::Different { field, of } if of.contains(&pattern.name) => {
                                (field, None)
                            }
                            Relation::Value { first, second, .. } => {
                                let has_numbers = [first, second]
                                    .iter()
                                    .all(|number| number.accepts(pattern, event));
                                return has_numbers.then_some(Found::NONE);
                            }
                            Relation::Sum { second, .. } => {
                                return second.accepts(pattern, event).then_some(Found::NONE);
                            }
                            _ => return Some(Found::NONE),
                        };
                        let found: Found = match column {
                            Some(column) => {
                                let number = is_indexed.then(|| column.number_of(index));
                                let number = number.flatten();
                                number.filter(|number| !excluded.contains(number)).into()
                            }
                            None => values(event, field, topology)
                                .into_iter()
                                .filter(|value| ignored.is_none_or(|all| !all.contains(value)))
                                .map(|value| numbers.of(value))
                                .collect(),
                        };
                        let is_optional = matches!(relation, Relation::Shared { .. });
                        (is_optional || !found.is_empty()).then_some(found)
                    })
                    .collect();
                let record = if is_indexed {
                    events.record_of(index)
                } else {
                    events.len() + records.of(record(event))
                };
                let added = added(&summed, event, record, &mut keys);
                let counted = match (distinct, distinct_column) {
                    (Some(_), Some(column)) => column.number_of(index).into(),
                    (Some(field), None) => values(event, field, topology)
                        .into_iter()
                        .filter(|value| *field != Field::Tag || is_wanted_tag(pattern, value))
                        .map(|value| counted.of(value))
                        .collect(),
                    _ => Found::One(record),
                };
                if let (Some(shared), Some(added), false) = (related, added, counted.is_empty()) {
                    of_pattern.push(Candidate {
                        index,
                        at: event.at(),
                        decided_at: delays.decided_at(pattern, event),
                        entity: if is_indexed {
                            events.entity_of(index)
                        } else {
                            events.number_of_entities() + entities.of(event.entity())
                        },
                        record,
                        shared,
                        counted,
                        added,
                    });
                }
            }
            of_pattern.sort_by_key(|candidate| (candidate.at, candidate.index));
            candidates.push(of_pattern);
        }

        let mut search = Self {
            rule,
            events,
            assumed,
            functions,
            delays,
            as_of,
            budget,
            candidates,
            positions: Vec::new(),
            reached: Vec::new(),
            reaching: Vec::new(),
            singles: Vec::new(),
            totals: Vec::new(),
            is_countable: Vec::new(),
            counting: RefCell::default(),
        };
        search.totals = rule
            .shares
            .iter()
            .map(|share| search.totals_of(&share.relation, &shared, topology))
            .collect();
        search.reached = rule
            .relations
            .iter()
            .map(|relation| search.reach(relation, topology))
            .collect();
        search.reaching = search.reached.iter().map(inverse).collect();
        search.positions = (0..rule.patterns.len())
            .map(|pattern| search.positions_of(pattern))
            .collect();
        search.singles = search.order();
        search.is_countable = (0..rule.patterns.len())
            .map(|pattern| search.is_countable(pattern))
            .collect();
        if !assumed.is_empty() {
            search
                .singles
                .retain(|&pattern| !rule.patterns[pattern].silent);
        }
        search
    }

    /// Returns the search for the time after all time limits. The candidates only depend on the
    /// time of the evaluation if they are compared with the other members of a group.
    fn at_end_of_time(self, settings: Settings<'a>) -> Self {
        let settings = settings.at_end_of_time();
        let (rule, events, assumed) = (self.rule, self.events, self.assumed);
        if rule.patterns.iter().any(compares_with_peers) {
            drop(self);
            return Self::new(rule, events, assumed, settings);
        }
        Self {
            as_of: settings.as_of,
            counting: RefCell::default(),
            ..self
        }
    }

    fn matches(&self) -> BTreeSet<Match> {
        let mut found = BTreeSet::new();
        if self.is_possible() {
            let _ = self.bind(&mut vec![None; self.rule.patterns.len()], &mut |one| {
                found.insert(one);
                ControlFlow::Continue(())
            });
        }
        found
    }

    fn event(&self, index: usize) -> &'a Event {
        event_at(self.events, self.assumed, index)
    }

    /// Returns the position of the relation in the rule.
    fn position_of(&self, relation: &Relation) -> Option<usize> {
        self.rule.relations.iter().position(|of| of == relation)
    }

    fn totals_of(
        &self,
        relation: &Relation,
        shared: &[Numbers<Value>],
        topology: &Topology,
    ) -> BTreeMap<usize, usize> {
        if let Relation::Same {
            field: Field::Group(kind),
            ..
        } = relation
        {
            let sizes = topology.group_sizes(kind);
            let values = self.position_of(relation).map(|relation| &shared[relation]);
            let values = values.into_iter().flat_map(|values| &values.0);
            return values
                .filter_map(|(value, &number)| match value {
                    Value::Text(group) => Some((number, *sizes.get(group.as_str())?)),
                    Value::Number(_) => None,
                })
                .collect();
        }
        let Relation::Linked { kind, hops, .. } = relation else {
            return BTreeMap::new();
        };
        let patterns = (0..self.rule.patterns.len()).filter(|&pattern| self.is_single(pattern));
        let ends =
            patterns.filter_map(|pattern| Some((pattern, self.other_end(relation, pattern)?.1)));
        let mut totals = BTreeMap::new();
        for (pattern, is_to) in ends {
            let entity = |candidate: &Candidate| self.event(candidate.index).entity();
            let candidates = &self.candidates[pattern];
            let numbers = candidates.iter().map(entity);
            let numbers = topology.numbers_linked(numbers, (kind, *hops), is_to);
            totals.extend(
                candidates
                    .iter()
                    .map(|one| (one.entity, numbers[entity(one)])),
            );
        }
        totals
    }

    /// Returns the number of different entities that the counted events require. `group`
    /// contains the values of the relations in `alone`.
    fn required_entities(
        &self,
        pattern: usize,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
        (alone, group): (&[usize], &[usize]),
    ) -> usize {
        let name = &self.rule.patterns[pattern].name;
        let shares = self.rule.shares.iter().zip(&self.totals);
        let required = shares
            .filter(|(share, _)| share.names().contains(&name))
            .map(|(share, totals)| {
                let key = match self.other_end(&share.relation, pattern) {
                    Some((other, _)) => bound[other].map(|other| other.entity),
                    None => self.position_of(&share.relation).and_then(|relation| {
                        let position = alone.iter().position(|&of| of == relation);
                        position.map_or(chosen[relation], |position| Some(group[position]))
                    }),
                };
                let total = key.and_then(|key| totals.get(&key));
                total.map_or(usize::MAX, |&total| share.of_total(total))
            });
        required.max().unwrap_or(0)
    }

    fn reach(&self, relation: &Relation, topology: &Topology) -> Entities {
        let (Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. }) = relation
        else {
            return Entities::new();
        };
        let entities = |name: &str| -> BTreeMap<&str, usize> {
            let candidates = self.position(name).map(|pattern| &self.candidates[pattern]);
            let candidates = candidates.into_iter().flatten();
            candidates
                .map(|candidate| {
                    let entity = self.event(candidate.index).entity();
                    (entity, candidate.entity)
                })
                .collect()
        };
        let targets = entities(to);
        entities(from)
            .into_iter()
            .map(|(entity, number)| {
                let reached = match relation {
                    Relation::Linked { kind, hops, .. } => topology.linked(entity, kind, *hops),
                    Relation::CutOff { kind, .. } => topology.cut_off_by(entity, kind),
                    Relation::Same { .. }
                    | Relation::Different { .. }
                    | Relation::Shared { .. }
                    | Relation::Value { .. }
                    | Relation::Sum { .. }
                    | Relation::Function { .. } => Vec::new(),
                };
                let reached = reached
                    .into_iter()
                    .filter_map(|to| targets.get(to).copied());
                (number, reached.collect())
            })
            .collect()
    }

    /// Returns the positions of the candidates for each relation.
    fn positions_of(&self, pattern: usize) -> Vec<Positions> {
        let relations = self.rule.relations.iter().enumerate();
        relations
            .map(|(number, relation)| {
                let mut positions = Positions::new();
                let has_values = self.compares(number, pattern) || self.shares(number, pattern);
                if !has_values && self.other_end(relation, pattern).is_none() {
                    return positions;
                }
                for (position, candidate) in self.candidates[pattern].iter().enumerate() {
                    let entity = [candidate.entity];
                    let values = if has_values {
                        &*candidate.shared[number]
                    } else {
                        entity.as_slice()
                    };
                    for &value in values {
                        positions.entry(value).or_default().push(position);
                    }
                }
                positions
            })
            .collect()
    }

    /// Returns the pattern at the other end of a link relation, and `true` if `pattern` is
    /// the pattern in `to`.
    fn other_end(&self, relation: &Relation, pattern: usize) -> Option<(usize, bool)> {
        let (Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. }) = relation
        else {
            return None;
        };
        let (from, to) = (self.position(from)?, self.position(to)?);
        match pattern {
            _ if pattern == to => Some((from, true)),
            _ if pattern == from => Some((to, false)),
            _ => None,
        }
    }

    /// Selects the pattern with the fewest candidates first, followed by
    /// patterns with a time limit to a selected pattern.
    fn order(&self) -> Vec<usize> {
        let mut waiting: Vec<usize> = (0..self.rule.patterns.len())
            .filter(|&pattern| self.is_single(pattern))
            .collect();
        waiting.sort_by_key(|&pattern| self.candidates[pattern].len());
        let mut order: Vec<usize> = Vec::new();
        while !waiting.is_empty() {
            let is_next = |&pattern: &usize| {
                self.rule.times.iter().any(|limit| {
                    let ends = [self.position(&limit.from), self.position(&limit.to)];
                    ends.contains(&Some(pattern))
                        && ends.iter().flatten().any(|end| order.contains(end))
                })
            };
            let next = waiting.iter().position(is_next).unwrap_or(0);
            order.push(waiting.remove(next));
        }
        order
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.rule
            .patterns
            .iter()
            .position(|pattern| pattern.name == name)
    }

    fn is_single(&self, pattern: usize) -> bool {
        self.rule.patterns[pattern].quantity == Quantity::One
    }

    fn has_single(&self) -> bool {
        (0..self.rule.patterns.len()).any(|pattern| self.is_single(pattern))
    }

    fn is_possible(&self) -> bool {
        self.rule
            .patterns
            .iter()
            .zip(&self.candidates)
            .all(|(pattern, candidates)| {
                pattern.quantity == Quantity::None || !candidates.is_empty()
            })
    }

    /// Returns the pattern without an assigned event that has the fewest candidates for the
    /// assigned events. The order of [`Search::order`] applies to equal numbers and to the
    /// first pattern.
    fn next_single<'s>(&'s self, bound: &Bound<'_>) -> Option<(usize, Related<'s>)> {
        let mut waiting = self.singles.iter().filter(|&&one| bound[one].is_none());
        let &first = waiting.next()?;
        let mut next = (first, self.related(first, bound, &[]));
        if bound.iter().all(Option::is_none) {
            return Some(next);
        }
        let mut fewest = next.1.at_most();
        for &pattern in waiting {
            if fewest <= 1 {
                break;
            }
            let related = self.related(pattern, bound, &[]);
            let candidates = related.at_most();
            if candidates < fewest {
                fewest = candidates;
                next = (pattern, related);
            }
        }
        Some(next)
    }

    /// Assigns an event to each pattern with a single event.
    fn bind<'s>(&'s self, bound: &mut Bound<'s>, found: &mut OnMatch<'_>) -> ControlFlow<()> {
        let Some((pattern, related)) = self.next_single(bound) else {
            return self.complete(bound, found);
        };
        for candidate in related {
            if !self.budget.take(1) {
                return ControlFlow::Break(());
            }
            if self.fits(pattern, candidate, bound) {
                bound[pattern] = Some(candidate);
                self.bind(bound, found)?;
                bound[pattern] = None;
            }
        }
        ControlFlow::Continue(())
    }

    /// Returns a minimum for the number of comparisons that [`Search::bind`] requires.
    fn required<'s>(&'s self, depth: usize, bound: &mut Bound<'s>) -> u64 {
        let Some((pattern, related)) = self.next_single(bound) else {
            return self.required_to_complete(bound);
        };
        let mut required = related.at_least();
        if depth + 1 == self.rule.patterns.len() {
            return required;
        }
        for candidate in related {
            if !self.budget.take(1) {
                break;
            }
            if self.fits(pattern, candidate, bound) {
                bound[pattern] = Some(candidate);
                required = required.saturating_add(self.required(depth + 1, bound));
                bound[pattern] = None;
            }
        }
        required
    }

    /// Returns a minimum for the number of comparisons that [`Search::complete`] requires.
    fn required_to_complete(&self, bound: &Bound<'_>) -> u64 {
        let before = self.budget.used();
        let mut counted: u64 = 0;
        for chosen in self.product(&self.choices(bound)) {
            if self.absent(bound, &chosen).is_none() {
                continue;
            }
            for (pattern, of) in self.rule.patterns.iter().enumerate() {
                if matches!(of.quantity, Quantity::Many(_)) {
                    let related = || self.related(pattern, bound, &chosen).at_least();
                    counted = counted.saturating_add(match self.step(pattern, bound, &chosen) {
                        Step::Compare => related(),
                        Step::CreateList => {
                            let all = 0..self.candidates[pattern].len();
                            let all = self.related_within(pattern, bound, &chosen, all);
                            all.at_least().saturating_add(1)
                        }
                        Step::UseList => 1,
                    });
                }
            }
        }
        counted.saturating_add(self.budget.used() - before)
    }

    /// Returns the values of each relation for which counted events are selected.
    fn choices(&self, bound: &Bound<'_>) -> Vec<Vec<Option<usize>>> {
        let patterns = self.rule.patterns.iter().enumerate();
        (0..self.rule.relations.len())
            .map(|relation| {
                let has_several = patterns.clone().any(|(pattern, of)| {
                    matches!(of.quantity, Quantity::Many(_)) && self.compares(relation, pattern)
                });
                match self.agreed(relation, bound) {
                    Some(values) if has_several => values.into_iter().map(Some).collect(),
                    _ => vec![None],
                }
            })
            .collect()
    }

    /// Returns the times at which the absence of the events is confirmed, or `None` if one of
    /// them is not confirmed.
    fn absent(&self, bound: &Bound<'_>, chosen: &[Option<usize>]) -> Option<Vec<Timestamp>> {
        let patterns = self.rule.patterns.iter().enumerate();
        patterns
            .filter(|(_, of)| of.quantity == Quantity::None)
            .map(|(pattern, _)| self.absent_until(pattern, bound, chosen))
            .collect()
    }

    /// Evaluates the counted and the absent events for the assigned events.
    fn complete<'s>(&'s self, bound: &Bound<'s>, found: &mut OnMatch<'_>) -> ControlFlow<()> {
        let patterns = || self.rule.patterns.iter().enumerate();
        for chosen in self.product(&self.choices(bound)) {
            let Some(absent) = self.absent(bound, &chosen) else {
                continue;
            };
            let runs: Vec<Vec<Run>> = patterns()
                .map(|(pattern, of)| match (&of.quantity, bound[pattern]) {
                    (Quantity::Many(count), _) => self.several(pattern, count, bound, &chosen),
                    (_, single) => vec![Run {
                        at: single.map(|candidate| candidate.decided_at),
                        events: single
                            .iter()
                            .map(|candidate| candidate.index)
                            .collect::<Vec<_>>()
                            .into(),
                    }],
                })
                .collect();
            for runs in self.product(&runs) {
                let times = runs.iter().filter_map(|run| run.at);
                if let Some(at) = times.chain(absent.iter().copied()).max() {
                    let events = runs.into_iter().map(|run| run.events).collect();
                    found(Match { at, events })?;
                }
            }
            if self.budget.is_exceeded() {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// Returns the groups of events that reach the count. If the rule has a
    /// single event, all events of a group form one result.
    fn several(
        &self,
        pattern: usize,
        count: &Count,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> Vec<Run> {
        let step = self.step(pattern, bound, chosen);
        if !matches!(step, Step::Compare) {
            let run = self.counted_by_position(pattern, count, bound, chosen);
            return run.into_iter().collect();
        }
        let alone: Vec<usize> = (0..self.rule.relations.len())
            .filter(|&relation| {
                self.compares(relation, pattern) && self.agreed(relation, bound).is_none()
            })
            .collect();
        let mut groups: BTreeMap<Vec<usize>, Vec<&Candidate>> = BTreeMap::new();
        for candidate in self.related(pattern, bound, chosen) {
            if !self.budget.take(1) {
                return Vec::new();
            }
            if !self.belongs(pattern, candidate, bound, chosen) {
                continue;
            }
            let values: Vec<Vec<usize>> = alone
                .iter()
                .map(|&relation| candidate.shared[relation].to_vec())
                .collect();
            for group in self.product(&values) {
                groups.entry(group).or_default().push(candidate);
            }
        }
        let mut reached = Vec::new();
        let compared = self.compared_sums(pattern, count, bound);
        let until = (!compared.is_empty()).then(|| self.decided_until(pattern, bound));
        if until.is_some_and(|until| until > self.as_of) {
            return Vec::new();
        }
        let has_sums = |group: &[&Candidate]| {
            compared.iter().all(|&(sum, operator, number, tolerance)| {
                let added: BTreeMap<usize, f64> = group.iter().map(|one| one.added[sum]).collect();
                let mut total = Total::default();
                added.values().for_each(|&number| total.add(number));
                match tolerance {
                    Some(tolerance) => total.exceeds(tolerance, operator, number),
                    None => total.compares(operator, number),
                }
            })
        };
        for (values, group) in &groups {
            if !has_sums(group) {
                continue;
            }
            let entities = self.required_entities(pattern, bound, chosen, (&alone, values));
            let runs = runs(Minimum { count, entities }, group);
            if !self.has_single() {
                reached.extend(runs);
            } else if !runs.is_empty() {
                reached.push(Run {
                    at: runs.iter().filter_map(|run| run.at).min().max(until),
                    events: runs
                        .iter()
                        .flat_map(|run| run.events.iter())
                        .collect::<Vec<_>>()
                        .into(),
                });
            }
        }
        reached
    }

    /// Returns the position of each sum of the pattern that a relation compares, with the operator
    /// and the number of the assigned event.
    fn compared_sums(
        &self,
        pattern: usize,
        count: &Count,
        bound: &Bound<'_>,
    ) -> Vec<(usize, Operator, f64, Option<Tolerance>)> {
        let sums = sums_of(self.rule, &self.rule.patterns[pattern]);
        let sums = (count.sums.len()..).zip(sums);
        sums.filter_map(|(position, (_, (operator, number, tolerance)))| {
            let other = bound[self.position(&number.of)?]?;
            let number = number.number(self.event(other.index))?;
            Some((position, operator, number, tolerance))
        })
        .collect()
    }

    /// Returns `true` if the pattern has [`Pattern::max_listed_events`], and the relations and the
    /// count depend only on the properties and the time of the assigned events.
    fn is_countable(&self, pattern: usize) -> bool {
        let of = &self.rule.patterns[pattern];
        let Quantity::Many(count) = &of.quantity else {
            return false;
        };
        let depends_on_event = |relation: &Relation| match relation {
            Relation::Value { first, second, .. } => [&first.of, &second.of].contains(&&of.name),
            Relation::Sum { first, .. } => first.of == of.name,
            Relation::Function { of: names, .. } => names.contains(&of.name),
            Relation::Same { of: names, .. } => {
                let is_single = |name: &String| {
                    let position = self.position(name);
                    position.is_some_and(|position| self.is_single(position))
                };
                names.contains(&of.name) && !names.iter().any(is_single)
            }
            _ => false,
        };
        of.max_listed_events.is_some()
            && self.has_single()
            && count.distinct.is_none()
            && count.sums.is_empty()
            && count.within.is_none()
            && !self.rule.relations.iter().any(depends_on_event)
            && !self
                .rule
                .shares
                .iter()
                .any(|share| share.names().contains(&&of.name))
            && self.candidates[pattern].is_sorted_by_key(|candidate| candidate.decided_at)
    }

    /// Returns the properties of the assigned events that the relations of the pattern refer to.
    fn properties(
        &self,
        pattern: usize,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> Properties {
        let name = &self.rule.patterns[pattern].name;
        let mut properties = Properties::new();
        for (number, relation) in self.rule.relations.iter().enumerate() {
            let names = match relation {
                Relation::Same { of, .. }
                | Relation::Different { of, .. }
                | Relation::Shared { of, .. } => of,
                _ => {
                    let other = self.other_end(relation, pattern);
                    let other = other.and_then(|(other, _)| bound[other]);
                    properties.extend(other.map(|other| vec![other.entity]));
                    continue;
                }
            };
            if !names.contains(name) {
                continue;
            }
            if let Some(&Some(value)) = chosen.get(number) {
                properties.push(vec![value]);
            }
            let of_relation = bound.iter().enumerate().filter_map(|(position, other)| {
                let is_named = names.contains(&self.rule.patterns[position].name);
                other.filter(|_| is_named)
            });
            properties.extend(of_relation.map(|other| other.shared[number].to_vec()));
        }
        properties
    }

    /// Selects how the related events are counted. A list is created if the comparisons without
    /// the list have reached the number of comparisons for the list. The number of comparisons
    /// is therefore at most doubled if later matches do not use the list.
    fn step(&self, pattern: usize, bound: &Bound<'_>, chosen: &[Option<usize>]) -> Step {
        if !self.is_countable[pattern] {
            return Step::Compare;
        }
        let mut counting = self.counting.borrow_mut();
        let key = (pattern, self.properties(pattern, bound, chosen));
        let counting = counting.entry(key).or_insert_with(|| {
            let all = 0..self.candidates[pattern].len();
            Counting::Compared {
                compared: 0,
                all: self.related_within(pattern, bound, chosen, all).at_most(),
            }
        });
        match counting {
            Counting::Listed(_) => Step::UseList,
            Counting::Compared { compared, all } => {
                if *compared < *all {
                    *compared += self.related(pattern, bound, chosen).at_most();
                    return Step::Compare;
                }
                *counting = Counting::Listed(None);
                Step::CreateList
            }
        }
    }

    /// Returns the list for the assigned events, or `None` if the budget is exceeded.
    fn list(
        &self,
        pattern: usize,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> Option<Rc<List>> {
        let key = (pattern, self.properties(pattern, bound, chosen));
        if let Some(Counting::Listed(Some(list))) = self.counting.borrow().get(&key) {
            return Some(Rc::clone(list));
        }
        let candidates = &self.candidates[pattern];
        let mut list = Vec::new();
        let mut related = self.related_within(pattern, bound, chosen, 0..candidates.len());
        while let Some(position) = related.next_position() {
            let candidate = &candidates[position];
            if !self.budget.take(1) {
                return None;
            }
            if self.has_chosen(pattern, candidate, chosen)
                && self.has_relations(pattern, candidate, bound)
            {
                list.push(position);
            }
        }
        let mut of_record: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (position, &candidate) in list.iter().enumerate() {
            let record = candidates[candidate].record;
            of_record.entry(record).or_default().push(position);
        }
        let list = Rc::new(List {
            events: list.iter().map(|&one| candidates[one].index).collect(),
            candidates: list,
            of_record,
        });
        let listed = Counting::Listed(Some(Rc::clone(&list)));
        self.counting.borrow_mut().insert(key, listed);
        Some(list)
    }

    /// Returns the related events within the time limits if they reach the count.
    fn counted_by_position(
        &self,
        pattern: usize,
        count: &Count,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> Option<Run> {
        let list = self.list(pattern, bound, chosen)?;
        if !self.budget.take(1) {
            return None;
        }
        let candidate = |position: usize| &self.candidates[pattern][list.candidates[position]];
        let (first, last) = self.window(pattern, bound);
        let position_of = |is_before: &dyn Fn(Timestamp) -> bool| {
            let candidates = &self.candidates[pattern];
            let is_before = |&position: &usize| is_before(candidates[position].at);
            list.candidates.partition_point(is_before)
        };
        let start = position_of(&|at| at < first);
        let end = position_of(&|at| at <= last).max(start);
        let own = bound.iter().flatten();
        let own = own.filter_map(|other| list.of_record.get(&other.record));
        let own: BTreeSet<usize> = own
            .flat_map(|positions| within(positions, start..end))
            .copied()
            .collect();

        let at_least = usize::try_from(count.at_least).unwrap_or(usize::MAX).max(1);
        let last = if list.of_record.len() == list.events.len() {
            let mut last = start.saturating_add(at_least - 1);
            for &position in &own {
                last = last.saturating_add(usize::from(position <= last));
            }
            last
        } else {
            let mut records = BTreeSet::new();
            let mut positions = (start..end).filter(|position| !own.contains(position));
            positions.find(|&position| {
                records.insert(candidate(position).record);
                !self.budget.take(1) || records.len() == at_least
            })?
        };
        (last < end).then(|| Run {
            at: Some(candidate(last).decided_at),
            events: Matched::part_of(&list.events, start..end, own.into_iter().collect()),
        })
    }

    /// Returns the time at which the absence of the event is confirmed. Returns
    /// `None` if the event occurred or its time limit has not passed.
    fn absent_until(
        &self,
        pattern: usize,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> Option<Timestamp> {
        let is_present = self.related(pattern, bound, chosen).any(|candidate| {
            !self.budget.take(1) || self.belongs(pattern, candidate, bound, chosen)
        });
        let certain = self.decided_until(pattern, bound);
        (!is_present && certain <= self.as_of).then_some(certain)
    }

    /// Returns the time after which no other event of the pattern can occur within the time limits.
    fn decided_until(&self, pattern: usize, bound: &Bound<'_>) -> Timestamp {
        let (first, last) = self.window(pattern, bound);
        if first <= last {
            last + self.delays.of(&self.rule.patterns[pattern])
        } else {
            Timestamp::from_millis(i64::MIN)
        }
    }

    fn belongs(
        &self,
        pattern: usize,
        candidate: &Candidate,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> bool {
        self.has_chosen(pattern, candidate, chosen) && self.fits(pattern, candidate, bound)
    }

    fn has_chosen(&self, pattern: usize, candidate: &Candidate, chosen: &[Option<usize>]) -> bool {
        chosen.iter().enumerate().all(|(relation, value)| {
            value.is_none_or(|value| {
                !self.compares(relation, pattern) || candidate.shared[relation].contains(&value)
            })
        })
    }

    /// Returns `true` if the relations accept the event together with the assigned events.
    fn fits(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        self.is_other_record(candidate, bound)
            && self.has_relations(pattern, candidate, bound)
            && self.is_accepted(pattern, candidate, bound)
    }

    /// Evaluates the relations that depend only on the properties of the assigned events.
    fn has_relations(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        self.is_linked(pattern, candidate, bound)
            && self.agrees(pattern, candidate, bound)
            && self.differs(pattern, candidate, bound)
            && self.has_common(pattern, candidate, bound)
    }

    /// Evaluates each comparison of values and each function that refers to the pattern,
    /// unless the event of another pattern is not assigned yet.
    fn is_accepted(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        let own = &self.rule.patterns[pattern].name;
        let event = |name: &String| {
            let position = self.position(name)?;
            let candidate = if position == pattern {
                candidate
            } else {
                bound[position]?
            };
            Some(self.event(candidate.index))
        };
        let is_accepted = |relation: &Relation| match relation {
            Relation::Value {
                first,
                operator,
                second,
                tolerance,
            } if [&first.of, &second.of].contains(&own) => {
                let (Some(a), Some(b)) = (event(&first.of), event(&second.of)) else {
                    return true;
                };
                let numbers = first.number(a).zip(second.number(b));
                numbers.is_some_and(|(a, b)| operator.accepts_with(*tolerance, a, b))
            }
            Relation::Function { name, of } if of.contains(own) => {
                let events: Option<Vec<&Event>> = of.iter().map(event).collect();
                events.is_none_or(|events| self.functions.accepts(name, &events))
            }
            _ => true,
        };
        self.rule.relations.iter().all(is_accepted)
    }

    fn compares(&self, relation: usize, pattern: usize) -> bool {
        matches!(&self.rule.relations[relation], Relation::Same { of, .. }
            if of.contains(&self.rule.patterns[pattern].name))
    }

    fn shares(&self, relation: usize, pattern: usize) -> bool {
        matches!(&self.rule.relations[relation], Relation::Shared { of, .. }
            if of.contains(&self.rule.patterns[pattern].name))
    }

    /// Returns the values of each assigned event that [`Relation::Shared`] compares with
    /// the pattern.
    fn to_share<'s>(
        &'s self,
        relation: usize,
        pattern: usize,
        bound: &Bound<'s>,
    ) -> impl Iterator<Item = &'s Found> {
        let others = bound.iter().enumerate().filter(move |(other, _)| {
            *other != pattern && self.shares(relation, pattern) && self.shares(relation, *other)
        });
        others.filter_map(move |(_, other)| other.map(|other| &other.shared[relation]))
    }

    /// Returns `true` if the event has a value in common with each assigned event for
    /// which a relation requires a common value.
    fn has_common(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        (0..self.rule.relations.len()).all(|relation| {
            let values = &candidate.shared[relation];
            self.to_share(relation, pattern, bound)
                .all(|others| others.iter().any(|value| values.contains(value)))
        })
    }

    /// Returns the common values of the assigned events, or `None` if the
    /// relation does not refer to an assigned event.
    fn agreed(&self, relation: usize, bound: &Bound<'_>) -> Option<Vec<usize>> {
        let mut named = bound
            .iter()
            .enumerate()
            .filter(|(pattern, _)| self.compares(relation, *pattern))
            .filter_map(|(_, candidate)| candidate.map(|candidate| &candidate.shared[relation]));
        let mut agreed = named.next()?.to_vec();
        for values in named {
            agreed.retain(|value| values.contains(value));
        }
        Some(agreed)
    }

    fn agrees(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        (0..self.rule.relations.len())
            .filter(|&relation| self.compares(relation, pattern))
            .all(|relation| {
                self.agreed(relation, bound).is_none_or(|agreed| {
                    candidate.shared[relation]
                        .iter()
                        .any(|value| agreed.contains(value))
                })
            })
    }

    /// Returns `true` if the event has no value in common with the assigned events
    /// that a relation requires to be different.
    fn differs(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        let mut relations = self.rule.relations.iter().enumerate();
        relations.all(|(relation, of)| {
            let Relation::Different { of, .. } = of else {
                return true;
            };
            let is_named = |pattern: usize| of.contains(&self.rule.patterns[pattern].name);
            let values = &candidate.shared[relation];
            !is_named(pattern)
                || bound.iter().enumerate().all(|(position, other)| {
                    let other = other.filter(|_| is_named(position));
                    other.is_none_or(|other| {
                        let mut others = other.shared[relation].iter();
                        others.all(|value| !values.contains(value))
                    })
                })
        })
    }

    fn is_other_record(&self, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        bound
            .iter()
            .flatten()
            .all(|other| other.record != candidate.record)
    }

    fn is_linked(&self, pattern: usize, candidate: &Candidate, bound: &Bound<'_>) -> bool {
        self.rule
            .relations
            .iter()
            .zip(&self.reached)
            .all(|(relation, reached)| {
                let (Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. }) =
                    relation
                else {
                    return true;
                };
                let end = |name: &str| {
                    let position = self.position(name)?;
                    if position == pattern {
                        Some(candidate)
                    } else {
                        bound[position]
                    }
                };
                let is_named = [from, to].contains(&&self.rule.patterns[pattern].name);
                match (end(from), end(to)) {
                    (Some(from), Some(to)) if is_named => reached
                        .get(&from.entity)
                        .is_some_and(|reached| reached.contains(&to.entity)),
                    _ => true,
                }
            })
    }

    /// Returns the Cartesian product of the lists. The result is empty if the budget
    /// is exceeded.
    fn product<T: Clone>(&self, lists: &[Vec<T>]) -> Vec<Vec<T>> {
        let sizes = lists.iter().map(|list| list.len().max(1) as u64);
        let combinations = sizes.fold(1, u64::saturating_mul);
        if !self.budget.take(combinations - 1) {
            return Vec::new();
        }
        lists.iter().fold(vec![Vec::new()], |taken, list| {
            taken
                .iter()
                .flat_map(|taken| {
                    list.iter().map(move |item| {
                        let mut next = taken.clone();
                        next.push(item.clone());
                        next
                    })
                })
                .collect()
        })
    }

    /// Returns the earliest and the latest time for an event of the pattern.
    fn window(&self, pattern: usize, bound: &Bound<'_>) -> (Timestamp, Timestamp) {
        let mut first = i64::MIN;
        let mut last = i64::MAX;
        let name = &self.rule.patterns[pattern].name;
        let time = |other: &str| {
            let candidate = bound[self.position(other)?]?;
            Some(candidate.at.as_millis())
        };
        for limit in &self.rule.times {
            let (min, max) = (limit.min.as_millis(), limit.max.as_millis());
            if limit.to == *name
                && let Some(from) = time(&limit.from)
            {
                first = first.max(from.saturating_add(min));
                last = last.min(from.saturating_add(max));
            }
            if limit.from == *name
                && let Some(to) = time(&limit.to)
            {
                first = first.max(to.saturating_sub(max));
                last = last.min(to.saturating_sub(min));
            }
        }
        (Timestamp::from_millis(first), Timestamp::from_millis(last))
    }

    /// Returns the candidates that can satisfy the time limits and one of the relations to
    /// the assigned events, sorted by time. The relation with the fewest values is used.
    /// `chosen` contains the selected values of the relations.
    ///
    /// If the relation has several values, some candidates are returned without a selection
    /// by value. Their number covers the time for the selection, and the total number never
    /// exceeds the number of candidates within the time limits.
    fn related<'s>(
        &'s self,
        pattern: usize,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
    ) -> Related<'s> {
        let (first, last) = self.window(pattern, bound);
        let candidates = self.candidates[pattern].as_slice();
        let start = candidates.partition_point(|candidate| candidate.at < first);
        let end = candidates.partition_point(|candidate| candidate.at <= last);
        self.related_within(pattern, bound, chosen, start..end.max(start))
    }

    /// Returns the candidates within the positions that can satisfy one of the relations.
    fn related_within<'s>(
        &'s self,
        pattern: usize,
        bound: &Bound<'_>,
        chosen: &[Option<usize>],
        Range { start, end }: Range<usize>,
    ) -> Related<'s> {
        let candidates = self.candidates[pattern].as_slice();
        let relations = self.rule.relations.iter().enumerate();
        let selections = relations.filter_map(|(number, relation)| {
            let positions = &self.positions[pattern][number];
            if self.compares(number, pattern) {
                let values = match chosen.get(number) {
                    Some(&Some(value)) => vec![value],
                    _ => self.agreed(number, bound)?,
                };
                return Some((Values::Shared(values), positions));
            }
            if self.shares(number, pattern) {
                let others = self.to_share(number, pattern, bound);
                let values = others.min_by_key(|values| values.len())?;
                return Some((Values::Shared(values.to_vec()), positions));
            }
            let (other, is_to) = self.other_end(relation, pattern)?;
            let entities = if is_to { &self.reached } else { &self.reaching };
            let entities = entities[number].get(&bound[other]?.entity);
            Some((Values::Entities(entities), positions))
        });
        let selection = selections.min_by_key(|(values, positions)| {
            let events = values.single().map(|value| {
                let positions = positions.get(&value).map_or(&[][..], Vec::as_slice);
                within(positions, start..end).len()
            });
            (values.len(), events)
        });
        let unselected = selection.as_ref().map_or(end - start, |(values, _)| {
            values.len().saturating_sub(1).min(end - start)
        });
        Related {
            candidates,
            unselected: start..start + unselected,
            selected: start + unselected..end,
            selection,
            lists: Vec::new(),
            next: BinaryHeap::new(),
        }
    }
}

/// Returns the entities of the counted events and the number of all related entities. If the
/// events have several groups in common, the smallest group is used.
pub(crate) fn share_of<'a>(
    share: &Share,
    rule: &Rule,
    of: impl Fn(&str) -> Vec<&'a Event>,
    settings: Settings<'_>,
) -> Option<(BTreeSet<&'a str>, usize)> {
    let is_counted = |name: &&&String| {
        let pattern = rule.pattern(name);
        pattern.is_some_and(|pattern| matches!(pattern.quantity, Quantity::Many(_)))
    };
    let names = share.names();
    let counted = *names.iter().find(is_counted)?;
    let topology = settings.topology;
    let total = match &share.relation {
        Relation::Linked {
            from,
            to,
            kind,
            hops,
        } => {
            let other = if from == counted { to } else { from };
            let entity = of(other).first()?.entity();
            topology.numbers_linked([entity], (kind, *hops), other == to)[entity]
        }
        Relation::Same {
            field: field @ Field::Group(kind),
            ..
        } => {
            let sizes = topology.group_sizes(kind);
            let ignored = settings.ignored.get(field);
            let events: Vec<&Event> = names.iter().flat_map(|name| of(name)).collect();
            let has = |event: &Event, group: &str| {
                let mut groups = topology.groups_of(event.entity(), kind);
                groups.any(|of| of == group)
            };
            let common = sizes.into_iter().filter(|(group, _)| {
                ignored.is_none_or(|all| !all.contains(&Value::from(*group)))
                    && events.iter().all(|event| has(event, group))
            });
            common.map(|(_, size)| size).min()?
        }
        _ => return None,
    };
    let entities = of(counted).into_iter().map(Event::entity).collect();
    Some((entities, total))
}

/// Returns the related entities in the opposite direction.
fn inverse(entities: &Entities) -> Entities {
    let mut inverse = Entities::new();
    for (&from, reached) in entities {
        for &to in reached {
            inverse.entry(to).or_default().insert(from);
        }
    }
    inverse
}

/// Returns the part of the sorted positions that is within the range.
fn within(positions: &[usize], range: Range<usize>) -> &[usize] {
    let start = positions.partition_point(|&position| position < range.start);
    let end = positions.partition_point(|&position| position < range.end);
    positions.get(start..end).unwrap_or_default()
}

/// The values of a relation that a candidate can have.
enum Values<'s> {
    Shared(Vec<usize>),
    Entities(Option<&'s BTreeSet<usize>>),
}

impl Values<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Shared(values) => values.len(),
            Self::Entities(entities) => entities.map_or(0, BTreeSet::len),
        }
    }

    fn iter(&self) -> impl Iterator<Item = usize> {
        let (shared, entities) = match self {
            Self::Shared(values) => (Some(values), None),
            Self::Entities(entities) => (None, *entities),
        };
        let entities = entities.into_iter().flatten();
        shared.into_iter().flatten().chain(entities).copied()
    }

    fn single(&self) -> Option<usize> {
        self.iter().next().filter(|_| self.len() == 1)
    }
}

/// The iterator of [`Search::related`].
struct Related<'s> {
    candidates: &'s [Candidate],
    /// The positions that are returned without a selection by value.
    unselected: Range<usize>,
    /// The positions from which the candidates are selected by value.
    selected: Range<usize>,
    /// The values and the positions for each value, until the lists are created.
    selection: Option<(Values<'s>, &'s Positions)>,
    /// The remaining positions for each value.
    lists: Vec<&'s [usize]>,
    /// The first position of each list, with the number of the list.
    next: BinaryHeap<Reverse<(usize, usize)>>,
}

impl Related<'_> {
    /// Returns a minimum for the number of candidates. It is exact if the relation has at most
    /// one value.
    fn at_least(&self) -> u64 {
        let selected = self.selection.as_ref().map_or(0, |(values, positions)| {
            let lists = values.iter().filter_map(|value| positions.get(&value));
            let sizes = lists.map(|positions| within(positions, self.selected.clone()).len());
            sizes.max().unwrap_or(0)
        });
        (self.unselected.len() + selected) as u64
    }

    /// Returns a maximum for the number of candidates.
    fn at_most(&self) -> usize {
        let selected = self.selection.as_ref().map_or(0, |(values, positions)| {
            let lists = values.iter().filter_map(|value| positions.get(&value));
            let sizes = lists.map(|positions| within(positions, self.selected.clone()).len());
            sizes.sum()
        });
        self.unselected.len() + selected
    }

    /// Returns the position of the next candidate.
    fn next_position(&mut self) -> Option<usize> {
        if let Some(position) = self.unselected.next() {
            return Some(position);
        }
        if let Some((values, positions)) = self.selection.take()
            && !self.selected.is_empty()
        {
            for positions in values.iter().filter_map(|value| positions.get(&value)) {
                let list = within(positions, self.selected.clone());
                if let Some(&first) = list.first() {
                    self.next.push(Reverse((first, self.lists.len())));
                    self.lists.push(list);
                }
            }
        }
        let &Reverse((position, _)) = self.next.peek()?;
        while let Some(mut first) = self.next.peek_mut()
            && first.0.0 == position
        {
            let list = &mut self.lists[first.0.1];
            *list = &list[1..];
            match list.first() {
                Some(&next) => first.0.0 = next,
                None => {
                    PeekMut::pop(first);
                }
            }
        }
        Some(position)
    }
}

impl<'s> Iterator for Related<'s> {
    type Item = &'s Candidate;

    fn next(&mut self) -> Option<Self::Item> {
        let position = self.next_position()?;
        self.candidates.get(position)
    }
}

/// Returns `true` if the pattern lists the tag or lists no tags.
fn is_wanted_tag(pattern: &Pattern, tag: &Value) -> bool {
    pattern.tags.is_empty() || matches!(tag, Value::Text(tag) if pattern.tags.contains(tag))
}

/// The events that a match contains for a pattern.
#[derive(Clone)]
struct Run {
    /// The time at which the pattern was satisfied. `None` for an absent event.
    at: Option<Timestamp>,
    events: Matched,
}

/// The conditions for the events within a time span.
#[derive(Clone, Copy)]
struct Minimum<'a> {
    count: &'a Count,
    /// The number of different entities.
    entities: usize,
}

/// The events within a time span, counted by value and added up.
struct Tally {
    counted: BTreeMap<usize, usize>,
    /// The number of events for each entity. `None` if the entities are not limited.
    entities: Option<BTreeMap<usize, usize>>,
    sums: Vec<(BTreeMap<usize, usize>, Total)>,
}

impl Tally {
    fn new(Minimum { count, entities }: Minimum<'_>) -> Self {
        Self {
            counted: BTreeMap::new(),
            entities: (entities > 0).then(BTreeMap::new),
            sums: count.sums.iter().map(|_| Default::default()).collect(),
        }
    }

    fn add(&mut self, event: &Candidate) {
        for &value in event.counted.iter() {
            *self.counted.entry(value).or_default() += 1;
        }
        if let Some(entities) = &mut self.entities {
            *entities.entry(event.entity).or_default() += 1;
        }
        for (&(key, number), (keys, total)) in event.added.iter().zip(&mut self.sums) {
            let times = keys.entry(key).or_default();
            *times += 1;
            if *times == 1 {
                total.add(number);
            }
        }
    }

    fn remove(&mut self, event: &Candidate) {
        for &value in event.counted.iter() {
            is_last(&mut self.counted, value);
        }
        if let Some(entities) = &mut self.entities {
            is_last(entities, event.entity);
        }
        for (&(key, number), (keys, total)) in event.added.iter().zip(&mut self.sums) {
            if is_last(keys, key) {
                total.remove(number);
            }
        }
    }

    fn reaches(&self, Minimum { count, entities }: Minimum<'_>) -> bool {
        let at_least = usize::try_from(count.at_least).unwrap_or(usize::MAX);
        let mut sums = count.sums.iter().zip(&self.sums);
        self.counted.len() >= at_least
            && self.entities.as_ref().map_or(0, BTreeMap::len) >= entities
            && sums.all(|(sum, (_, total))| total.reaches(sum.at_least))
    }
}

/// Decreases the number of the key. Returns `true` if the key is removed.
fn is_last(numbers: &mut BTreeMap<usize, usize>, key: usize) -> bool {
    match numbers.get_mut(&key) {
        Some(1) => numbers.remove(&key).is_some(),
        Some(number) => {
            *number -= 1;
            false
        }
        None => false,
    }
}

/// A sum with its rounding error, which is computed by Neumaier's method.
#[derive(Default)]
struct Total {
    sum: f64,
    error: f64,
    /// The sum of the absolute values.
    size: f64,
}

impl Total {
    fn add(&mut self, number: f64) {
        let sum = self.sum + number;
        let added = sum - self.sum;
        self.error += (self.sum - (sum - added)) + (number - added);
        self.sum = sum;
        self.size += number.abs();
    }

    fn remove(&mut self, number: f64) {
        self.add(-number);
        self.size -= 2.0 * number.abs();
    }

    fn get(&self) -> f64 {
        self.sum + self.error
    }

    /// Returns `true` if the sum differs from the other number by more than the tolerance.
    fn exceeds(&self, tolerance: Tolerance, operator: Operator, other: f64) -> bool {
        let error = f64::EPSILON * self.size.max(0.0);
        tolerance.is_exceeded(operator, (self.get(), error), other)
    }

    fn reaches(&self, at_least: f64) -> bool {
        self.compares(Operator::Gte, at_least)
    }

    /// Decimal numbers such as 0.1 have no exact binary representation. The
    /// tolerance covers this difference.
    fn compares(&self, operator: Operator, other: f64) -> bool {
        let sum = self.get();
        let tolerance = f64::EPSILON * (self.size.max(0.0) + other.abs());
        match operator {
            Operator::Gt => sum - tolerance > other,
            Operator::Gte => sum + tolerance >= other,
            Operator::Lt => sum + tolerance < other,
            Operator::Lte => sum - tolerance <= other,
        }
    }
}

/// Calls `visit` for each time span that starts at an event, with the positions
/// of its events. Without a limit, there is a single span with all events.
fn spans(minimum: Minimum<'_>, group: &[&Candidate], mut visit: impl FnMut(usize, usize, &Tally)) {
    let count = minimum.count;
    let mut tally = Tally::new(minimum);
    let mut end = 0;
    for (start, first) in group.iter().enumerate() {
        while let Some(next) = group.get(end).filter(|next| {
            count
                .within
                .is_none_or(|span| next.at.since(first.at) <= span)
        }) {
            tally.add(next);
            end += 1;
        }
        visit(start, end, &tally);
        if count.within.is_none() {
            break;
        }
        tally.remove(first);
    }
}

/// Returns the events of all time spans that reach the minimum.
/// Overlapping spans are combined.
fn runs(minimum: Minimum<'_>, group: &[&Candidate]) -> Vec<Run> {
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    spans(minimum, group, |start, end, tally| {
        if tally.reaches(minimum) {
            match runs.last_mut() {
                Some(last) if start < last.2 => last.2 = end,
                _ => runs.push((start, end, end)),
            }
        }
    });
    runs.into_iter()
        .map(|(start, end_of_first, end)| {
            let run = &group[start..end];
            let at = if run.is_sorted_by_key(|event| event.decided_at) {
                reached_at(minimum, &group[start..end_of_first])
            } else {
                first_reached_at(minimum, run)
            };
            Run {
                at,
                events: run.iter().map(|one| one.index).collect::<Vec<_>>().into(),
            }
        })
        .collect()
}

/// Returns the time since which the events of a time span reach the minimum. Later events of
/// the span do not change this time, unless a negative number reduces a sum below its limit.
fn reached_at(minimum: Minimum<'_>, span: &[&Candidate]) -> Option<Timestamp> {
    let mut tally = Tally::new(minimum);
    for event in span {
        tally.add(event);
    }
    let mut reached = None;
    for events in span
        .chunk_by(|one, next| one.decided_at == next.decided_at)
        .rev()
    {
        reached = events.first().map(|event| event.decided_at);
        for event in events {
            tally.remove(event);
        }
        if !tally.reaches(minimum) {
            break;
        }
    }
    reached
}

/// Returns the first time at which the events decided until then reach the minimum within a
/// time span. The decisions can have a different order than the events.
fn first_reached_at(minimum: Minimum<'_>, run: &[&Candidate]) -> Option<Timestamp> {
    let decided: BTreeSet<Timestamp> = run.iter().map(|event| event.decided_at).collect();
    let decided: Vec<Timestamp> = decided.into_iter().collect();
    let first = decided.partition_point(|&at| {
        let known: Vec<&Candidate> = run
            .iter()
            .copied()
            .filter(|event| event.decided_at <= at)
            .collect();
        let mut is_reached = false;
        spans(minimum, &known, |_, _, tally| {
            is_reached |= tally.reaches(minimum)
        });
        !is_reached
    });
    decided.get(first).or(decided.last()).copied()
}

/// Returns the numbers that the event adds to the sums, or `None` if the event has
/// no number for a sum. Equal numbers of one record have the same key.
fn added(
    sums: &[&str],
    event: &Event,
    record: usize,
    keys: &mut [Numbers<(usize, Number)>],
) -> Option<Vec<(usize, f64)>> {
    let sums = sums.iter().zip(keys);
    sums.map(|(sum, keys)| match event.value(sum) {
        Some(&Value::Number(number)) => Some((keys.of((record, number)), number.get())),
        _ => None,
    })
    .collect()
}

/// Returns the sums of `value` that are at least `at_least`, for all time spans of
/// the events.
pub(crate) fn sums(
    events: &[&Event],
    value: &str,
    within: Option<TimeSpan>,
    at_least: f64,
) -> Vec<f64> {
    let count = Count {
        within,
        ..Count::at_least(0).sum(value, at_least)
    };
    let minimum = Minimum {
        count: &count,
        entities: 0,
    };
    let mut records = Numbers::new();
    let mut keys = [Numbers::new()];
    let mut group: Vec<Candidate> = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let record = records.of(record(event));
        if let Some(added) = added(&[value], event, record, &mut keys) {
            group.push(Candidate {
                index,
                at: event.at(),
                decided_at: event.at(),
                entity: 0,
                record,
                shared: Vec::new(),
                counted: Found::NONE,
                added,
            });
        }
    }
    let mut sums = Vec::new();
    spans(minimum, &group.iter().collect::<Vec<_>>(), |_, _, tally| {
        if tally.reaches(minimum) {
            sums.extend(tally.sums.iter().map(|(_, total)| total.get()));
        }
    });
    sums
}

/// Returns the original record of the event. Events without a source are separate
/// records.
fn record(event: &Event) -> (bool, &str) {
    let source = event.source();
    (source.is_some(), source.unwrap_or(event.id()))
}
