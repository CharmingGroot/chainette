use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use chainette::Timestamp;

use super::{Item, Source, Wire, count, escaped, item_name, time_cell};

/// The number of entities in a drawing.
const MAX_LANES: usize = 24;

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The number of entities from which the lines are closer together.
const DENSE: usize = 9;

/// The distances between the time labels.
const STEPS: [i64; 18] = [
    SECOND,
    5 * SECOND,
    10 * SECOND,
    30 * SECOND,
    MINUTE,
    2 * MINUTE,
    5 * MINUTE,
    10 * MINUTE,
    15 * MINUTE,
    30 * MINUTE,
    HOUR,
    2 * HOUR,
    6 * HOUR,
    12 * HOUR,
    DAY,
    7 * DAY,
    30 * DAY,
    365 * DAY,
];

/// The positions of times in percent of the width.
pub struct Axis {
    first: i64,
    length: i64,
}

impl Axis {
    pub fn new(times: impl Iterator<Item = Timestamp>) -> Self {
        let times: BTreeSet<i64> = times.map(Timestamp::as_millis).collect();
        let first = times.first().copied().unwrap_or(0);
        let last = times.last().copied().unwrap_or(0);
        match last.saturating_sub(first) {
            0 => Self {
                first: first.saturating_sub(MINUTE),
                length: 2 * MINUTE,
            },
            length => Self { first, length },
        }
    }

    pub fn position(&self, at: Timestamp) -> f64 {
        let since = at.as_millis().saturating_sub(self.first);
        5.0 + 90.0 * since as f64 / self.length as f64
    }

    /// Writes the time labels and the vertical lines.
    pub fn write(&self, body: &mut String) {
        let step = STEPS.iter().find(|&&step| self.length / step <= 6);
        let step = step.copied().unwrap_or(self.length / 6);
        let start = self.first.div_euclid(step) + i64::from(self.first.rem_euclid(step) != 0);
        let ticks = (start..).map(|tick| Timestamp::from_millis(tick.saturating_mul(step)));
        let end = self.first.saturating_add(self.length);
        let ticks: Vec<Timestamp> = ticks.take(8).filter(|at| at.as_millis() <= end).collect();
        let (mut labels, mut lines) = (String::new(), String::new());
        for at in ticks {
            let (text, position) = (at.to_string(), self.position(at));
            let (date, time) = text.split_once('T').unwrap_or((&text, ""));
            let label = match step {
                DAY.. => date,
                MINUTE.. => time.get(..5).unwrap_or(time),
                _ => time.trim_end_matches('Z'),
            };
            let _ = write!(labels, "<span style=\"left:{position:.2}%\">{label}</span>");
            let _ = write!(lines, "<i style=\"left:{position:.2}%\"></i>");
        }
        let _ = write!(
            body,
            "<div class=\"axis\"><div></div><div class=\"ticks\">{labels}</div></div><div class=\"grid\">{lines}</div>"
        );
    }
}

/// Returns the position of a label that starts or ends at `position`.
pub fn beside(position: f64) -> String {
    if position > 60.0 {
        format!("right:calc({:.2}% - 8px)", 100.0 - position)
    } else {
        format!("left:calc({position:.2}% - 8px)")
    }
}

