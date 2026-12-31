use std::collections::{BTreeMap, BTreeSet};

use super::{Outcome, Rule, RuleError, RuleProblem};

/// Sorts the rules by dependency and by id. `previous` contains the ids of the previous
/// rules for each rule of a group.
pub(super) fn by_dependency(
    mut rules: Vec<Rule>,
    previous: &BTreeMap<String, Vec<String>>,
) -> Result<Vec<Rule>, RuleError> {
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    let needs = needs(&rules, previous);
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); rules.len()];
    for (user, needs) in needs.iter().enumerate() {
        for &needed in needs {
            users[needed].push(user);
        }
    }

    let mut missing: Vec<usize> = needs.iter().map(BTreeSet::len).collect();
    let mut ready: BTreeSet<usize> = (0..rules.len()).filter(|&i| missing[i] == 0).collect();
    let mut waiting: BTreeSet<usize> = (0..rules.len()).collect();
    let mut order = Vec::with_capacity(rules.len());
    while let Some(next) = ready.pop_first() {
        waiting.remove(&next);
        order.push(next);
        for &user in &users[next] {
            missing[user] -= 1;
            if missing[user] == 0 {
                ready.insert(user);
            }
        }
    }
    if let Some(&start) = waiting.first() {
        let cycle = cycle(start, &needs, &waiting);
        let ids = cycle.iter().map(|&i| rules[i].id.clone()).collect();
        return Err(RuleError::new(&rules[cycle[0]], RuleProblem::Cycle(ids)));
    }

    let mut slots: Vec<Option<Rule>> = rules.into_iter().map(Some).collect();
    Ok(order.into_iter().filter_map(|i| slots[i].take()).collect())
}

/// Returns the positions of the rules that must precede each rule.
fn needs(rules: &[Rule], previous: &BTreeMap<String, Vec<String>>) -> Vec<BTreeSet<usize>> {
    let mut by_kind: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut by_id: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, rule) in rules.iter().enumerate() {
        by_id.entry(&rule.id).or_default().push(i);
        if let Outcome::Emit { kind, .. } = &rule.outcome {
            by_kind.entry(kind).or_default().push(i);
        }
    }
    let of_rule = |user: &Rule| {
        let kinds = user.patterns.iter().flat_map(|pattern| &pattern.kinds);
        let creating = kinds.filter_map(|kind| by_kind.get(kind.as_str()));
        let previous = previous.get(&user.id).into_iter().flatten();
        let previous = previous.filter_map(|id| by_id.get(id.as_str()));
        creating.chain(previous).flatten().copied().collect()
    };
    rules.iter().map(of_rule).collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pattern;

    /// Applies the definition: the next rule is the one with the lowest id of which no needed
    /// rule is waiting.
    fn direct(rules: &[Rule], previous: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
        let mut waiting: Vec<&Rule> = rules.iter().collect();
        waiting.sort_by_key(|rule| &rule.id);
        let mut order = Vec::new();
        while !waiting.is_empty() {
            let is_ready = |user: &&Rule| {
                let previous = previous.get(&user.id);
                !waiting.iter().any(|other| {
                    let is_previous = previous.is_some_and(|ids| ids.contains(&other.id));
                    other.creates_for(user) || is_previous
                })
            };
            let next = waiting.iter().position(is_ready)?;
            order.push(waiting.remove(next).id.clone());
        }
        Some(order)
    }

    #[test]
    fn the_order_agrees_with_its_definition() {
        let mut seed: u64 = 7;
        let mut random = |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit
        };
        let mut found = [0; 2];
        for _ in 0..3000 {
            let number = 1 + random(9);
            let mut ids: Vec<String> = (0..number).map(|i| format!("r{i}")).collect();
            for i in 1..number {
                ids.swap(i, random(i + 1));
            }
            let rules: Vec<Rule> = ids
                .iter()
                .map(|id| {
                    let outcome = match random(4) {
                        0 => Outcome::cause("a"),
                        _ => Outcome::emit(format!("k{}", random(12)), "a"),
                    };
                    let kinds = (0..=random(2)).map(|_| format!("k{}", random(24)));
                    let first = kinds.fold(Pattern::one("a"), Pattern::kind);
                    let second = Pattern::one("b").kind(format!("k{}", random(24)));
                    Rule::new(id, outcome).event(first).event(second)
                })
                .collect();
            let group = random(number.min(4));
            let previous = (0..group)
                .map(|i| (ids[i].clone(), ids[..i].to_vec()))
                .collect();
            let expected = direct(&rules, &previous);
            found[usize::from(expected.is_some())] += 1;
            match by_dependency(rules.clone(), &previous) {
                Ok(ordered) => {
                    let ordered: Vec<String> = ordered.into_iter().map(|rule| rule.id).collect();
                    assert_eq!(Some(ordered), expected);
                }
                Err(error) => assert_eq!(expected, None, "{error}"),
            }
        }
        assert!(found[0] > 300 && found[1] > 300, "{found:?}");
    }
}
