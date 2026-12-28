use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use crate::budget::Budget;
use crate::correlate::{Applied, Previous, decision, first_result};
use crate::matching::{self, Given, Match, Settings, SilentMatch};
use crate::rules::{Range, Sum};
use crate::select::{Comparison, Selection};
use crate::{
    Correlator, Count, Errors, Event, EventError, Exception, Field, Outcome, Pattern, Quantity,
    Relation, Rule, Skipped, TimeLimit, Timestamp,
};

impl Correlator {
    /// Applies the rules and returns an [`Explainer`] for the same events. The
    /// parameters are described in [`Correlator::run`]. The number of comparisons for an
    /// explanation is not limited.
    pub fn explainer(
        &self,
        events: impl IntoIterator<Item = Event>,
        as_of: Timestamp,
    ) -> Result<Explainer<'_>, Errors<EventError>> {
        Ok(Explainer {
            correlator: self,
            applied: self.apply(events, as_of)?,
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

    fn rule(&self, id: &str) -> Result<&Rule, ExplainError> {
        let mut skipped = self.applied.skipped.iter();
        if let Some(skipped) = skipped.find(|skipped| skipped.rule == id) {
            return Err(ExplainError::Skipped(skipped.clone()));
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
            let position = self.applied.events.iter().position(|one| one.id() == *id);
            wanted.insert(position.ok_or_else(|| ExplainError::UnknownEvent((*id).to_owned()))?);
        }
        let assumed = silent.map_or_else(Vec::new, |(pattern, entity)| {
            self.assumed(rule, pattern, entity)
        });
        let case = Case {
            explainer: self,
            rule,
            silent,
            selections: rule.patterns.iter().map(|of| self.selection(of)).collect(),
            events: self.applied.events.iter().chain(&assumed).collect(),
            budget: Budget::unlimited(),
            previous: self.correlator.previous(rule, &self.applied.delays),
        };
        Ok(case.explanation(&wanted))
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
                let events = self.applied.events.iter();
                times.extend(
                    events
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
    Absent(&'a Pattern),
    /// The previous rules of the group have no result for the event of the pattern.
    First(&'a str),
    NotExplained,
    /// No exception applies to the event of the pattern or to the cause without an event.
    NotExcluded(&'a str),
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
        let is_match = passed == steps.len();
        let mut events: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        if !is_match {
            for &(event, name) in &assigned {
                events.entry(name.to_owned()).or_default().push(event);
            }
        } else if let (Some(found), Some(rule)) = (found, rule) {
            for (pattern, of) in rule.patterns.into_iter().zip(found.events) {
                events.insert(pattern.name, of);
            }
        }
        let is_reported = |(i, step): &(usize, &Step<'_>)| {
            !matches!(step, Step::Selected | Step::Separate) || *i == passed
        };
        let steps_reported = steps.iter().enumerate().filter(is_reported);
        let conditions = steps_reported.map(|(i, &step)| {
            let (state, found) = match i.cmp(&passed) {
                std::cmp::Ordering::Less => {
                    (ConditionState::Satisfied, self.satisfied(step, &events))
                }
                std::cmp::Ordering::Equal => (
                    ConditionState::Failed,
                    Some(self.failed(step, &steps[..=i], &assigned, wanted)),
                ),
                std::cmp::Ordering::Greater => (ConditionState::NotEvaluated, None),
            };
            Condition {
                requirement: self.requirement(step),
                state,
                found,
            }
        });
        Explanation {
            rule: self.rule.id.clone(),
            version: self.rule.version,
            conditions: conditions.collect(),
            selects_events: wanted.is_empty() || passed > 0,
            events: if is_match {
                let ids = |of: &[usize]| self.real(of).map(|event| event.id().to_owned()).collect();
                events
                    .iter()
                    .map(|(name, of)| (name.clone(), ids(of)))
                    .collect()
            } else {
                BTreeMap::new()
            },
        }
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
        let times = self.rule.times.iter();
        steps.extend(
            times
                .filter(|limit| !self.has_absent(&[&limit.from, &limit.to]))
                .map(Step::Time),
        );
        let relations = self.rule.relations.iter();
        steps.extend(
            relations
                .filter(|relation| !self.is_of_absent(relation))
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
        steps.extend(absent.into_iter().map(Step::Absent));
        if let Outcome::Emit { entity, .. } = &self.rule.outcome
            && !self.previous.is_empty()
        {
            steps.push(Step::First(entity));
        }
        if self.silent.is_some() {
            steps.push(Step::NotExplained);
        }
        let mut exceptions = self.explainer.correlator.rules().exceptions(self.rule);
        if exceptions.next().is_some() {
            let (Outcome::Emit { entity: name, .. } | Outcome::Cause(name)) = &self.rule.outcome;
            steps.push(Step::NotExcluded(name));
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
            Relation::Same { .. } | Relation::Different { .. } => false,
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
            Step::NotExplained => (!self.silent_matches(assigned).is_empty()).then_some(None),
            Step::NotExcluded(_) if self.silent.is_some() => {
                let found = self.silent_matches(assigned);
                let mut found = found.iter();
                found
                    .any(|found| self.silent_exception(found).is_none())
                    .then_some(None)
            }
            Step::First(base) | Step::NotExcluded(base) => {
                let given = self.given(self.explainer.as_of);
                let accepts_excluded = matches!(steps.last(), Some(Step::First(_)));
                let is_result = |found: &Match| {
                    self.is_first(base, found)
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
        of.first().copied()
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
            events: &self.events,
            real: self.explainer.applied.events.len(),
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
    fn silent_matches(&self, assigned: &[(usize, &str)]) -> Vec<SilentMatch> {
        let Some((_, entity)) = self.silent else {
            return Vec::new();
        };
        let events = &self.explainer.applied.events;
        let settings = self.settings(self.explainer.as_of);
        let found = matching::matches(self.rule, events, settings);
        let mut silent = matching::silent_matches(self.rule, events, &found, settings);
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
        rule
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
            Step::Absent(pattern) => format!(
                "no event matches `{}` with its relations and time limits",
                pattern.name
            ),
            Step::First(name) => {
                format!("no previous rule of `first_match` has a result for the event of `{name}`")
            }
            Step::NotExcluded(name) => format!("no exception applies to `{name}`"),
            Step::NotExplained => "one cause without an event explains all given events".to_owned(),
        }
    }

    fn satisfied(&self, step: Step<'_>, events: &BTreeMap<String, Vec<usize>>) -> Option<String> {
        let of = |name: &String| -> &[usize] { events.get(name).map_or(&[], Vec::as_slice) };
        match step {
            Step::Pattern(pattern) => {
                let ids: Vec<&str> = self.real(of(&pattern.name)).map(Event::id).collect();
                (!ids.is_empty()).then(|| ids.join(", "))
            }
            Step::Time(limit) => self.differences(of(&limit.from), of(&limit.to)),
            Step::Relation(relation) => match relation {
                Relation::Same { field, of: names } => {
                    let all: Vec<usize> = names.iter().flat_map(of).copied().collect();
                    Some(self.common_values(field, &all))
                }
                Relation::Different { field, of: names }
                | Relation::Shared { field, of: names } => {
                    let events = names.iter().flat_map(of).copied();
                    let real = self.explainer.applied.events.len();
                    Some(self.each_value(field, events.filter(|&event| event < real)))
                }
                Relation::Linked { from, to, .. } | Relation::CutOff { from, to, .. } => {
                    let entities = |name| {
                        let entities = of(name).iter().map(|&event| self.events[event].entity());
                        quoted(&entities.collect::<BTreeSet<_>>())
                    };
                    Some(format!("{} to {}", entities(from), entities(to)))
                }
                Relation::Function { .. } => None,
            },
            Step::Count(pattern, count) => {
                let events = of(&pattern.name);
                Some(match &count.distinct {
                    Some(field) => {
                        let values = events.iter().flat_map(|&event| {
                            matching::values(self.events[event], field, self.topology())
                        });
                        quoted(&values.map(|value| value.to_string()).collect())
                    }
                    None => format!("{} events", events.len()),
                })
            }
            Step::Sum(pattern, _, sum) => {
                let events: Vec<&Event> = self.real(of(&pattern.name)).collect();
                let total = matching::sums(&events, &sum.value, None, f64::MIN);
                total.first().map(|&total| rounded(total))
            }
            Step::Selected
            | Step::Separate
            | Step::Absent(_)
            | Step::First(_)
            | Step::NotExplained
            | Step::NotExcluded(_) => None,
        }
    }

    /// Describes why the last step failed. The other steps are satisfied.
    fn failed(
        &self,
        step: Step<'_>,
        steps: &[Step<'_>],
        assigned: &[(usize, &str)],
        wanted: &BTreeSet<usize>,
    ) -> String {
        let of = |name: &String| -> Vec<usize> {
            let assigned = assigned.iter().filter(|(_, of)| of == name);
            assigned.map(|(event, _)| *event).collect()
        };
        let is_silent = |name: &String| self.silent.is_some_and(|(silent, _)| silent.name == *name);
        let others = || "no other events satisfy this and the previous conditions".to_owned();
        match step {
            Step::Selected => self.unselected(wanted),
            Step::Pattern(pattern) if is_silent(&pattern.name) => {
                "an origin cannot be a cause without an event".to_owned()
            }
            Step::Pattern(_) => "no event".to_owned(),
            Step::Separate => "the events have the same source".to_owned(),
            Step::Time(limit) => {
                if is_silent(&limit.from) || is_silent(&limit.to) {
                    return "no time of the cause satisfies the time limits for all events"
                        .to_owned();
                }
                self.differences(&of(&limit.from), &of(&limit.to))
                    .unwrap_or_else(others)
            }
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
                format!("at most {low}")
            }
            Step::Sum(pattern, count, sum) => self
                .largest_sum(pattern, count, sum, steps, assigned)
                .map_or_else(
                    || format!("no event has a number `{}`", sum.value),
                    |sum| format!("at most {}", rounded(sum)),
                ),
            Step::Absent(pattern) => self.present(pattern, steps, assigned),
            Step::First(name) => self.preceded(name, assigned),
            Step::NotExcluded(name) => self.excepted(name, assigned),
            Step::NotExplained => {
                let (_, entity) = self.silent.unwrap_or((&self.rule.patterns[0], ""));
                let causes = self.explaining(entity, assigned);
                if causes.is_empty() {
                    "separate causes explain the events".to_owned()
                } else {
                    format!("{} explains the events", causes.join(", "))
                }
            }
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
            let events: Vec<&Event> = self.real(&found.events[position]).collect();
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

    fn unselected(&self, wanted: &BTreeSet<usize>) -> String {
        let is_unselected = |event: &&usize| {
            let (absent, present) = self.selecting(**event);
            absent.is_empty() && present.is_empty()
        };
        let unselected: Vec<String> = wanted
            .iter()
            .filter(is_unselected)
            .map(|&event| {
                let event = self.events[event];
                self.compared(event)
                    .unwrap_or_else(|| format!("{} (kind `{}`)", event.id(), event.kind()))
            })
            .collect();
        if unselected.is_empty() {
            "several events are given for an entry with a single event".to_owned()
        } else {
            format!("no entry selects {}", unselected.join(", "))
        }
    }

    /// Describes the comparison with a group that excludes the event. Returns `None`
    /// if the event is excluded by another condition.
    fn compared(&self, event: &Event) -> Option<String> {
        let mut selections = self.selections.iter();
        let selection = selections.find(|of| of.contains_alone(event))?;
        let reason = selection.comparisons(event).find_map(|(limit, found)| {
            let value = &limit.value;
            Some(match found {
                Comparison::Median { is_met: true, .. } => return None,
                Comparison::Median {
                    median, members, ..
                } => format!(
                    "`{value}` is {}, and the median of {members} other members is {}",
                    event.value(value)?,
                    rounded(median)
                ),
                Comparison::TooFew(members) => {
                    format!("the number of other members with `{value}` is {members}")
                }
                Comparison::Undecided(end) => format!(
                    "the comparison of `{value}` ends at {end}, after the end of the events at {}",
                    self.explainer.as_of
                ),
            })
        })?;
        Some(format!("{} ({reason})", event.id()))
    }

    /// Returns the smallest and the largest time between the events.
    fn differences(&self, from: &[usize], to: &[usize]) -> Option<String> {
        if self.real(from).chain(self.real(to)).count() < from.len() + to.len() {
            return None;
        }
        let differences = from.iter().flat_map(|&from| {
            let from = self.events[from].at();
            to.iter().map(move |&to| self.events[to].at().since(from))
        });
        let differences: BTreeSet<_> = differences.collect();
        let (first, last) = (differences.first()?, differences.last()?);
        Some(if first == last {
            first.to_string()
        } else {
            format!("{first} to {last}")
        })
    }

    fn common_values(&self, field: &Field, events: &[usize]) -> String {
        let mut common: Option<BTreeSet<String>> = None;
        for &event in events {
            let values = self.values(field, event).0;
            common = Some(match common {
                Some(common) => common.intersection(&values).cloned().collect(),
                None => values,
            });
        }
        quoted(&common.unwrap_or_default())
    }

    /// Lists each event with its values.
    fn each_value(&self, field: &Field, events: impl IntoIterator<Item = usize>) -> String {
        let describe = |event: usize| {
            let event = self.events[event];
            let values = matching::values(event, field, self.topology());
            let values = values.iter().map(ToString::to_string).collect();
            format!("{}: {}", event.id(), quoted(&values))
        };
        let described: Vec<String> = events.into_iter().map(describe).collect();
        described.join(", ")
    }

    /// Returns the values used for a comparison and the excluded values.
    fn values(&self, field: &Field, event: usize) -> (BTreeSet<String>, BTreeSet<String>) {
        let ignored = self.explainer.applied.ignored.get(field);
        let (excluded, used): (Vec<_>, Vec<_>) =
            matching::values(self.events[event], field, self.topology())
                .into_iter()
                .partition(|value| ignored.is_some_and(|all| all.contains(value)));
        let texts = |values: Vec<crate::Value>| values.iter().map(ToString::to_string).collect();
        (texts(used), texts(excluded))
    }

    /// Describes a failed relation. Returns `None` if an event of the relation is
    /// not given.
    fn unrelated(
        &self,
        relation: &Relation,
        of: &impl Fn(&String) -> Vec<usize>,
        is_silent: &impl Fn(&String) -> bool,
    ) -> Option<String> {
        match relation {
            Relation::Same { field, of: names } | Relation::Shared { field, of: names } => {
                let events: Vec<usize> = names.iter().flat_map(of).collect();
                let describe = |&event: &usize| {
                    let (used, excluded) = self.values(field, event);
                    let id = self.events[event].id();
                    if used.is_empty() && !excluded.is_empty() {
                        format!("{id}: {} (excluded by `ignore`)", quoted(&excluded))
                    } else {
                        format!("{id}: {}", quoted(&used))
                    }
                };
                let described: Vec<String> = events.iter().map(describe).collect();
                let is_empty = |&event: &usize| self.values(field, event).0.is_empty();
                (events.len() > 1 || events.iter().any(is_empty)).then(|| described.join(", "))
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
                let mut failed = Vec::new();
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
                    }
                }
                (!failed.is_empty()).then(|| failed.join(", "))
            }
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
                (!rejected.is_empty()).then(|| format!("`false` for {}", rejected.join(", ")))
            }
        }
    }

    /// Describes why an absence is not confirmed.
    fn present(&self, pattern: &Pattern, steps: &[Step<'_>], assigned: &[(usize, &str)]) -> String {
        let mut rule = self.partial(steps);
        let end_of_time = self.given(Timestamp::from_millis(i64::MAX));
        if let Some(found) = matching::first_match(&rule, &end_of_time, assigned) {
            return format!(
                "the absence is confirmed at {}, after the end of the events at {}",
                found.at, self.explainer.as_of
            );
        }
        let absent = rule.patterns.iter().position(|of| of.name == pattern.name);
        if let Some(absent) = absent {
            rule.patterns[absent].quantity = Quantity::One;
            let given = self.given(self.explainer.as_of);
            if let Some(found) = matching::first_match(&rule, &given, assigned) {
                let ids: Vec<&str> = self.real(&found.events[absent]).map(Event::id).collect();
                return ids.join(", ");
            }
        }
        "an event occurred".to_owned()
    }

    /// Describes the result of a previous rule for the event of the pattern `name`.
    fn preceded(&self, name: &str, assigned: &[(usize, &str)]) -> String {
        let given = self.given(self.explainer.as_of);
        let found = matching::first_match(self.rule, &given, assigned);
        let Some(base) = found.and_then(|found| self.base(name, &found)) else {
            return "a previous rule has a result".to_owned();
        };
        match self.first_result(base) {
            Some((rule, Some(created))) => {
                format!("rule `{rule}` has the result {}", self.events[created].id())
            }
            Some((rule, None)) => {
                format!("rule `{rule}` has a result that an exception excludes")
            }
            None => format!(
                "the previous rules are decided at {}, after the end of the events at {}",
                decision(&self.previous, self.events[base]),
                self.explainer.as_of
            ),
        }
    }

    /// Describes the exception that applies to the pattern `name`.
    fn excepted(&self, name: &str, assigned: &[(usize, &str)]) -> String {
        let given = self.given(self.explainer.as_of);
        let is_first = |found: &Match| self.is_first(name, found);
        let silent = self.silent_matches(assigned);
        let exception = if self.silent.is_some() {
            silent
                .first()
                .and_then(|found| self.silent_exception(found))
        } else {
            let found = matching::first_match_where(self.rule, &given, assigned, is_first);
            found.and_then(|found| self.exception(&found))
        };
        exception.map_or_else(
            || "an exception applies".to_owned(),
            |exception| format!("the exception `{}` applies", exception.reason()),
        )
    }

    /// Returns the ids of the events of the entity that explain a given event.
    fn explaining(&self, entity: &str, assigned: &[(usize, &str)]) -> Vec<&str> {
        let events = &self.explainer.applied.events;
        let settings = self.settings(self.explainer.as_of);
        let found = matching::matches(self.rule, events, settings);
        let silent = self.rule.patterns.iter().position(|pattern| pattern.silent);
        let mut causes: BTreeSet<usize> = BTreeSet::new();
        for found in found {
            let all = found.events.concat();
            if assigned.iter().any(|(event, _)| all.contains(event)) {
                causes.extend(silent.into_iter().flat_map(|silent| &found.events[silent]));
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
        Relation::Function { name, of } => {
            let of: Vec<String> = of.iter().map(|name| format!("`{name}`")).collect();
            format!("function `{name}` returns `true` for {}", of.join(", "))
        }
    }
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

/// The conditions of a rule, evaluated for given events.
///
/// The conditions are evaluated in order. Each condition is evaluated together
/// with the previous conditions, and the evaluation ends at the first failed
/// condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    rule: String,
    version: u32,
    events: BTreeMap<String, Vec<String>>,
    conditions: Vec<Condition>,
    selects_events: bool,
}

impl Explanation {
    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns `true` if one match of the rule contains all given events. A given
    /// event that only an absent entry selects is not part of a match. The result
    /// is `true` if this event does not prevent the match.
    pub fn is_match(&self) -> bool {
        self.failed().is_none()
    }

    /// Returns the ids of the events of one match for each pattern name. The
    /// result is empty if the rule does not match.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns all conditions in the order of evaluation.
    pub fn conditions(&self) -> &[Condition] {
        &self.conditions
    }

    /// Returns the first failed condition, or `None` if the rule matches.
    pub fn failed(&self) -> Option<&Condition> {
        let mut conditions = self.conditions.iter();
        conditions.find(|condition| condition.state == ConditionState::Failed)
    }

    /// Returns `true` if the entries of the rule select all given events.
    pub fn selects_events(&self) -> bool {
        self.selects_events
    }
}

/// A condition of a rule with its result. The texts are intended for display and
/// can change between versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    requirement: String,
    state: ConditionState,
    found: Option<String>,
}

impl Condition {
    /// Returns a description of the condition.
    pub fn requirement(&self) -> &str {
        &self.requirement
    }

    /// Returns the result.
    pub fn state(&self) -> ConditionState {
        self.state
    }

    /// Returns the events or values that determined the result.
    pub fn found(&self) -> Option<&str> {
        self.found.as_deref()
    }
}

/// The result of a [`Condition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionState {
    /// The condition and all previous conditions are satisfied.
    Satisfied,
    /// The condition is not satisfied together with the previous conditions.
    Failed,
    /// A previous condition failed.
    NotEvaluated,
}

impl fmt::Display for ConditionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Satisfied => "satisfied",
            Self::Failed => "failed",
            Self::NotEvaluated => "not evaluated",
        })
    }
}

fn within(count: &Count) -> String {
    let span = count.within;
    span.map_or_else(String::new, |span| format!(" within {span}"))
}

/// Formats the number with 12 significant digits, which omits rounding errors.
fn rounded(number: f64) -> String {
    let digits = format!("{number:.11e}");
    digits.parse().unwrap_or(number).to_string()
}

/// An error in the request for an explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExplainError {
    /// The rule set does not contain the rule.
    UnknownRule(String),
    /// No input event or created event has this id.
    UnknownEvent(String),
    /// The rule does not accept a cause without an event.
    NotSilent(String),
    /// The rule was skipped.
    Skipped(Skipped),
}

impl fmt::Display for ExplainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRule(id) => write!(f, "rule `{id}` does not exist"),
            Self::UnknownEvent(id) => write!(f, "event `{id}` does not exist"),
            Self::NotSilent(id) => {
                write!(f, "rule `{id}` does not accept a cause without an event")
            }
            Self::Skipped(skipped) => skipped.fmt(f),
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

    fn correlator() -> Correlator {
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
        let correlator = correlator();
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
                            let all = found.events.concat();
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
