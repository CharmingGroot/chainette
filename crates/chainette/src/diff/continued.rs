use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use super::DiffError;
use super::report_file::ReportFile;
use crate::Timestamp;

/// The number of steps that is accepted for reports of any size.
const MIN_STEPS: usize = 10_000_000;

/// Limits the memory for reports in which many results have the same events.
pub(super) struct Steps(usize);

impl Steps {
    pub(super) fn new(previous: &ReportFile, current: &ReportFile) -> Self {
        let events = [previous, current].map(|report| {
            let results = report.created.iter().chain(&report.provisional);
            results
                .flat_map(|result| result.from.values())
                .map(Vec::len)
                .sum::<usize>()
        });
        Self(MIN_STEPS + 10 * (events[0] + events[1]))
    }

    fn take(&mut self, steps: usize) -> Result<(), DiffError> {
        self.0 = self.0.checked_sub(steps).ok_or(DiffError::TooManyEvents)?;
        Ok(())
    }
}

/// Numbers for the ids of the input events of both reports.
#[derive(Default)]
pub(super) struct Numbers<'a> {
    of: HashMap<&'a str, u32>,
    ids: Vec<&'a str>,
}

impl<'a> Numbers<'a> {
    fn add(&mut self, id: &'a str) -> u32 {
        *self.of.entry(id).or_insert_with(|| {
            self.ids.push(id);
            u32::try_from(self.ids.len() - 1).unwrap_or(u32::MAX)
        })
    }

    pub(super) fn id(&self, number: u32) -> &'a str {
        self.ids[number as usize]
    }
}

/// The input events of the results of a report.
pub(super) struct Inputs<'a> {
    /// The index in `of` for each created event.
    created: HashMap<&'a str, usize>,
    /// The input events of the created and then of the provisional events.
    pub(super) of: Vec<Vec<u32>>,
}

impl<'a> Inputs<'a> {
    /// Returns the input events of a report. A rule uses only the events of previous rules, which are listed first.
    pub(super) fn of(
        report: &'a ReportFile,
        numbers: &mut Numbers<'a>,
        steps: &mut Steps,
    ) -> Result<Self, DiffError> {
        let mut inputs = Self {
            created: HashMap::new(),
            of: Vec::new(),
        };
        for result in &report.created {
            let of = inputs.expand(result.from.values().flatten(), numbers, steps)?;
            inputs.created.insert(&result.event.id, inputs.of.len());
            inputs.of.push(of);
        }
        for result in &report.provisional {
            let of = inputs.expand(result.from.values().flatten(), numbers, steps)?;
            inputs.of.push(of);
        }
        Ok(inputs)
    }

    /// Returns the numbers of the events, with the input events of each created event.
    pub(super) fn expand(
        &self,
        ids: impl IntoIterator<Item = &'a String>,
        numbers: &mut Numbers<'a>,
        steps: &mut Steps,
    ) -> Result<Vec<u32>, DiffError> {
        let mut found = Vec::new();
        for id in ids {
            match self.created.get(id.as_str()) {
                Some(&index) => {
                    steps.take(self.of[index].len())?;
                    found.extend_from_slice(&self.of[index]);
                }
                None => found.push(numbers.add(id)),
            }
        }
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }
}

/// A result, an incident or an excluded result.
#[derive(Clone, Copy)]
pub(super) struct Item<'a> {
    pub(super) id: &'a str,
    pub(super) rule: &'a str,
    pub(super) entity: &'a str,
    pub(super) at: Option<Timestamp>,
    pub(super) inputs: &'a [u32],
}

/// The current item for each previous item.
pub(super) struct Pairs<'a> {
    pub(super) previous: &'a [Item<'a>],
    pub(super) current: &'a [Item<'a>],
    pub(super) of: Vec<Option<usize>>,
    is_used: Vec<bool>,
    /// Whether a current item can continue several previous items.
    is_shared: bool,
}

