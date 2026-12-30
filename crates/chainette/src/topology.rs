use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::error::Error;
use std::fmt;

use crate::Errors;

/// Entities with their links and groups.
///
/// A topology is immutable. Use [`Topology::builder`] to create one.
#[derive(Debug, Clone, Default)]
pub struct Topology {
    pub(crate) names: Vec<String>,
    pub(crate) links: BTreeMap<String, Vec<Vec<usize>>>,
    pub(crate) origins: Vec<usize>,
    /// The dependent entities of each entity, for each kind that defines a dependence.
    pub(crate) dependents: BTreeMap<String, BTreeMap<usize, Vec<usize>>>,
    groups: Groups,
}

/// One of the two entities of a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEnd {
    /// The first entity, such as `web` in `link("web", "uses", "db")`.
    From,
    /// The second entity, such as `db` in `link("web", "uses", "db")`.
    To,
}

/// The kind and name of the groups of each entity.
type Groups = BTreeMap<String, BTreeSet<(String, String)>>;

impl Topology {
    /// Creates an empty builder.
    pub fn builder() -> TopologyBuilder {
        TopologyBuilder::default()
    }

    /// Returns the entities of all links and groups in alphabetical order.
    pub fn entities(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }

    /// Returns the kind and the two entities of each link, sorted by kind and by the first
    /// entity. An undirected link is returned in both directions.
    pub fn links(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.links.iter().flat_map(move |(kind, links)| {
            links.iter().enumerate().flat_map(move |(from, all)| {
                let name = |entity: usize| self.names[entity].as_str();
                all.iter()
                    .map(move |&to| (kind.as_str(), name(from), name(to)))
            })
        })
    }

    /// Returns the entities from which the paths start, in alphabetical order.
    pub fn origins(&self) -> impl Iterator<Item = &str> {
        let origins: BTreeSet<&str> = self
            .origins
            .iter()
            .map(|&i| self.names[i].as_str())
            .collect();
        origins.into_iter()
    }

    /// Returns `true` if the topology contains a link of this kind.
    pub fn has_link_kind(&self, kind: &str) -> bool {
        self.links.contains_key(kind)
    }

    /// Returns `true` if the topology contains a group of this kind.
    pub fn has_group_kind(&self, kind: &str) -> bool {
        self.groups.values().flatten().any(|(of, _)| of == kind)
    }

    /// Returns the groups of this kind that contain the entity, in alphabetical
    /// order.
    pub fn groups_of(&self, entity: &str, kind: &str) -> impl Iterator<Item = &str> {
        self.groups
            .get(entity)
            .into_iter()
            .flatten()
            .filter(move |(of, _)| of == kind)
            .map(|(_, group)| group.as_str())
    }

    /// Returns the entities that are reachable from `entity` over at most `hops`
    /// links of this kind, in alphabetical order. The result does not contain
    /// `entity`.
    ///
    /// Directed links are followed from `from` to `to`.
    pub fn linked(&self, entity: &str, kind: &str, hops: u32) -> Vec<&str> {
        let (Some(start), Some(links)) = (self.index(entity), self.links.get(kind)) else {
            return Vec::new();
        };
        self.marked(&within_hops(start, links, hops))
    }

    /// Returns the entities that become unreachable from all origins if `entity`
    /// fails, in alphabetical order. The result contains `entity`.
    ///
    /// Directed links are followed from `from` to `to`.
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

