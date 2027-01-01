use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::budget::Budget;
use crate::causes::{Graph, Group};
use crate::delay::Delays;
use crate::ids::{self, Ids};
use crate::indexed::IndexedEvents;
use crate::matched::{self, LastWith, Matched, Visited};
use crate::matching::{self, Evaluated, Ignored, Match, Settings, SilentMatch};
use crate::once::{self, Once};
use crate::rules::{Base, Period, Thousandths};
use crate::select::contains_alone;
use crate::{
    Cause, Disabled, Errors, Event, EventError, Exception, Excluded, Finding, IgnoredValue,
    Incident, Link, Number, Outcome, Pattern, Pending, Preference, Provisional, Quantity, Report,
    Rule, RuleError, RuleSet, SkipReason, Skipped, TimeSpan, Timestamp, Topology, Value, Warning,
    threads, warnings,
};

/// The number of rules that are evaluated for each thread before their results are added.
const RULES_FOR_EACH_THREAD: usize = 4;

/// Applies a [`RuleSet`] to events, using a [`Topology`].
///
/// ```
/// use chainette::{
///     Correlator, Count, Event, Field, Outcome, Pattern, Relation, Rule, RuleSet, TimeSpan,
///     Timestamp, Topology,
/// };
///
/// let paid_twice = Rule::new("paid-twice", Outcome::emit("double_charge", "p"))
///     .event(
///         Pattern::many("p", Count::at_least(2).within(TimeSpan::from_mins(10))).kind("paid"),
///     )
///     .relate(Relation::same(Field::value("order"), ["p"]));
/// let rules = RuleSet::builder().rule(paid_twice).build()?;
/// let correlator = Correlator::new(rules, Topology::default())?;
///
/// let paid = |id: &str, order: &str, second: i64| {
///     Event::new(id, "paid", "shop", Timestamp::from_millis(second * 1_000))
///         .with_value("order", order)
/// };
/// let events = [paid("p1", "A7", 0), paid("p2", "B1", 20), paid("p3", "A7", 30)];
/// let report = correlator.run(events, Timestamp::from_millis(60_000))?;
///
/// let finding = report.findings().next().unwrap();
/// assert_eq!(finding.event().kind(), "double_charge");
/// assert_eq!(finding.events()["p"], ["p1", "p3"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct Correlator {
    pub(crate) rules: RuleSet,
    pub(crate) topology: Topology,
    max_comparisons: u64,
    threads: usize,
    skips_invalid_events: bool,
}

/// The input events and the created events, with the links between them. Events
/// are represented by their index in `events`.
pub(crate) struct Applied {
    /// The input events, followed by the created events.
    pub(crate) events: IndexedEvents,
    pub(crate) given: usize,
    pub(crate) invalid: Vec<EventError>,
    pub(crate) ignored: Ignored,
    reported: Vec<IgnoredValue>,
    pub(crate) created: Vec<Finding>,
    /// The position of the rule and the match for each provisional result.
    provisional: Vec<(usize, Match)>,
    pending: Vec<Pending>,
    excluded: Vec<Excluded>,
    /// The events of the excluded results.
    in_excluded: BTreeSet<usize>,
    pub(crate) skipped: Vec<Skipped>,
    warnings: Vec<Warning>,
    /// The events of each created event for each pattern.
    pub(crate) sources: Vec<Vec<Matched>>,
    /// The cause, the effect and the position of the rule.
    links: BTreeSet<(usize, usize, usize)>,
    silent: BTreeSet<(SilentMatch, usize)>,
    ids: Ids,
    pub(crate) delays: Delays,
    pub(crate) results: Results,
    pub(crate) once: BTreeMap<String, Once>,
}

impl Correlator {
    /// The default for [`Correlator::with_max_comparisons`].
    pub const DEFAULT_MAX_COMPARISONS: u64 = 1_000_000;

    /// Creates a correlator. Returns an error if the rules refer to link kinds
    /// or group kinds that the topology does not contain.
    pub fn new(rules: RuleSet, topology: Topology) -> Result<Self, Errors<RuleError>> {
        rules.check_topology(&topology)?;
        Ok(Self {
            rules,
            topology,
            max_comparisons: Self::DEFAULT_MAX_COMPARISONS,
            threads: 1,
            skips_invalid_events: false,
        })
    }

    /// Sets the limit for the number of comparisons of each rule in one run.
    ///
    /// The number of comparisons determines the time and the memory that a rule
    /// requires. It grows with the square of the number of events that a rule relates
    /// to each other. A rule that requires more comparisons has no result and is listed
    /// in [`Report::skipped`], together with the rules that use its events. The other
    /// rules are not affected.
    ///
    /// The same rules and events always require the same number of comparisons in one
    /// version of chainette. The number can change between versions. Comparisons with a
    /// group by [`Limit::peers`](crate::Limit::peers) are not counted.
    pub fn with_max_comparisons(mut self, comparisons: u64) -> Self {
        self.max_comparisons = comparisons;
        self
    }

