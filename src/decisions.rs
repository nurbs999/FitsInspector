//! Keep / Reject decisions and applying them on disk.
//!
//! A decision only lives in memory until the user clicks *Apply*. Applying renames every frame whose
//! decision differs from its on-disk state: rejected frames get the `BAD_` prefix, kept frames lose it.
//! Files already named `BAD_…` start out as Reject (they already match the disk, so nothing is pending).
use crate::tf;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::types::{has_bad_prefix, BAD_PREFIX};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    Keep,
    Reject,
}

fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// The decision encoded on disk by the file name.
pub fn disk_decision(path: &Path) -> Decision {
    if has_bad_prefix(file_name(path)) {
        Decision::Reject
    } else {
        Decision::Keep
    }
}

/// Where `path` has to live on disk to encode `decision`.
pub fn target_path(path: &Path, decision: Decision) -> PathBuf {
    let name = file_name(path);
    let new_name = match (decision, has_bad_prefix(name)) {
        (Decision::Reject, false) => format!("{}{}", BAD_PREFIX, name),
        (Decision::Keep, true) => name[BAD_PREFIX.len()..].to_string(),
        _ => return path.to_path_buf(),
    };
    path.with_file_name(new_name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    pub from: PathBuf,
    pub to: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct ApplyOutcome {
    pub done: Vec<Rename>,
    pub failed: Vec<(Rename, String)>,
}

/// In-memory decisions. Only decisions that differ from the disk state are stored.
#[derive(Debug, Clone, Default)]
pub struct Decisions {
    overrides: HashMap<PathBuf, Decision>,
}

impl Decisions {
    pub fn get(&self, path: &Path) -> Decision {
        self.overrides.get(path).copied().unwrap_or_else(|| disk_decision(path))
    }

    pub fn set(&mut self, path: &Path, decision: Decision) {
        if decision == disk_decision(path) {
            self.overrides.remove(path);
        } else {
            self.overrides.insert(path.to_path_buf(), decision);
        }
    }

    pub fn is_pending(&self, path: &Path) -> bool {
        self.overrides.contains_key(path)
    }

    pub fn pending_count(&self) -> usize {
        self.overrides.len()
    }

    /// Renames needed to bring the disk in line with the decisions, in a stable order.
    pub fn pending_renames(&self) -> Vec<Rename> {
        let mut plans: Vec<Rename> = self
            .overrides
            .iter()
            .map(|(p, d)| Rename { from: p.clone(), to: target_path(p, *d) })
            .collect();
        plans.sort_by(|a, b| a.from.cmp(&b.from));
        plans
    }

    /// Re-keys a decision after the file was renamed by something other than `apply`.
    pub fn rename_path(&mut self, old: &Path, new: &Path) {
        if let Some(d) = self.overrides.remove(old) {
            self.set(new, d);
        }
    }

    pub fn clear(&mut self) {
        self.overrides.clear();
    }
}

/// Performs the renames. A rename whose target already exists is not attempted.
pub fn execute_renames(plans: &[Rename]) -> ApplyOutcome {
    let mut outcome = ApplyOutcome::default();
    for plan in plans {
        if plan.to.exists() {
            outcome.failed.push((plan.clone(), tf!("'{}' already exists", plan.to.display())));
            continue;
        }
        match std::fs::rename(&plan.from, &plan.to) {
            Ok(()) => outcome.done.push(plan.clone()),
            Err(e) => outcome.failed.push((plan.clone(), e.to_string())),
        }
    }
    outcome
}

/// Reverses renames done by [`execute_renames`] (in reverse order).
pub fn undo_renames(done: &[Rename]) -> ApplyOutcome {
    let reversed: Vec<Rename> = done
        .iter()
        .rev()
        .map(|r| Rename { from: r.to.clone(), to: r.from.clone() })
        .collect();
    execute_renames(&reversed)
}
