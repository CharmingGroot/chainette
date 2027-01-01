use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use chainette::Correlator;
use chainette_cli::files::{self, Paths};
use sha2::{Digest, Sha256};
use tokio::time::{MissedTickBehavior, interval_at};

use crate::arguments::Limits;

/// A valid rule set with its topology.
pub struct RuleSet {
    pub correlator: Correlator,
    /// The SHA-256 of the contents of all files.
    pub digest: String,
}

impl RuleSet {
    fn load(paths: &Paths, limits: Limits) -> Result<Self, String> {
        let loaded = files::load(paths)?;
        let mut hasher = Sha256::new();
        for text in &loaded.texts {
            hasher.update(text);
        }
        let mut digest = String::new();
        for byte in hasher.finalize() {
            let _ = write!(digest, "{byte:02x}");
        }
        Ok(Self {
            correlator: loaded
                .correlator
                .with_max_comparisons(limits.max_comparisons)
                .with_threads(limits.threads),
            digest,
        })
    }
}

struct Entry {
    paths: Paths,
    current: RwLock<Arc<RuleSet>>,
}

impl Entry {
    fn current(&self) -> Arc<RuleSet> {
        Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The rule sets by name.
pub struct RuleSets {
    entries: BTreeMap<String, Entry>,
    limits: Limits,
}

impl RuleSets {
    /// Reads all rule sets. The error contains the problems of all of them.
    pub fn load(paths: &BTreeMap<String, Paths>, limits: Limits) -> Result<Self, String> {
        let mut entries = BTreeMap::new();
        let mut errors = Vec::new();
        for (name, paths) in paths {
            match RuleSet::load(paths, limits) {
                Ok(rule_set) => {
                    let entry = Entry {
                        paths: paths.clone(),
                        current: RwLock::new(Arc::new(rule_set)),
                    };
                    entries.insert(name.clone(), entry);
                }
                Err(error) => errors.push(error),
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        Ok(Self { entries, limits })
    }

    pub fn get(&self, name: &str) -> Option<Arc<RuleSet>> {
        self.entries.get(name).map(Entry::current)
    }

    /// Replaces each rule set whose files have changed and are valid. `reported` contains the
    /// last error for each name, so that an error is printed once.
    fn update(&self, reported: &mut BTreeMap<String, String>) {
        for (name, entry) in &self.entries {
            match RuleSet::load(&entry.paths, self.limits) {
                Ok(rule_set) => {
                    reported.remove(name);
                    if rule_set.digest == entry.current().digest {
                        continue;
                    }
                    let digest = rule_set.digest.clone();
                    *entry
                        .current
                        .write()
                        .unwrap_or_else(PoisonError::into_inner) = Arc::new(rule_set);
                    eprintln!("rules `{name}` replaced: {digest}");
                }
                Err(error) => {
                    if reported.get(name) != Some(&error) {
                        eprintln!("rules `{name}` not replaced:\n{error}");
                        reported.insert(name.clone(), error);
                    }
                }
            }
        }
    }
}

/// Reads the files at this interval.
pub async fn reload(rule_sets: Arc<RuleSets>, interval: Duration) {
    let mut ticks = interval_at(tokio::time::Instant::now() + interval, interval);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut reported = BTreeMap::new();
    loop {
        ticks.tick().await;
        let rule_sets = Arc::clone(&rule_sets);
        let update = tokio::task::spawn_blocking(move || {
            rule_sets.update(&mut reported);
            reported
        });
        reported = update.await.unwrap_or_default();
    }
}