    /// Sets the number of threads that evaluate the rules. The default is 1, and 0 has the same
    /// effect as 1.
    ///
    /// Rules that do not use the events of each other are evaluated at the same time. The
    /// threads are created for an evaluation and end with it. The number of threads has no effect
    /// on the result.
    ///
    /// The time decreases with many rules. It changes little if one rule requires most of it. Each
    /// further thread requires additional memory. An application that evaluates several inputs at
    /// the same time can keep the default.
    /// [`available_parallelism`](std::thread::available_parallelism) returns a number for an
    /// application with a single evaluation.
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = threads.max(1);
        self
    }

    /// Excludes invalid events in place of an error for the complete input. The report
    /// lists the errors of the excluded events in [`Report::invalid_events`].
    ///
    /// An excluded event can be the one that a rule requires to be absent. In this case,
    /// the rule confirms the absence although the event was part of the input.
    pub fn skip_invalid_events(mut self) -> Self {
        self.skips_invalid_events = true;
        self
    }

    /// Returns the rules.
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    /// Returns the topology. For example, [`Topology::impact_of`] returns the entities
    /// that are affected by a failure of the entity of a cause.
    pub fn topology(&self) -> &Topology {
        &self.topology
    }

    /// Applies the rules to the events. The order of the events has no effect
    /// on the result.
    ///
    /// `as_of` is the time up to which the events are complete. The absence of
    /// an event is confirmed only if its time limit ends at or before `as_of`.
    ///
    /// Identical copies of an event are counted once. An invalid event is an error for the
    /// complete input, unless [`Correlator::skip_invalid_events`] is set.
    pub fn run(
        &self,
        events: impl IntoIterator<Item = Event>,
        as_of: Timestamp,
    ) -> Result<Report, Errors<EventError>> {
        let mut applied = self.apply(events, as_of)?;
        let (silent, provisional) = self.complete(&mut applied);
        let Applied {
            events,
            given,
            invalid,
            reported,
            mut created,
            pending,
            excluded,
            in_excluded,
            skipped,
            warnings,
            sources,
            links,
            ..
        } = applied;
        let linked = links.iter().flat_map(|&(cause, effect, _)| [cause, effect]);
        for used in linked.chain(in_excluded.iter().copied()) {
            if let Some(used) = used.checked_sub(given).and_then(|i| created.get_mut(i)) {
                used.is_used = true;
            }
        }
        let mut graph = Graph {
            input: given,
            created: sources,
            ..Graph::default()
        };
        for &(cause, effect, _) in &links {
            graph.effects.entry(cause).or_default().insert(effect);
        }
        graph.preferences = self.preferences(&events, &links);
        graph.weights = self.rules.weights(&events);
        let groups = graph.groups();
        Ok(Report {
            as_of,
            settings: self.rules.settings.clone(),
            disabled: self.disabled(),
            unexplained: self.unexplained(&events, &graph, &groups, in_excluded),
            incidents: self.incidents(&events, &silent, &graph, groups, &links),
            created,
            provisional: provisional.into_iter().map(|(result, _)| result).collect(),
            pending,
            excluded,
            ignored: reported,
            skipped,
            invalid_events: invalid,
            warnings,
            impacts: BTreeMap::new(),
        })
    }

    pub(crate) fn disabled(&self) -> Vec<Disabled> {
        let rules = self.rules.disabled().iter();
        rules
            .map(|rule| Disabled {
                rule: rule.id.clone(),
                version: rule.version,
            })
            .collect()
    }

    /// Applies each rule and adds the created events.
    pub(crate) fn apply(
        &self,
        events: impl IntoIterator<Item = Event>,
        as_of: Timestamp,
    ) -> Result<Applied, Errors<EventError>> {
        let (events, invalid) = checked(events);
        if !self.skips_invalid_events {
            Errors::check(invalid.clone())?;
        }
        let (ignored, reported) = self.ignored(&events);
        let mut ids = Ids::of(&events);
        let given = events.len();
        let mut events = IndexedEvents::new(events, self.rules.rules());
        let mut created: Vec<Finding> = Vec::new();
        let mut provisional: Vec<(usize, Match)> = Vec::new();
        let mut pending: Vec<Pending> = Vec::new();
        let mut excluded: Vec<Excluded> = Vec::new();
        let mut in_excluded: BTreeSet<usize> = BTreeSet::new();
        let mut skipped: Vec<Skipped> = Vec::new();
        let mut sources: Vec<Vec<Matched>> = Vec::new();
        let mut links: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
        let mut silent: BTreeSet<(SilentMatch, usize)> = BTreeSet::new();
        let mut delays = Delays::default();
        let mut results = Results::new();
        let mut once_by_rule: BTreeMap<String, Once> = BTreeMap::new();
        let mut provisional_bases: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
        let creators_end = self.rules.creators_end();
        let mut evaluated: BTreeMap<usize, Result<Evaluated, u64>> = BTreeMap::new();
        let mut created_by: Vec<(&Rule, Range<usize>)> = Vec::new();
        for (position, rule) in self.rules.rules().iter().enumerate() {
            let sources_skipped = self.skipped_sources(rule, &skipped);
            let skip = |reason, required_comparisons| Skipped {
                rule: rule.id.clone(),
                version: rule.version,
                reason,
                required_comparisons,
            };
            if !sources_skipped.is_empty() {
                skipped.push(skip(SkipReason::SkippedRules(sources_skipped), None));
                evaluated.remove(&position);
                continue;
            }
            if !evaluated.contains_key(&position) {
                let is_waiting = |other: usize| !evaluated.contains_key(&other);
                let rules = self.independent_rules(position, &creators_end, &skipped, is_waiting);
                let results = threads::map(self.threads, &rules, |&rule| {
                    let budget = Budget::new(self.max_comparisons);
                    let settings = Settings {
                        ignored: &ignored,
                        functions: &self.rules.functions,
                        topology: &self.topology,
                        delays: &delays,
                        as_of,
                        budget: &budget,
                    };
                    matching::evaluate(&self.rules.rules()[rule], &events, settings)
                });
                evaluated.extend(rules.into_iter().zip(results));
            }
            let (found, undecided, without_event) = match evaluated.remove(&position) {
                Some(Ok(of_rule)) => (of_rule.decided, of_rule.undecided, of_rule.silent),
                Some(Err(required)) => {
                    let limit = self.max_comparisons;
                    skipped.push(skip(SkipReason::MaxComparisons(limit), Some(required)));
                    continue;
                }
                None => continue,
            };
            let previous = self.previous(rule, &delays);
            let mut visited_in_excluded = Visited::default();
            let mut once = Once::default();
            let mut found: Vec<Match> = found.into_iter().collect();
            if matches!(rule.outcome, Outcome::Cause(_)) {
                for found in without_event {
                    let Some(exception) = self.silent_exception(rule, &found, &events) else {
                        silent.insert((found, position));
                        continue;
                    };
                    let mut of: Vec<usize> = found.events.iter().copied().collect();
                    of.sort_unstable_by_key(|&event| (events[event].at(), event));
                    let ids = of.iter().map(|&event| events[event].id().to_owned());
                    excluded.push(Excluded {
                        rule: rule.id.clone(),
                        version: rule.version,
                        reason: exception.reason().to_owned(),
                        entity: found.entity,
                        at: None,
                        events: ids.collect(),
                        count: BTreeMap::new(),
                    });
                    in_excluded.extend(of);
                }
                once::sort(rule, &mut found, |found| found, &events);
                for Match { events: of, .. } in found {
                    if once.conflict(rule, &of).is_some() {
                        continue;
                    }
                    once.add(rule, &of, None);
                    if let Some(exception) = self.exception(rule, &of, &events)
                        && let Some(base) = base_event(rule, &of)
                    {
                        excluded.push(excluded_result(rule, exception, base, &of, &events));
                        in_excluded.extend(matched::all(&of));
                        continue;
                    }
                    links.extend(causal_links(rule, &of).map(|(from, to)| (from, to, position)));
                }
                let mut undecided: Vec<Match> = undecided.into_iter().collect();
                undecided.retain(|found| once.conflict(rule, &found.events).is_none());
                pending.extend(undecided.iter().map(|found| waiting(rule, found, &events)));
                once_by_rule.insert(rule.id.clone(), once);
                created_by.push((rule, events.len()..events.len()));
                continue;
            }
            let applied_to = events.len();
            let mut seen = Seen::new(rule);
            let mut visited = Visited::default();
            let mut kept: BTreeMap<&str, LastWith> = BTreeMap::new();
            let mut of_rule: BTreeMap<usize, Option<usize>> = BTreeMap::new();
            let longest = previous.iter().map(|previous| previous.longest).max();
            delays.add_rule(rule, longest.unwrap_or(TimeSpan::ZERO));
            let mut undecided: Vec<(bool, Match)> = undecided
                .into_iter()
                .map(|found| (rule.is_provisional, found))
                .collect();
            let all = undecided.iter_mut().map(|(_, found)| found);
            for found in all.chain(&mut found) {
                if let Some(place) = base_event(rule, &found.events) {
                    found.at = found.at.max(decision(&previous, &events[place]));
                }
            }
            once::sort(rule, &mut found, |found| found, &events);
            let mut waits_for_previous: Vec<(bool, Match)> = Vec::new();
            for Match {
                at: decided_at,
                events: of,
            } in found
            {
                let Some(place) = base_event(rule, &of) else {
                    continue;
                };
                if decision(&previous, &events[place]) > as_of {
                    let at = decided_at;
                    waits_for_previous.push((true, Match { at, events: of }));
                    continue;
                }
                if first_result(&previous, &results, place).is_some() {
                    continue;
                }
                let key = seen.key(rule, events[place].entity(), &of);
                if let Some(known) = seen.get(&key, &of) {
                    of_rule.entry(place).or_insert(known);
                    continue;
                }
                if once.conflict(rule, &of).is_some() {
                    continue;
                }
                let exception = self.exception(rule, &of, &events);
                let result = exception.is_none().then_some(events.len());
                seen.insert(key, &of, result);
                once.add(rule, &of, result);
                of_rule.entry(place).or_insert(result);
                for of in &of {
                    visited.visit(of, |event| {
                        if let Some(used) = event.checked_sub(given) {
                            created[used].is_used = true;
                        }
                    });
                }
                let identifying = ids::identifying(rule, &of);
                let id = ids.add(
                    &rule.id,
                    identifying.into_iter().map(|event| &events[event]),
                );
                if let Some(exception) = exception {
                    excluded.push(excluded_result(rule, exception, place, &of, &events));
                    for of in &of {
                        visited_in_excluded.visit(of, |event| {
                            in_excluded.insert(event);
                        });
                    }
                    continue;
                }
                let event = created_event(rule, id, &of, decided_at, &events, &mut kept);
                let Some(event) = event else {
                    continue;
                };
                delays.add_event(&event, decided_at);
                created.push(finding(rule, event.clone(), decided_at, &of, &events));
                sources.push(of);
                events.push(event);
            }
            results.insert(rule.id.clone(), of_rule);
            let mut bases: BTreeSet<usize> = BTreeSet::new();
            let mut expected = once.clone();
            let mut undecided: Vec<_> = waits_for_previous.into_iter().chain(undecided).collect();
            once::sort(rule, &mut undecided, |(_, found)| found, &events);
            for (is_provisional, found) in undecided {
                let Some(place) = base_event(rule, &found.events) else {
                    continue;
                };
                let key = seen.key(rule, events[place].entity(), &found.events);
                if first_result(&previous, &results, place).is_some()
                    || seen.get(&key, &found.events).is_some()
                    || once.conflict(rule, &found.events).is_some()
                {
                    continue;
                }
                seen.insert(key, &found.events, None);
                pending.push(waiting(rule, &found, &events));
                let mut previous_bases = previous
                    .iter()
                    .filter_map(|one| provisional_bases.get(one.rule));
                if previous_bases.any(|bases| bases.contains(&place))
                    || expected.conflict(rule, &found.events).is_some()
                {
                    continue;
                }
                expected.add(rule, &found.events, None);
                if !is_provisional {
                    continue;
                }
                bases.insert(place);
                if self.exception(rule, &found.events, &events).is_none() {
                    provisional.push((position, found));
                }
            }
            provisional_bases.insert(&rule.id, bases);
            once_by_rule.insert(rule.id.clone(), once);
            created_by.push((rule, applied_to..events.len()));
        }
        let of_rules = threads::map(self.threads, &created_by, |(rule, created)| {
            warnings::warnings(&self.rules, rule, &events, created.clone(), &self.topology)
        });
        let mut warnings: Vec<Warning> = of_rules.into_iter().flatten().collect();
        pending.sort_unstable();
        for group in self.rules.unique() {
            let rules = group.iter().filter_map(|id| self.rules.rule(id));
            let group: Vec<&Rule> = rules.collect();
            warnings.extend(warnings::multiple_matches(&group, |rule| {
                let bases = results.get(&rule.id).into_iter().flat_map(BTreeMap::keys);
                bases.map(|&base| &events[base]).collect()
            }));
        }

        Ok(Applied {
            events,
            given,
            invalid,
            ignored,
            reported,
            created,
            provisional,
            pending,
            excluded,
            in_excluded,
            skipped,
            warnings,
            sources,
            links,
            silent,
            ids,
            delays,
            results,
            once: once_by_rule,
        })
    }

    /// Returns the causes without an event and the provisional results. Their ids are
    /// assigned after the ids of all created events.
    pub(crate) fn complete(
        &self,
        applied: &mut Applied,
    ) -> (Vec<Cause>, Vec<(Provisional, Vec<Matched>)>) {
        let Applied {
            events, links, ids, ..
        } = applied;
        let silent = std::mem::take(&mut applied.silent);
        let silent = silent_causes(silent, events, links, ids);
        let provisional = std::mem::take(&mut applied.provisional);
        (silent, self.provisional(provisional, events, ids))
    }

    /// Returns the provisional results with their events, sorted by the time of the decision.
    fn provisional(
        &self,
        found: Vec<(usize, Match)>,
        events: &[Event],
        ids: &mut Ids,
    ) -> Vec<(Provisional, Vec<Matched>)> {
        let mut kept: BTreeMap<&str, LastWith> = BTreeMap::new();
        let results = found
            .into_iter()
            .filter_map(|(position, Match { at, events: of })| {
                let rule = &self.rules.rules()[position];
                let identifying = ids::identifying(rule, &of).into_iter();
                let id = ids.add(&rule.id, identifying.map(|event| &events[event]));
                let result = Provisional {
                    event: created_event(rule, id, &of, at, events, &mut kept)?,
                    until: at,
                    rule: rule.id.clone(),
                    version: rule.version,
                    events: ids_by_pattern(rule, &of, events),
                    count: count(rule, &of),
                };
                Some((result, of))
            });
        let mut results: Vec<(Provisional, Vec<Matched>)> = results.collect();
        results.sort_by(|(a, _), (b, _)| (a.until, &a.rule).cmp(&(b.until, &b.rule)));
        results
    }

    /// Returns the exception that applies to a match with these events.
    pub(crate) fn exception(
        &self,
        rule: &Rule,
        of: &[Matched],
        events: &[impl Borrow<Event>],
    ) -> Option<&Exception> {
        let base = &of[base_pattern(rule)?];
        let base = base.iter().map(|event| events[event].borrow());
        self.rules.exception(rule, base)
    }

    /// Returns the exception that applies to a cause without an event.
    pub(crate) fn silent_exception(
        &self,
        rule: &Rule,
        found: &SilentMatch,
        events: &[Event],
    ) -> Option<&Exception> {
        let at = found.events.iter().map(|&event| events[event].at()).min()?;
        let base = Base {
            entity: &found.entity,
            at,
            event: None,
        };
        self.rules.exception(rule, [base])
    }

    /// Returns the previous rules of the group that contains the rule. The delays of the
    /// rules that create their events must be known.
    pub(crate) fn previous(&self, rule: &Rule, delays: &Delays) -> Vec<Previous<'_>> {
        let previous = self.rules.previous(rule);
        previous
            .filter_map(|rule| {
                let Outcome::Emit { entity, .. } = &rule.outcome else {
                    return None;
                };
                Some(Previous {
                    rule: &rule.id,
                    base: rule.pattern(entity)?,
                    valid: rule.valid,
                    longest: delays.longest(rule, entity),
                })
            })
            .collect()
    }

    /// Returns the positions of the rule at `position` and of further rules that can be evaluated
    /// before the results of the rule are added. Their number is limited, because the results of
    /// the further rules remain in memory until their events are added.
    fn independent_rules(
        &self,
        position: usize,
        creators_end: &[usize],
        skipped: &[Skipped],
        is_waiting: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let rules = self.rules.rules();
        let is_independent = |&other: &usize| {
            other == position
                || creators_end[other] <= position
                    && is_waiting(other)
                    && self.skipped_sources(&rules[other], skipped).is_empty()
        };
        let most = if self.threads > 1 {
            self.threads.saturating_mul(RULES_FOR_EACH_THREAD)
        } else {
            1
        };
        let positions = (position..rules.len()).filter(is_independent);
        positions.take(most).collect()
    }

    /// Returns the ids of the skipped rules that create events for the rule or precede it
    /// in a group.
    fn skipped_sources(&self, rule: &Rule, skipped: &[Skipped]) -> Vec<String> {
        let is_previous = |other: &Rule| self.rules.previous(rule).any(|one| one.id == other.id);
        let sources = skipped.iter().filter_map(|one| self.rules.rule(&one.rule));
        sources
            .filter(|other| other.creates_for(rule) || is_previous(other))
            .map(|other| other.id.clone())
            .collect()
    }

    /// Returns the value to compare for each cause that has it. All rules that link the cause
    /// must name the same value.
    fn preferences(
        &self,
        events: &[Event],
        links: &BTreeSet<(usize, usize, usize)>,
    ) -> BTreeMap<usize, (String, Number)> {
        let mut names: BTreeMap<usize, BTreeSet<Option<&String>>> = BTreeMap::new();
        for &(cause, _, rule) in links {
            let name = self.rules.rules()[rule].prefer_largest.as_ref();
            names.entry(cause).or_default().insert(name);
        }
        let preferences = names.into_iter().filter_map(|(cause, mut names)| {
            let name = names.pop_first().flatten().filter(|_| names.is_empty())?;
            match events.get(cause)?.value(name)? {
                Value::Number(number) => Some((cause, (name.clone(), *number))),
                Value::Text(_) => None,
            }
        });
        preferences.collect()
    }

    fn incidents(
        &self,
        events: &[Event],
        silent: &[Cause],
        graph: &Graph,
        groups: Vec<Group>,
        links: &BTreeSet<(usize, usize, usize)>,
    ) -> Vec<Incident> {
        let id = |event: usize| match events.get(event) {
            Some(event) => event.id().to_owned(),
            None => silent[event - events.len()].id.clone(),
        };
        let ids = |of: BTreeSet<usize>| -> Vec<String> {
            let mut of: Vec<usize> = of.into_iter().collect();
            of.sort_unstable_by_key(|&event| (events[event].at(), event));
            of.into_iter().map(&id).collect()
        };
        let mut links_to: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for &(cause, effect, rule) in links {
            links_to.entry(effect).or_default().push((cause, rule));
        }
        let mut incidents: Vec<(Option<Timestamp>, Incident)> = Vec::new();
        for group in groups {
            let effects = group.events.iter().chain(&group.created);
            let of_group = effects.flat_map(|&effect| {
                let links = links_to.get(&effect).into_iter().flatten();
                links.map(move |&(cause, rule)| (cause, effect, rule))
            });
            let mut links: Vec<(Timestamp, Link)> = of_group
                .map(|(cause, effect, rule)| {
                    let rule = &self.rules.rules()[rule];
                    let link = Link {
                        cause: id(cause),
                        effect: id(effect),
                        rule: rule.id.clone(),
                        version: rule.version,
                    };
                    (events[effect].at(), link)
                })
                .collect();
            links.sort_unstable();
            let selected = group.causes.iter().take(group.tied);
            let first = selected
                .filter_map(|(cause, _)| events.get(*cause))
                .chain(group.events.iter().map(|&event| &events[event]))
                .map(Event::at)
                .min();
            let causes = group.causes.into_iter().map(|(cause, of)| {
                let known = events.get(cause).map(|event| Cause {
                    id: event.id().to_owned(),
                    kind: event.kind().to_owned(),
                    entity: event.entity().to_owned(),
                    at: Some(event.at()),
                    events: Vec::new(),
                    weight: None,
                });
                Cause {
                    weight: graph.weight(cause, &of).and_then(number),
                    events: ids(of),
                    ..known.unwrap_or_else(|| silent[cause - events.len()].clone())
                }
            });
            let incident = Incident {
                causes: causes.collect(),
                tied: group.tied,
                events: ids(group.events),
                links: links.into_iter().map(|(_, link)| link).collect(),
                prefer_largest: group.compared.map(|compared| Preference {
                    value: compared.value,
                    causes: compared
                        .causes
                        .into_iter()
                        .map(|(cause, number)| (id(cause), number))
                        .collect(),
                }),
            };
            incidents.push((first, incident));
        }
        incidents.sort_by(|(a, one), (b, other)| {
            let by_weight = other.weight().cmp(&one.weight());
            let by_time =
                (a, &one.causes[0].id, &one.events).cmp(&(b, &other.causes[0].id, &other.events));
            by_weight.then(by_time)
        });
        incidents
            .into_iter()
            .map(|(_, incident)| incident)
            .collect()
    }

    /// `known` contains the events of the excluded results.
    fn unexplained(
        &self,
        events: &[Event],
        graph: &Graph,
        groups: &[Group],
        mut known: BTreeSet<usize>,
    ) -> Vec<String> {
        let mut visited = Visited::default();
        for of in graph.created.iter().flatten() {
            visited.visit(of, |event| {
                known.insert(event);
            });
        }
        for group in groups {
            known.extend(&group.events);
            known.extend(group.causes.iter().map(|(cause, _)| cause));
        }
        let mut unexplained: Vec<&Event> = events[..graph.input]
            .iter()
            .enumerate()
            .filter(|(i, event)| !known.contains(i) && !self.rules.is_context(event.kind()))
            .map(|(_, event)| event)
            .collect();
        unexplained.sort_by_key(|event| event.at());
        unexplained
            .into_iter()
            .map(|event| event.id().to_owned())
            .collect()
    }

    fn ignored(&self, events: &[Event]) -> (Ignored, Vec<IgnoredValue>) {
        let mut ignored = self.rules.ignored.clone();
        let mut reported = Vec::new();
        for (field, &limit) in &self.rules.ignored_above {
            let mut counts: BTreeMap<Value, usize> = BTreeMap::new();
            for event in events {
                for value in matching::values(event, field, &self.topology) {
                    *counts.entry(value).or_default() += 1;
                }
            }
            let listed = ignored.entry(field.clone()).or_default();
            for (value, events) in counts {
                if u32::try_from(events).is_ok_and(|events| events <= limit) {
                    continue;
                }
                if listed.insert(value.clone()) {
                    reported.push(IgnoredValue {
                        field: field.clone(),
                        value,
                        events,
                    });
                }
            }
        }
        (ignored, reported)
    }
}

