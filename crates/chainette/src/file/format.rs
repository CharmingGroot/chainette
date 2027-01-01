use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{
    DeserializeSeed, Deserializer, Error, IntoDeserializer, MapAccess, SeqAccess, Visitor,
};
use serde_saphyr::Spanned;

use super::{FileProblem, Position};
use crate::{
    Count, EventSum, EventValue, Exception, Field, Limit, LinkEnd, Number, Operator, Outcome,
    Pattern, Peers, Relation, Rule, RuleSetBuilder, Setting, TimeLimit, TimeSpan, Timestamp,
    Tolerance, TopologyBuilder, TopologyError, Value, Weight,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RulesFile {
    #[serde(default)]
    pub(super) meta: MetaEntry,
    #[serde(default)]
    pub(super) settings: BTreeMap<String, Spanned<Setting>>,
    #[serde(default)]
    pub(super) context: Vec<String>,
    #[serde(default)]
    pub(super) ignore: Vec<Spanned<IgnoreEntry>>,
    #[serde(default)]
    pub(super) exceptions: Vec<Spanned<ExceptionEntry>>,
    #[serde(default)]
    pub(super) weights: Vec<Spanned<WeightEntry>>,
    #[serde(default)]
    pub(super) rules: Vec<Spanned<RuleItem>>,
}

/// `{ type: rules, name: Refunds, description: Repeated refunds, owner: payments }`.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MetaEntry {
    #[serde(default, rename = "type")]
    _type: FileType,
    pub(super) name: Option<String>,
    pub(super) description: Option<String>,
    pub(super) owner: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FileType {
    #[default]
    Rules,
}

/// `{ same: account, values: [admin], above: 500 }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct IgnoreEntry {
    same: FieldEntry,
    #[serde(default)]
    values: Vec<ValueEntry>,
    above: Option<Given<u32>>,
}

impl IgnoreEntry {
    pub(super) fn field(&self) -> &Field {
        &self.same.0
    }

    pub(super) fn is_empty(&self) -> bool {
        self.values.is_empty() && self.above.is_none()
    }

    pub(super) fn has_number(&self) -> bool {
        let mut values = self.values.iter();
        values.any(|ValueEntry(value)| matches!(value, Value::Number(_)))
    }

    /// Returns the value of `above`.
    pub(super) fn above(&mut self, applied: &mut Applied) -> Result<Option<u32>, Vec<FileProblem>> {
        let mut context = Context::new(None, applied);
        let above = self.above.take().map(|above| context.value(above));
        if context.found.is_empty() {
            Ok(above)
        } else {
            Err(context.found)
        }
    }

    pub(super) fn add_to(self, mut rules: RuleSetBuilder, above: Option<u32>) -> RuleSetBuilder {
        let FieldEntry(field) = self.same;
        for ValueEntry(value) in self.values {
            rules = rules.ignore(field.clone(), value);
        }
        match above {
            Some(events) => rules.ignore_above(field, events),
            None => rules,
        }
    }
}

/// `{ kind: order_late, value: days_late }` or `{ kinds: [stopped, idle], weight: 5 }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WeightEntry {
    kind: Option<String>,
    kinds: Option<Vec<String>>,
    value: Option<String>,
    weight: Option<Given<f64>>,
}

impl WeightEntry {
    /// Returns the weight for each kind.
    pub(super) fn into_weights(
        self,
        applied: &mut Applied,
    ) -> Result<Vec<(String, Weight)>, Vec<FileProblem>> {
        let mut context = Context::new(None, applied);
        let weight = match (self.value, self.weight) {
            (Some(name), None) => Some(Weight::value(name)),
            (None, Some(weight)) => Some(Weight::fixed(context.value(weight))),
            _ => None,
        };
        let kinds = match (self.kind, self.kinds) {
            (Some(kind), None) => vec![kind],
            (None, Some(kinds)) => kinds,
            _ => Vec::new(),
        };
        match weight.filter(|_| !kinds.is_empty()) {
            None => Err(vec![FileProblem::WeightForm]),
            Some(_) if !context.found.is_empty() => Err(context.found),
            Some(weight) => Ok(kinds
                .into_iter()
                .map(|kind| (kind, weight.clone()))
                .collect()),
        }
    }
}

/// `{ rules: [disk-full], entities: [test-1], reason: test machine }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ExceptionEntry {
    #[serde(default, deserialize_with = "present")]
    rules: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    entities: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    values: Option<BTreeMap<String, Vec<ValueEntry>>>,
    #[serde(default, deserialize_with = "present")]
    valid: Option<PeriodEntry>,
    reason: String,
}

/// `{ from: 2026-01-10T01:00:00Z, until: 2026-01-10T03:00:00Z }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeriodEntry {
    #[serde(default, deserialize_with = "present")]
    from: Option<Time>,
    #[serde(default, deserialize_with = "present")]
    until: Option<Time>,
}