/// Writes the events of an incident in the order of time, with one line per entity.
pub fn write(body: &mut String, causes: &[Item<'_>], wires: &[Wire<'_>]) {
    let effects = wires.iter().map(|wire| wire.effect);
    let mut entities: Vec<&str> = Vec::new();
    let mut lanes: BTreeMap<&str, BTreeMap<(i64, &str), Item<'_>>> = BTreeMap::new();
    for item in causes.iter().copied().chain(effects) {
        if !lanes.contains_key(item.entity) {
            entities.push(item.entity);
        }
        let time = item.at.map_or(i64::MIN, Timestamp::as_millis);
        lanes
            .entry(item.entity)
            .or_default()
            .insert((time, item.id), item);
    }
    let omitted = entities.len().saturating_sub(MAX_LANES);
    entities.truncate(MAX_LANES);
    let place: BTreeMap<&str, usize> = entities.iter().copied().zip(0..).collect();
    let axis = Axis::new(
        lanes
            .values()
            .flat_map(BTreeMap::values)
            .filter_map(|item| item.at),
    );
    let position = |item: &Item<'_>| item.at.map_or(1.8, |at| axis.position(at));
    let is_cause = |item: &Item<'_>| causes.iter().any(|cause| cause.id == item.id);

    let is_dense = entities.len() >= DENSE;
    let mut named = BTreeSet::new();
    let class = if is_dense { "lanes dense" } else { "lanes" };
    let _ = write!(
        body,
        "<h3>Order of events</h3>\n<div class=\"{class}\" aria-hidden=\"true\">"
    );
    axis.write(body);
    for (number, &entity) in entities.iter().enumerate() {
        let of_cause = causes.iter().any(|cause| cause.entity == entity);
        let class = if of_cause { "lane of-cause" } else { "lane" };
        let name = escaped(entity);
        let _ = write!(
            body,
            "<div class=\"{class}\"><div title=\"{name}\">{name}</div><div class=\"track\">"
        );
        vertical_wires(body, number, wires, &place, &position, &is_cause);
        let mut drawn = BTreeSet::new();
        for wire in wires.iter().filter(|wire| wire.effect.entity == entity) {
            let (from, to) = (position(&wire.cause), position(&wire.effect));
            let (left, width) = (from.min(to), (from - to).abs());
            let class = wire_class(is_cause(&wire.cause));
            let line = format!(
                "<span class=\"{class} h\" style=\"left:{left:.2}%;width:{width:.2}%\"></span>"
            );
            if drawn.insert(line.clone()) {
                body.push_str(&line);
            }
        }
        let mut is_named = |item: &Item<'_>| !is_dense || named.insert(item.kind.to_owned());
        marks(body, &lanes[entity], &position, &is_cause, &mut is_named);
        body.push_str("</div></div>");
    }
    body.push_str("</div>\n");
    if omitted > 0 {
        let entities = count(omitted, "further line");
        let _ = writeln!(body, "<p class=\"soft\">{entities} not drawn.</p>");
    }
}

fn wire_class(is_cause: bool) -> &'static str {
    if is_cause { "wire of-cause" } else { "wire" }
}

/// Writes the vertical lines that cross or end in the lane `number`.
fn vertical_wires(
    body: &mut String,
    number: usize,
    wires: &[Wire<'_>],
    place: &BTreeMap<&str, usize>,
    position: &impl Fn(&Item<'_>) -> f64,
    is_cause: &impl Fn(&Item<'_>) -> bool,
) {
    let mut reach: BTreeMap<&str, (Item<'_>, usize, usize)> = BTreeMap::new();
    for wire in wires {
        let ends = (place.get(wire.cause.entity), place.get(wire.effect.entity));
        let (Some(&from), Some(&to)) = ends else {
            continue;
        };
        let (_, first, last) = reach
            .entry(wire.cause.id)
            .or_insert((wire.cause, from, from));
        *first = (*first).min(to);
        *last = (*last).max(to);
    }
    for (cause, first, last) in reach.values() {
        if number > *first && number <= *last {
            let (class, left) = (wire_class(is_cause(cause)), position(cause));
            let _ = write!(
                body,
                "<span class=\"{class} v\" style=\"left:{left:.2}%;top:0;bottom:0\"></span>"
            );
        }
    }
}

fn marks(
    body: &mut String,
    items: &BTreeMap<(i64, &str), Item<'_>>,
    position: &impl Fn(&Item<'_>) -> f64,
    is_cause: &impl Fn(&Item<'_>) -> bool,
    is_named: &mut impl FnMut(&Item<'_>) -> bool,
) {
    let mut drawn = BTreeSet::new();
    let mut free_from = 0.0;
    let mut labels = String::new();
    for item in items.values() {
        let (at, of_cause) = (position(item), is_cause(item));
        if !drawn.insert((format!("{at:.1}"), of_cause)) {
            continue;
        }
        let class = match (of_cause, item.source) {
            (true, Source::Silent) => "mark cause silent",
            (true, _) => "mark cause",
            (false, Source::Created) => "mark created",
            (false, _) => "mark",
        };
        let title = match item.at {
            Some(at) => format!(
                "{}, {}, {}",
                escaped(item.id),
                item_name(item),
                time_cell(Some(at))
            ),
            None => format!("{}, no event", item_name(item)),
        };
        let _ = write!(
            body,
            "<span class=\"{class}\" style=\"left:{at:.2}%\" title=\"{title}\"></span>"
        );
        let width = 0.95 * item.kind.chars().count() as f64 + 2.0;
        let start = if at > 60.0 { at - width } else { at };
        if (of_cause || start >= free_from) && is_named(item) {
            let class = if of_cause { "label of-cause" } else { "label" };
            let (mut kind, position) = (escaped(item.kind), beside(at));
            if item.source == Source::Silent {
                kind += ", no event";
            }
            let _ = write!(
                labels,
                "<span class=\"{class}\" style=\"{position}\">{kind}</span>"
            );
            free_from = start + width;
        }
    }
    body.push_str(&labels);
}