/// A previous rule in an ordered group of rules.
pub(crate) struct Previous<'a> {
    rule: &'a str,
    /// The pattern of the base event.
    base: &'a Pattern,
    valid: Period,
    /// The longest time from the base event to the decision whether the rule matches.
    longest: TimeSpan,
}

/// The first created event for each rule and base event, or `None` for an excluded result.
pub(crate) type Results = BTreeMap<String, BTreeMap<usize, Option<usize>>>;

/// Returns the time since which none of the previous rules can have a further match with the
/// base event. The time does not depend on other events. Without such a rule, the result is
/// the earliest possible time.
pub(crate) fn decision(previous: &[Previous<'_>], base: &Event) -> Timestamp {
    let previous = previous.iter();
    let ends = previous
        .filter(|previous| {
            previous.valid.contains(base.at()) && contains_alone(previous.base, base)
        })
        .map(|previous| base.at() + previous.longest);
    ends.max().unwrap_or(Timestamp::from_millis(i64::MIN))
}

/// Returns the rule that already has a result for the base event, and the created event. The
/// event is `None` if the result is excluded.
pub(crate) fn first_result<'a>(
    previous: &[Previous<'a>],
    results: &Results,
    base: usize,
) -> Option<(&'a str, Option<usize>)> {
    previous.iter().find_map(|previous| {
        let created = results.get(previous.rule)?.get(&base)?;
        Some((previous.rule, *created))
    })
}

/// Returns the cause and the effect of each link of a match.
fn causal_links(rule: &Rule, of: &[Matched]) -> impl Iterator<Item = (usize, usize)> {
    let mut causes = Vec::new();
    let mut effects = Vec::new();
    for (pattern, of) in rule.patterns.iter().zip(of) {
        match &rule.outcome {
            Outcome::Cause(cause) if *cause == pattern.name => causes.extend(of.iter()),
            _ => effects.extend(of.iter()),
        }
    }
    let effects_of = move |cause| effects.clone().into_iter().map(move |to| (cause, to));
    causes.into_iter().flat_map(effects_of)
}

/// Combines the matches of the same entity and kind that can have a common time
/// into one cause, and adds their links. The indices of the causes follow the
/// indices of the events.
fn silent_causes(
    found: BTreeSet<(SilentMatch, usize)>,
    events: &[Event],
    links: &mut BTreeSet<(usize, usize, usize)>,
    ids: &mut Ids,
) -> Vec<Cause> {
    let mut causes: Vec<Cause> = Vec::new();
    let mut explained: Vec<BTreeSet<(Timestamp, usize)>> = Vec::new();
    let mut open: Option<Timestamp> = None;
    for (found, rule) in found {
        let is_same = causes
            .last()
            .is_some_and(|cause| cause.kind == found.kind && cause.entity == found.entity);
        if !(is_same && open.is_some_and(|last| found.first <= last)) {
            open = Some(found.last);
            explained.push(BTreeSet::new());
            causes.push(Cause {
                id: String::new(),
                kind: found.kind,
                entity: found.entity,
                at: None,
                events: Vec::new(),
                weight: None,
            });
        }
        let cause = events.len() + causes.len() - 1;
        links.extend(found.events.iter().map(|&event| (cause, event, rule)));
        let of = found
            .events
            .iter()
            .map(|&event| (events[event].at(), event));
        if let Some(explained) = explained.last_mut() {
            explained.extend(of);
        }
    }
    for (cause, of) in causes.iter_mut().zip(explained) {
        let prefix = format!("{}@{}", cause.kind, cause.entity);
        cause.id = ids.add(&prefix, of.first().map(|&(_, first)| &events[first]));
    }
    causes
}

fn number(weight: Thousandths) -> Option<Number> {
    Number::new(weight as f64 / 1_000.0)
}

/// Returns the position of the pattern that provides the entity of the created event, or of
/// the cause.
fn base_pattern(rule: &Rule) -> Option<usize> {
    let mut patterns = rule.patterns.iter();
    patterns.position(|pattern| pattern.name == *rule.base())
}

/// `base` is the event that provides the entity of the created event, or the cause.
fn excluded_result(
    rule: &Rule,
    exception: &Exception,
    base: usize,
    of: &[Matched],
    events: &[Event],
) -> Excluded {
    let of_patterns = rule.patterns.iter().zip(of);
    let mut listed: Vec<usize> = of_patterns
        .flat_map(|(pattern, of)| listed(pattern, of))
        .collect();
    listed.sort_unstable_by_key(|&event| (events[event].at(), event));
    let ids = listed.iter().map(|&event| events[event].id().to_owned());
    Excluded {
        rule: rule.id.clone(),
        version: rule.version,
        reason: exception.reason().to_owned(),
        entity: events[base].entity().to_owned(),
        at: Some(events[base].at()),
        events: ids.collect(),
        count: count(rule, of),
    }
}

/// Returns the event that provides the entity of the created event, or the cause.
fn base_event(rule: &Rule, of: &[Matched]) -> Option<usize> {
    of[base_pattern(rule)?].last()
}

/// The results of a rule. Two matches have the same result if they contain the same events, and
/// the events of the patterns with a single event are the same as well.
struct Seen {
    /// Compares the events of matches that can refer to a common list. The other matches are
    /// distinguished by the sorted events in the key.
    has_lists: bool,
    results: BTreeMap<SeenKey, Vec<SeenMatch>>,
}

/// The events of a match, if they are compared, and the created event.
type SeenMatch = (Vec<Matched>, Option<usize>);

/// The entity, the single events and the other events of a match.
type SeenKey = (String, BTreeSet<usize>, Vec<usize>);

impl Seen {
    fn new(rule: &Rule) -> Self {
        let mut patterns = rule.patterns.iter();
        let has_single = patterns.clone().any(|one| one.quantity == Quantity::One);
        Self {
            has_lists: has_single && patterns.any(|one| one.max_listed_events.is_some()),
            results: BTreeMap::new(),
        }
    }

    fn key(&self, rule: &Rule, entity: &str, of: &[Matched]) -> SeenKey {
        let mut events = Vec::new();
        if !self.has_lists {
            events.extend(matched::all(of));
            events.sort_unstable();
        }
        (entity.to_owned(), single_events(rule, of), events)
    }

    fn get(&self, key: &SeenKey, of: &[Matched]) -> Option<Option<usize>> {
        let mut results = self.results.get(key)?.iter();
        let is_same = |seen: &[Matched]| !self.has_lists || matched::has_same_events(seen, of);
        let (_, result) = results.find(|(seen, _)| is_same(seen))?;
        Some(*result)
    }

    fn insert(&mut self, key: SeenKey, of: &[Matched], result: Option<usize>) {
        let of = if self.has_lists {
            of.to_vec()
        } else {
            Vec::new()
        };
        self.results.entry(key).or_default().push((of, result));
    }
}

/// Returns the events of the patterns with a single event.
fn single_events(rule: &Rule, of: &[Matched]) -> BTreeSet<usize> {
    let patterns = rule.patterns.iter().zip(of);
    patterns
        .filter(|(pattern, _)| pattern.quantity == Quantity::One)
        .flat_map(|(_, of)| of.iter())
        .collect()
}

/// Returns the event that a rule with [`Outcome::Emit`] creates for a match. `kept` contains the
/// last events with each value.
fn created_event<'a>(
    rule: &'a Rule,
    id: String,
    of: &[Matched],
    decided_at: Timestamp,
    events: &[Event],
    kept: &mut BTreeMap<&'a str, LastWith>,
) -> Option<Event> {
    let Outcome::Emit { kind, at, keep, .. } = &rule.outcome else {
        return None;
    };
    let place = base_event(rule, of)?;
    let occurred = at.as_ref().and_then(|name| {
        let mut patterns = rule.patterns.iter().zip(of);
        let (_, of) = patterns.find(|(pattern, _)| pattern.name == *name)?;
        of.first().map(|event| events[event].at())
    });
    let at = occurred.unwrap_or(decided_at);
    let mut event = Event::new(id, kind, events[place].entity(), at);
    for name in keep {
        let value = events[place].value(name).or_else(|| {
            let last = kept.entry(name).or_default();
            let has_value = |event: usize| events[event].value(name).is_some();
            let sources = of.iter().filter_map(|of| last.find(of, has_value));
            let source = sources.max_by_key(|&event| (events[event].at(), event))?;
            events[source].value(name)
        });
        if let Some(value) = value {
            event = event.with_value(name, value.clone());
        }
    }
    Some(event)
}