    /// Returns the number of other entities that a path of at most `hops` links connects to each
    /// of `entities`. The paths end at the entity if `is_to` is `true`, and otherwise start at it.
    pub(crate) fn numbers_linked<'a>(
        &self,
        entities: impl IntoIterator<Item = &'a str>,
        (kind, hops): (&str, u32),
        is_to: bool,
    ) -> BTreeMap<&'a str, usize> {
        let links = self.links.get(kind).map_or(&[][..], Vec::as_slice);
        let reversed = if is_to { reversed(links) } else { Vec::new() };
        let links = if is_to { &reversed } else { links };
        let mut numbers = BTreeMap::new();
        for entity in entities {
            numbers.entry(entity).or_insert_with(|| {
                let start = self.index(entity).filter(|_| !links.is_empty());
                let linked = start.map_or_else(Vec::new, |start| within_hops(start, links, hops));
                linked.into_iter().filter(|&is_linked| is_linked).count()
            });
        }
        numbers
    }

    /// Returns the number of members of each group of this kind.
    pub(crate) fn group_sizes(&self, kind: &str) -> BTreeMap<&str, usize> {
        let mut sizes = BTreeMap::new();
        for (_, group) in self.groups.values().flatten().filter(|(of, _)| of == kind) {
            *sizes.entry(group.as_str()).or_default() += 1;
        }
        sizes
    }

    /// Returns `true` if at least one origin has an outgoing link of this kind.
    pub fn has_paths(&self, kind: &str) -> bool {
        self.links
            .get(kind)
            .is_some_and(|links| self.origins.iter().any(|&origin| !links[origin].is_empty()))
    }

    pub(crate) fn is_origin(&self, entity: &str) -> bool {
        self.index(entity)
            .is_some_and(|entity| self.origins.contains(&entity))
    }

    /// Returns entities with a path of at most `hops` links to one of `targets`.
    /// The result can contain targets without such a path.
    pub(crate) fn linked_to(
        &self,
        targets: &BTreeSet<&str>,
        kind: &str,
        hops: u32,
    ) -> BTreeSet<&str> {
        let Some(links) = self.links.get(kind) else {
            return BTreeSet::new();
        };
        let reversed = reversed(links);
        let mut found = BTreeSet::new();
        let mut frontier: Vec<usize> = targets.iter().filter_map(|name| self.index(name)).collect();
        for _ in 0..hops {
            frontier = frontier
                .iter()
                .flat_map(|&to| &reversed[to])
                .copied()
                .filter(|&from| found.insert(from))
                .collect();
            if frontier.is_empty() {
                break;
            }
        }
        found.into_iter().map(|i| self.names[i].as_str()).collect()
    }

    /// Returns the entities on one path from an origin to each of `targets`. The
    /// result contains every entity that can cut off a target.
    pub(crate) fn on_paths_to(&self, targets: &BTreeSet<&str>, kind: &str) -> BTreeSet<&str> {
        let Some(links) = self.links.get(kind) else {
            return BTreeSet::new();
        };
        let mut previous: Vec<Option<usize>> = vec![None; self.names.len()];
        let mut waiting: VecDeque<usize> = self.origins.iter().copied().collect();
        for &origin in &self.origins {
            previous[origin] = Some(origin);
        }
        while let Some(from) = waiting.pop_front() {
            for &to in &links[from] {
                if previous[to].is_none() {
                    previous[to] = Some(from);
                    waiting.push_back(to);
                }
            }
        }
        let mut found = BTreeSet::new();
        for target in targets.iter().filter_map(|name| self.index(name)) {
            let mut at = target;
            while let Some(before) = previous[at] {
                if !found.insert(at) || before == at {
                    break;
                }
                at = before;
            }
        }
        found.into_iter().map(|i| self.names[i].as_str()).collect()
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

    pub(crate) fn index(&self, entity: &str) -> Option<usize> {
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

/// Returns the links in the opposite direction.
fn reversed(links: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut reversed = vec![Vec::new(); links.len()];
    for (from, of_entity) in links.iter().enumerate() {
        for &to in of_entity {
            reversed[to].push(from);
        }
    }
    reversed
}

/// Marks the entities that are reachable from `start` over at most `hops` links, without `start`.
fn within_hops(start: usize, links: &[Vec<usize>], hops: u32) -> Vec<bool> {
    let mut seen = vec![false; links.len()];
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
    seen
}

/// A builder for [`Topology`].
#[derive(Debug, Clone, Default)]
pub struct TopologyBuilder {
    links: BTreeSet<(String, String, String)>,
    undirected: BTreeSet<String>,
    dependent: BTreeMap<String, LinkEnd>,
    origins: BTreeSet<String>,
    groups: Groups,
}

impl TopologyBuilder {
    /// Adds a link of the given kind. For example, `link("web", "uses", "db")`
    /// states that `web` uses `db`.
    pub fn link(
        mut self,
        from: impl Into<String>,
        kind: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        self.links.insert((kind.into(), from.into(), to.into()));
        self
    }

    /// Defines links of this kind as undirected.
    pub fn undirected(mut self, kind: impl Into<String>) -> Self {
        self.undirected.insert(kind.into());
        self
    }

    /// Defines that one entity of each link of this kind depends on the other one. For
    /// example, `dependent("uses", LinkEnd::From)` states that `web` is affected by a
    /// failure of `db` if `web` uses `db`. The definition is used by
    /// [`Topology::impact_of`] and has no effect on the rules.
    pub fn dependent(mut self, kind: impl Into<String>, end: LinkEnd) -> Self {
        self.dependent.insert(kind.into(), end);
        self
    }

    /// Adds an entity from which reachability is evaluated.
    pub fn origin(mut self, entity: impl Into<String>) -> Self {
        self.origins.insert(entity.into());
        self
    }

    /// Adds an entity to a group. The kind is the type of the group, such as
    /// `site`. An entity can belong to several groups of the same kind.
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

    /// Validates the input and creates the topology. All errors are returned
    /// together.
    pub fn build(self) -> Result<Topology, Errors<TopologyError>> {
        let mut errors = Vec::new();
        let linked: BTreeSet<&str> = self
            .links
            .iter()
            .flat_map(|(_, from, to)| [from.as_str(), to.as_str()])
            .collect();
        let kinds: BTreeSet<&str> = self.links.iter().map(|(kind, ..)| kind.as_str()).collect();
        let blank = |name: &str| name.trim().is_empty();
        for (kind, from, to) in &self.links {
            if [kind, from, to].iter().any(|name| blank(name)) {
                errors.push(TopologyError::EmptyNameInLink {
                    from: from.clone(),
                    kind: kind.clone(),
                    to: to.clone(),
                });
            }
        }
        for (entity, groups) in &self.groups {
            for (kind, group) in groups {
                if [entity, kind, group].iter().any(|name| blank(name)) {
                    errors.push(TopologyError::EmptyNameInGroup {
                        kind: kind.clone(),
                        group: group.clone(),
                        entity: entity.clone(),
                    });
                }
            }
        }
        for (kind, from, to) in &self.links {
            if from == to {
                errors.push(TopologyError::SelfLink {
                    entity: from.clone(),
                    kind: kind.clone(),
                });
            }
        }
        for kind in self
            .undirected
            .union(&self.dependent.keys().cloned().collect())
        {
            if !kinds.contains(kind.as_str()) {
                errors.push(TopologyError::UnknownLinkKind(kind.clone()));
            }
        }
        for kind in self.dependent.keys() {
            if self.undirected.contains(kind) {
                errors.push(TopologyError::UndirectedDependence(kind.clone()));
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
        let mut dependents: BTreeMap<String, BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
        for (kind, from, to) in &self.links {
            let (from, to) = (index[from.as_str()], index[to.as_str()]);
            let of_kind = links
                .entry(kind.clone())
                .or_insert_with(|| vec![Vec::new(); names.len()]);
            of_kind[from].push(to);
            if self.undirected.contains(kind) {
                of_kind[to].push(from);
            }
            if let Some(end) = self.dependent.get(kind) {
                let (dependent, on) = match end {
                    LinkEnd::From => (from, to),
                    LinkEnd::To => (to, from),
                };
                let of_kind = dependents.entry(kind.clone()).or_default();
                of_kind.entry(on).or_default().push(dependent);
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
            dependents,
            groups: self.groups,
            names,
        })
    }
}

/// An error in the definition of a topology.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TopologyError {
    /// A link contains an empty name.
    EmptyNameInLink {
        /// The first entity.
        from: String,
        /// The kind of the link.
        kind: String,
        /// The second entity.
        to: String,
    },
    /// The kind, the name or an entity of a group is empty.
    EmptyNameInGroup {
        /// The kind of the group.
        kind: String,
        /// The name of the group.
        group: String,
        /// The entity.
        entity: String,
    },
    /// A link connects an entity to itself.
    SelfLink {
        /// The entity.
        entity: String,
        /// The kind of the link.
        kind: String,
    },
    /// A link kind that is defined as undirected or dependent is not used by any link.
    UnknownLinkKind(String),
    /// A link kind is defined as undirected and as dependent.
    UndirectedDependence(String),
    /// An origin has no link.
    UnlinkedOrigin(String),
}

impl fmt::Display for TopologyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyNameInLink { from, kind, to } => write!(
                f,
                "a name in the link from `{from}` to `{to}` of kind `{kind}` is empty"
            ),
            Self::EmptyNameInGroup {
                kind,
                group,
                entity,
            } => write!(
                f,
                "a name in the group `{group}` of kind `{kind}` with the entity `{entity}` is empty"
            ),
            Self::SelfLink { entity, kind } => {
                write!(f, "`{entity}` has a `{kind}` link to itself")
            }
            Self::UnknownLinkKind(kind) => {
                write!(f, "the kind `{kind}` is not used by any link")
            }
            Self::UndirectedDependence(kind) => {
                write!(f, "the kind `{kind}` is both undirected and dependent")
            }
            Self::UnlinkedOrigin(origin) => write!(f, "the origin `{origin}` has no link"),
        }
    }
}