impl PeriodEntry {
    const fn is_empty(&self) -> bool {
        self.from.is_none() && self.until.is_none()
    }
}

const fn enabled() -> bool {
    true
}

/// Reads the value of a given key. A key without a value is an error.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

impl ExceptionEntry {
    /// Returns the keys that contain an empty list or no other key.
    pub(super) fn empty_keys(&self) -> Vec<&'static str> {
        let is_empty = |list: &Option<Vec<String>>| list.as_ref().is_some_and(Vec::is_empty);
        let values = self.values.as_ref();
        let no_value =
            values.is_some_and(|values| values.is_empty() || values.values().any(Vec::is_empty));
        let no_limit = self.valid.as_ref().is_some_and(PeriodEntry::is_empty);
        let keys = [
            ("rules", is_empty(&self.rules)),
            ("entities", is_empty(&self.entities)),
            ("values", no_value),
            ("valid", no_limit),
        ];
        let empty = keys.into_iter().filter(|(_, is_empty)| *is_empty);
        empty.map(|(key, _)| key).collect()
    }

    pub(super) fn into_exception(self) -> Exception {
        let mut exception = Exception::new(self.reason);
        for rule in self.rules.unwrap_or_default() {
            exception = exception.rule(rule);
        }
        for entity in self.entities.unwrap_or_default() {
            exception = exception.entity(entity);
        }
        for (name, values) in self.values.unwrap_or_default() {
            for ValueEntry(value) in values {
                exception = exception.value(&name, value);
            }
        }
        let period = self.valid.map(|valid| (valid.from, valid.until));
        let (from, until) = period.unwrap_or_default();
        if let Some(Time(from)) = from {
            exception = exception.valid_from(from);
        }
        if let Some(Time(until)) = until {
            exception = exception.valid_until(until);
        }
        exception
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RuleEntry {
    pub(super) id: String,
    version: Option<u32>,
    #[serde(default)]
    provisional: bool,
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default, deserialize_with = "present")]
    valid: Option<PeriodEntry>,
    events: Vec<EventEntry>,
    #[serde(default)]
    relate: Vec<RelationEntry>,
    #[serde(default)]
    time: Vec<TimeEntry>,
    cause: Option<String>,
    #[serde(default, deserialize_with = "present")]
    prefer_largest: Option<String>,
    emit: Option<EmitEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventEntry {
    #[serde(rename = "as")]
    name: String,
    kind: Option<String>,
    kinds: Option<Vec<String>>,
    tag: Option<String>,
    tags: Option<Vec<String>>,
    #[serde(default)]
    value: BTreeMap<String, LimitEntry>,
    count: Option<CountEntry>,
    #[serde(default)]
    sum: BTreeMap<String, Minimum>,
    span: Option<Given<TimeSpan>>,
    silent: Option<Silent>,
    #[serde(default)]
    once: bool,
    max_listed_events: Option<Given<u32>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitEntry {
    gt: Option<Given<f64>>,
    gte: Option<Given<f64>>,
    lt: Option<Given<f64>>,
    lte: Option<Given<f64>>,
    peers: Option<PeersEntry>,
}

/// `{ group: line, ratio: { gte: 2 }, count: { gte: 3 }, within: 1m }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeersEntry {
    group: String,
    ratio: Bounds,
    count: Members,
    within: Given<TimeSpan>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Members {
    gte: Given<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    gt: Option<Given<f64>>,
    gte: Option<Given<f64>>,
    lt: Option<Given<f64>>,
    lte: Option<Given<f64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Minimum {
    gte: Given<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Silent {
    Allowed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RelationEntry {
    same: Option<FieldEntry>,
    different: Option<FieldEntry>,
    shared: Option<FieldEntry>,
    function: Option<String>,
    of: Option<Names>,
    value: Option<String>,
    sum: Option<String>,
    gt: Option<EventValueEntry>,
    gte: Option<EventValueEntry>,
    lt: Option<EventValueEntry>,
    lte: Option<EventValueEntry>,
    tolerance: Option<Given<f64>>,
    tolerance_percent: Option<Given<f64>>,
    linked: Option<String>,
    hops: Option<Given<u32>>,
    min_percent: Option<Given<u32>>,
    cut_off: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

/// `{ value: amount, of: paid }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventValueEntry {
    value: String,
    of: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimeEntry {
    from: String,
    to: String,
    min: Option<Given<TimeSpan>>,
    max: Given<TimeSpan>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmitEntry {
    kind: String,
    entity: String,
    at: Option<String>,
    #[serde(default)]
    keep: Vec<String>,
}

/// An item of `rules`: a rule, or a mapping such as `{ first_match: [...] }` with a group of
/// rules.
pub(super) enum RuleItem {
    Rule(Box<RuleEntry>),
    Group(GroupType, Vec<Spanned<RuleEntry>>),
}

const FIRST_MATCH: &str = "first_match";
const UNIQUE_MATCH: &str = "unique_match";

#[derive(Clone, Copy)]
pub(super) enum GroupType {
    FirstMatch,
    UniqueMatch,
}

impl GroupType {
    /// Returns the type and the keys that the mapping can contain.
    fn new(key: &str) -> Option<(Self, &'static [&'static str])> {
        match key {
            FIRST_MATCH => Some((Self::FirstMatch, &[FIRST_MATCH])),
            UNIQUE_MATCH => Some((Self::UniqueMatch, &[UNIQUE_MATCH])),
            _ => None,
        }
    }

    pub(super) fn add(self, rules: RuleSetBuilder, group: Vec<Rule>) -> RuleSetBuilder {
        match self {
            Self::FirstMatch => rules.first_match(group),
            Self::UniqueMatch => rules.unique_match(group),
        }
    }
}

impl<'de> Deserialize<'de> for RuleItem {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RuleItemVisitor)
    }
}

struct RuleItemVisitor;

impl<'de> Visitor<'de> for RuleItemVisitor {
    type Value = RuleItem;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a rule, `first_match` or `unique_match`")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RuleItem, A::Error> {
        let first: Option<String> = map.next_key()?;
        let Some((group, keys)) = first.as_deref().and_then(GroupType::new) else {
            let rule = MapAccessDeserializer::new(Resumed { first, map });
            return RuleEntry::deserialize(rule).map(|rule| RuleItem::Rule(Box::new(rule)));
        };
        let rules = map.next_value()?;
        match map.next_key::<String>()? {
            Some(other) => Err(A::Error::unknown_field(&other, keys)),
            None => Ok(RuleItem::Group(group, rules)),
        }
    }
}

/// A mapping of which the first key is already read.
struct Resumed<A> {
    first: Option<String>,
    map: A,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Resumed<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        match self.first.take() {
            Some(first) => seed.deserialize(first.into_deserializer()).map(Some),
            None => self.map.next_key_seed(seed),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        self.map.next_value_seed(seed)
    }
}

impl RuleEntry {
    pub(super) fn into_rule(self, applied: &mut Applied) -> Result<Rule, Vec<FileProblem>> {
        let mut context = Context::new(Some(&self.id), applied);
        let outcome = match (self.cause, self.emit) {
            (Some(cause), None) => Some(Outcome::cause(cause)),
            (None, Some(emit)) => {
                let outcome = Outcome::emit(emit.kind, emit.entity);
                let outcome = emit.at.into_iter().fold(outcome, Outcome::at);
                Some(emit.keep.into_iter().fold(outcome, Outcome::keep))
            }
            (Some(_), Some(_)) => {
                context.both("cause", "emit");
                None
            }
            (None, None) => {
                context.found.push(FileProblem::NoOutcome(self.id.clone()));
                None
            }
        };
        let patterns: Vec<Pattern> = self
            .events
            .into_iter()
            .map(|event| event.into_pattern(&mut context))
            .collect();
        let relations: Vec<(Relation, Option<u32>)> = self
            .relate
            .into_iter()
            .filter_map(|mut relation| {
                let percent = relation.min_percent.take();
                let percent = percent.map(|percent| context.value(percent));
                let relation = relation.into_relation(&mut context);
                if relation.is_none() {
                    let problem = FileProblem::RelationForm(self.id.clone());
                    context.found.push(problem);
                }
                Some((relation?, percent))
            })
            .collect();
        let limits: Vec<TimeLimit> = self
            .time
            .into_iter()
            .map(|time| {
                let (min, max) = (
                    time.min.map(|min| context.value(min)),
                    context.value(time.max),
                );
                let limit = TimeLimit::new(time.from, time.to, max);
                min.into_iter().fold(limit, TimeLimit::min)
            })
            .collect();
        if self.valid.as_ref().is_some_and(PeriodEntry::is_empty) {
            let problem = FileProblem::PeriodWithoutLimit(self.id.clone());
            context.found.push(problem);
        }
        let found = context.found;
        let Some(outcome) = outcome.filter(|_| found.is_empty()) else {
            return Err(found);
        };
        let mut rule = Rule::new(self.id, outcome);
        if let Some(version) = self.version {
            rule = rule.with_version(version);
        }
        if let Some(value) = self.prefer_largest {
            rule = rule.prefer_largest(value);
        }
        if self.provisional {
            rule = rule.provisional();
        }
        if !self.enabled {
            rule = rule.disabled();
        }
        let period = self.valid.map(|valid| (valid.from, valid.until));
        let (from, until) = period.unwrap_or_default();
        if let Some(Time(from)) = from {
            rule = rule.valid_from(from);
        }
        if let Some(Time(until)) = until {
            rule = rule.valid_until(until);
        }
        rule = patterns.into_iter().fold(rule, Rule::event);
        rule = relations
            .into_iter()
            .fold(rule, |rule, (relation, percent)| match percent {
                Some(percent) => rule.relate_min_percent(relation, percent),
                None => rule.relate(relation),
            });
        rule = limits.into_iter().fold(rule, Rule::time);
        Ok(rule)
    }
}

impl EventEntry {
    fn into_pattern(self, context: &mut Context<'_>) -> Pattern {
        let span = self.span.map(|span| context.value(span));
        if self.kind.is_some() && self.kinds.is_some() {
            context.both("kind", "kinds");
        }
        if self.tag.is_some() && self.tags.is_some() {
            context.both("tag", "tags");
        }
        let is_absent = matches!(self.count, Some(CountEntry::Absent));
        let count = match self.count {
            None if self.sum.is_empty() => None,
            None => Some(Count::at_least(1)),
            Some(CountEntry::Absent) => {
                if !self.sum.is_empty() {
                    context.both("count: 0", "sum");
                }
                None
            }
            Some(CountEntry::AtLeast(entry)) => {
                let count = Count::at_least(context.value(entry.gte));
                Some(match entry.distinct {
                    Some(FieldEntry(field)) => count.distinct(field),
                    None => count,
                })
            }
        };
        if span.is_some() && count.is_none() {
            let (rule, event) = (context.rule(), self.name.clone());
            let problem = FileProblem::SpanWithoutCount { rule, event };
            context.found.push(problem);
        }
        let mut pattern = match count {
            None if is_absent => Pattern::none(self.name),
            None => Pattern::one(self.name),
            Some(mut count) => {
                for (value, minimum) in self.sum {
                    count = count.sum(value, context.value(minimum.gte));
                }
                if let Some(span) = span {
                    count = count.within(span);
                }
                Pattern::many(self.name, count)
            }
        };
        for kind in self.kind.into_iter().chain(self.kinds.unwrap_or_default()) {
            pattern = pattern.kind(kind);
        }
        for tag in self.tag.into_iter().chain(self.tags.unwrap_or_default()) {
            pattern = pattern.tag(tag);
        }
        for (value, limit) in self.value {
            pattern = pattern.limit(limit.into_limit(value, context));
        }
        if self.once {
            pattern = pattern.once();
        }
        if let Some(events) = self.max_listed_events {
            pattern = pattern.max_listed_events(context.value(events));
        }
        match self.silent {
            Some(Silent::Allowed) => pattern.or_silent(),
            None => pattern,
        }
    }
}

impl LimitEntry {
    fn into_limit(self, value: String, context: &mut Context<'_>) -> Limit {
        let Self {
            gt,
            gte,
            lt,
            lte,
            peers,
        } = self;
        let bounds = Bounds { gt, gte, lt, lte };
        let to = [Limit::gt, Limit::gte, Limit::lt, Limit::lte];
        let limit = bounds.add_to(Limit::on(value), to, context);
        let Some(peers) = peers else { return limit };
        let within = context.value(peers.within);
        let members = context.value(peers.count.gte);
        let to = [Peers::gt, Peers::gte, Peers::lt, Peers::lte];
        let of = Peers::new(peers.group, members, within);
        limit.peers(peers.ratio.add_to(of, to, context))
    }
}

impl Bounds {
    /// Applies the functions for `gt`, `gte`, `lt` and `lte`.
    fn add_to<T>(
        self,
        mut limit: T,
        [gt, gte, lt, lte]: [fn(T, f64) -> T; 4],
        context: &mut Context<'_>,
    ) -> T {
        let mut value = |bound: Option<Given<f64>>| bound.map(|bound| context.value(bound));
        let (lower, upper) = (
            (value(self.gt), value(self.gte)),
            (value(self.lt), value(self.lte)),
        );
        match lower {
            (Some(_), Some(_)) => context.both("gt", "gte"),
            (Some(bound), None) => limit = gt(limit, bound),
            (None, Some(bound)) => limit = gte(limit, bound),
            (None, None) => {}
        }
        match upper {
            (Some(_), Some(_)) => context.both("lt", "lte"),
            (Some(bound), None) => limit = lt(limit, bound),
            (None, Some(bound)) => limit = lte(limit, bound),
            (None, None) => {}
        }
        limit
    }
}

impl RelationEntry {
    /// Returns `None` if the keys are not one of the accepted combinations.
    fn into_relation(self, context: &mut Context<'_>) -> Option<Relation> {
        let types = [
            self.same.is_some(),
            self.different.is_some(),
            self.shared.is_some(),
            self.function.is_some(),
            self.value.is_some(),
            self.sum.is_some(),
            self.linked.is_some(),
            self.cut_off.is_some(),
        ];
        let hops = self.hops.map(|hops| context.value(hops));
        let is_compared = self.value.is_some() || self.sum.is_some();
        if self.tolerance.is_some() && self.tolerance_percent.is_some() {
            context.both("tolerance", "tolerance_percent");
        }
        let absolute = self.tolerance.map(|number| context.value(number));
        let percent = self.tolerance_percent.map(|number| context.value(number));
        let tolerance = match (absolute, percent) {
            (Some(number), _) => Some(Tolerance::Absolute(Number::new(number)?)),
            (None, Some(number)) => Some(Tolerance::Percent(Number::new(number)?)),
            (None, None) => None,
        };
        if types.into_iter().filter(|&is_given| is_given).count() != 1
            || (hops.is_some() && self.linked.is_none())
            || (tolerance.is_some() && !is_compared)
        {
            return None;
        }
        let bounds = [
            (Operator::Gt, self.gt),
            (Operator::Gte, self.gte),
            (Operator::Lt, self.lt),
            (Operator::Lte, self.lte),
        ];
        let mut bounds = bounds
            .into_iter()
            .filter_map(|(operator, value)| Some((operator, value?)));
        let bound = bounds.next();
        if bounds.next().is_some() {
            return None;
        }
        match (self.of, bound, self.from, self.to) {
            (Some(Names::Several(of)), None, None, None) => {
                if let Some(FieldEntry(field)) = self.same {
                    Some(Relation::same(field, of))
                } else if let Some(FieldEntry(field)) = self.different {
                    Some(Relation::different(field, of))
                } else if let Some(FieldEntry(field)) = self.shared {
                    Some(Relation::shared(field, of))
                } else {
                    self.function.map(|name| Relation::function(name, of))
                }
            }
            (Some(Names::One(of)), Some((operator, other)), None, None) => {
                let other = EventValue::new(other.value, other.of);
                if let Some(sum) = self.sum {
                    return Some(EventSum::new(sum, of).compared(operator, other, tolerance));
                }
                let first = EventValue::new(self.value?, of);
                Some(first.compared(operator, other, tolerance))
            }
            (None, None, Some(from), Some(to)) => match (self.linked, self.cut_off) {
                (Some(kind), _) => Some(Relation::linked_within(kind, from, to, hops.unwrap_or(1))),
                (None, kind) => Some(Relation::cut_off(kind?, from, to)),
            },
            _ => None,
        }
    }
}

/// The settings with their applied values.
pub(super) struct Applied {
    pub(super) values: BTreeMap<String, Setting>,
    /// The names to which the entries refer.
    pub(super) used: BTreeSet<String>,
}

/// Applies the settings to an entry and collects its problems.
struct Context<'a> {
    rule: Option<String>,
    applied: &'a mut Applied,
    found: Vec<FileProblem>,
}

impl<'a> Context<'a> {
    fn new(rule: Option<&String>, applied: &'a mut Applied) -> Self {
        Self {
            rule: rule.cloned(),
            applied,
            found: Vec::new(),
        }
    }

    fn rule(&self) -> String {
        self.rule.clone().unwrap_or_default()
    }

    fn both(&mut self, first: &'static str, second: &'static str) {
        self.found.push(FileProblem::BothKeys {
            rule: self.rule(),
            keys: [first, second],
        });
    }

    /// Returns the value of an entry. After a problem, the result is the default of the type.
    fn value<T: FromSetting>(&mut self, given: Given<T>) -> T {
        let setting = match given {
            Given::Value(value) => return value,
            Given::Setting(name) => name,
        };
        self.applied.used.insert(setting.clone());
        let rule = self.rule.clone();
        let problem = match self.applied.values.get(&setting) {
            None => FileProblem::UndefinedSetting { rule, setting },
            Some(&value) => match T::from_setting(value) {
                Some(value) => return value,
                None => FileProblem::SettingValue {
                    rule,
                    setting,
                    value,
                    expected: T::EXPECTED_SETTING,
                },
            },
        };
        if !self.found.contains(&problem) {
            self.found.push(problem);
        }
        T::default()
    }
}

/// A value, or the name of a setting, such as `$job_limit`.
enum Given<T> {
    Value(T),
    Setting(String),
}

/// A type that is read from a text or a number.
trait Scalar: Sized {
    /// The description for errors.
    const EXPECTED: &'static str;

    fn from_text(_text: &str) -> Option<Self> {
        None
    }

    fn from_integer(_integer: i128) -> Option<Self> {
        None
    }

    fn from_float(_number: f64) -> Option<Self> {
        None
    }
}

/// A type for which a rule can refer to a setting.
trait FromSetting: Scalar + Default {
    /// The description for a setting with a different type.
    const EXPECTED_SETTING: &'static str;

    fn from_setting(setting: Setting) -> Option<Self>;
}

pub(super) const NUMBER: &str = "a number without quotes";
pub(super) const WHOLE_NUMBER: &str = "a whole number from 0 to 4294967295";
const TIME: &str = "an integer with the unit ms, s, m, h or d, such as 15m";
const SETTING: &str = "a number, or an integer with the unit ms, s, m, h or d, such as 15m";
/// The descriptions to which the text of the scalar is added.
pub(super) const EXPECTED: [&str; 4] = [NUMBER, WHOLE_NUMBER, TIME, SETTING];

impl Scalar for f64 {
    const EXPECTED: &'static str = NUMBER;

    fn from_integer(integer: i128) -> Option<Self> {
        Some(integer as f64)
    }

    fn from_float(number: f64) -> Option<Self> {
        Some(number)
    }
}

impl FromSetting for f64 {
    const EXPECTED_SETTING: &'static str = "a number";

    fn from_setting(setting: Setting) -> Option<Self> {
        match setting {
            Setting::Number(number) => Some(number.get()),
            Setting::Time(_) => None,
        }
    }
}

impl Scalar for u32 {
    const EXPECTED: &'static str = WHOLE_NUMBER;

    fn from_integer(integer: i128) -> Option<Self> {
        integer.try_into().ok()
    }
}

impl FromSetting for u32 {
    const EXPECTED_SETTING: &'static str = WHOLE_NUMBER;

    fn from_setting(setting: Setting) -> Option<Self> {
        let number = f64::from_setting(setting)?;
        let is_valid = number.fract() == 0.0 && (0.0..=f64::from(Self::MAX)).contains(&number);
        is_valid.then_some(number as Self)
    }
}

impl Scalar for TimeSpan {
    const EXPECTED: &'static str = TIME;

    fn from_text(text: &str) -> Option<Self> {
        parse_span(text)
    }
}

impl FromSetting for TimeSpan {
    const EXPECTED_SETTING: &'static str = "a time such as 15m";

    fn from_setting(setting: Setting) -> Option<Self> {
        match setting {
            Setting::Time(time) => Some(time),
            Setting::Number(_) => None,
        }
    }
}

impl Scalar for Setting {
    const EXPECTED: &'static str = SETTING;

    fn from_text(text: &str) -> Option<Self> {
        parse_span(text).map(Self::Time)
    }

    fn from_integer(integer: i128) -> Option<Self> {
        Self::from_float(integer as f64)
    }

    fn from_float(number: f64) -> Option<Self> {
        Number::new(number).map(Self::Number)
    }
}

impl<T: Scalar> Scalar for Given<T> {
    const EXPECTED: &'static str = T::EXPECTED;

    fn from_text(text: &str) -> Option<Self> {
        match text.strip_prefix('$') {
            Some(name) => Some(Self::Setting(name.to_owned())),
            None => T::from_text(text).map(Self::Value),
        }
    }

    fn from_integer(integer: i128) -> Option<Self> {
        T::from_integer(integer).map(Self::Value)
    }

    fn from_float(number: f64) -> Option<Self> {
        T::from_float(number).map(Self::Value)
    }
}

impl<'de, T: Scalar> Deserialize<'de> for Given<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ScalarVisitor(PhantomData))
    }
}

