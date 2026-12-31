use std::collections::BTreeMap;
use std::fmt::Display;

use serde::ser::{Serialize, SerializeStruct, Serializer};

use crate::{
    Cause, Changed, ChangedPart, Condition, ConditionState, ConditionValue, Diff, Differences,
    Disabled, Event, EventError, Excluded, Explanation, Finding, IgnoredValue, Impact, Incident,
    Link, Number, Pending, Preference, Provisional, RemovalReason, Removed, Report, Setting,
    SkipReason, Skipped, Value, Warning, WarningKind,
};

/// Implements `Serialize` with the listed keys. The keys are part of the output format,
/// which docs/CLI.md describes.
///
/// The key after the braces is only part of the output if its value is not empty.
macro_rules! object {
    ($type:ident $(<$life:lifetime>)?, |$value:ident| { $($key:tt: $field:expr,)* }
        $(, $optional:tt: $of:expr)?) => {
        impl Serialize for $type $(<$life>)? {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let $value = self;
                let length = [$(stringify!($key)),*].len() $(+ usize::from(!$of.is_empty()))?;
                let mut object = serializer.serialize_struct(stringify!($type), length)?;
                $(object.serialize_field(stringify!($key), &$field)?;)*
                $(if !$of.is_empty() {
                    object.serialize_field(stringify!($optional), &$of)?;
                })?
                object.end()
            }
        }
    };
}

object!(Report, |report| {
    as_of: Text(report.as_of),
    settings: report.settings,
    incidents: report.incidents,
    impacts: report.impacts.iter().map(ImpactOf).collect::<Vec<_>>(),
    created: report.created,
    provisional: report.provisional,
    pending: report.pending,
    excluded: report.excluded,
    unexplained: report.unexplained,
    ignored: report.ignored,
    skipped: report.skipped,
    disabled: report.disabled,
    invalid_events: report.invalid_events,
    warnings: report.warnings,
});

object!(Incident, |incident| {
    causes: incident.causes,
    tied: incident.tied,
    events: incident.events,
    links: incident.links,
    prefer_largest: incident.prefer_largest,
    weight: incident.weight().map(Number::get),
});

object!(Preference, |preference| {
    value: preference.value,
    causes: Numbers(&preference.causes),
});

object!(Cause, |cause| {
    id: cause.id,
    kind: cause.kind,
    entity: cause.entity,
    at: cause.at.map(Text),
    events: cause.events,
    weight: cause.weight.map(Number::get),
});

object!(Link, |link| {
    cause: link.cause,
    effect: link.effect,
    rule: link.rule,
    version: link.version,
});

object!(Finding, |finding| {
    rule: finding.rule,
    version: finding.version,
    event: Created(&finding.event),
    decided_at: Text(finding.decided_at),
    from: finding.events,
    used: finding.is_used,
}, count: finding.count);

object!(Provisional, |provisional| {
    rule: provisional.rule,
    version: provisional.version,
    event: Created(&provisional.event),
    until: Text(provisional.until),
    from: provisional.events,
}, count: provisional.count);

object!(Pending, |pending| {
    rule: pending.rule,
    version: pending.version,
    until: Text(pending.until),
    from: pending.events,
}, count: pending.count);

object!(Excluded, |excluded| {
    rule: excluded.rule,
    version: excluded.version,
    reason: excluded.reason,
    entity: excluded.entity,
    at: excluded.at.map(Text),
    events: excluded.events,
}, count: excluded.count);

object!(IgnoredValue, |ignored| {
    field: Text(&ignored.field),
    value: Scalar(&ignored.value),
    events: ignored.events,
});

object!(Skipped, |skipped| {
    rule: skipped.rule,
    version: skipped.version,
    max_comparisons: match skipped.reason {
        SkipReason::MaxComparisons(limit) => Some(limit),
        SkipReason::SkippedRules(_) => None,
    },
    required_comparisons: skipped.required_comparisons,
    skipped_rules: match &skipped.reason {
        SkipReason::MaxComparisons(_) => &[],
        SkipReason::SkippedRules(rules) => rules.as_slice(),
    },
});

object!(Disabled, |disabled| {
    rule: disabled.rule,
    version: disabled.version,
});

object!(EventError, |error| {
    id: error.id(),
    error: Text(error),
});

