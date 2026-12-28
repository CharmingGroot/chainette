use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write;

use chainette::{Impact, Topology};

use super::{Item, Wire, entities_text, escaped};

/// The number of entities in a drawing.
const MAX_NODES: usize = 36;

/// The number of characters of a name in a drawing.
const MAX_NAME: usize = 26;

const HEIGHT: f64 = 46.0;
const ROW: f64 = 62.0;
const GAP: f64 = 58.0;

type Neighbors<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

/// Writes the links between the causes, the entities of the explained events and the
/// entities that a failure of the causes affects.
pub fn write(
    body: &mut String,
    topology: &Topology,
    causes: &[Item<'_>],
    wires: &[Wire<'_>],
    impacts: &[&Impact],
) {
    let mut neighbors: Neighbors<'_> = BTreeMap::new();
    for (_, from, to) in topology.links() {
        neighbors.entry(from).or_default().insert(to);
        neighbors.entry(to).or_default().insert(from);
    }
    let of = |part: fn(&Impact) -> &[String]| -> BTreeSet<&str> {
        let all = impacts.iter().flat_map(|impact| part(impact));
        all.map(String::as_str).collect()
    };
    let (lost, dependent) = (of(Impact::lost), of(Impact::dependent));
    let rerouted = of(Impact::rerouted);
    let roots: BTreeSet<&str> = causes.iter().map(|cause| cause.entity).collect();
    let before = previous(&roots, &neighbors);

    let origin = topology
        .origins()
        .filter(|origin| before.contains_key(origin));
    let origin = origin.min_by_key(|origin| path(origin, &before).len());
    let effects = wires.iter().map(|wire| wire.effect.entity);
    let affected = lost.iter().chain(&dependent).chain(&rerouted).copied();
    let state = |entity: &str| {
        if roots.contains(entity) {
            ("cause", "cause")
        } else if lost.contains(entity) {
            ("lost", "cut off")
        } else if dependent.contains(entity) {
            ("dependent", "dependent")
        } else if rerouted.contains(entity) {
            ("rerouted", "has another path")
        } else if origin == Some(entity) {
            ("", "origin")
        } else {
            ("", "")
        }
    };
    let wanted: Vec<&str> = origin
        .into_iter()
        .chain(effects)
        .chain(affected)
        .filter(|entity| before.contains_key(entity))
        .collect();
    let groups = groups(&wanted, &neighbors, |entity| {
        (!roots.contains(entity) && origin != Some(entity)).then(|| state(entity).0)
    });
    let shown = |entity: &&str| {
        groups
            .values()
            .all(|all| all.iter().skip(1).all(|of| of != entity))
    };
    let mut nodes: BTreeSet<&str> = roots
        .iter()
        .copied()
        .filter(|root| neighbors.contains_key(root))
        .collect();
    let mut omitted = BTreeSet::new();
    for entity in wanted.into_iter().filter(shown) {
        let path = path(entity, &before);
        let added = path
            .iter()
            .filter(|entity| !nodes.contains(*entity))
            .count();
        if nodes.len() + added > MAX_NODES {
            omitted.extend(groups.get(entity).map_or(vec![entity], Clone::clone));
        } else {
            nodes.extend(path);
        }
    }
    omitted.retain(|entity| !nodes.contains(entity));
    if nodes.len() < 2 {
        return;
    }

    neighbors.retain(|entity, _| nodes.contains(entity));
    for of_entity in neighbors.values_mut() {
        of_entity.retain(|entity| nodes.contains(entity));
    }
    let start = origin.map_or(roots.clone(), |origin| BTreeSet::from([origin]));
    let columns = columns(&start, &nodes, &neighbors);
    body.push_str(if impacts.is_empty() {
        "<h3>Links between the entities</h3>\n"
    } else {
        "<h3>Entities affected by a failure of the cause</h3>\n"
    });
    drawing(body, &columns, &neighbors, &groups, &state);
    let mut notes = Vec::new();
    if !impacts.is_empty() {
        for (number, what) in [
            (lost.len(), "cut off"),
            (dependent.len(), "dependent"),
            (rerouted.len(), "with another path"),
        ] {
            if number > 0 {
                notes.push(format!("{} {what}", entities_text(number)));
            }
        }
        if notes.is_empty() {
            notes.push("No other entity is affected".to_owned());
        }
    }
    let mut note = notes.join(", ");
    if !omitted.is_empty() {
        let separator = if note.is_empty() { "" } else { ". " };
        let _ = write!(
            note,
            "{separator}{} not drawn",
            entities_text(omitted.len())
        );
    }
    if !note.is_empty() {
        let _ = writeln!(body, "<p class=\"soft\">{note}.</p>");
    }
}

/// Returns the entities that have the same links and the same state, by the first entity
/// of each group. `state` returns `None` for an entity that is always drawn.
fn groups<'a>(
    entities: &[&'a str],
    neighbors: &Neighbors<'a>,
    state: impl Fn(&str) -> Option<&'static str>,
) -> BTreeMap<&'a str, Vec<&'a str>> {
    let mut alike: BTreeMap<_, BTreeSet<&str>> = BTreeMap::new();
    for &entity in entities {
        if let Some(state) = state(entity) {
            let key = (&neighbors[entity], state);
            alike.entry(key).or_default().insert(entity);
        }
    }
    let several = alike.into_values().filter(|all| all.len() > 2);
    several
        .filter_map(|all| Some((*all.first()?, all.into_iter().collect())))
        .collect()
}

/// Returns the entities that are connected to `starts`, with the previous entity of a
/// shortest path.
fn previous<'a>(
    starts: &BTreeSet<&'a str>,
    neighbors: &Neighbors<'a>,
) -> BTreeMap<&'a str, Option<&'a str>> {
    let known = starts
        .iter()
        .filter_map(|start| neighbors.get_key_value(start));
    let mut waiting: VecDeque<&str> = known.map(|(&start, _)| start).collect();
    let mut previous: BTreeMap<&str, Option<&str>> =
        waiting.iter().map(|&start| (start, None)).collect();
    while let Some(entity) = waiting.pop_front() {
        for &next in neighbors.get(entity).into_iter().flatten() {
            if !previous.contains_key(next) {
                previous.insert(next, Some(entity));
                waiting.push_back(next);
            }
        }
    }
    previous
}

fn path<'a>(entity: &'a str, previous: &BTreeMap<&'a str, Option<&'a str>>) -> Vec<&'a str> {
    let step = |entity: &&'a str| previous.get(entity).copied().flatten();
    std::iter::successors(Some(entity), step).collect()
}

