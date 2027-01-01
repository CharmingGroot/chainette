mod condition;

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use crate::budget::Budget;
use crate::correlate::{Applied, Previous, decision, first_result, listed};
use crate::matched::{self, Matched};
use crate::matching::{self, Given, Match, Settings, SilentMatch};
use crate::once::Used;
use crate::rules::{Period, Range, Share, Sum};
use crate::select::{Comparison, Selection};
use crate::{
    Correlator, Count, Disabled, Errors, Event, EventError, EventSum, EventValue, Exception, Field,
    Outcome, Pattern, Provisional, Quantity, Relation, Rule, Skipped, TimeLimit, TimeSpan,
    Timestamp, Tolerance, Value,
};

pub use condition::{Condition, ConditionState, ConditionType, ConditionValue, Explanation};
use condition::{Found, Values, number, values};

impl Correlator {
    /// Applies the rules and returns an [`Explainer`] for the same events. The
    /// parameters are described in [`Correlator::run`]. The number of comparisons for an
    /// explanation is not limited.
    pub fn explainer(
        &self,
        events: impl IntoIterator<Item = Event>,
        as_of: Timestamp,
    ) -> Result<Explainer<'_>, Errors<EventError>> {
        let mut applied = self.apply(events, as_of)?;
        let (_, provisional) = self.complete(&mut applied);
        let ids = applied.events.iter().map(|event| event.id().to_owned());
        Ok(Explainer {
            correlator: self,
            positions: ids.zip(0..).collect(),
            provisional: provisional
                .into_iter()
                .map(|(result, of)| (result.event.id().to_owned(), (result, of)))
                .collect(),
            applied,
            disabled: self.disabled(),
            as_of,
        })
    }
}

/// Evaluates the conditions of a rule for given events.
///
/// ```
/// use chainette::{
///     Correlator, Event, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit, TimeSpan,
///     Timestamp, Topology,
/// };
///
/// let slows = Rule::new("disk-peak-slows-users", Outcome::cause("peak"))
///     .event(Pattern::one("peak").kind("disk_peak"))
///     .event(Pattern::one("slow").kind("slow_response"))
///     .relate(Relation::linked("uses", "slow", "peak"))
///     .time(TimeLimit::new("peak", "slow", TimeSpan::from_mins(10)));
/// let rules = RuleSet::builder().rule(slows).build()?;
/// let topology = Topology::builder().link("web", "uses", "db").build()?;
/// let correlator = Correlator::new(rules, topology)?;
///
/// let minute = |minute: i64| Timestamp::from_millis(minute * 60_000);
/// let events = [
///     Event::new("e1", "disk_peak", "db", minute(0)),
///     Event::new("e2", "slow_response", "web", minute(12)),
/// ];
/// let explainer = correlator.explainer(events, minute(60))?;
/// let explanation = explainer.explain("disk-peak-slows-users", &["e1", "e2"])?;
///
/// let failed = explanation.failed().unwrap();
/// assert_eq!(failed.requirement(), "`slow` occurs between 0s and 10m after `peak`");
/// assert_eq!(failed.found(), Some("12m"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Explainer<'a> {
    correlator: &'a Correlator,
    applied: Applied,
    /// The index of each event by id.
    positions: BTreeMap<String, usize>,
    /// The provisional results by id.
    provisional: BTreeMap<String, (Provisional, Vec<Matched>)>,
    disabled: Vec<Disabled>,
    as_of: Timestamp,
}

impl Explainer<'_> {
    /// Evaluates whether one match of the rule contains all given events.
    ///
    /// `events` lists ids of input events or created events. An empty list
    /// evaluates whether the rule matches any events. A cause without an event is
    /// evaluated by [`Explainer::explain_silent`].
    pub fn explain(&self, rule: &str, events: &[&str]) -> Result<Explanation, ExplainError> {
        self.evaluate(self.rule(rule)?, events, None)
    }

    /// Returns the errors of the events that were excluded, as described in
    /// [`Correlator::skip_invalid_events`].
    pub fn invalid_events(&self) -> &[EventError] {
        &self.applied.invalid
    }

    /// Returns the disabled rules, as in [`Report::disabled`](crate::Report::disabled).
    pub fn disabled(&self) -> &[Disabled] {
        &self.disabled
    }

    /// Evaluates whether the rule links the given events to a cause without an
    /// event at `entity`.
    pub fn explain_silent(
        &self,
        rule: &str,
        entity: &str,
        events: &[&str],
    ) -> Result<Explanation, ExplainError> {
        let rule = self.rule(rule)?;
        let silent = rule.patterns.iter().find(|pattern| pattern.silent);
        let silent = silent.ok_or_else(|| ExplainError::NotSilent(rule.id.clone()))?;
        self.evaluate(rule, events, Some((silent, entity)))
    }

    /// Explains a result of [`Report::created`](crate::Report::created) or
    /// [`Report::provisional`](crate::Report::provisional) with the events of this result.
    ///
    /// All conditions of the rule are satisfied. For a provisional result, they are evaluated
    /// as if no further events occur, and [`Explanation::until`] returns the time of the
    /// decision.
    pub fn explain_result(&self, id: &str) -> Result<Explanation, ExplainError> {
        let created = self.positions.get(id).and_then(|&position| {
            let position = position.checked_sub(self.applied.given)?;
            let created = &self.applied.created[position];
            Some((created.rule(), &self.applied.sources[position], None))
        });
        let provisional = || {
            let (found, of) = self.provisional.get(id)?;
            Some((found.rule(), of, Some(found.until())))
        };
        let found = created.or_else(provisional);
        let (rule, of, until) = found.ok_or_else(|| ExplainError::UnknownResult(id.to_owned()))?;
        let rule = self.rule(rule)?;
        let events = rule.patterns.iter().zip(of);
        let events = events.map(|(pattern, of)| (pattern.name.clone(), of.iter().collect()));
        let case = self.case(rule, None, &[]);
        Ok(Explanation {
            result: Some(id.to_owned()),
            until,
            ..case.matched(&case.steps(false), events.collect())
        })
    }

    fn rule(&self, id: &str) -> Result<&Rule, ExplainError> {
        let mut skipped = self.applied.skipped.iter();
        if let Some(skipped) = skipped.find(|skipped| skipped.rule == id) {
            return Err(ExplainError::Skipped(skipped.clone()));
        }
        let mut disabled = self.correlator.rules.disabled().iter();
        if disabled.any(|rule| rule.id == id) {
            return Err(ExplainError::Disabled(id.to_owned()));
        }
        let rules = self.correlator.rules.rules();
        rules
            .iter()
            .find(|rule| rule.id == id)
            .ok_or_else(|| ExplainError::UnknownRule(id.to_owned()))
    }

    fn evaluate(
        &self,
        rule: &Rule,
        ids: &[&str],
        silent: Option<(&Pattern, &str)>,
    ) -> Result<Explanation, ExplainError> {
        let mut wanted = BTreeSet::new();
        for id in ids {
            let position = self.positions.get(*id).copied();
            wanted.insert(position.ok_or_else(|| ExplainError::UnknownEvent((*id).to_owned()))?);
        }
        let assumed = silent.map_or_else(Vec::new, |(pattern, entity)| {
            self.assumed(rule, pattern, entity)
        });
        let mut case = self.case(rule, silent, &assumed);
        case.selections = rule.patterns.iter().map(|of| self.selection(of)).collect();
        Ok(case.explanation(&wanted))
    }

    /// Returns a case without selections.
    fn case<'s>(
        &'s self,
        rule: &'s Rule,
        silent: Option<(&'s Pattern, &'s str)>,
        assumed: &'s [Event],
    ) -> Case<'s> {
        Case {
            explainer: self,
            rule,
            silent,
            selections: Vec::new(),
            events: self.applied.events.iter().chain(assumed).collect(),
            assumed,
            budget: Budget::unlimited(),
            previous: self.correlator.previous(rule, &self.applied.delays),
        }
    }

    fn selection<'s>(&'s self, pattern: &'s Pattern) -> Selection<'s> {
        let topology = &self.correlator.topology;
        let delays = &self.applied.delays;
        Selection::new(pattern, &self.applied.events, topology, delays, self.as_of)
    }

    /// Returns a cause for each time at which it can explain a first event.
    fn assumed(&self, rule: &Rule, silent: &Pattern, entity: &str) -> Vec<Event> {
        let mut times = BTreeSet::new();
        for limit in &rule.times {
            let other = if limit.from == silent.name {
                &limit.to
            } else if limit.to == silent.name {
                &limit.from
            } else {
                continue;
            };
            let other = rule.pattern(other);
            if let Some(other) = other.filter(|other| other.quantity != Quantity::None) {
                let selection = self.selection(other);
                let events = &self.applied.events;
                let positions = events.positions(other);
                times.extend(
                    positions
                        .iter()
                        .map(|&position| &events[position])
                        .filter(|event| selection.contains(event))
                        .map(|event| matching::limit_of_cause(limit, &silent.name, event.at()).1),
                );
            }
        }
        let kind = silent.kinds.first().map_or("", String::as_str);
        times
            .into_iter()
            .map(|at| Event::new("", kind, entity, at))
            .collect()
    }
}

