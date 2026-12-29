use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{DeserializeSeed, Deserializer, Error, IntoDeserializer, MapAccess, Visitor};
use serde_saphyr::Spanned;

use super::FileProblem;
use crate::{
    Count, Exception, Field, Limit, LinkEnd, Number, Outcome, Pattern, Peers, Relation, Rule,
    RuleSetBuilder, TimeLimit, TimeSpan, Timestamp, Topology, TopologyBuilder, TopologyError,
    Value,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RulesFile {
    #[serde(default)]
    pub(super) meta: MetaEntry,
    #[serde(default)]
    pub(super) context: Vec<String>,
    #[serde(default)]
    pub(super) ignore: Vec<Spanned<IgnoreEntry>>,
    #[serde(default)]
    pub(super) exceptions: Vec<Spanned<ExceptionEntry>>,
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
    above: Option<u32>,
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

    pub(super) fn add_to(self, mut rules: RuleSetBuilder) -> RuleSetBuilder {
        let FieldEntry(field) = self.same;
        for ValueEntry(value) in self.values {
            rules = rules.ignore(field.clone(), value);
        }
        match self.above {
            Some(events) => rules.ignore_above(field, events),
            None => rules,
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
        let valid = self.valid.as_ref();
        let no_limit = valid.is_some_and(|valid| valid.from.is_none() && valid.until.is_none());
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
    events: Vec<EventEntry>,
    #[serde(default)]
    relate: Vec<RelationEntry>,
    #[serde(default)]
    time: Vec<TimeEntry>,
    cause: Option<String>,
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
    span: Option<Span>,
    silent: Option<Silent>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitEntry {
    gt: Option<f64>,
    gte: Option<f64>,
    lt: Option<f64>,
    lte: Option<f64>,
    peers: Option<PeersEntry>,
}

/// `{ group: line, ratio: { gte: 2 }, count: { gte: 3 }, within: 1m }`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PeersEntry {
    group: String,
    ratio: Bounds,
    count: Members,
    within: Span,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Members {
    gte: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    gt: Option<f64>,
    gte: Option<f64>,
    lt: Option<f64>,
    lte: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Minimum {
    gte: f64,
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
    of: Option<Vec<String>>,
    linked: Option<String>,
    hops: Option<u32>,
    cut_off: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimeEntry {
    from: String,
    to: String,
    min: Option<Span>,
    max: Span,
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

/// An item of `rules`: a rule, or `{ first_match: [...] }` with an ordered group of rules.
pub(super) enum RuleItem {
    Rule(Box<RuleEntry>),
    FirstMatch(Vec<Spanned<RuleEntry>>),
}

const FIRST_MATCH: &str = "first_match";

impl<'de> Deserialize<'de> for RuleItem {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(RuleItemVisitor)
    }
}

struct RuleItemVisitor;

impl<'de> Visitor<'de> for RuleItemVisitor {
    type Value = RuleItem;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a rule or `first_match`")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RuleItem, A::Error> {
        let first: Option<String> = map.next_key()?;
        if first.as_deref() != Some(FIRST_MATCH) {
            let rule = MapAccessDeserializer::new(Resumed { first, map });
            return RuleEntry::deserialize(rule).map(|rule| RuleItem::Rule(Box::new(rule)));
        }
        let rules = map.next_value()?;
        match map.next_key::<String>()? {
            Some(other) => Err(A::Error::unknown_field(&other, &[FIRST_MATCH])),
            None => Ok(RuleItem::FirstMatch(rules)),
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
    pub(super) fn into_rule(self) -> Result<Rule, Vec<FileProblem>> {
        let id = &self.id;
        let mut found = Vec::new();
        let outcome = match (self.cause, self.emit) {
            (Some(cause), None) => Some(Outcome::cause(cause)),
            (None, Some(emit)) => {
                let outcome = Outcome::emit(emit.kind, emit.entity);
                let outcome = emit.at.into_iter().fold(outcome, Outcome::at);
                Some(emit.keep.into_iter().fold(outcome, Outcome::keep))
            }
            (Some(_), Some(_)) => {
                found.push(both(id, "cause", "emit"));
                None
            }
            (None, None) => {
                found.push(FileProblem::NoOutcome(id.clone()));
                None
            }
        };
        let patterns: Vec<Pattern> = self
            .events
            .into_iter()
            .map(|event| event.into_pattern(id, &mut found))
            .collect();
        let relations: Vec<Relation> = self
            .relate
            .into_iter()
            .filter_map(|relation| {
                let relation = relation.into_relation();
                if relation.is_none() {
                    found.push(FileProblem::RelationForm(id.clone()));
                }
                relation
            })
            .collect();
        let Some(outcome) = outcome.filter(|_| found.is_empty()) else {
            return Err(found);
        };
        let mut rule = Rule::new(self.id, outcome);
        if let Some(version) = self.version {
            rule = rule.with_version(version);
        }
        if self.provisional {
            rule = rule.provisional();
        }
        rule = patterns.into_iter().fold(rule, Rule::event);
        rule = relations.into_iter().fold(rule, Rule::relate);
        for time in self.time {
            let mut limit = TimeLimit::new(time.from, time.to, time.max.0);
            if let Some(Span(min)) = time.min {
                limit = limit.min(min);
            }
            rule = rule.time(limit);
        }
        Ok(rule)
    }
}

impl EventEntry {
    fn into_pattern(self, rule: &str, found: &mut Vec<FileProblem>) -> Pattern {
        if self.kind.is_some() && self.kinds.is_some() {
            found.push(both(rule, "kind", "kinds"));
        }
        if self.tag.is_some() && self.tags.is_some() {
            found.push(both(rule, "tag", "tags"));
        }
        let is_absent = matches!(self.count, Some(CountEntry::Absent));
        let count = match self.count {
            None if self.sum.is_empty() => None,
            None => Some(Count::at_least(1)),
            Some(CountEntry::Absent) => {
                if !self.sum.is_empty() {
                    found.push(both(rule, "count: 0", "sum"));
                }
                None
            }
            Some(CountEntry::AtLeast(entry)) => {
                let count = Count::at_least(entry.gte);
                Some(match entry.distinct {
                    Some(FieldEntry(field)) => count.distinct(field),
                    None => count,
                })
            }
        };
        if self.span.is_some() && count.is_none() {
            found.push(FileProblem::SpanWithoutCount {
                rule: rule.to_owned(),
                event: self.name.clone(),
            });
        }
        let mut pattern = match count {
            None if is_absent => Pattern::none(self.name),
            None => Pattern::one(self.name),
            Some(mut count) => {
                for (value, minimum) in self.sum {
                    count = count.sum(value, minimum.gte);
                }
                if let Some(Span(span)) = self.span {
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
            pattern = pattern.limit(limit.into_limit(value, rule, found));
        }
        match self.silent {
            Some(Silent::Allowed) => pattern.or_silent(),
            None => pattern,
        }
    }
}

impl LimitEntry {
    fn into_limit(self, value: String, rule: &str, found: &mut Vec<FileProblem>) -> Limit {
        let Self {
            gt,
            gte,
            lt,
            lte,
            peers,
        } = self;
        let bounds = Bounds { gt, gte, lt, lte };
        let to = [Limit::gt, Limit::gte, Limit::lt, Limit::lte];
        let limit = bounds.add_to(Limit::on(value), to, rule, found);
        let Some(peers) = peers else { return limit };
        let Span(within) = peers.within;
        let to = [Peers::gt, Peers::gte, Peers::lt, Peers::lte];
        let of = Peers::new(peers.group, peers.count.gte, within);
        limit.peers(peers.ratio.add_to(of, to, rule, found))
    }
}

impl Bounds {
    /// Applies the functions for `gt`, `gte`, `lt` and `lte`.
    fn add_to<T>(
        self,
        mut limit: T,
        [gt, gte, lt, lte]: [fn(T, f64) -> T; 4],
        rule: &str,
        found: &mut Vec<FileProblem>,
    ) -> T {
        match (self.gt, self.gte) {
            (Some(_), Some(_)) => found.push(both(rule, "gt", "gte")),
            (Some(bound), None) => limit = gt(limit, bound),
            (None, Some(bound)) => limit = gte(limit, bound),
            (None, None) => {}
        }
        match (self.lt, self.lte) {
            (Some(_), Some(_)) => found.push(both(rule, "lt", "lte")),
            (Some(bound), None) => limit = lt(limit, bound),
            (None, Some(bound)) => limit = lte(limit, bound),
            (None, None) => {}
        }
        limit
    }
}

impl RelationEntry {
    fn into_relation(self) -> Option<Relation> {
        match self {
            Self {
                same: Some(FieldEntry(field)),
                different: None,
                shared: None,
                function: None,
                of: Some(of),
                linked: None,
                hops: None,
                cut_off: None,
                from: None,
                to: None,
            } => Some(Relation::same(field, of)),
            Self {
                same: None,
                different: Some(FieldEntry(field)),
                shared: None,
                function: None,
                of: Some(of),
                linked: None,
                hops: None,
                cut_off: None,
                from: None,
                to: None,
            } => Some(Relation::different(field, of)),
            Self {
                same: None,
                different: None,
                shared: Some(FieldEntry(field)),
                function: None,
                of: Some(of),
                linked: None,
                hops: None,
                cut_off: None,
                from: None,
                to: None,
            } => Some(Relation::shared(field, of)),
            Self {
                same: None,
                different: None,
                shared: None,
                function: Some(name),
                of: Some(of),
                linked: None,
                hops: None,
                cut_off: None,
                from: None,
                to: None,
            } => Some(Relation::function(name, of)),
            Self {
                same: None,
                different: None,
                shared: None,
                function: None,
                of: None,
                linked: Some(kind),
                hops,
                cut_off: None,
                from: Some(from),
                to: Some(to),
            } => Some(Relation::linked_within(kind, from, to, hops.unwrap_or(1))),
            Self {
                same: None,
                different: None,
                shared: None,
                function: None,
                of: None,
                linked: None,
                hops: None,
                cut_off: Some(kind),
                from: Some(from),
                to: Some(to),
            } => Some(Relation::cut_off(kind, from, to)),
            _ => None,
        }
    }
}

fn both(rule: &str, first: &'static str, second: &'static str) -> FileProblem {
    FileProblem::BothKeys {
        rule: rule.to_owned(),
        keys: [first, second],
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
    gte: u32,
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

/// An integer with a unit, such as `90s` or `-1m`.
struct Span(TimeSpan);

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SpanVisitor;

        impl Visitor<'_> for SpanVisitor {
            type Value = Span;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an integer with the unit ms, s, m, h or d, such as 15m")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
                parse_span(text)
                    .map(Span)
                    .ok_or_else(|| E::invalid_value(serde::de::Unexpected::Str(text), &self))
            }
        }

        deserializer.deserialize_any(SpanVisitor)
    }
}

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

impl TopologyFile {
    pub(super) fn builder(&self) -> TopologyBuilder {
        let mut topology = Topology::builder();
        for link in &self.links {
            let Link(from, kind, to) = &link.value;
            topology = topology.link(from, kind, to);
        }
        for kind in &self.undirected {
            topology = topology.undirected(&kind.value);
        }
        for (kind, end) in &self.dependent {
            let end = match end.value {
                LinkEndEntry::From => LinkEnd::From,
                LinkEndEntry::To => LinkEnd::To,
            };
            topology = topology.dependent(kind, end);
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

    pub(super) fn line_of(&self, error: &TopologyError) -> Option<u64> {
        let named = |entries: &[Spanned<String>], name: &str| {
            entries
                .iter()
                .find(|entry| entry.value == name)
                .map(|entry| entry.referenced.line())
        };
        let dependent = |kind: &str| {
            let end = self.dependent.get(kind);
            end.map(|end| end.referenced.line())
        };
        let link = |from: &str, kind: &str, to: &str| {
            let mut links = self.links.iter();
            let link = links.find(|link| {
                let Link(of_from, of_kind, of_to) = &link.value;
                (of_from.as_str(), of_kind.as_str(), of_to.as_str()) == (from, kind, to)
            });
            link.map(|link| link.referenced.line())
        };
        match error {
            TopologyError::EmptyNameInLink { from, kind, to } => link(from, kind, to),
            TopologyError::EmptyNameInGroup { .. } => None,
            TopologyError::SelfLink { entity, kind } => link(entity, kind, entity),
            TopologyError::UnknownLinkKind(kind) => {
                named(&self.undirected, kind).or_else(|| dependent(kind))
            }
            TopologyError::UndirectedDependence(kind) => dependent(kind),
            TopologyError::UnlinkedOrigin(origin) => named(&self.origins, origin),
        }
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