/// Returns the entities by their distance from `starts`. Within a column, the entities
/// follow the order of their neighbors in the previous column.
fn columns<'a>(
    starts: &BTreeSet<&'a str>,
    nodes: &BTreeSet<&'a str>,
    neighbors: &Neighbors<'a>,
) -> Vec<Vec<&'a str>> {
    let previous = previous(starts, neighbors);
    let mut columns: Vec<Vec<&str>> = Vec::new();
    for &entity in nodes.iter().filter(|entity| previous.contains_key(*entity)) {
        let distance = path(entity, &previous).len() - 1;
        columns.resize(columns.len().max(distance + 1), Vec::new());
        columns[distance].push(entity);
    }
    for column in 1..columns.len() {
        let (before, after) = columns.split_at_mut(column);
        let before = &before[column - 1];
        let rank = |entity: &&str| {
            let places = before.iter().enumerate();
            let linked = places.filter(|(_, other)| neighbors[*entity].contains(*other));
            let linked: Vec<usize> = linked.map(|(place, _)| place).collect();
            linked.iter().sum::<usize>() * 1_000 / linked.len().max(1)
        };
        after[0].sort_by_key(rank);
    }
    columns
}

fn drawing(
    body: &mut String,
    columns: &[Vec<&str>],
    neighbors: &Neighbors<'_>,
    groups: &BTreeMap<&str, Vec<&str>>,
    state: &impl Fn(&str) -> (&'static str, &'static str),
) {
    let label = |entity: &str| {
        let mut name: String = entity.chars().take(MAX_NAME).collect();
        if name.len() < entity.len() {
            name.pop();
            name.push('…');
        }
        match groups.get(entity) {
            Some(all) => format!("{name} and {} more", all.len() - 1),
            None => name,
        }
    };
    let rows = columns.iter().map(Vec::len).max().unwrap_or(0) as f64;
    let mut boxes: BTreeMap<&str, (usize, f64, f64, f64)> = BTreeMap::new();
    let mut left = 1.0;
    for (number, column) in columns.iter().enumerate() {
        let texts = column.iter().map(|entity| {
            let name = label(entity).chars().count() as f64 * 7.4;
            name.max(state(entity).1.chars().count() as f64 * 6.6)
        });
        let width = texts.fold(64.0, f64::max) + 28.0;
        let top = (rows - column.len() as f64) * ROW / 2.0 + 1.0;
        for (row, &entity) in column.iter().enumerate() {
            boxes.insert(entity, (number, left, top + row as f64 * ROW, width));
        }
        left += width + GAP;
    }
    let (width, height) = (left - GAP + 3.0, rows * ROW - (ROW - HEIGHT) + 2.0);
    let _ = write!(
        body,
        "<div class=\"scroll\"><svg class=\"graph\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\" role=\"img\" aria-label=\"Links between the entities\">"
    );
    for (&entity, others) in neighbors {
        for &other in others {
            let (Some(from), Some(to)) = (boxes.get(entity), boxes.get(other)) else {
                continue;
            };
            if (from.0, entity) > (to.0, other) {
                continue;
            }
            let is_hit = |entity: &str| ["cause", "lost", "dependent"].contains(&state(entity).0);
            let class = if is_hit(entity) && is_hit(other) {
                " class=\"hit\""
            } else {
                ""
            };
            let (start, y1, y2) = (from.1 + from.3, from.2 + HEIGHT / 2.0, to.2 + HEIGHT / 2.0);
            let curve = if from.0 == to.0 {
                let bend = start + GAP / 2.0;
                format!(
                    "M{start:.0} {y1:.0}C{bend:.0} {y1:.0} {bend:.0} {y2:.0} {start:.0} {y2:.0}"
                )
            } else {
                let (end, middle) = (to.1, f64::midpoint(start, to.1));
                format!(
                    "M{start:.0} {y1:.0}C{middle:.0} {y1:.0} {middle:.0} {y2:.0} {end:.0} {y2:.0}"
                )
            };
            let _ = write!(body, "<path{class} d=\"{curve}\"/>");
        }
    }
    for (entity, (_, left, top, width)) in boxes {
        let (class, text) = state(entity);
        let title = groups.get(entity).map(|all| all.join(", "));
        let title = title.unwrap_or_else(|| entity.to_owned());
        let (x, name_y) = (left + 14.0, top + if text.is_empty() { 28.0 } else { 20.0 });
        let _ = write!(
            body,
            "<g class=\"{class}\"><title>{}</title><rect x=\"{left:.0}\" y=\"{top:.0}\" width=\"{width:.0}\" height=\"{HEIGHT:.0}\" rx=\"10\"/>\
             <text class=\"name-of\" x=\"{x:.0}\" y=\"{name_y:.0}\">{}</text>",
            escaped(&title),
            escaped(&label(entity))
        );
        if !text.is_empty() {
            let _ = write!(
                body,
                "<text class=\"state\" x=\"{x:.0}\" y=\"{:.0}\">{text}</text>",
                top + 36.0
            );
        }
        body.push_str("</g>");
    }
    body.push_str("</svg></div>\n");
}
