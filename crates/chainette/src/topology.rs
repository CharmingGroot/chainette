use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use crate::Errors;

/// The entities, the links between them and their groups. It cannot change
/// after it is built.
#[derive(Debug, Clone, Default)]
pub struct Topology {
    names: Vec<String>,
    links: BTreeMap<String, Vec<Vec<usize>>>,
    origins: Vec<usize>,
    groups: Groups,
}

/// Kind and name of the groups of each entity.
type Groups = BTreeMap<String, BTreeSet<(String, String)>>;

impl Topology {
    /// An empty builder.
    pub fn builder() -> TopologyBuilder {
        TopologyBuilder::default()
    }

    /// The entities named by a link or a group, in order.
    pub fn entities(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }

    /// Whether any link has this kind.
    pub fn has_link_kind(&self, kind: &str) -> bool {
        self.links.contains_key(kind)
    }

    /// Whether any group has this kind.
    pub fn has_group_kind(&self, kind: &str) -> bool {
        self.groups.values().flatten().any(|(of, _)| of == kind)
    }

    /// The groups of this kind that hold an entity, in order.
    pub fn groups_of(&self, entity: &str, kind: &str) -> impl Iterator<Item = &str> {
        self.groups
            .get(entity)
            .into_iter()
            .flatten()
            .filter(move |(of, _)| of == kind)
            .map(|(_, group)| group.as_str())
    }