impl<'de> Deserialize<'de> for Setting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ScalarVisitor(PhantomData))
    }
}

/// Reads a scalar. An error consists of the description of the type, to which the caller adds
/// the text of the scalar.
struct ScalarVisitor<T>(PhantomData<T>);

impl<'de, T: Scalar> Visitor<'de> for ScalarVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(T::EXPECTED)
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<T, E> {
        T::from_text(text).ok_or_else(|| E::custom(T::EXPECTED))
    }

    fn visit_i64<E: Error>(self, integer: i64) -> Result<T, E> {
        self.visit_i128(integer.into())
    }

    fn visit_u64<E: Error>(self, integer: u64) -> Result<T, E> {
        self.visit_i128(integer.into())
    }

    fn visit_i128<E: Error>(self, integer: i128) -> Result<T, E> {
        T::from_integer(integer).ok_or_else(|| E::custom(T::EXPECTED))
    }

    fn visit_u128<E: Error>(self, integer: u128) -> Result<T, E> {
        match integer.try_into() {
            Ok(integer) => self.visit_i128(integer),
            Err(_) => self.visit_f64(integer as f64),
        }
    }

    fn visit_f64<E: Error>(self, number: f64) -> Result<T, E> {
        T::from_float(number).ok_or_else(|| E::custom(T::EXPECTED))
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<T, E> {
        Err(E::custom(T::EXPECTED))
    }

    fn visit_unit<E: Error>(self) -> Result<T, E> {
        Err(E::custom(T::EXPECTED))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<T, A::Error> {
        let expected = format_args!("expected {}, found a list", T::EXPECTED);
        Err(A::Error::custom(expected))
    }

    fn visit_map<A: MapAccess<'de>>(self, _: A) -> Result<T, A::Error> {
        let expected = format_args!("expected {}, found keys with values", T::EXPECTED);
        Err(A::Error::custom(expected))
    }
}

