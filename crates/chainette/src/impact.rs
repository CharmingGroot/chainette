use std::collections::{BTreeSet, VecDeque};

use crate::Topology;

/// The entities that are affected if an entity fails.
///
/// Each entity is contained in one list only: [`Impact::lost`] before
/// [`Impact::dependent`], and [`Impact::dependent`] before [`Impact::rerouted`]. The
/// lists are in alphabetical order and do not contain the failed entity.
///
/// ```
/// use chainette::{LinkEnd, Topology};
///
/// let topology = Topology::builder()
///     .undirected("connected")
///     .origin("gateway")
///     .link("gateway", "connected", "switch-a")
///     .link("gateway", "connected", "switch-b")
///     .link("switch-a", "connected", "switch-c")
///     .link("switch-b", "connected", "switch-c")
///     .link("switch-b", "connected", "db")
///     .link("web", "uses", "db")
///     .dependent("uses", LinkEnd::From)
///     .build()?;
///
/// let impact = topology.impact_of("switch-b").unwrap();
/// assert_eq!(impact.lost(), ["db"]);
/// assert_eq!(impact.dependent(), ["web"]);
/// assert_eq!(impact.rerouted(), ["switch-c"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Impact {
    lost: Vec<String>,
    dependent: Vec<String>,
    rerouted: Vec<String>,
}

impl Impact {
    /// Returns the entities that no origin reaches after the failure.
    pub fn lost(&self) -> &[String] {
        &self.lost
    }

    /// Returns the entities that depend on the failed entity or on a lost entity,
    /// directly or over other dependent entities.
    pub fn dependent(&self) -> &[String] {
        &self.dependent
    }

    /// Returns the entities with a shortest path from an origin over the failed entity
    /// that remain reachable over another path.
    pub fn rerouted(&self) -> &[String] {
        &self.rerouted
    }

    /// Returns `true` if no other entity is affected.
    pub fn is_empty(&self) -> bool {
        self.lost.is_empty() && self.dependent.is_empty() && self.rerouted.is_empty()
    }
}

impl Topology {
    /// Returns the entities that are affected if `entity` fails. Returns `None` if the
    /// topology does not contain the entity.
    ///
    /// Link kinds that are defined with
    /// [`TopologyBuilder::dependent`](crate::TopologyBuilder::dependent) determine the
    /// dependent entities. All other link kinds with paths from an origin determine the
    /// lost and the rerouted entities. The impact is always empty if the topology contains
    /// neither of them, as reported by [`Topology::defines_impact`].
    pub fn impact_of(&self, entity: &str) -> Option<Impact> {
        let failed = self.index(entity)?;
        let mut lost: BTreeSet<usize> = BTreeSet::new();
        let mut rerouted: BTreeSet<usize> = BTreeSet::new();
        for (_, links) in self.path_links() {
            let before = distances(links, &self.origins, None);
            let Some(to_failed) = before[failed] else {
                continue;
            };
            let after = distances(links, &self.origins, Some(failed));
            let from_failed = distances(links, &[failed], None);
            for (entity, distance) in before.iter().enumerate() {
                let Some(distance) = distance else { continue };
                if after[entity].is_none() {
                    lost.insert(entity);
                } else if from_failed[entity].is_some_and(|rest| to_failed + rest == *distance) {
                    rerouted.insert(entity);
                }
            }
        }

        lost.insert(failed);
        let mut dependent: BTreeSet<usize> = BTreeSet::new();
        let mut waiting: Vec<usize> = lost.iter().copied().collect();
        while let Some(entity) = waiting.pop() {
            for users in self.dependents.values() {
                let users = users.get(&entity).into_iter().flatten();
                let new = users.filter(|user| !lost.contains(user) && dependent.insert(**user));
                waiting.extend(new);
            }
        }
        lost.remove(&failed);
        rerouted.retain(|entity| !lost.contains(entity) && !dependent.contains(entity));
        let names = |of: BTreeSet<usize>| of.into_iter().map(|i| self.names[i].clone()).collect();
        Some(Impact {
            lost: names(lost),
            dependent: names(dependent),
            rerouted: names(rerouted),
        })
    }

    /// Returns `true` if the topology contains paths from an origin or link kinds that
    /// define a dependence.
    pub fn defines_impact(&self) -> bool {
        !self.dependents.is_empty() || self.path_links().any(|(kind, _)| self.has_paths(kind))
    }

    fn path_links(&self) -> impl Iterator<Item = (&String, &Vec<Vec<usize>>)> {
        let links = self.links.iter();
        links.filter(|(kind, _)| !self.dependents.contains_key(*kind))
    }
}

