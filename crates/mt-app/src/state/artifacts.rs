//! Instruction and skill artifact inventory: workspace and user discovery.
//!
//! Workspace scans run off the UI thread under the latest-wins request ticket,
//! while global skill roots reuse the stamp-validated [`DiscoveryCache`].
//! Test builds enable no host global roots unless a test injects explicit
//! roots, so no test reads the developer's home directory.

use super::*;

/// Global discovery inputs: injected roots (hermetic tests) or the host
/// harness roots, plus whether global discovery runs at all.
#[derive(Default)]
pub(crate) struct ArtifactGlobalRoots {
    pub(crate) roots: Option<inventory::InventoryRoots>,
    pub(crate) include: bool,
}

impl AppState {
    /// Rebuild the artifact inventory for the current workspace and configured
    /// global roots. A newer request supersedes any scan still in flight.
    pub fn refresh_artifacts(&self) {
        let workspace = self.workspace_root_untracked();
        let (include_global, injected) = {
            let config = self.artifact_global.borrow();
            (config.include, config.roots.clone())
        };
        let mut roots = match &workspace {
            Some(root) => inventory::project_roots_for(root),
            None => inventory::InventoryRoots::default(),
        };
        if include_global {
            let global = injected.unwrap_or_else(inventory::host_global_roots);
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
        #[cfg(any(test, feature = "test-vault"))]
        let gate_path = workspace.clone();
        let state = self.clone();
        self.spawn_task(async move {
            #[cfg(any(test, feature = "test-vault"))]
            let dropped_path = gate_path.clone();
            let scanned = blocking(move || {
                #[cfg(any(test, feature = "test-vault"))]
                if let Some(path) = gate_path.as_deref() {
                    crate::test_vault::wait_for_artifact_scan(path);
                }
                let mut cache = cache;
                let inventory = inventory::discover_with_cache(&roots, false, &mut cache);
                (inventory, cache)
            })
            .await;
            if !state.artifact_request.accepts(ticket) {
                #[cfg(any(test, feature = "test-vault"))]
                if let Some(path) = dropped_path.as_deref() {
                    crate::test_vault::note_artifact_scan_dropped(path);
                }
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

    /// Inject explicit global roots for hermetic discovery tests.
    #[cfg(any(test, feature = "test-vault"))]
    pub fn set_artifact_global_roots(&self, roots: inventory::InventoryRoots) {
        {
            let mut config = self.artifact_global.borrow_mut();
            config.roots = Some(roots);
            config.include = true;
        }
        self.refresh_artifacts();
    }
}
