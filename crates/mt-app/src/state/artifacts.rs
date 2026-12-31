//! Instruction and skill artifact inventory: workspace and user discovery.
//!
//! Workspace scans run off the UI thread under the latest-wins request ticket,
//! while global skill roots reuse the stamp-validated [`DiscoveryCache`].
//! Test builds enable no host global roots, so no test reads the developer's
//! home directory.

use super::*;

/// Whether discovery of the host harness roots runs at all.
#[derive(Default)]
pub(crate) struct ArtifactGlobalRoots {
    pub(crate) include: bool,
}

impl AppState {
    /// Rebuild the artifact inventory for the current workspace and configured
    /// global roots. A newer request supersedes any scan still in flight.
    pub fn refresh_artifacts(&self) {
        let workspace = self.workspace_root_untracked();
        let include_global = self.artifact_global.borrow().include;
        let mut roots = match &workspace {
            Some(root) => inventory::project_roots_for(root),
            None => inventory::InventoryRoots::default(),
        };
        if include_global {
            let global = inventory::host_global_roots();
            roots.instruction_global = global.instruction_global;
            roots.skill_global = global.skill_global;
        }
        if roots.instruction_project.is_empty()
            && roots.skill_project.is_empty()
            && roots.instruction_global.is_empty()
            && roots.skill_global.is_empty()
        {
            self.artifact_request.supersede();
            self.artifacts.set(Vec::new());
            return;
        }
        let ticket = self.artifact_request.begin();
        let cache = self.artifact_cache.borrow().clone();
        let state = self.clone();
        self.spawn_task(async move {
            let scanned = blocking(move || {
                let mut cache = cache;
                let inventory = inventory::discover_with_cache(&roots, false, &mut cache);
                (inventory, cache)
            })
            .await;
            if !state.artifact_request.accepts(ticket) {
                return;
            }
            if let Ok((inventory, cache)) = scanned {
                *state.artifact_cache.borrow_mut() = cache;
                state.artifacts.set(inventory.entries);
            }
        });
    }

    /// Invalidate any in-flight artifact scan when a newer workspace open
    /// begins; its eventually returning result commits nothing.
    pub(super) fn invalidate_artifacts(&self) {
        self.artifact_request.supersede();
    }
}