object!(Warning, |warning| {
    rule: warning.rule,
    version: warning.version,
    entry: warning.pattern,
    kind: match warning.kind {
        WarningKind::UnknownEntity(_) => "unknown_entity",
        WarningKind::TextValue(_) => "text_value",
        WarningKind::MissingField(_) => "missing_field",
        WarningKind::MixedTypes { .. } => "mixed_types",
        WarningKind::MultipleMatches(_) => "multiple_matches",
    },
    rules: match &warning.kind {
        WarningKind::MultipleMatches(rules) => Some(rules),
        _ => None,
    },
    events: warning.events,
    first_event: warning.first_event,
    warning: Text(warning),
});

object!(Explanation, |explanation| {
    rule: explanation.rule,
    version: explanation.version,
    result: explanation.result,
    until: explanation.until.map(Text),
    matches: explanation.is_match(),
    from: explanation.events,
    conditions: explanation.conditions,
}, count: explanation.count);

object!(Condition, |condition| {
    type: Text(condition.condition_type),
    entries: condition.patterns,
    state: match condition.state {
        ConditionState::Satisfied => "satisfied",
        ConditionState::Failed => "failed",
        ConditionState::NotEvaluated => "not_evaluated",
    },
    expected: condition.expected,
    found: condition.found_values(),
    text: match condition.found() {
        Some(found) => format!("{}: {found}", condition.requirement),
        None => condition.requirement.clone(),
    },
});

object!(Diff, |diff| {
    results: diff.results,
    incidents: diff.incidents,
});

object!(Differences, |differences| {
    added: differences.added,
    changed: differences.changed,
    unchanged: differences.unchanged,
    removed: differences.removed,
});

object!(Changed, |changed| {
    previous: changed.previous,
    current: changed.current,
    parts: changed.parts,
});

object!(Removed, |removed| {
    id: removed.id,
    type: match removed.reason {
        RemovalReason::NotMatched => "not_matched",
        RemovalReason::MissingEvents(_) => "missing_events",
        RemovalReason::Excluded(_) => "excluded",
        RemovalReason::Skipped => "skipped",
        RemovalReason::Disabled => "disabled",
    },
    events: match &removed.reason {
        RemovalReason::MissingEvents(events) => events.as_slice(),
        _ => &[],
    },
    reason: match &removed.reason {
        RemovalReason::Excluded(reason) => Some(reason),
        _ => None,
    },
});

impl Serialize for ChangedPart {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl Serialize for ConditionValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Integer(integer) => serializer.serialize_i64(*integer),
            Self::Number(number) => serializer.serialize_f64(number.get()),
            Self::Text(text) => serializer.serialize_str(text),
            Self::List(list) => list.serialize(serializer),
            Self::Map(map) => map.serialize(serializer),
        }
    }
}

/// A time is a text such as `5m`, and a number without decimal places is an integer.
impl Serialize for Setting {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        const LARGEST_INTEGER: f64 = 9_007_199_254_740_991.0;
        let number = match self {
            Self::Time(_) => return serializer.collect_str(self),
            Self::Number(number) => number.get(),
        };
        if number.fract() == 0.0 && number.abs() <= LARGEST_INTEGER {
            return serializer.serialize_i64(number as i64);
        }
        serializer.serialize_f64(number)
    }
}

/// The impact of a failure of an entity.
struct ImpactOf<'a>((&'a String, &'a Impact));

object!(ImpactOf<'_>, |impact| {
    entity: impact.0.0,
    lost: impact.0.1.lost(),
    dependent: impact.0.1.dependent(),
    rerouted: impact.0.1.rerouted(),
});

/// An event created by a rule, which has no tags and no source.
struct Created<'a>(&'a Event);

object!(Created<'_>, |event| {
    id: event.0.id(),
    kind: event.0.kind(),
    entity: event.0.entity(),
    at: Text(event.0.at()),
    values: Values(event.0),
});

struct Values<'a>(&'a Event);

impl Serialize for Values<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let values = self.0.values().iter();
        serializer.collect_map(values.map(|(name, value)| (name, Scalar(value))))
    }
}

struct Numbers<'a>(&'a BTreeMap<String, Number>);

impl Serialize for Numbers<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let numbers = self.0.iter();
        serializer.collect_map(numbers.map(|(name, number)| (name, number.get())))
    }
}

struct Scalar<'a>(&'a Value);

impl Serialize for Scalar<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Text(text) => serializer.serialize_str(text),
            Value::Number(number) => serializer.serialize_f64(number.get()),
        }
    }
}

/// A value in its text form.
struct Text<T>(T);

impl<T: Display> Serialize for Text<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}
