use std::collections::BTreeSet;

use super::{Outcome, Rule, RuleError, RuleProblem};

/// Puts every rule after the rules whose events it uses, and otherwise by id.
pub(super) fn by_dependency(mut rules: Vec<Rule>) -> Result<Vec<Rule>, RuleError> {
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    let needs: Vec<BTreeSet<usize>> = rules
        .iter()
        .map(|user| {
            (0..rules.len())
                .filter(|&i| creates_for(&rules[i], user))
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

fn creates_for(creator: &Rule, user: &Rule) -> bool {
    match &creator.outcome {
        Outcome::Emit { kind, .. } => user
            .patterns
            .iter()
            .any(|pattern| pattern.kinds.contains(kind)),
        Outcome::Cause(_) => false,
    }
}

/// The first rule of the cycle by id comes first. Every waiting rule needs
/// another waiting one, so the walk meets itself.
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