/// `0`, or `{ gte: 3, distinct: tag }`.
enum CountEntry {
    Absent,
    AtLeast(AtLeast),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AtLeast {
    gte: Given<u32>,
    distinct: Option<FieldEntry>,
}

impl<'de> Deserialize<'de> for CountEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CountVisitor;

        impl<'de> Visitor<'de> for CountVisitor {
            type Value = CountEntry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("0 or a minimum such as { gte: 3 }")
            }

            fn visit_u64<E: Error>(self, count: u64) -> Result<Self::Value, E> {
                match count {
                    0 => Ok(CountEntry::Absent),
                    _ => Err(E::custom(format_args!(
                        "a count is 0 or a minimum such as {{ gte: {count} }}"
                    ))),
                }
            }

            fn visit_i64<E: Error>(self, count: i64) -> Result<Self::Value, E> {
                match u64::try_from(count) {
                    Ok(count) => self.visit_u64(count),
                    Err(_) => Err(E::custom("a count must not be negative")),
                }
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                AtLeast::deserialize(MapAccessDeserializer::new(map)).map(CountEntry::AtLeast)
            }
        }

        deserializer.deserialize_any(CountVisitor)
    }
}

/// `entity`, `kind`, `tag`, the name of a value, or `{ group: site }`.
struct FieldEntry(Field);

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum NamedField {
    Group(String),
    Value(String),
}