fn finding(
    rule: &Rule,
    event: Event,
    decided_at: Timestamp,
    of: &[Matched],
    events: &[Event],
) -> Finding {
    Finding {
        event,
        decided_at,
        rule: rule.id.clone(),
        version: rule.version,
        events: ids_by_pattern(rule, of, events),
        count: count(rule, of),
        is_used: false,
    }
}

fn waiting(rule: &Rule, found: &Match, events: &[Event]) -> Pending {
    Pending {
        until: found.at,
        rule: rule.id.clone(),
        version: rule.version,
        events: ids_by_pattern(rule, &found.events, events),
        count: count(rule, &found.events),
    }
}

fn ids_by_pattern(rule: &Rule, of: &[Matched], events: &[Event]) -> BTreeMap<String, Vec<String>> {
    let of_patterns = rule.patterns.iter().zip(of);
    of_patterns
        .map(|(pattern, of)| {
            let ids = listed(pattern, of).map(|event| events[event].id().to_owned());
            (pattern.name.clone(), ids.collect())
        })
        .collect()
}

/// Returns the events of the pattern that a result lists.
pub(crate) fn listed(pattern: &Pattern, of: &Matched) -> impl Iterator<Item = usize> {
    let limit = pattern.max_listed_events;
    of.iter()
        .take(limit.map_or(usize::MAX, |limit| limit as usize))
}