    /// The other entities within `hops` links of `entity`, in order. Links are
    /// followed from `from` to `to`, and both ways when undirected.
    pub fn linked(&self, entity: &str, kind: &str, hops: u32) -> Vec<&str> {
        let (Some(start), Some(links)) = (self.index(entity), self.links.get(kind)) else {
            return Vec::new();
        };
        let mut seen = vec![false; self.names.len()];
        seen[start] = true;
        let mut frontier = vec![start];
        for _ in 0..hops {
            let mut next = Vec::new();
            for &from in &frontier {
                for &to in &links[from] {
                    if !seen[to] {
                        seen[to] = true;
                        next.push(to);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        seen[start] = false;
        self.marked(&seen)
    }

    /// The entities that no origin reaches any more when `entity` fails, in
    /// order and including `entity`. Links are followed away from the origins.
    pub fn cut_off_by(&self, entity: &str, kind: &str) -> Vec<&str> {
        let (Some(failed), Some(links)) = (self.index(entity), self.links.get(kind)) else {
            return Vec::new();
        };
        let mut lost = self.reached(links, None);
        for (lost, reached) in lost.iter_mut().zip(self.reached(links, Some(failed))) {
            *lost &= !reached;
        }
        self.marked(&lost)
    }

    /// Whether an origin has a link of this kind that leads away from it.
    pub fn has_paths(&self, kind: &str) -> bool {
        self.links
            .get(kind)
            .is_some_and(|links| self.origins.iter().any(|&origin| !links[origin].is_empty()))
    }

    fn reached(&self, links: &[Vec<usize>], failed: Option<usize>) -> Vec<bool> {
        let mut seen = vec![false; self.names.len()];
        let mut stack = Vec::new();
        for &origin in &self.origins {
            if Some(origin) != failed && !seen[origin] {
                seen[origin] = true;
                stack.push(origin);
            }
        }
        while let Some(from) = stack.pop() {
            for &to in &links[from] {
                if Some(to) != failed && !seen[to] {
                    seen[to] = true;
                    stack.push(to);
                }
            }
        }
        seen
    }

    fn index(&self, entity: &str) -> Option<usize> {
        self.names
            .binary_search_by(|name| name.as_str().cmp(entity))
            .ok()
    }

    fn marked(&self, marks: &[bool]) -> Vec<&str> {
        self.entities()
            .zip(marks)
            .filter_map(|(name, &marked)| marked.then_some(name))
            .collect()
    }
}

/// Collects links, groups and origins for a [`Topology`].
#[derive(Debug, Clone, Default)]
pub struct TopologyBuilder {
    links: BTreeSet<(String, String, String)>,
    undirected: BTreeSet<String>,
    origins: BTreeSet<String>,
    groups: Groups,
}

impl TopologyBuilder {
    /// Adds a link, read as "`from` `kind` `to`": `web uses db`.
    pub fn link(
        mut self,
        from: impl Into<String>,
        kind: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.links.insert((kind.into(), from.into(), to.into()));
        self
    }

    /// Makes the links of this kind work both ways.
    pub fn undirected(mut self, kind: impl Into<String>) -> Self {
        self.undirected.insert(kind.into());
        self
    }

    /// Names an entity from which reachability is measured.
    pub fn origin(mut self, entity: impl Into<String>) -> Self {
        self.origins.insert(entity.into());
        self
    }

    /// Adds an entity to a group of a kind: a `site`, a `line`. An entity can
    /// be in several groups, also of one kind.
    pub fn member(
        mut self,
        kind: impl Into<String>,
        group: impl Into<String>,
        entity: impl Into<String>,
    ) -> Self {
        self.groups
            .entry(entity.into())
            .or_default()
            .insert((kind.into(), group.into()));
        self
    }

    /// Checks everything and reports all errors at once.
    pub fn build(self) -> Result<Topology, Errors<TopologyError>> {
        let mut errors = Vec::new();
        let linked: BTreeSet<&str> = self
            .links
            .iter()
            .flat_map(|(_, from, to)| [from.as_str(), to.as_str()])
            .collect();
        let kinds: BTreeSet<&str> = self.links.iter().map(|(kind, ..)| kind.as_str()).collect();
        let blank = |name: &str| name.trim().is_empty();
        if linked.iter().chain(&kinds).any(|name| blank(name))
            || self.groups.iter().any(|(entity, groups)| {
                blank(entity)
                    || groups
                        .iter()
                        .any(|(kind, group)| blank(kind) || blank(group))
            })
        {
            errors.push(TopologyError::EmptyName);
        }
        for (kind, from, to) in &self.links {
            if from == to {
                errors.push(TopologyError::SelfLink {
                    entity: from.clone(),
                    kind: kind.clone(),
                });
            }
        }
        for kind in &self.undirected {
            if !kinds.contains(kind.as_str()) {
                errors.push(TopologyError::UnknownLinkKind(kind.clone()));
            }
        }
        for origin in &self.origins {
            if !linked.contains(origin.as_str()) {
                errors.push(TopologyError::UnlinkedOrigin(origin.clone()));
            }
        }
        Errors::check(errors)?;

        let names: Vec<String> = linked
            .into_iter()
            .chain(self.groups.keys().map(String::as_str))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let index: BTreeMap<&str, usize> = names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.as_str(), i))
            .collect();
        let mut links: BTreeMap<String, Vec<Vec<usize>>> = BTreeMap::new();
        for (kind, from, to) in &self.links {
            let (from, to) = (index[from.as_str()], index[to.as_str()]);
            let of_kind = links
                .entry(kind.clone())
                .or_insert_with(|| vec![Vec::new(); names.len()]);
            of_kind[from].push(to);
            if self.undirected.contains(kind) {
                of_kind[to].push(from);
            }
        }
        let origins = self
            .origins
            .iter()
            .map(|origin| index[origin.as_str()])
            .collect();
        Ok(Topology {
            links,
            origins,
            groups: self.groups,
            names,
        })
    }
}

/// An error in the links, groups or origins of a topology.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TopologyError {
    /// An entity, link kind or group has no name.
    EmptyName,
    /// A link leads from an entity to itself.
    SelfLink {
        /// The entity at both ends.
        entity: String,
        /// The kind of the link.
        kind: String,
    },
    /// A kind declared undirected is used by no link.
    UnknownLinkKind(String),
    /// An origin has no link.
    UnlinkedOrigin(String),
}

impl fmt::Display for TopologyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("an entity, link kind or group has an empty name"),
            Self::SelfLink { entity, kind } => {
                write!(f, "`{entity}` has a `{kind}` link to itself")
            }
            Self::UnknownLinkKind(kind) => {
                write!(f, "`{kind}` is declared undirected, but no link uses it")
            }
            Self::UnlinkedOrigin(origin) => write!(f, "the origin `{origin}` has no link"),
        }
    }
}