impl Error for TopologyError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// `acc-1` has two paths to the origin, `acc-2` and `acc-3` have one.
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
    fn links_and_origins_are_returned_in_order() {
        let topology = Topology::builder()
            .link("b", "wire", "a")
            .link("c", "uses", "a")
            .undirected("wire")
            .origin("c")
            .origin("b")
            .build()
            .unwrap();
        let links: Vec<_> = topology.links().collect();
        assert_eq!(
            links,
            [("uses", "c", "a"), ("wire", "a", "b"), ("wire", "b", "a")]
        );
        assert_eq!(topology.origins().collect::<Vec<_>>(), ["b", "c"]);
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
            .undirected("uses")
            .dependent("conected", LinkEnd::To)
            .dependent("uses", LinkEnd::From)
            .dependent("use", LinkEnd::From)
            .origin("nco")
            .build()
            .unwrap_err();
        assert_eq!(
            errors.as_slice(),
            [
                TopologyError::EmptyNameInLink {
                    from: "b".into(),
                    kind: "uses".into(),
                    to: " ".into()
                },
                TopologyError::SelfLink {
                    entity: "a".into(),
                    kind: "uses".into()
                },
                TopologyError::UnknownLinkKind("conected".into()),
                TopologyError::UnknownLinkKind("use".into()),
                TopologyError::UndirectedDependence("conected".into()),
                TopologyError::UndirectedDependence("uses".into()),
                TopologyError::UnlinkedOrigin("nco".into()),
            ]
        );
        assert_eq!(errors.to_string().lines().count(), 7);
    }
}