/// Returns the number of links from the closest start to each entity. Paths over
/// `failed` are excluded.
fn distances(links: &[Vec<usize>], starts: &[usize], failed: Option<usize>) -> Vec<Option<usize>> {
    let mut distances = vec![None; links.len()];
    let mut waiting = VecDeque::new();
    for &start in starts.iter().filter(|&&start| Some(start) != failed) {
        distances[start] = Some(0);
        waiting.push_back((start, 0));
    }
    while let Some((from, distance)) = waiting.pop_front() {
        for &to in &links[from] {
            if Some(to) != failed && distances[to].is_none() {
                distances[to] = Some(distance + 1);
                waiting.push_back((to, distance + 1));
            }
        }
    }
    distances
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LinkEnd, TopologyBuilder};

    /// Returns all paths without a repeated entity from an origin to `to`.
    fn paths<'a>(
        topology: &'a Topology,
        kind: &str,
        origins: &[&'a str],
        to: &str,
    ) -> Vec<Vec<&'a str>> {
        let mut found = Vec::new();
        let mut open: Vec<Vec<&str>> = origins.iter().map(|&origin| vec![origin]).collect();
        while let Some(path) = open.pop() {
            let last = path[path.len() - 1];
            if last == to {
                found.push(path);
                continue;
            }
            for next in topology.linked(last, kind, 1) {
                if !path.contains(&next) {
                    open.push([path.as_slice(), &[next]].concat());
                }
            }
        }
        found
    }

    #[test]
    fn the_impact_agrees_with_the_definition() {
        let mut seed: u64 = 11;
        let mut random = |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit
        };
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let (mut lost, mut dependent, mut rerouted) = (0, 0, 0);
        for round in 0..600 {
            let mut builder = Topology::builder();
            let mut origins = Vec::new();
            let mut uses = Vec::new();
            for (kind, links) in [("path", 2 + random(10)), ("uses", 1 + random(5))] {
                for _ in 0..links {
                    let (from, to) = (random(7), random(7));
                    if from == to {
                        continue;
                    }
                    let (from, to) = (names[from], names[to]);
                    builder = builder.link(from, kind, to);
                    match kind {
                        "path" if origins.len() < 1 + round % 2 => origins.push(from),
                        "uses" => uses.push((from, to)),
                        _ => {}
                    }
                }
            }
            let is_undirected = round % 3 == 0;
            if origins.is_empty() || uses.is_empty() {
                continue;
            }
            if is_undirected {
                builder = builder.undirected("path");
            }
            let (end, uses): (_, Vec<_>) = match round % 4 {
                0 => (
                    LinkEnd::To,
                    uses.iter().map(|&(from, to)| (to, from)).collect(),
                ),
                _ => (LinkEnd::From, uses),
            };
            origins.dedup();
            let with_origin = |builder: TopologyBuilder, origin: &&str| builder.origin(*origin);
            let topology = origins
                .iter()
                .fold(builder.dependent("uses", end), with_origin);
            let topology = topology.build().unwrap();
            for failed in topology.entities() {
                let mut expected = [Vec::new(), Vec::new(), Vec::new()];
                let mut affected = vec![failed];
                let mut on_shortest = Vec::new();
                for entity in topology.entities().filter(|&entity| entity != failed) {
                    let paths = paths(&topology, "path", &origins, entity);
                    let shortest = paths.iter().map(Vec::len).min();
                    if !paths.is_empty() && paths.iter().all(|path| path.contains(&failed)) {
                        expected[0].push(entity);
                        affected.push(entity);
                    } else if paths
                        .iter()
                        .any(|path| Some(path.len()) == shortest && path.contains(&failed))
                    {
                        on_shortest.push(entity);
                    }
                }
                for _ in names {
                    for &(user, used) in &uses {
                        if affected.contains(&used) && !affected.contains(&user) {
                            affected.push(user);
                            expected[1].push(user);
                        }
                    }
                }
                expected[1].sort_unstable();
                on_shortest.retain(|entity| !affected.contains(entity));
                expected[2] = on_shortest;
                let impact = topology.impact_of(failed).unwrap();
                let found = [impact.lost(), impact.dependent(), impact.rerouted()];
                assert_eq!(found, expected, "{failed} in {topology:?}");
                assert_eq!(impact.is_empty(), expected.iter().all(Vec::is_empty));
                lost += expected[0].len();
                dependent += expected[1].len();
                rerouted += expected[2].len();
            }
        }
        assert!(
            lost > 500 && dependent > 500 && rerouted > 100,
            "{lost} {dependent} {rerouted}"
        );
    }

    #[test]
    fn only_paths_and_dependences_define_an_impact() {
        let links = || {
            Topology::builder()
                .link("a", "path", "b")
                .link("a", "uses", "c")
        };
        let topology = |builder: TopologyBuilder| builder.build().unwrap();
        let plain = topology(links());
        assert!(!plain.defines_impact());
        assert!(plain.impact_of("a").unwrap().is_empty());
        assert_eq!(plain.impact_of("nowhere"), None);
        assert!(topology(links().origin("a")).defines_impact());
        assert!(!topology(links().origin("b")).defines_impact());
        assert!(topology(links().dependent("uses", LinkEnd::From)).defines_impact());

        let both = topology(links().dependent("uses", LinkEnd::From).origin("a"));
        assert_eq!(both.impact_of("a").unwrap().lost(), ["b"]);
    }
}