impl<'a> Pairs<'a> {
    pub(super) fn new(previous: &'a [Item<'a>], current: &'a [Item<'a>], is_shared: bool) -> Self {
        Self {
            previous,
            current,
            of: vec![None; previous.len()],
            is_used: vec![false; current.len()],
            is_shared,
        }
    }

    fn add(&mut self, previous: usize, current: usize) {
        if self.of[previous].is_none() && (self.is_shared || !self.is_used[current]) {
            self.of[previous] = Some(current);
            self.is_used[current] = true;
        }
    }

    /// Returns the previous items without a current item.
    pub(super) fn removed(&self) -> impl Iterator<Item = Item<'a>> {
        let items = self.previous.iter().zip(&self.of);
        items.filter_map(|(item, of)| of.is_none().then_some(*item))
    }

    /// Returns the previous item for each current item.
    pub(super) fn previous_of(&self) -> Vec<Option<usize>> {
        let mut previous = vec![None; self.current.len()];
        for (index, current) in self.of.iter().enumerate() {
            if let Some(current) = *current {
                previous[current] = Some(index);
            }
        }
        previous
    }

    /// Returns the previous and the current items that can still be connected.
    fn open(&self) -> (Vec<usize>, Vec<usize>) {
        let previous = (0..self.of.len()).filter(|&index| self.of[index].is_none());
        let current = 0..self.current.len();
        let current = current.filter(|&index| self.is_shared || !self.is_used[index]);
        (previous.collect(), current.collect())
    }

    /// Connects items of the same rule with the same id.
    pub(super) fn connect_ids(&mut self) {
        let current = self.current.iter().enumerate().rev();
        let current: HashMap<_, usize> = current
            .map(|(index, item)| ((item.rule, item.id), index))
            .collect();
        for (index, item) in self.previous.iter().enumerate() {
            if let Some(&found) = current.get(&(item.rule, item.id)) {
                self.add(index, found);
            }
        }
    }

    /// Connects items of the same rule with common input events. The items with the most
    /// common events are connected first, and then the earliest items.
    pub(super) fn connect_common(&mut self, steps: &mut Steps) -> Result<(), DiffError> {
        let (previous, current) = self.open();
        let mut holders: HashMap<(&str, u32), Vec<usize>> = HashMap::new();
        for index in previous {
            let item = self.previous[index];
            for &event in item.inputs {
                holders.entry((item.rule, event)).or_default().push(index);
            }
        }
        let ranks = [self.previous, self.current].map(ranks);
        let mut found = Vec::new();
        for index in current {
            let item = self.current[index];
            let mut common: HashMap<usize, u32> = HashMap::new();
            for &event in item.inputs {
                let Some(holders) = holders.get(&(item.rule, event)) else {
                    continue;
                };
                steps.take(holders.len())?;
                for &holder in holders {
                    *common.entry(holder).or_default() += 1;
                }
            }
            found.extend(common.into_iter().map(|(other, count)| {
                let has_other_id = self.previous[other].id != item.id;
                let [previous, current] = [ranks[0].of[other], ranks[1].of[index]];
                (Reverse(count), has_other_id, previous, current)
            }));
        }
        found.sort_unstable();
        for (_, _, previous, current) in found {
            self.add(
                ranks[0].indexes[previous as usize],
                ranks[1].indexes[current as usize],
            );
        }
        Ok(())
    }

    /// Connects items of the same rule and entity if one of `results` contains input events of
    /// both. The results with the fewest input events are evaluated first.
    pub(super) fn connect_through(
        &mut self,
        results: &[Vec<u32>],
        steps: &mut Steps,
    ) -> Result<(), DiffError> {
        let (previous, current) = self.open();
        if previous.is_empty() || current.is_empty() {
            return Ok(());
        }
        let previous = holders(self.previous, &previous);
        let current = holders(self.current, &current);
        let mut results: Vec<&[u32]> = results.iter().map(Vec::as_slice).collect();
        results.sort_by_key(|inputs| inputs.len());
        for inputs in results.into_iter().filter(|inputs| inputs.len() > 1) {
            let mut found: BTreeMap<(&str, &str), [Vec<usize>; 2]> = BTreeMap::new();
            for (side, (items, holders)) in [(self.previous, &previous), (self.current, &current)]
                .into_iter()
                .enumerate()
            {
                for &index in inputs
                    .iter()
                    .filter_map(|event| holders.get(event))
                    .flatten()
                {
                    steps.take(1)?;
                    let is_open = match side {
                        0 => self.of[index].is_none(),
                        _ => self.is_shared || !self.is_used[index],
                    };
                    if is_open {
                        let item = items[index];
                        found.entry((item.rule, item.entity)).or_default()[side].push(index);
                    }
                }
            }
            for [mut previous, mut current] in found.into_values() {
                for (items, indexes) in
                    [(self.previous, &mut previous), (self.current, &mut current)]
                {
                    indexes.sort_unstable_by_key(|&index| (items[index].at, index));
                    indexes.dedup();
                }
                if self.is_shared {
                    current.truncate(1);
                    current = current.repeat(previous.len());
                }
                for (previous, current) in previous.into_iter().zip(current) {
                    self.add(previous, current);
                }
            }
        }
        Ok(())
    }
}

/// The order of items by time.
struct Ranks {
    of: Vec<u32>,
    indexes: Vec<usize>,
}

fn ranks(items: &[Item<'_>]) -> Ranks {
    let mut indexes: Vec<usize> = (0..items.len()).collect();
    indexes.sort_by_key(|&index| items[index].at);
    let mut of = vec![0; items.len()];
    for (rank, &index) in (0..).zip(&indexes) {
        of[index] = rank;
    }
    Ranks { of, indexes }
}

/// Returns the items for each input event.
fn holders(items: &[Item<'_>], indexes: &[usize]) -> HashMap<u32, Vec<usize>> {
    let mut holders: HashMap<u32, Vec<usize>> = HashMap::new();
    for &index in indexes {
        for &event in items[index].inputs {
            holders.entry(event).or_default().push(index);
        }
    }
    holders
}