impl<'de> Deserialize<'de> for FieldEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;

        impl<'de> Visitor<'de> for FieldVisitor {
            type Value = FieldEntry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("entity, kind, tag, the name of a value, or { group: ... }")
            }

            fn visit_str<E: Error>(self, name: &str) -> Result<Self::Value, E> {
                Ok(FieldEntry(match name {
                    "entity" => Field::Entity,
                    "kind" => Field::Kind,
                    "tag" => Field::Tag,
                    "group" => {
                        return Err(E::custom(
                            "a group requires its kind, such as { group: site }",
                        ));
                    }
                    _ => Field::value(name),
                }))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                NamedField::deserialize(MapAccessDeserializer::new(map)).map(|field| {
                    FieldEntry(match field {
                        NamedField::Group(kind) => Field::group(kind),
                        NamedField::Value(name) => Field::value(name),
                    })
                })
            }
        }

        deserializer.deserialize_any(FieldVisitor)
    }
}

/// The name of an entry, or a list of names.
enum Names {
    One(String),
    Several(Vec<String>),
}

impl<'de> Deserialize<'de> for Names {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NamesVisitor;

        impl<'de> Visitor<'de> for NamesVisitor {
            type Value = Names;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("the name of an event, or a list of names")
            }

            fn visit_str<E: Error>(self, name: &str) -> Result<Self::Value, E> {
                Ok(Names::One(name.to_owned()))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, names: A) -> Result<Self::Value, A::Error> {
                Vec::deserialize(SeqAccessDeserializer::new(names)).map(Names::Several)
            }
        }

        deserializer.deserialize_any(NamesVisitor)
    }
}

