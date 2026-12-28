use std::collections::{BTreeMap, BTreeSet};

use super::{Rule, RuleError, RuleProblem};

/// Sorts the rules by dependency and by id. `previous` contains the ids of the previous
/// rules for each rule of a group.
pub(super) fn by_dependency(
    mut rules: Vec<Rule>,
    previous: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<Rule>, RuleError> {
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    let needs: Vec<BTreeSet<usize>> = rules
        .iter()
        .map(|user| {
            let previous = previous.get(&user.id);
            let is_previous = |id| previous.is_some_and(|previous| previous.contains(id));
            (0..rules.len())
                .filter(|&i| rules[i].creates_for(user) || is_previous(&rules[i].id))
                .collect()
        })
        .collect();

    let mut order = Vec::with_capacity(rules.len());
    let mut waiting: BTreeSet<usize> = (0..rules.len()).collect();
    while let Some(&next) = waiting.iter().find(|&&i| needs[i].is_disjoint(&waiting)) {
        waiting.remove(&next);
        order.push(next);
    }
    if let Some(&start) = waiting.first() {
        let cycle = cycle(start, &needs, &waiting);
        let ids = cycle.iter().map(|&i| rules[i].id.clone()).collect();
        return Err(RuleError::new(&rules[cycle[0]], RuleProblem::Cycle(ids)));
    }

    let mut slots: Vec<Option<Rule>> = rules.into_iter().map(Some).collect();
    Ok(order.into_iter().filter_map(|i| slots[i].take()).collect())
}

/// Returns the rules of a cycle, starting with the lowest id. Each waiting rule
/// depends on another waiting rule, which guarantees that a cycle is found.
fn cycle(start: usize, needs: &[BTreeSet<usize>], waiting: &BTreeSet<usize>) -> Vec<usize> {
    let mut path = vec![start];
    let mut at = start;
    while let Some(&next) = needs[at].intersection(waiting).next() {
        if let Some(first) = path.iter().position(|&seen| seen == next) {
            path.drain(..first);
            break;
        }
        path.push(next);
        at = next;
    }
    if let Some(first) = (0..path.len()).min_by_key(|&i| path[i]) {
        path.rotate_left(first);
    }
    path
}
