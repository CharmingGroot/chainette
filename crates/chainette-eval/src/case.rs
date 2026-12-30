use std::collections::{BTreeMap, BTreeSet};

use chainette::{Event, Topology};

/// Two entities that are not connected to the others. A rule with a kind of link that the topology
/// does not contain is an error, so that each reader connects these entities with all kinds.
pub const UNUSED: [&str; 2] = ["unused/a", "unused/b"];

/// A dataset with events, a topology and the known faults.
pub struct Case {
    pub topology: Topology,
    /// The events in the order of their times.
    pub events: Vec<Event>,
    pub faults: Vec<Fault>,
    /// The location of each entity that is part of another entity, such as the device of a port.
    pub locations: BTreeMap<String, String>,
}

/// A fault with its known effects. The rules and the baselines do not receive this data.
pub struct Fault {
    pub kind: String,
    /// The ids of the events that the fault caused.
    pub events: Vec<String>,
    /// The locations that are correct answers.
    pub locations: BTreeSet<String>,
}

impl Case {
    pub fn location<'a>(&'a self, entity: &'a str) -> &'a str {
        self.locations.get(entity).map_or(entity, String::as_str)
    }
}