/// A text or a number.
struct ValueEntry(Value);

impl<'de> Deserialize<'de> for ValueEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor;

        impl Visitor<'_> for ValueVisitor {
            type Value = ValueEntry;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a text or a number")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
                Ok(ValueEntry(text.into()))
            }

            fn visit_i64<E: Error>(self, number: i64) -> Result<Self::Value, E> {
                self.visit_f64(number as f64)
            }

            fn visit_u64<E: Error>(self, number: u64) -> Result<Self::Value, E> {
                self.visit_f64(number as f64)
            }

            fn visit_f64<E: Error>(self, number: f64) -> Result<Self::Value, E> {
                Number::new(number)
                    .map(|number| ValueEntry(number.into()))
                    .ok_or_else(|| E::invalid_value(serde::de::Unexpected::Float(number), &self))
            }
        }

        deserializer.deserialize_any(ValueVisitor)
    }
}

/// A date and time with an offset, such as `2026-01-05T10:00:00Z`.
struct Time(Timestamp);

impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TimeVisitor;

        impl Visitor<'_> for TimeVisitor {
            type Value = Time;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a time with an offset, such as 2026-01-05T10:00:00Z")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
                let time = text.parse().map(Time);
                time.map_err(|_| E::invalid_value(serde::de::Unexpected::Str(text), &self))
            }
        }

        deserializer.deserialize_str(TimeVisitor)
    }
}