/// A condition of a rule, in the order of evaluation.
#[derive(Clone, Copy)]
enum Step<'a> {
    /// The entries select all given events. Reported only if failed.
    Selected,
    Pattern(&'a Pattern),
    /// The entries match events with different sources. Reported only if failed.
    Separate,
    Time(&'a TimeLimit),
    Relation(&'a Relation),
    Count(&'a Pattern, &'a Count),
    Sum(&'a Pattern, &'a Count, &'a Sum),
    MinPercent(&'a Share),
    Absent(&'a Pattern),
    /// The event of the pattern occurred in the period of the rule. For a cause without an
    /// event, the condition applies to the first explained event.
    Valid(&'a String),
    /// The previous rules of the group have no result for the event of the pattern.
    First(&'a String),
    /// No other match contains the events of the patterns with `once`.
    Once,
    NotExplained,
    /// No exception applies to the event of the pattern or to the cause without an event.
    NotExcluded(&'a String),
}

/// A rule with the given events, evaluated with one condition after another.
struct Case<'a> {
    explainer: &'a Explainer<'a>,
    rule: &'a Rule,
    silent: Option<(&'a Pattern, &'a str)>,
    /// The selection of each pattern.
    selections: Vec<Selection<'a>>,
    /// All events, followed by the assumed causes.
    events: Vec<&'a Event>,
    assumed: &'a [Event],
    budget: Budget,
    previous: Vec<Previous<'a>>,
}

type Assigned<'a> = Vec<(usize, &'a str)>;

impl<'a> Case<'a> {
    fn explanation(&self, wanted: &BTreeSet<usize>) -> Explanation {
        let steps = self.steps(!wanted.is_empty());
        let assignments = self.assignments(wanted);
        let mut best: Option<(usize, Assigned<'a>, Option<Match>, Option<Rule>)> = None;
        for assigned in assignments {
            let mut passed = 0;
            let mut last = (None, None);
            for step in 0..steps.len() {
                let Some(found) = self.passes(&steps[..=step], &assigned) else {
                    break;
                };
                passed = step + 1;
                if let Some(found) = found {
                    last = (Some(found.0), Some(found.1));
                }
            }
            if best.as_ref().is_none_or(|(most, ..)| passed > *most) {
                best = Some((passed, assigned, last.0, last.1));
            }
        }
        let (passed, assigned, found, rule) = best.unwrap_or_default();
        let mut events: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        if let (Some(found), Some(rule)) = (found, rule) {
            let names = rule.patterns.into_iter().map(|pattern| pattern.name);
            events.extend(names.zip(found.events.iter().map(|of| of.iter().collect())));
        }
        if passed == steps.len() {
            return self.matched(&steps, events);
        }
        let mut given: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &(event, name) in &assigned {
            given.entry(name.to_owned()).or_default().push(event);
        }
        for (name, of) in &events {
            given.entry(name.clone()).or_insert_with(|| of.clone());
        }
        let failed = self.failed(steps[passed], &steps[..=passed], &assigned, wanted);
        Explanation {
            conditions: self.conditions(&steps, &given, &events, Some((passed, failed))),
            selects_events: wanted.is_empty() || passed > 0,
            events: BTreeMap::new(),
            ..self.matched(&[], BTreeMap::new())
        }
    }

    /// Returns the explanation of a match with these events for each pattern.
    fn matched(&self, steps: &[Step<'a>], events: BTreeMap<String, Vec<usize>>) -> Explanation {
        let conditions = self.conditions(steps, &events, &events, None);
        let (mut ids, mut count) = (BTreeMap::new(), BTreeMap::new());
        for (name, of) in events {
            let (listed, all) = self.listed(&name, &of);
            count.extend(all.map(|all| (name.clone(), all)));
            ids.insert(name, listed.into_iter().map(str::to_owned).collect());
        }
        Explanation {
            rule: self.rule.id.clone(),
            version: self.rule.version,
            result: None,
            until: None,
            conditions,
            selects_events: true,
            events: ids,
            count,
        }
    }

    /// Returns the ids of the events that a result lists for the pattern, and the number of all
    /// events if the number of listed events is limited.
    fn listed<'s>(&'s self, name: &str, of: &'s [usize]) -> (Vec<&'s str>, Option<usize>) {
        let limit = self.rule.pattern(name).and_then(|of| of.max_listed_events);
        let mut ids: Vec<&str> = self.real(of).map(Event::id).collect();
        let all = limit.map(|_| ids.len());
        ids.truncate(limit.map_or(usize::MAX, |limit| limit as usize));
        (ids, all)
    }

    /// `all` contains the events that satisfy the conditions before the failed step, whose
    /// position is part of `failed`. `events` contains only the given events for each pattern
    /// with a given event.
    fn conditions(
        &self,
        steps: &[Step<'a>],
        events: &BTreeMap<String, Vec<usize>>,
        all: &BTreeMap<String, Vec<usize>>,
        failed: Option<(usize, Found)>,
    ) -> Vec<Condition> {
        let (position, mut failed) = failed.map_or((steps.len(), None), |(at, of)| (at, Some(of)));
        let mut conditions = Vec::new();
        for (i, &step) in steps.iter().enumerate() {
            if matches!(step, Step::Selected | Step::Separate) && i != position {
                continue;
            }
            let events = match step {
                Step::Count(..)
                | Step::Sum(..)
                | Step::Relation(Relation::Sum { .. })
                | Step::MinPercent(_) => all,
                Step::Valid(_) if self.silent.is_some() => all,
                _ => events,
            };
            let (state, found) = match i.cmp(&position) {
                Ordering::Less => (ConditionState::Satisfied, self.satisfied(step, events)),
                Ordering::Equal => (ConditionState::Failed, failed.take().unwrap_or_default()),
                Ordering::Greater => (ConditionState::NotEvaluated, Found::default()),
            };
            let (condition_type, patterns, expected) = self.expected(step);
            conditions.push(Condition {
                condition_type,
                patterns: patterns.into_iter().cloned().collect(),
                requirement: self.requirement(step),
                expected,
                state,
                found,
            });
        }
        conditions
    }

    /// Time limits precede relations, because they reduce the number of events to
    /// evaluate.
    fn steps(&self, has_events: bool) -> Vec<Step<'a>> {
        let (absent, present): (Vec<&Pattern>, Vec<&Pattern>) = self
            .rule
            .patterns
            .iter()
            .partition(|pattern| pattern.quantity == Quantity::None);
        let mut steps = Vec::new();
        if has_events {
            steps.push(Step::Selected);
        }
        steps.extend(present.iter().copied().map(Step::Pattern));
        steps.push(Step::Separate);
        let valid = Step::Valid(self.rule.base());
        let is_limited = self.rule.valid.is_limited();
        if is_limited && self.silent.is_none() {
            steps.push(valid);
        }
        let times = self.rule.times.iter();
        steps.extend(
            times
                .filter(|limit| !self.has_absent(&[&limit.from, &limit.to]))
                .map(Step::Time),
        );
        let relations = self.rule.relations.iter();
        steps.extend(
            relations
                .filter(|relation| !self.is_of_absent(relation) && !is_sum(relation))
                .map(Step::Relation),
        );
        for pattern in present {
            let Quantity::Many(count) = &pattern.quantity else {
                continue;
            };
            let is_one = *count == Count::at_least(1);
            if count.at_least > 1 || (count.sums.is_empty() && !is_one) {
                steps.push(Step::Count(pattern, count));
            }
            let sums = count.sums.iter();
            steps.extend(sums.map(|sum| Step::Sum(pattern, count, sum)));
        }
        let sums = self.rule.relations.iter().filter(|of| is_sum(of));
        steps.extend(sums.map(Step::Relation));
        steps.extend(self.rule.shares.iter().map(Step::MinPercent));
        steps.extend(absent.into_iter().map(Step::Absent));
        if let Outcome::Emit { entity, .. } = &self.rule.outcome
            && !self.previous.is_empty()
        {
            steps.push(Step::First(entity));
        }
        if self.rule.patterns.iter().any(|pattern| pattern.once) {
            steps.push(Step::Once);
        }
        if self.silent.is_some() {
            steps.push(Step::NotExplained);
        }
        if is_limited && self.silent.is_some() {
            steps.push(valid);
        }
        let mut exceptions = self.explainer.correlator.rules().exceptions(self.rule);
        if exceptions.next().is_some() {
            steps.push(Step::NotExcluded(self.rule.base()));
        }
        steps
    }

    fn has_absent(&self, names: &[&String]) -> bool {
        names.iter().any(|name| {
            let pattern = self.rule.pattern(name);
            pattern.is_some_and(|pattern| pattern.quantity == Quantity::None)
        })
    }

    /// Returns `true` for a link relation, [`Relation::Shared`] or a function of an absent
    /// event. The relation is evaluated together with the absence.
    fn is_of_absent(&self, relation: &Relation) -> bool {
        match relation {
            Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. } => {
                self.has_absent(&[from, to])
            }
            Relation::Shared { of, .. } | Relation::Function { of, .. } => {
                self.has_absent(&of.iter().collect::<Vec<_>>())
            }
            Relation::Same { .. }
            | Relation::Different { .. }
            | Relation::Value { .. }
            | Relation::Sum { .. } => false,
        }
    }

    /// Returns each assignment of the events to the patterns that select them.
    /// Events that match only an absent pattern are omitted. The result is empty
    /// if no pattern selects one of the events.
    fn assignments(&self, wanted: &BTreeSet<usize>) -> Vec<Assigned<'a>> {
        let mut assignments: Vec<Assigned<'a>> = vec![Vec::new()];
        for &event in wanted {
            let (absent, present) = self.selecting(event);
            if present.is_empty() && !absent.is_empty() {
                continue;
            }
            assignments = assignments
                .iter()
                .flat_map(|assigned| {
                    let free = present.iter().filter(|pattern| {
                        pattern.quantity != Quantity::One
                            || assigned.iter().all(|(_, name)| *name != pattern.name)
                    });
                    free.map(|pattern| {
                        let mut assigned = assigned.clone();
                        assigned.push((event, &pattern.name));
                        assigned
                    })
                })
                .collect();
        }
        assignments
    }

    /// Returns the absent and the other patterns that select the event.
    fn selecting(&self, event: usize) -> (Vec<&'a Pattern>, Vec<&'a Pattern>) {
        let is_silent = |pattern: &Pattern| self.silent.is_some() && pattern.silent;
        let patterns = self.rule.patterns.iter().zip(&self.selections);
        patterns
            .filter(|(pattern, of)| !is_silent(pattern) && of.contains(self.events[event]))
            .map(|(pattern, _)| pattern)
            .partition(|pattern| pattern.quantity == Quantity::None)
    }

    /// Returns `None` if the last step fails. The inner value is a match of the
    /// rule with the conditions of `steps`.
    #[expect(clippy::option_option, reason = "a selection has no match")]
    fn passes(
        &self,
        steps: &[Step<'_>],
        assigned: &[(usize, &str)],
    ) -> Option<Option<(Match, Rule)>> {
        match steps.last()? {
            Step::Selected => Some(None),
            Step::Pattern(pattern) => {
                let is_silent = self.silent.is_some() && pattern.silent;
                if is_silent {
                    let origin = |(_, entity)| self.topology().is_origin(entity);
                    return (!self.silent.is_some_and(origin)).then_some(None);
                }
                let selected = self.rule.patterns.iter().zip(&self.selections);
                let mut of_pattern = selected.filter(|(of, _)| of.name == pattern.name);
                let mut events = self.explainer.applied.events.iter();
                of_pattern
                    .any(|(_, of)| events.any(|event| of.contains(event)))
                    .then_some(None)
            }
            Step::NotExplained => {
                let found = self.silent_matches(&self.rule.without_period(), assigned);
                (!found.is_empty()).then_some(None)
            }
            Step::Valid(_) if self.silent.is_some() => {
                let found = self.silent_matches(self.rule, assigned);
                (!found.is_empty()).then_some(None)
            }
            Step::NotExcluded(_) if self.silent.is_some() => {
                let found = self.silent_matches(self.rule, assigned);
                let mut found = found.iter();
                found
                    .any(|found| self.silent_exception(found).is_none())
                    .then_some(None)
            }
            Step::First(_) | Step::Once | Step::NotExcluded(_) => {
                let given = self.given(self.explainer.as_of);
                let accepts_used = matches!(steps.last(), Some(Step::First(_)));
                let accepts_excluded = !matches!(steps.last(), Some(Step::NotExcluded(_)));
                let is_result = |found: &Match| {
                    self.is_first(self.rule.base(), found)
                        && (accepts_used || self.used(found).is_none())
                        && (accepts_excluded || self.exception(found).is_none())
                };
                let found = matching::first_match_where(self.rule, &given, assigned, is_result)?;
                Some(Some((found, self.rule.clone())))
            }
            _ => {
                let rule = self.partial(steps);
                let found =
                    matching::first_match(&rule, &self.given(self.explainer.as_of), assigned)?;
                Some(Some((found, rule)))
            }
        }
    }

    /// Returns `true` if the previous rules are decided and have no result for the event of
    /// the pattern `name`.
    fn is_first(&self, name: &str, found: &Match) -> bool {
        self.previous.is_empty()
            || self.base(name, found).is_some_and(|base| {
                decision(&self.previous, self.events[base]) <= self.explainer.as_of
                    && self.first_result(base).is_none()
            })
    }

    /// Returns an event of a pattern with `once` that is part of another match, and this match.
    fn used(&self, found: &Match) -> Option<(usize, &Used)> {
        let once = self.explainer.applied.once.get(&self.rule.id)?;
        once.conflict(self.rule, &found.events)
    }

    fn exception(&self, found: &Match) -> Option<&Exception> {
        let correlator = self.explainer.correlator;
        correlator.exception(self.rule, &found.events, &self.events)
    }

    fn silent_exception(&self, found: &SilentMatch) -> Option<&Exception> {
        let events = &self.explainer.applied.events;
        let correlator = self.explainer.correlator;
        correlator.silent_exception(self.rule, found, events)
    }

    /// Returns the event of the pattern `name` in the match.
    fn base(&self, name: &str, found: &Match) -> Option<usize> {
        let mut patterns = self.rule.patterns.iter().zip(&found.events);
        let (_, of) = patterns.find(|(pattern, _)| pattern.name == name)?;
        of.first()
    }

    /// Returns the previous rule with a result for the event, and the created event.
    fn first_result(&self, base: usize) -> Option<(&'a str, Option<usize>)> {
        first_result(&self.previous, &self.explainer.applied.results, base)
    }

    fn topology(&self) -> &'a crate::Topology {
        &self.explainer.correlator.topology
    }

    fn given(&self, as_of: Timestamp) -> Given<'_> {
        Given {
            events: &self.explainer.applied.events,
            assumed: self.assumed,
            settings: self.settings(as_of),
        }
    }

    fn settings(&self, as_of: Timestamp) -> Settings<'_> {
        Settings {
            ignored: &self.explainer.applied.ignored,
            functions: &self.explainer.correlator.rules.functions,
            topology: self.topology(),
            delays: &self.explainer.applied.delays,
            as_of,
            budget: &self.budget,
        }
    }

    /// Returns the matches of the given entity without an event that explain all events of
    /// `assigned`.
    fn silent_matches(&self, rule: &Rule, assigned: &[(usize, &str)]) -> Vec<SilentMatch> {
        let Some((_, entity)) = self.silent else {
            return Vec::new();
        };
        let events = &self.explainer.applied.events;
        let settings = self.settings(self.explainer.as_of);
        let found = matching::matches(rule, events, settings);
        let mut silent = matching::silent_matches(rule, events, &found, settings);
        silent.retain(|found| {
            let mut assigned = assigned.iter();
            found.entity == entity && assigned.all(|(event, _)| found.events.contains(event))
        });
        silent
    }

    /// Returns the rule with only the conditions of `steps`.
    fn partial(&self, steps: &[Step<'_>]) -> Rule {
        let absent: BTreeSet<&str> = steps
            .iter()
            .filter_map(|step| match step {
                Step::Absent(pattern) => Some(pattern.name.as_str()),
                _ => None,
            })
            .collect();
        let has = |names: &[&String]| names.iter().any(|name| absent.contains(name.as_str()));
        let mut rule = self.rule.clone();
        if !steps.iter().any(|step| matches!(step, Step::Valid(_))) {
            rule = rule.without_period();
        }
        rule.patterns.retain(|pattern| {
            pattern.quantity != Quantity::None || absent.contains(pattern.name.as_str())
        });
        for pattern in &mut rule.patterns {
            let Quantity::Many(count) = &mut pattern.quantity else {
                continue;
            };
            let mut is_counted = false;
            let mut sums = Vec::new();
            for step in steps {
                match step {
                    Step::Count(of, _) if of.name == pattern.name => is_counted = true,
                    Step::Sum(of, _, sum) if of.name == pattern.name => sums.push((*sum).clone()),
                    _ => {}
                }
            }
            if !is_counted && sums.is_empty() {
                *count = Count::at_least(1);
            }
            count.sums = sums;
        }
        rule.times.retain(|limit| {
            has(&[&limit.from, &limit.to])
                || steps
                    .iter()
                    .any(|step| matches!(step, Step::Time(of) if *of == limit))
        });
        rule.relations.retain(|relation| match relation {
            Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. }
                if has(&[from, to]) =>
            {
                true
            }
            Relation::Shared { of, .. } | Relation::Function { of, .. }
                if has(&of.iter().collect::<Vec<_>>()) =>
            {
                true
            }
            _ => steps
                .iter()
                .any(|step| matches!(step, Step::Relation(of) if *of == relation)),
        });
        rule.shares.retain(|share| {
            steps
                .iter()
                .any(|step| matches!(step, Step::MinPercent(of) if *of == share))
        });
        rule
    }

    /// Returns the names of the patterns with `once`.
    fn once(&self) -> impl Iterator<Item = &'a String> {
        let patterns = self.rule.patterns.iter();
        patterns
            .filter(|pattern| pattern.once)
            .map(|pattern| &pattern.name)
    }

    fn real<'e>(&'e self, of: &'e [usize]) -> impl Iterator<Item = &'e Event> + 'e {
        let real = self.explainer.applied.events.len();
        of.iter()
            .filter(move |&&event| event < real)
            .map(|&event| self.events[event])
    }

    fn requirement(&self, step: Step<'_>) -> String {
        match step {
            Step::Selected => "the entries of the rule select all given events".to_owned(),
            Step::Pattern(pattern) => match self.silent {
                Some((silent, entity)) if silent.name == pattern.name => {
                    format!(
                        "`{}` is the entity `{entity}` without an event",
                        pattern.name
                    )
                }
                _ => format!(
                    "`{}` selects events with {}",
                    pattern.name,
                    selection(pattern)
                ),
            },
            Step::Separate => {
                "each entry matches a different event with a different source".to_owned()
            }
            Step::Time(TimeLimit { from, to, min, max }) => {
                format!("`{to}` occurs between {min} and {max} after `{from}`")
            }
            Step::Relation(relation) => describe(relation),
            Step::Count(pattern, count) => {
                let what = match &count.distinct {
                    Some(field) => format!("distinct values ({field})"),
                    None => "events".to_owned(),
                };
                format!(
                    "`{}` has at least {} {what}{}",
                    pattern.name,
                    count.at_least,
                    within(count)
                )
            }
            Step::Sum(pattern, count, Sum { value, at_least }) => format!(
                "the sum of `{value}` of `{}` is at least {at_least}{}",
                pattern.name,
                within(count)
            ),
            Step::MinPercent(share) => {
                let related = match &share.relation {
                    Relation::Linked { kind, from, to, .. } => {
                        let counted = self.counted(share);
                        let other = if from == counted { to } else { from };
                        format!("entities that are linked to `{other}` by `{kind}`")
                    }
                    Relation::Same { field, .. } => format!("members of the {field}"),
                    _ => "entities".to_owned(),
                };
                format!(
                    "`{}` occurs at {} percent or more of the {related}",
                    self.counted(share),
                    share.part
                )
            }
            Step::Absent(pattern) => format!(
                "no event matches `{}` with its relations and time limits",
                pattern.name
            ),
            Step::Valid(name) => {
                let event = match self.silent {
                    Some(_) => format!("the first event that `{name}` explains"),
                    None => format!("`{name}`"),
                };
                format!(
                    "{event} occurs in the period of the rule, {}",
                    self.rule.valid
                )
            }
            Step::Once => {
                let names: Vec<&str> = self.once().map(String::as_str).collect();
                format!(
                    "no other match of the rule contains the event of `{}`",
                    names.join("` or `")
                )
            }
            Step::First(name) => {
                format!("no previous rule of `first_match` has a result for the event of `{name}`")
            }
            Step::NotExcluded(name) => format!("no exception applies to `{name}`"),
            Step::NotExplained => "one cause without an event explains all given events".to_owned(),
        }
    }

    /// Returns the type, the pattern names and the required values of a condition.
    fn expected(&self, step: Step<'a>) -> (ConditionType, Vec<&'a String>, Values) {
        let patterns = self.rule.patterns.iter();
        match step {
            Step::Selected => {
                let names = patterns.map(|pattern| &pattern.name);
                (ConditionType::Given, names.collect(), Values::new())
            }
            Step::Separate => {
                let present = patterns.filter(|pattern| pattern.quantity != Quantity::None);
                let names = present.map(|pattern| &pattern.name);
                (ConditionType::Source, names.collect(), Values::new())
            }
            Step::Pattern(pattern) => {
                let names = vec![&pattern.name];
                match self.silent {
                    Some((silent, entity)) if silent.name == pattern.name => {
                        let expected = values([("entity", Some(entity.into()))]);
                        (ConditionType::Silent, names, expected)
                    }
                    _ => (ConditionType::Events, names, selected(pattern)),
                }
            }
            Step::Time(TimeLimit { from, to, min, max }) => {
                let expected = [
                    ("min_ms", Some((*min).into())),
                    ("max_ms", Some((*max).into())),
                ];
                (ConditionType::Time, vec![from, to], values(expected))
            }
            Step::Relation(relation) => related(relation),
            Step::Count(pattern, count) => {
                let expected = [
                    ("gte", Some(count.at_least.into())),
                    ("distinct", count.distinct.as_ref().map(Into::into)),
                    ("within_ms", count.within.map(Into::into)),
                ];
                (ConditionType::Count, vec![&pattern.name], values(expected))
            }
            Step::Sum(pattern, count, Sum { value, at_least }) => {
                let expected = [
                    ("value", Some(value.into())),
                    ("gte", number(*at_least)),
                    ("within_ms", count.within.map(Into::into)),
                ];
                (ConditionType::Sum, vec![&pattern.name], values(expected))
            }
            Step::MinPercent(share) => {
                let (_, names, mut expected) = related(&share.relation);
                expected.insert("gte".to_owned(), share.part.into());
                (ConditionType::MinPercent, names, expected)
            }
            Step::Absent(pattern) => (
                ConditionType::Absent,
                vec![&pattern.name],
                selected(pattern),
            ),
            Step::Valid(name) => {
                let Period { from, until } = self.rule.valid;
                let expected = [
                    ("from", from.map(Into::into)),
                    ("until", until.map(Into::into)),
                ];
                (ConditionType::Valid, vec![name], values(expected))
            }
            Step::Once => (ConditionType::Once, self.once().collect(), Values::new()),
            Step::First(name) => (ConditionType::FirstMatch, vec![name], Values::new()),
            Step::NotExcluded(name) => (ConditionType::Exceptions, vec![name], Values::new()),
            Step::NotExplained => {
                let silent = self.silent.map(|(silent, _)| &silent.name);
                let entity = self.silent.map(|(_, entity)| entity.into());
                let expected = values([("entity", entity)]);
                (
                    ConditionType::Unexplained,
                    silent.into_iter().collect(),
                    expected,
                )
            }
        }
    }

    fn satisfied(&self, step: Step<'_>, events: &BTreeMap<String, Vec<usize>>) -> Found {
        let of = |name: &String| -> &[usize] { events.get(name).map_or(&[], Vec::as_slice) };
        match step {
            Step::Pattern(pattern) => {
                let (ids, all) = self.listed(&pattern.name, of(&pattern.name));
                if ids.is_empty() {
                    return Found::default();
                }
                if let Some(all) = all.filter(|&all| all > ids.len()) {
                    let text = format!("{}, {} of {all} events", ids.join(", "), ids.len());
                    return Found::text(text)
                        .with("events", ConditionValue::from_iter(ids))
                        .with("count", all);
                }
                Found::text(ids.join(", ")).with("events", ConditionValue::from_iter(ids))
            }
            Step::Time(limit) => self
                .differences(of(&limit.from), of(&limit.to))
                .unwrap_or_default(),
            Step::Relation(relation) => match relation {
                Relation::Same { field, of: names } => {
                    let all: Vec<usize> = names.iter().flat_map(of).copied().collect();
                    let common = self.common_values(field, &all);
                    let found = Found::text(texts(&common));
                    if common.is_empty() {
                        return found;
                    }
                    found.with("common", ConditionValue::from_iter(&common))
                }
                Relation::Different { field, of: names }
                | Relation::Shared { field, of: names } => {
                    let events = names.iter().flat_map(of).copied();
                    let real = self.explainer.applied.events.len();
                    self.each_value(field, events.filter(|&event| event < real))
                }
                Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. } => {
                    let entities = |name| -> BTreeSet<&str> {
                        let entities = of(name).iter().map(|&event| self.events[event].entity());
                        entities.collect()
                    };
                    let (from, to) = (entities(from), entities(to));
                    let mut found = Found::text(format!("{} to {}", quoted(&from), quoted(&to)));
                    for (name, entities) in [("from", from), ("to", to)] {
                        if !entities.is_empty() {
                            found = found.with(name, ConditionValue::from_iter(entities));
                        }
                    }
                    found
                }
                Relation::Value { first, second, .. } => {
                    self.each_number([first, second], |name| of(name).to_vec())
                }
                Relation::Sum { first, second, .. } => {
                    self.compared_sum(first, second, |name| of(name).to_vec())
                }
                Relation::Function { .. } => Found::default(),
            },
            Step::Count(pattern, count) => {
                let events = of(&pattern.name);
                let Some(field) = &count.distinct else {
                    return Found::text(format!("{} events", events.len()))
                        .with("count", events.len());
                };
                let distinct = events.iter().flat_map(|&event| {
                    matching::values(self.events[event], field, self.topology())
                });
                let distinct: BTreeSet<Value> = distinct.collect();
                Found::text(texts(&distinct))
                    .with("count", distinct.len())
                    .with("values", ConditionValue::from_iter(&distinct))
            }
            Step::Sum(pattern, _, sum) => {
                let events: Vec<&Event> = self.real(of(&pattern.name)).collect();
                let total = matching::sums(&events, &sum.value, None, f64::MIN);
                total.first().map_or_else(Found::default, |&total| {
                    let total = rounded(total);
                    sum_found(total.to_string(), total)
                })
            }
            Step::MinPercent(share) => {
                let share = self.share_of(share, self.rule, |name| of(&name.to_owned()).to_vec());
                share.map_or_else(Found::default, |share| share_found("", share))
            }
            Step::Valid(_) if self.silent.is_some() => {
                let first = self.first(events.values().flatten().copied());
                self.times(first.as_slice())
            }
            Step::Valid(name) => self.times(of(name)),
            Step::Selected
            | Step::Separate
            | Step::Absent(_)
            | Step::First(_)
            | Step::Once
            | Step::NotExplained
            | Step::NotExcluded(_) => Found::default(),
        }
    }

    /// Describes why the last step failed. The other steps are satisfied.
    fn failed(
        &self,
        step: Step<'_>,
        steps: &[Step<'_>],
        assigned: &[(usize, &str)],
        wanted: &BTreeSet<usize>,
    ) -> Found {
        let of = |name: &String| -> Vec<usize> {
            let assigned = assigned.iter().filter(|(_, of)| of == name);
            assigned.map(|(event, _)| *event).collect()
        };
        let is_silent = |name: &String| self.silent.is_some_and(|(silent, _)| silent.name == *name);
        let others = || Found::text("no other events satisfy this and the previous conditions");
        match step {
            Step::Selected => self.unselected(wanted),
            Step::Pattern(pattern) if is_silent(&pattern.name) => {
                Found::text("an origin cannot be a cause without an event")
            }
            Step::Pattern(_) => Found::text("no event"),
            Step::Separate => Found::text("the events have the same source"),
            Step::Time(limit) => {
                if is_silent(&limit.from) || is_silent(&limit.to) {
                    return Found::text(
                        "no time of the cause satisfies the time limits for all events",
                    );
                }
                self.differences(&of(&limit.from), &of(&limit.to))
                    .unwrap_or_else(others)
            }
            Step::Relation(relation @ Relation::Sum { first, second, .. }) => self
                .other_sum(relation, (first, second), steps, assigned)
                .unwrap_or_else(others),
            Step::Relation(relation) => self
                .unrelated(relation, &of, &is_silent)
                .unwrap_or_else(others),
            Step::Count(pattern, count) => {
                let reached = |at_least: u32| {
                    let mut rule = self.partial(steps);
                    for of in &mut rule.patterns {
                        if of.name == pattern.name {
                            of.quantity = Quantity::Many(Count {
                                at_least,
                                ..count.clone()
                            });
                        }
                    }
                    let given = self.given(self.explainer.as_of);
                    matching::first_match(&rule, &given, assigned).is_some()
                };
                let (mut low, mut high) = (0, count.at_least);
                while high - low > 1 {
                    let middle = low + (high - low) / 2;
                    if reached(middle) {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                Found::text(format!("at most {low}")).with("count", low)
            }
            Step::Sum(pattern, count, sum) => self
                .largest_sum(pattern, count, sum, steps, assigned)
                .map_or_else(
                    || Found::text(format!("no event has a number `{}`", sum.value)),
                    |sum| {
                        let sum = rounded(sum);
                        sum_found(format!("at most {sum}"), sum)
                    },
                ),
            Step::MinPercent(share) => self
                .largest_share(share, steps, assigned)
                .map_or_else(others, |share| share_found("at most ", share)),
            Step::Absent(pattern) => self.present(pattern, steps, assigned),
            Step::Valid(name) => {
                let given = match self.silent {
                    Some(_) => self.first_explained(assigned),
                    None => of(name),
                };
                let is_outside =
                    |&event: &usize| !self.rule.valid.contains(self.events[event].at());
                let outside: Vec<usize> = given.into_iter().filter(is_outside).collect();
                if outside.is_empty() {
                    others()
                } else {
                    self.times(&outside)
                }
            }
            Step::First(name) => self.preceded(name, assigned),
            Step::Once => self.other_match(assigned),
            Step::NotExcluded(name) => self.excepted(name, assigned),
            Step::NotExplained => {
                let (_, entity) = self.silent.unwrap_or((&self.rule.patterns[0], ""));
                let causes = self.explaining(entity, assigned);
                if causes.is_empty() {
                    Found::text("separate causes explain the events")
                } else {
                    Found::text(format!("{} explains the events", causes.join(", ")))
                        .with("events", ConditionValue::from_iter(causes))
                }
            }
        }
    }

    /// Returns the first event that each cause without an event explains. The period of the
    /// rule is not evaluated.
    fn first_explained(&self, assigned: &[(usize, &str)]) -> Vec<usize> {
        let found = self.silent_matches(&self.rule.without_period(), assigned);
        let first = found
            .iter()
            .filter_map(|found| self.first(found.events.iter().copied()));
        let first: BTreeSet<usize> = first.collect();
        first.into_iter().collect()
    }

    /// Returns the earliest of the events. The event that represents a cause without an event is
    /// excluded.
    fn first(&self, events: impl Iterator<Item = usize>) -> Option<usize> {
        let real = events.filter(|&event| event < self.explainer.applied.events.len());
        real.min_by_key(|&event| (self.events[event].at(), event))
    }

    /// Lists each event with its time.
    fn times(&self, events: &[usize]) -> Found {
        let events: Vec<&Event> = self.real(events).collect();
        if events.is_empty() {
            return Found::default();
        }
        let text = events
            .iter()
            .map(|event| format!("{}: {}", event.id(), event.at()));
        let text: Vec<String> = text.collect();
        let times = events
            .iter()
            .map(|event| (event.id().to_owned(), event.at().into()));
        Found::text(text.join(", ")).with("values", ConditionValue::Map(times.collect()))
    }

    /// Returns the name of the pattern whose events determine the share.
    fn counted(&self, share: &'a Share) -> &'a str {
        let is_counted = |name: &&&String| {
            let pattern = self.rule.pattern(name);
            pattern.is_some_and(|pattern| matches!(pattern.quantity, Quantity::Many(_)))
        };
        share
            .names()
            .iter()
            .find(is_counted)
            .map_or("", |name| name)
    }

    /// Returns the number of entities with an event and the number of related entities.
    fn share_of(
        &self,
        share: &Share,
        rule: &Rule,
        of: impl Fn(&str) -> Vec<usize>,
    ) -> Option<(usize, usize)> {
        let events = |name: &str| of(name).into_iter().map(|i| self.events[i]).collect();
        let settings = self.settings(self.explainer.as_of);
        let (entities, total) = matching::share_of(share, rule, events, settings)?;
        Some((entities.len(), total))
    }

    /// Returns the largest share that the events reach, as the number of entities with an event
    /// and the number of related entities.
    fn largest_share(
        &self,
        share: &Share,
        steps: &[Step<'_>],
        assigned: &[(usize, &str)],
    ) -> Option<(usize, usize)> {
        let mut rule = self.partial(steps);
        let position = rule.shares.iter().position(|of| of == share)?;
        let mut total = |part: usize, of: usize| {
            rule.shares[position].part = u32::try_from(part).ok()?;
            rule.shares[position].of = u32::try_from(of).ok()?;
            let given = self.given(self.explainer.as_of);
            let found = matching::first_match(&rule, &given, assigned)?;
            let of_pattern = |name: &str| {
                let mut patterns = rule.patterns.iter().zip(&found.events);
                let events = patterns.find(|(pattern, _)| pattern.name == name);
                events.map_or_else(Vec::new, |(_, events)| events.iter().collect())
            };
            Some(self.share_of(share, &rule, of_pattern)?.1)
        };
        let mut all = total(0, 1)?;
        loop {
            let (mut low, mut high) = (0, all + 1);
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                if total(middle, all).is_some() {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            let next = total(low, all)?;
            if next == all {
                return Some((low, all));
            }
            all = next;
        }
    }

    /// Returns the largest minimum that the sum would reach with the events of
    /// `assigned`.
    fn largest_sum(
        &self,
        pattern: &Pattern,
        count: &Count,
        sum: &Sum,
        steps: &[Step<'_>],
        assigned: &[(usize, &str)],
    ) -> Option<f64> {
        let mut rule = self.partial(steps);
        let position = rule
            .patterns
            .iter()
            .position(|of| of.name == pattern.name)?;
        let mut reached = |at_least: f64| {
            if let Quantity::Many(count) = &mut rule.patterns[position].quantity {
                count.sums.last_mut()?.at_least = at_least;
            }
            let given = self.given(self.explainer.as_of);
            let found = matching::first_match(&rule, &given, assigned)?;
            let events: Vec<usize> = found.events[position].iter().collect();
            let events: Vec<&Event> = self.real(&events).collect();
            let sums = matching::sums(&events, &sum.value, count.within, at_least);
            sums.into_iter().min_by(f64::total_cmp)
        };
        let mut low = reached(f64::MIN)?;
        let mut high = sum.at_least;
        for _ in 0..64 {
            let middle = low + (high - low) / 2.0;
            if !(low < middle && middle < high) {
                break;
            }
            match reached(middle) {
                Some(sum) => low = sum,
                None => high = middle,
            }
        }
        Some(low)
    }

    fn unselected(&self, wanted: &BTreeSet<usize>) -> Found {
        let is_unselected = |event: &&usize| {
            let (absent, present) = self.selecting(**event);
            absent.is_empty() && present.is_empty()
        };
        let (mut unselected, mut not_selected) = (Vec::new(), Values::new());
        for &event in wanted.iter().filter(is_unselected) {
            let event = self.events[event];
            let (reason, found) = self.compared(event).unwrap_or_else(|| {
                let kind = [("kind", Some(event.kind().into()))];
                (format!("kind `{}`", event.kind()), values(kind))
            });
            unselected.push(format!("{} ({reason})", event.id()));
            not_selected.insert(event.id().to_owned(), ConditionValue::Map(found));
        }
        if unselected.is_empty() {
            return Found::text("several events are given for an entry with a single event");
        }
        Found::text(format!("no entry selects {}", unselected.join(", ")))
            .with("not_selected", ConditionValue::Map(not_selected))
    }

    /// Describes the comparison with a group that excludes the event. Returns `None`
    /// if the event is excluded by another condition.
    fn compared(&self, event: &Event) -> Option<(String, Values)> {
        let mut selections = self.selections.iter();
        let selection = selections.find(|of| of.contains_alone(event))?;
        selection.comparisons(event).find_map(|(limit, found)| {
            let name = &limit.value;
            let (text, found) = match found {
                Comparison::Median { is_met: true, .. } => return None,
                Comparison::Median {
                    median, members, ..
                } => {
                    let (value, median) = (event.value(name)?, rounded(median));
                    (
                        format!(
                            "`{name}` is {value}, and the median of {members} other members is \
                             {median}"
                        ),
                        values([
                            ("found", Some(value.into())),
                            ("median", number(median)),
                            ("members", Some(members.into())),
                        ]),
                    )
                }
                Comparison::TooFew(members) => (
                    format!("the number of other members with `{name}` is {members}"),
                    values([("members", Some(members.into()))]),
                ),
                Comparison::Undecided(end) => (
                    format!(
                        "the comparison of `{name}` ends at {end}, after the end of the events at \
                         {}",
                        self.explainer.as_of
                    ),
                    values([("until", Some(end.into()))]),
                ),
            };
            let mut found = found;
            found.insert("value".to_owned(), name.into());
            Some((text, found))
        })
    }

    /// Returns the smallest and the largest time between the events.
    fn differences(&self, from: &[usize], to: &[usize]) -> Option<Found> {
        if self.real(from).chain(self.real(to)).count() < from.len() + to.len() {
            return None;
        }
        let differences = from.iter().flat_map(|&from| {
            let from = self.events[from].at();
            to.iter().map(move |&to| self.events[to].at().since(from))
        });
        let differences: BTreeSet<TimeSpan> = differences.collect();
        let (&first, &last) = (differences.first()?, differences.last()?);
        let text = if first == last {
            first.to_string()
        } else {
            format!("{first} to {last}")
        };
        Some(Found::text(text).with("min_ms", first).with("max_ms", last))
    }

    fn common_values(&self, field: &Field, events: &[usize]) -> BTreeSet<Value> {
        let mut common: Option<BTreeSet<Value>> = None;
        for &event in events {
            let values = self.values(field, event).0;
            common = Some(match common {
                Some(common) => common.intersection(&values).cloned().collect(),
                None => values,
            });
        }
        common.unwrap_or_default()
    }

    /// Lists each event with its values.
    fn each_value(&self, field: &Field, events: impl IntoIterator<Item = usize>) -> Found {
        let (mut described, mut by_event) = (Vec::new(), Values::new());
        for event in events {
            let event = self.events[event];
            let values = matching::values(event, field, self.topology());
            described.push(format!("{}: {}", event.id(), texts(&values)));
            by_event.insert(event.id().to_owned(), ConditionValue::from_iter(&values));
        }
        let found = Found::text(described.join(", "));
        if by_event.is_empty() {
            return found;
        }
        found.with("values", ConditionValue::Map(by_event))
    }

    /// Lists each event with its number.
    fn each_number<'n>(
        &self,
        numbers: impl IntoIterator<Item = &'n EventValue>,
        of: impl Fn(&String) -> Vec<usize>,
    ) -> Found {
        let real = self.explainer.applied.events.len();
        let (mut described, mut by_event) = (Vec::new(), Values::new());
        for number in numbers {
            for event in of(&number.of).into_iter().filter(|&event| event < real) {
                let event = self.events[event];
                let value = event.value(&number.value);
                let text = value.map_or("none".to_owned(), |value| format!("`{value}`"));
                described.push(format!("{}: {text}", event.id()));
                by_event.insert(event.id().to_owned(), ConditionValue::from_iter(value));
            }
        }
        let found = Found::text(described.join(", "));
        if by_event.is_empty() {
            return found;
        }
        found.with("values", ConditionValue::Map(by_event))
    }

    /// Describes the sum and the value that [`Relation::Sum`] compares.
    fn compared_sum(
        &self,
        sum: &EventSum,
        number: &EventValue,
        of: impl Fn(&String) -> Vec<usize>,
    ) -> Found {
        let events = of(&sum.of);
        let events: Vec<&Event> = self.real(&events).collect();
        let total = matching::sums(&events, &sum.value, None, f64::MIN);
        let Some(&total) = total.first() else {
            return Found::default();
        };
        let total = rounded(total);
        let mut found = self.each_number([number], of);
        let text = found.text.unwrap_or_default();
        found.text = Some(format!("the sum is {total}, {text}"));
        found.values.extend(sum_found(String::new(), total).values);
        found
    }

    /// Describes the sum that does not satisfy the relation, or the time at which it is decided.
    fn other_sum(
        &self,
        relation: &Relation,
        (sum, number): (&EventSum, &EventValue),
        steps: &[Step<'_>],
        assigned: &[(usize, &str)],
    ) -> Option<Found> {
        let mut rule = self.partial(steps);
        let end_of_time = self.given(Timestamp::from_millis(i64::MAX));
        if let Some(found) = matching::first_match(&rule, &end_of_time, assigned) {
            let text = format!(
                "the sum is decided at {}, after the end of the events at {}",
                found.at, self.explainer.as_of
            );
            return Some(Found::text(text).with("until", found.at));
        }
        rule.relations.retain(|of| of != relation);
        let found = matching::first_match(&rule, &self.given(self.explainer.as_of), assigned)?;
        Some(self.compared_sum(sum, number, |name| {
            let mut patterns = rule.patterns.iter().zip(&found.events);
            let events = patterns.find(|(pattern, _)| pattern.name == *name);
            events.map_or_else(Vec::new, |(_, events)| events.iter().collect())
        }))
    }

    /// Returns the values used for a comparison and the excluded values.
    fn values(&self, field: &Field, event: usize) -> (BTreeSet<Value>, BTreeSet<Value>) {
        let ignored = self.explainer.applied.ignored.get(field);
        let values = matching::values(self.events[event], field, self.topology());
        let is_ignored = |value: &Value| ignored.is_some_and(|all| all.contains(value));
        let (excluded, used) = values.into_iter().partition(is_ignored);
        (used, excluded)
    }

    /// Describes a failed relation. Returns `None` if an event of the relation is
    /// not given.
    fn unrelated(
        &self,
        relation: &Relation,
        of: &impl Fn(&String) -> Vec<usize>,
        is_silent: &impl Fn(&String) -> bool,
    ) -> Option<Found> {
        match relation {
            Relation::Same { field, of: names } | Relation::Shared { field, of: names } => {
                let events: Vec<usize> = names.iter().flat_map(of).collect();
                let is_empty = |&event: &usize| self.values(field, event).0.is_empty();
                if events.len() < 2 && !events.iter().any(is_empty) {
                    return None;
                }
                let (mut used, mut ignored) = (Values::new(), Values::new());
                let mut described = Vec::new();
                for event in events {
                    let (of_event, excluded) = self.values(field, event);
                    let id = self.events[event].id();
                    described.push(if of_event.is_empty() && !excluded.is_empty() {
                        format!("{id}: {} (excluded by `ignore`)", texts(&excluded))
                    } else {
                        format!("{id}: {}", texts(&of_event))
                    });
                    used.insert(id.to_owned(), ConditionValue::from_iter(&of_event));
                    if !excluded.is_empty() {
                        ignored.insert(id.to_owned(), ConditionValue::from_iter(&excluded));
                    }
                }
                let found = Found::text(described.join(", "));
                let found = found.with("values", ConditionValue::Map(used));
                Some(if ignored.is_empty() {
                    found
                } else {
                    found.with("ignored", ConditionValue::Map(ignored))
                })
            }
            Relation::Different { field, of: names } => {
                let mut seen: BTreeSet<crate::Value> = BTreeSet::new();
                let mut is_failed = false;
                for events in names.iter().map(of) {
                    let values = events
                        .iter()
                        .map(|&event| matching::values(self.events[event], field, self.topology()));
                    let values: Vec<BTreeSet<crate::Value>> = values.collect();
                    is_failed |= values
                        .iter()
                        .any(|values| values.is_empty() || !values.is_disjoint(&seen));
                    seen.extend(values.into_iter().flatten());
                }
                is_failed.then(|| self.each_value(field, names.iter().flat_map(of)))
            }
            Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. } => {
                let entities = |name| -> BTreeSet<&str> {
                    match self.silent {
                        Some((_, entity)) if is_silent(name) => BTreeSet::from([entity]),
                        _ => {
                            let events = of(name).into_iter();
                            events.map(|event| self.events[event].entity()).collect()
                        }
                    }
                };
                let (from, to) = (entities(from), entities(to));
                let (mut failed, mut unreachable) = (Vec::new(), Values::new());
                for from in &from {
                    let (reached, text) = match relation {
                        Relation::CutOff { kind, .. } => {
                            (self.topology().cut_off_by(from, kind), "does not cut off")
                        }
                        Relation::Linked { kind, hops, .. } => {
                            (self.topology().linked(from, kind, *hops), "has no path to")
                        }
                        _ => return None,
                    };
                    let missing: BTreeSet<&str> = to
                        .iter()
                        .filter(|to| !reached.contains(to))
                        .copied()
                        .collect();
                    if !missing.is_empty() {
                        failed.push(format!("`{from}` {text} {}", quoted(&missing)));
                        let missing = ConditionValue::from_iter(missing);
                        unreachable.insert((*from).to_owned(), missing);
                    }
                }
                (!failed.is_empty()).then(|| {
                    Found::text(failed.join(", ")).with("missing", ConditionValue::Map(unreachable))
                })
            }
            Relation::Value {
                first,
                operator,
                second,
                tolerance,
            } => {
                let numbers = |number: &EventValue| -> Vec<Option<f64>> {
                    let events = of(&number.of).into_iter();
                    events
                        .map(|event| number.number(self.events[event]))
                        .collect()
                };
                let (left, right) = (numbers(first), numbers(second));
                let is_accepted = |a: &f64| {
                    let mut right = right.iter().flatten();
                    right.all(|b| operator.accepts_with(*tolerance, *a, *b))
                };
                let has_numbers = left.iter().chain(&right).all(Option::is_some);
                let is_satisfied = has_numbers && left.iter().flatten().all(is_accepted);
                (!is_satisfied).then(|| self.each_number([first, second], of))
            }
            Relation::Sum { .. } => None,
            Relation::Function { name, of: names } => {
                let mut given: Vec<Vec<&Event>> = vec![Vec::new()];
                for events in names.iter().map(of) {
                    let with = |given: &Vec<&'a Event>| -> Vec<Vec<&'a Event>> {
                        let events = events.iter().map(|&event| self.events[event]);
                        events
                            .map(|event| [&given[..], &[event]].concat())
                            .collect()
                    };
                    given = given.iter().flat_map(with).collect();
                }
                let functions = &self.explainer.correlator.rules.functions;
                given.retain(|events| !functions.accepts(name, events));
                let ids = |events: &Vec<&Event>| {
                    let ids: Vec<&str> = events.iter().map(|event| event.id()).collect();
                    format!("({})", ids.join(", "))
                };
                let rejected: Vec<String> = given.iter().map(ids).collect();
                (!rejected.is_empty()).then(|| {
                    let ids = |events: &Vec<&Event>| -> ConditionValue {
                        events.iter().map(|event| event.id()).collect()
                    };
                    let events: ConditionValue = given.iter().map(ids).collect();
                    Found::text(format!("`false` for {}", rejected.join(", ")))
                        .with("rejected", events)
                })
            }
        }
    }

    /// Describes why an absence is not confirmed.
    fn present(&self, pattern: &Pattern, steps: &[Step<'_>], assigned: &[(usize, &str)]) -> Found {
        let mut rule = self.partial(steps);
        let end_of_time = self.given(Timestamp::from_millis(i64::MAX));
        if let Some(found) = matching::first_match(&rule, &end_of_time, assigned) {
            return Found::text(format!(
                "the absence is confirmed at {}, after the end of the events at {}",
                found.at, self.explainer.as_of
            ))
            .with("until", found.at);
        }
        let absent = rule.patterns.iter().position(|of| of.name == pattern.name);
        if let Some(absent) = absent {
            rule.patterns[absent].quantity = Quantity::One;
            let given = self.given(self.explainer.as_of);
            if let Some(found) = matching::first_match(&rule, &given, assigned) {
                let events: Vec<usize> = found.events[absent].iter().collect();
                let ids: Vec<&str> = self.real(&events).map(Event::id).collect();
                return Found::text(ids.join(", ")).with("events", ConditionValue::from_iter(ids));
            }
        }
        Found::text("an event occurred")
    }

    /// Describes the match that already contains an event of a pattern with `once`.
    fn other_match(&self, assigned: &[(usize, &str)]) -> Found {
        let given = self.given(self.explainer.as_of);
        let is_first = |found: &Match| self.is_first(self.rule.base(), found);
        let found = matching::first_match_where(self.rule, &given, assigned, is_first);
        let Some((event, used)) = found.as_ref().and_then(|found| self.used(found)) else {
            return Found::text("another match contains the event");
        };
        let event = self.events[event].id();
        let of_patterns = self.rule.patterns.iter().zip(&used.events);
        let of = of_patterns.flat_map(|(pattern, of)| listed(pattern, of));
        let of: Vec<usize> = of.collect();
        let ids: Vec<&str> = self.real(&of).map(Event::id).collect();
        let text = format!("the match with {} contains {event}", ids.join(", "));
        let Some(created) = used.created else {
            return Found::text(text).with("events", ConditionValue::from_iter(ids));
        };
        let id = self.events[created].id();
        Found::text(format!("the result {id} contains {event}"))
            .with("events", ConditionValue::from_iter(ids))
            .with("result", id)
    }

    /// Describes the result of a previous rule for the event of the pattern `name`.
    fn preceded(&self, name: &str, assigned: &[(usize, &str)]) -> Found {
        let given = self.given(self.explainer.as_of);
        let found = matching::first_match(self.rule, &given, assigned);
        let Some(base) = found.and_then(|found| self.base(name, &found)) else {
            return Found::text("a previous rule has a result");
        };
        match self.first_result(base) {
            Some((rule, Some(created))) => {
                let id = self.events[created].id();
                Found::text(format!("rule `{rule}` has the result {id}"))
                    .with("rule", rule)
                    .with("result", id)
            }
            Some((rule, None)) => {
                let text = format!("rule `{rule}` has a result that an exception excludes");
                Found::text(text).with("rule", rule)
            }
            None => {
                let until = decision(&self.previous, self.events[base]);
                Found::text(format!(
                    "the previous rules are decided at {until}, after the end of the events at {}",
                    self.explainer.as_of
                ))
                .with("until", until)
            }
        }
    }

    /// Describes the exception that applies to the pattern `name`.
    fn excepted(&self, name: &str, assigned: &[(usize, &str)]) -> Found {
        let given = self.given(self.explainer.as_of);
        let is_first = |found: &Match| self.is_first(name, found);
        let silent = self.silent_matches(self.rule, assigned);
        let exception = if self.silent.is_some() {
            silent
                .first()
                .and_then(|found| self.silent_exception(found))
        } else {
            let found = matching::first_match_where(self.rule, &given, assigned, is_first);
            found.and_then(|found| self.exception(&found))
        };
        exception.map_or_else(
            || Found::text("an exception applies"),
            |exception| {
                let reason = exception.reason();
                Found::text(format!("the exception `{reason}` applies")).with("reason", reason)
            },
        )
    }

    /// Returns the ids of the events of the entity that explain a given event.
    fn explaining(&self, entity: &str, assigned: &[(usize, &str)]) -> Vec<&str> {
        let events = &self.explainer.applied.events;
        let settings = self.settings(self.explainer.as_of);
        let found = matching::matches(&self.rule.without_period(), events, settings);
        let silent = self.rule.patterns.iter().position(|pattern| pattern.silent);
        let mut causes: BTreeSet<usize> = BTreeSet::new();
        for found in found {
            let all: BTreeSet<usize> = matched::all(&found.events).collect();
            if assigned.iter().any(|(event, _)| all.contains(event)) {
                causes.extend(
                    silent
                        .into_iter()
                        .flat_map(|silent| found.events[silent].iter()),
                );
            }
        }
        causes
            .into_iter()
            .map(|cause| &events[cause])
            .filter(|cause: &&Event| cause.entity() == entity)
            .map(Event::id)
            .collect()
    }
}

/// Returns the kinds, the tags and the limits that select the events of a pattern.
fn selected(pattern: &Pattern) -> Values {
    let list = |names: &BTreeSet<String>| (!names.is_empty()).then(|| names.iter().collect());
    let mut limits = Values::new();
    for limit in &pattern.limits {
        limits.insert(limit.value.clone(), limit.into());
    }
    values([
        ("kinds", list(&pattern.kinds)),
        ("tags", list(&pattern.tags)),
        (
            "values",
            (!limits.is_empty()).then_some(ConditionValue::Map(limits)),
        ),
    ])
}

fn related(relation: &Relation) -> (ConditionType, Vec<&String>, Values) {
    let field = |field: &Field| values([("field", Some(field.into()))]);
    match relation {
        Relation::Same { field: name, of } => {
            (ConditionType::Same, of.iter().collect(), field(name))
        }
        Relation::Different { field: name, of } => {
            (ConditionType::Different, of.iter().collect(), field(name))
        }
        Relation::Shared { field: name, of } => {
            (ConditionType::Shared, of.iter().collect(), field(name))
        }
        Relation::Linked {
            kind,
            from,
            to,
            hops,
        } => {
            let expected = [("link", Some(kind.into())), ("hops", Some((*hops).into()))];
            (ConditionType::Linked, vec![from, to], values(expected))
        }
        Relation::CutOff { kind, from, to } => {
            let expected = values([("link", Some(kind.into()))]);
            (ConditionType::CutOff, vec![from, to], expected)
        }
        Relation::Value {
            first,
            operator,
            second,
            tolerance,
        } => {
            let value = |number: &EventValue| {
                [
                    ("value", Some((&number.value).into())),
                    ("of", Some((&number.of).into())),
                ]
            };
            let mut expected = values(value(first));
            let second_value = ConditionValue::Map(values(value(second)));
            expected.insert(operator.to_string(), second_value);
            expected.extend(tolerance.map(accepted));
            (ConditionType::Value, vec![&first.of, &second.of], expected)
        }
        Relation::Sum {
            first,
            operator,
            second,
            tolerance,
        } => {
            let value = |value: &String, of: &String| {
                values([("value", Some(value.into())), ("of", Some(of.into()))])
            };
            let mut expected = value(&first.value, &first.of);
            let second_value = ConditionValue::Map(value(&second.value, &second.of));
            expected.insert(operator.to_string(), second_value);
            expected.extend(tolerance.map(accepted));
            (ConditionType::Sum, vec![&first.of, &second.of], expected)
        }
        Relation::Function { name, of } => {
            let expected = values([("name", Some(name.into()))]);
            (ConditionType::Function, of.iter().collect(), expected)
        }
    }
}

fn selection(pattern: &Pattern) -> String {
    let any = |names: &BTreeSet<String>| -> String {
        let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
        names.join(" or ")
    };
    let mut parts = Vec::new();
    if !pattern.kinds.is_empty() {
        parts.push(format!("kind {}", any(&pattern.kinds)));
    }
    if !pattern.tags.is_empty() {
        parts.push(format!("tag {}", any(&pattern.tags)));
    }
    for limit in &pattern.limits {
        let name = format!("`{}`", limit.value);
        parts.extend(bounds(&name, limit.range));
        if let Some(peers) = &limit.peers {
            parts.push(format!(
                "{} times the median of at least {} other members of its group `{}` within {}",
                bounds(&name, peers.ratio).join(" and "),
                peers.at_least,
                peers.group,
                peers.within
            ));
        }
    }
    parts.join(", ")
}

fn bounds(name: &str, range: Range) -> Vec<String> {
    let bound = |bound: Option<(f64, bool)>, sign: &str| {
        let (number, itself) = bound?;
        let equal = if itself { "=" } else { "" };
        Some(format!("{name} {sign}{equal} {number}"))
    };
    let bounds = [bound(range.above, ">"), bound(range.below, "<")];
    bounds.into_iter().flatten().collect()
}

/// Returns the key and the value of the tolerance in a rule file.
fn accepted(tolerance: Tolerance) -> (String, ConditionValue) {
    (
        tolerance.key().to_owned(),
        ConditionValue::Number(tolerance.number()),
    )
}

fn by_more_than(tolerance: Option<Tolerance>) -> String {
    tolerance.map_or_else(String::new, |of| format!(" by more than {of}"))
}

fn describe(relation: &Relation) -> String {
    match relation {
        Relation::Same { field, of } => match of.as_slice() {
            [one] => format!("the events of `{one}` have the same {field}"),
            _ => format!("{} have the same {field}", quoted(&of.iter().collect())),
        },
        Relation::Different { field, of } => {
            let names = quoted(&of.iter().collect());
            format!("{names} have different values ({field})")
        }
        Relation::Shared { field, of } => {
            let names = quoted(&of.iter().collect());
            format!("{names} have at least one value in common ({field})")
        }
        Relation::Linked {
            kind,
            from,
            to,
            hops: 1,
        } => format!("a link `{kind}` leads from `{from}` to `{to}`"),
        Relation::Linked {
            kind,
            from,
            to,
            hops,
        } => format!("a path of at most {hops} links `{kind}` leads from `{from}` to `{to}`"),
        Relation::CutOff { kind, from, to } => {
            format!("a failure of `{from}` cuts off `{to}` over links `{kind}`")
        }
        Relation::Value {
            first,
            operator,
            second,
            tolerance,
        } => {
            let text = |number: &EventValue| format!("`{}` of `{}`", number.value, number.of);
            let sign = operator.sign();
            format!(
                "{} {sign} {}{}",
                text(first),
                text(second),
                by_more_than(*tolerance)
            )
        }
        Relation::Sum {
            first,
            operator,
            second,
            tolerance,
        } => format!(
            "the sum of `{}` of `{}` {} `{}` of `{}`{}",
            first.value,
            first.of,
            operator.sign(),
            second.value,
            second.of,
            by_more_than(*tolerance)
        ),
        Relation::Function { name, of } => {
            let of: Vec<String> = of.iter().map(|name| format!("`{name}`")).collect();
            format!("function `{name}` returns `true` for {}", of.join(", "))
        }
    }
}

fn is_sum(relation: &Relation) -> bool {
    matches!(relation, Relation::Sum { .. })
}

fn share_found(prefix: &str, (entities, total): (usize, usize)) -> Found {
    Found::text(format!("{prefix}{entities} of {total} entities"))
        .with("count", entities)
        .with("total", total)
}

fn quoted<T: AsRef<str>>(names: &BTreeSet<T>) -> String {
    if names.is_empty() {
        return "none".to_owned();
    }
    let names: Vec<String> = names
        .iter()
        .map(|name| format!("`{}`", name.as_ref()))
        .collect();
    names.join(", ")
}

fn within(count: &Count) -> String {
    let span = count.within;
    span.map_or_else(String::new, |span| format!(" within {span}"))
}

/// Returns the number with 12 significant digits, which omits rounding errors.
fn rounded(number: f64) -> f64 {
    let digits = format!("{number:.11e}");
    digits.parse().unwrap_or(number)
}

fn sum_found(text: String, sum: f64) -> Found {
    Found {
        text: Some(text),
        values: values([("sum", number(sum))]),
    }
}

fn texts(values: &BTreeSet<Value>) -> String {
    quoted(&values.iter().map(ToString::to_string).collect())
}

/// An error in the request for an explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExplainError {
    /// The rule set does not contain the rule.
    UnknownRule(String),
    /// No input event or created event has this id.
    UnknownEvent(String),
    /// No created or provisional result has this id.
    UnknownResult(String),
    /// The rule does not accept a cause without an event.
    NotSilent(String),
    /// The rule was skipped.
    Skipped(Skipped),
    /// The rule is disabled.
    Disabled(String),
}

impl fmt::Display for ExplainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRule(id) => write!(f, "rule `{id}` does not exist"),
            Self::UnknownEvent(id) => write!(f, "event `{id}` does not exist"),
            Self::UnknownResult(id) => write!(f, "result `{id}` does not exist"),
            Self::NotSilent(id) => {
                write!(f, "rule `{id}` does not accept a cause without an event")
            }
            Self::Skipped(skipped) => skipped.fmt(f),
            Self::Disabled(id) => write!(f, "rule `{id}` is disabled"),
        }
    }
}

impl Error for ExplainError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RuleSet, TimeSpan, Topology};

    fn minutes(minutes: i64) -> TimeSpan {
        TimeSpan::from_mins(minutes)
    }

    fn correlator(is_limited: bool) -> Correlator {
        let within = |max| TimeLimit::new("c", "e", minutes(max));
        let pairs = Count::at_least(2).within(minutes(4));
        let rules = [
            Rule::new("pair", Outcome::emit("m", "z"))
                .event(Pattern::many("z", pairs.clone()).kind("z"))
                .relate(Relation::same(Field::Entity, ["z"])),
            Rule::new("cuts-off", Outcome::cause("c"))
                .event(Pattern::one("c").kind("x").or_silent())
                .event(Pattern::many("e", Count::at_least(1)).kind("y"))
                .relate(Relation::cut_off("on", "c", "e"))
                .time(within(5).min(minutes(-1))),
            Rule::new("several", Outcome::cause("c"))
                .event(Pattern::one("c").kind("x").or_silent())
                .event(Pattern::many("e", pairs).kind("y").kind("z"))
                .event(Pattern::one("w").kind("w"))
                .event(Pattern::none("no").kind("x"))
                .relate(Relation::linked_within("on", "c", "e", 2))
                .relate(Relation::same(Field::Entity, ["no", "w"]))
                .time(within(6))
                .time(TimeLimit::new("c", "w", minutes(3)))
                .time(TimeLimit::new("w", "no", minutes(3))),
            Rule::new("large", Outcome::emit("l", "z"))
                .event(
                    Pattern::many("z", Count::at_least(1).sum("v", 5.0).within(minutes(3)))
                        .kind("z")
                        .kind("y"),
                )
                .relate(Relation::same(Field::Entity, ["z"])),
            Rule::new("outlier", Outcome::emit("p", "c"))
                .event(Pattern::one("c").kind("z").kind("y").limit(
                    crate::Limit::on("v").peers(crate::Peers::new("g", 1, minutes(3)).gte(2.0)),
                ))
                .event(Pattern::none("no").kind("w").limit(
                    crate::Limit::on("v").peers(crate::Peers::new("g", 1, minutes(2)).lt(1.0)),
                ))
                .time(TimeLimit::new("c", "no", minutes(4))),
            Rule::new("total", Outcome::emit("u", "a"))
                .event(Pattern::one("a").kind("x").kind("w"))
                .event(Pattern::many("b", Count::at_least(1)).kind("y").kind("z"))
                .event(Pattern::none("no").kind("w"))
                .relate(EventSum::new("v", "b").gt(EventValue::new("v", "a")))
                .time(TimeLimit::new("a", "b", minutes(5)).min(minutes(-1)))
                .time(TimeLimit::new("a", "no", minutes(2))),
            Rule::new("missing", Outcome::emit("n", "a"))
                .event(Pattern::one("a").kind("m").kind("w"))
                .event(Pattern::none("b").kind("y"))
                .relate(Relation::linked("on", "a", "b"))
                .time(TimeLimit::new("a", "b", minutes(4))),
            Rule::new("tested", Outcome::emit("t", "a"))
                .event(Pattern::one("a").kind("x").kind("w"))
                .event(Pattern::many("b", Count::at_least(2)).kind("y").kind("z"))
                .event(Pattern::none("c").kind("w"))
                .relate(Relation::function("in_order", ["a", "b"]))
                .relate(Relation::function("in_order", ["c", "a"]))
                .time(TimeLimit::new("a", "b", minutes(7)))
                .time(TimeLimit::new("a", "c", minutes(5)).min(minutes(-2))),
            Rule::new("nearby", Outcome::emit("s", "a"))
                .event(Pattern::one("a").kind("x").kind("z"))
                .event(Pattern::many("b", Count::at_least(2)).kind("y"))
                .event(Pattern::none("no").kind("w"))
                .relate(Relation::shared(Field::group("g"), ["a", "b"]))
                .relate(Relation::shared(Field::group("g"), ["no", "a"]))
                .time(TimeLimit::new("a", "b", minutes(7)))
                .time(TimeLimit::new("a", "no", minutes(5)).min(minutes(-2))),
            Rule::new("elsewhere", Outcome::cause("c"))
                .event(Pattern::one("c").kind("x").or_silent())
                .event(Pattern::many("e", Count::at_least(1)).kind("y").kind("z"))
                .event(Pattern::none("no").kind("w"))
                .relate(Relation::linked_within("on", "c", "e", 2))
                .relate(Relation::different(Field::group("g"), ["e", "c"]))
                .relate(Relation::different(Field::Entity, ["c", "no"]))
                .time(within(6))
                .time(TimeLimit::new("c", "no", minutes(3))),
        ];
        let limit = |rule: Rule| {
            let time = |minute: i64| Timestamp::from_millis(minute * 60_000);
            rule.valid_from(time(3)).valid_until(time(12))
        };
        let rules = rules.map(|rule| if is_limited { limit(rule) } else { rule });
        let functions =
            crate::Functions::new().with("in_order", |events| events[0].id() < events[1].id());
        let rules = rules.into_iter().fold(
            RuleSet::builder().functions(functions),
            crate::RuleSetBuilder::rule,
        );
        let topology = Topology::builder()
            .undirected("on")
            .origin("o")
            .link("o", "on", "a")
            .link("o", "on", "b")
            .link("a", "on", "c")
            .link("b", "on", "c")
            .link("c", "on", "d")
            .member("g", "one", "a")
            .member("g", "one", "b")
            .member("g", "two", "b")
            .member("g", "two", "c");
        Correlator::new(rules.build().unwrap(), topology.build().unwrap()).unwrap()
    }

    #[test]
    fn an_explanation_agrees_with_the_matches_of_the_rule() {
        agrees(&correlator(false));
    }

    #[test]
    fn an_explanation_agrees_with_the_matches_in_a_period() {
        agrees(&correlator(true));
    }

    fn agrees(correlator: &Correlator) {
        let mut seed: u64 = 11;
        let mut random = |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit
        };
        let mut matched = [0; 2];
        for _ in 0..30 {
            let events: Vec<Event> = (0..9)
                .map(|i| {
                    let kind = ["x", "y", "y", "z", "z", "w"][random(6)];
                    let at = Timestamp::from_millis(random(15) as i64 * 60_000);
                    let event =
                        Event::new(format!("e{i}"), kind, ["a", "b", "c", "d"][random(4)], at);
                    let number = crate::Number::new(random(6) as f64 - 1.0).unwrap();
                    let event = match random(5) {
                        0 => event,
                        _ => event.with_value("v", number),
                    };
                    match random(4) {
                        0 => event.with_source("one"),
                        _ => event,
                    }
                })
                .collect();
            let as_of = Timestamp::from_millis(16 * 60_000);
            let explainer = correlator.explainer(events, as_of).unwrap();
            let Applied {
                events,
                ignored,
                delays,
                ..
            } = &explainer.applied;
            let settings = Settings {
                ignored,
                functions: &correlator.rules.functions,
                topology: &correlator.topology,
                delays,
                as_of,
                budget: &Budget::unlimited(),
            };
            for rule in correlator.rules.rules() {
                let selections: Vec<Selection<'_>> = rule
                    .patterns
                    .iter()
                    .map(|of| explainer.selection(of))
                    .collect();
                let found = matching::matches(rule, events, settings);
                let silent = matching::silent_matches(rule, events, &found, settings);
                let contains = |of: &[usize], event: usize, is_silent: bool| {
                    let selects = |is_absent: bool| {
                        let mut patterns = rule.patterns.iter().zip(&selections);
                        patterns.any(|(pattern, selection)| {
                            (pattern.quantity == Quantity::None) == is_absent
                                && !(is_silent && pattern.silent)
                                && selection.contains(&events[event])
                        })
                    };
                    of.contains(&event) || (selects(true) && !selects(false))
                };
                for (i, one) in events.iter().enumerate() {
                    for (j, other) in events.iter().enumerate().skip(i) {
                        let ids = [one.id(), other.id()];
                        let explanation = explainer.explain(&rule.id, &ids).unwrap();
                        let is_found = found.iter().any(|found| {
                            let all: Vec<usize> = matched::all(&found.events).collect();
                            contains(&all, i, false) && contains(&all, j, false)
                        });
                        assert_eq!(explanation.is_match(), is_found, "{explanation:?}");
                        matched[0] += usize::from(is_found);
                        if !rule.accepts_silent_cause() {
                            continue;
                        }
                        for entity in ["o", "a", "b", "c", "d"] {
                            let explanation =
                                explainer.explain_silent(&rule.id, entity, &ids).unwrap();
                            let is_found = silent.iter().any(|found| {
                                let all: Vec<usize> = found.events.iter().copied().collect();
                                found.entity == entity
                                    && contains(&all, i, true)
                                    && contains(&all, j, true)
                            });
                            assert_eq!(explanation.is_match(), is_found, "{explanation:?}");
                            matched[1] += usize::from(is_found);
                        }
                    }
                }
            }
        }
        assert!(matched.iter().all(|&matched| matched > 100), "{matched:?}");
    }
}