/// Returns the number of all events of each pattern for which the number of listed events is
/// limited.
pub(crate) fn count(rule: &Rule, of: &[Matched]) -> BTreeMap<String, usize> {
    let of_patterns = rule.patterns.iter().zip(of);
    let limited = of_patterns.filter(|(pattern, _)| pattern.max_listed_events.is_some());
    limited
        .map(|(pattern, of)| (pattern.name.clone(), of.len()))
        .collect()
}

/// Returns the valid events sorted by id, which makes the result independent of the
/// input order, and one error for each problem of the other events.
fn checked(events: impl IntoIterator<Item = Event>) -> (Vec<Event>, Vec<EventError>) {
    let mut by_id: BTreeMap<String, Event> = BTreeMap::new();
    let mut errors = BTreeSet::new();
    let mut invalid = BTreeSet::new();
    for event in events {
        let found = EventError::of(&event);
        if !found.is_empty() {
            invalid.insert(event.id().to_owned());
            errors.extend(found);
        }
        match by_id.get(event.id()) {
            Some(known) if *known != event && !event.id().trim().is_empty() => {
                invalid.insert(event.id().to_owned());
                errors.insert(EventError::DuplicateId(event.id().to_owned()));
            }
            Some(_) => {}
            None => {
                by_id.insert(event.id().to_owned(), event);
            }
        }
    }
    by_id.retain(|id, _| !invalid.contains(id));
    (by_id.into_values().collect(), errors.into_iter().collect())
}