/// Reads an integer with a unit, such as `90s` or `-1m`.
fn parse_span(text: &str) -> Option<TimeSpan> {
    let unit = text.trim_start_matches(|c: char| c == '-' || c.is_ascii_digit());
    let number: i64 = text.strip_suffix(unit)?.parse().ok()?;
    let millis = match unit {
        "ms" => 1,
        "s" => 1000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    number.checked_mul(millis).map(TimeSpan::from_millis)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TopologyFile {
    #[serde(default)]
    links: Vec<Spanned<Link>>,
    #[serde(default)]
    undirected: Vec<Spanned<String>>,
    #[serde(default)]
    dependent: BTreeMap<String, Spanned<LinkEndEntry>>,
    #[serde(default)]
    origins: Vec<Spanned<String>>,
    #[serde(default)]
    groups: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

#[derive(Deserialize)]
#[serde(expecting = "a link in the form [from, kind, to]")]
struct Link(String, String, String);

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum LinkEndEntry {
    From,
    To,
}

impl From<LinkEndEntry> for LinkEnd {
    fn from(end: LinkEndEntry) -> Self {
        match end {
            LinkEndEntry::From => Self::From,
            LinkEndEntry::To => Self::To,
        }
    }
}

impl TopologyFile {
    pub(super) fn add_to(&self, mut topology: TopologyBuilder) -> TopologyBuilder {
        for link in &self.links {
            let Link(from, kind, to) = &link.value;
            topology = topology.link(from, kind, to);
        }
        for kind in &self.undirected {
            topology = topology.undirected(&kind.value);
        }
        for (kind, end) in &self.dependent {
            topology = topology.dependent(kind, end.value.into());
        }
        for origin in &self.origins {
            topology = topology.origin(&origin.value);
        }
        for (kind, groups) in &self.groups {
            for (group, entities) in groups {
                for entity in entities {
                    topology = topology.member(kind, group, entity);
                }
            }
        }
        topology
    }

    /// Returns the dependent end of each link kind with its line.
    pub(super) fn dependent(&self) -> impl Iterator<Item = (&str, LinkEnd, u64)> {
        let ends = self.dependent.iter();
        ends.map(|(kind, end)| (kind.as_str(), end.value.into(), end.referenced.line()))
    }
}

/// The positions of the entries of topology files. An entry with several positions has the
/// first one.
#[derive(Default)]
pub(super) struct TopologyPositions<'a> {
    links: BTreeMap<[&'a str; 3], Position>,
    undirected: BTreeMap<&'a str, Position>,
    dependent: BTreeMap<&'a str, Position>,
    origins: BTreeMap<&'a str, Position>,
    members: BTreeMap<[&'a str; 3], usize>,
}

impl<'a> TopologyPositions<'a> {
    pub(super) fn new(files: &'a [TopologyFile]) -> Self {
        let mut positions = Self::default();
        for (file, content) in files.iter().enumerate() {
            let at = |line| Position { file, line };
            for link in &content.links {
                let Link(from, kind, to) = &link.value;
                let of_link = positions.links.entry([from, kind, to]);
                of_link.or_insert(at(link.referenced.line()));
            }
            for kind in &content.undirected {
                let of_kind = positions.undirected.entry(&kind.value);
                of_kind.or_insert(at(kind.referenced.line()));
            }
            for (kind, end) in &content.dependent {
                let of_kind = positions.dependent.entry(kind);
                of_kind.or_insert(at(end.referenced.line()));
            }
            for origin in &content.origins {
                let of_origin = positions.origins.entry(&origin.value);
                of_origin.or_insert(at(origin.referenced.line()));
            }
            for (kind, groups) in &content.groups {
                for (group, entities) in groups {
                    for entity in entities {
                        let of_member = positions.members.entry([kind, group, entity]);
                        of_member.or_insert(file);
                    }
                }
            }
        }
        positions
    }

    /// Returns the index of the file and the line of the entry with the error.
    pub(super) fn of(&self, error: &TopologyError) -> (Option<usize>, Option<u64>) {
        let at = match error {
            TopologyError::EmptyNameInLink { from, kind, to } => {
                self.links.get(&[from.as_str(), kind, to])
            }
            TopologyError::EmptyNameInGroup {
                kind,
                group,
                entity,
            } => {
                let member = [kind.as_str(), group, entity];
                return (self.members.get(&member).copied(), None);
            }
            TopologyError::SelfLink { entity, kind } => {
                self.links.get(&[entity.as_str(), kind, entity])
            }
            TopologyError::UnknownLinkKind(kind) => {
                let undirected = self.undirected.get(kind.as_str());
                undirected.or_else(|| self.dependent.get(kind.as_str()))
            }
            TopologyError::UndirectedDependence(kind) => self.dependent.get(kind.as_str()),
            TopologyError::UnlinkedOrigin(origin) => self.origins.get(origin.as_str()),
        };
        at.map(|at| (at.file, at.line)).unzip()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_a_whole_number_and_a_unit() {
        for (text, millis) in [
            ("250ms", 250),
            ("90s", 90_000),
            ("15m", 900_000),
            ("48h", 172_800_000),
            ("2d", 172_800_000),
            ("-1m", -60_000),
            ("0s", 0),
        ] {
            assert_eq!(
                parse_span(text),
                Some(TimeSpan::from_millis(millis)),
                "{text}"
            );
        }
        for text in [
            "",
            "m",
            "15",
            "1.5h",
            "1h30m",
            "--1m",
            "1-m",
            "15 m",
            "15M",
            "1w",
            "+1m",
            "999999999999999d",
        ] {
            assert_eq!(parse_span(text), None, "{text}");
        }
    }
}