impl Error for TopologyError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// `acc-1` has two ways to the origin, `acc-2` and `acc-3` have one.
    fn network() -> Topology {
        Topology::builder()
            .undirected("connected")
            .origin("noc")
            .link("core-1", "connected", "noc")
            .link("agg-1", "connected", "core-1")
            .link("agg-2", "connected", "core-1")
            .link("acc-1", "connected", "agg-1")
            .link("acc-1", "connected", "agg-2")
            .link("acc-2", "connected", "agg-2")
            .link("acc-3", "connected", "acc-2")
            .link("lab-1", "connected", "lab-2")
            .link("app", "uses", "acc-3")
            .build()
            .unwrap()
    }

    #[test]
    fn follows_links_up_to_the_given_hops() {
        let topology = Topology::builder()
            .link("web", "uses", "app")
            .link("app", "uses", "db")
            .link("db", "uses", "web")
            .build()
            .unwrap();
        assert_eq!(topology.linked("web", "uses", 1), ["app"]);
        assert_eq!(topology.linked("web", "uses", 2), ["app", "db"]);
        assert_eq!(topology.linked("web", "uses", u32::MAX), ["app", "db"]);
        assert_eq!(topology.linked("web", "uses", 0), [""; 0]);
    }

    #[test]
    fn undirected_links_work_both_ways() {
        let network = network();
        assert_eq!(
            network.linked("agg-2", "connected", 1),
            ["acc-1", "acc-2", "core-1"]
        );
        assert_eq!(network.linked("app", "uses", 1), ["acc-3"]);
        assert_eq!(network.linked("acc-3", "uses", 1), [""; 0]);
    }

    #[test]
    fn a_second_path_keeps_an_entity_reachable() {
        let network = network();
        assert_eq!(network.cut_off_by("agg-1", "connected"), ["agg-1"]);
        assert_eq!(
            network.cut_off_by("agg-2", "connected"),
            ["acc-2", "acc-3", "agg-2"]
        );
        assert_eq!(network.cut_off_by("noc", "connected").len(), 7);
    }

    #[test]
    fn an_entity_without_a_path_is_not_blamed_on_a_failure() {
        let network = network();
        for entity in ["core-1", "lab-1"] {
            let lost = network.cut_off_by(entity, "connected");
            assert!(!lost.contains(&"lab-2"), "{entity} cut off lab-2");
        }
    }

    #[test]
    fn directed_paths_lead_away_from_the_origin() {
        let feed = |topology: TopologyBuilder| {
            topology
                .origin("plant")
                .link("plant", "feeds", "a")
                .link("plant", "feeds", "b")
                .link("a", "feeds", "lamp")
                .link("lamp", "feeds", "sign")
                .link("b", "feeds", "sign")
                .build()
                .unwrap()
        };
        let topology = feed(Topology::builder());
        assert_eq!(topology.cut_off_by("a", "feeds"), ["a", "lamp"]);
        assert!(topology.has_paths("feeds"));
        let both_ways = feed(Topology::builder().undirected("feeds"));
        assert_eq!(both_ways.cut_off_by("a", "feeds"), ["a"]);
    }

    #[test]
    fn an_entity_can_be_in_several_groups() {
        let topology = Topology::builder()
            .member("shift", "night", "press")
            .member("shift", "day", "press")
            .member("line", "line-1", "press")
            .build()
            .unwrap();
        assert_eq!(
            topology.groups_of("press", "shift").collect::<Vec<_>>(),
            ["day", "night"]
        );
        assert_eq!(topology.groups_of("press", "site").count(), 0);
        assert_eq!(topology.groups_of("lathe", "line").count(), 0);
        assert!(topology.has_group_kind("line") && !topology.has_group_kind("site"));
        assert_eq!(topology.entities().collect::<Vec<_>>(), ["press"]);
    }

    #[test]
    fn unknown_names_give_nothing() {
        let network = network();
        assert!(network.linked("nowhere", "connected", 1).is_empty());
        assert!(network.linked("agg-1", "nothing", 1).is_empty());
        assert!(network.cut_off_by("nowhere", "connected").is_empty());
    }

    #[test]
    fn reports_every_error() {
        let errors = Topology::builder()
            .link("a", "uses", "a")
            .link("b", "uses", " ")
            .undirected("conected")
            .origin("nco")
            .build()
            .unwrap_err();
        assert_eq!(
            errors.as_slice(),
            [
                TopologyError::EmptyName,
                TopologyError::SelfLink {
                    entity: "a".into(),
                    kind: "uses".into()
                },
                TopologyError::UnknownLinkKind("conected".into()),
                TopologyError::UnlinkedOrigin("nco".into()),
            ]
        );
        assert_eq!(errors.to_string().lines().count(), 4);
    }
}
