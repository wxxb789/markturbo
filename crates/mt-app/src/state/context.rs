//! The Effective Agent Context panel: resolving, refreshing and closing it.

use super::*;

impl AppState {
    pub(super) fn reset_context(&self) {
        self.context_generation
            .set(self.context_generation.get().wrapping_add(1));
        self.context_busy.set(false);
        self.context_resolved.set(None);
        self.context_selected.set(Vec::new());
        self.context_error.set(None);
        self.harness_skills.set(Vec::new());
        self.harness_instructions.set(Vec::new());
    }

    pub fn toggle_context(&self) {
        let open = !self.context_open.get();
        self.context_open.set(open);
        if open {
            self.close_review();
            self.refresh_context();
        }
    }

    pub fn close_context(&self) {
        self.context_open.set(false);
    }

    /// Resolve the local Effective Agent Context chain for the active document.
    pub fn refresh_context(&self) {
        let Some(root) = self.root.get() else {
            self.context_error
                .set(Some(SharedString::from("Open a folder first.")));
            return;
        };
        let target = self
            .active_tab()
            .map(|tab| tab.path)
            .unwrap_or_else(|| root.clone());
        let cwd = target
            .parent()
            .filter(|parent| parent.starts_with(&root))
            .map(Path::to_path_buf)
            .unwrap_or_else(|| root.clone());
        let codex_home_env = std::env::var_os("CODEX_HOME").filter(|value| !value.is_empty());
        let codex_home_override = codex_home_env.is_some();
        let codex_home = codex_home_env
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
            .unwrap_or_default();
        let scan_root = root.clone();
        let input = ContextInput {
            workspace: root,
            target,
            cwd,
            profile_id: CODEX_PROFILE_ID.to_owned(),
            codex_home,
            codex_home_override,
            fallback_filenames: Vec::new(),
            project_doc_max_bytes: 32_768,
            project_root_markers: vec![".git".to_owned()],
            project_trust: ProjectTrust::Unspecified,
        };
        let generation = self.context_generation.get().wrapping_add(1);
        self.context_generation.set(generation);
        self.context_busy.set(true);
        self.context_error.set(None);
        let state = self.clone();
        self.spawn_task(async move {
            let scanned = blocking(move || {
                let skills = skill::discover_with(&scan_root, Discovery::WORKSPACE);
                let instructions = instruction::discover(&scan_root);
                (resolve(&input, &skills), skills, instructions)
            })
            .await;
            if state.context_generation.get() != generation {
                return;
            }
            state.context_busy.set(false);
            match scanned {
                Ok((resolved, skills, instructions)) => {
                    let retained = state.context_selected.get();
                    let previous = state.context_resolved.get().map(|resolved| {
                        retained
                            .into_iter()
                            .filter_map(|index| resolved.sources.get(index).cloned())
                            .flat_map(|source| {
                                [Some(source.path), source.physical_path]
                                    .into_iter()
                                    .flatten()
                            })
                            .collect::<Vec<_>>()
                    });
                    let selected = match previous {
                        Some(previous) => resolved
                            .sources
                            .iter()
                            .enumerate()
                            .filter(|(_, source)| {
                                previous.iter().any(|path| {
                                    *path == source.path
                                        || source.physical_path.as_deref() == Some(path)
                                })
                            })
                            .map(|(index, _)| index)
                            .collect(),
                        None => Vec::new(),
                    };
                    state.context_selected.set(selected);
                    state.context_resolved.set(Some(resolved));
                    state.harness_skills.set(skills);
                    state.harness_instructions.set(instructions);
                }
                Err(error) => {
                    let language = state.settings.get().language;
                    state
                        .context_error
                        .set(Some(SharedString::from(match language {
                            Language::English => format!("Context resolution failed ({error})."),
                            Language::Chinese => format!("上下文解析失败（{error}）。"),
                        })))
                }
            }
        });
    }

    pub fn toggle_context_source(&self, index: usize) {
        self.context_selected.update(|selected| {
            if let Some(position) = selected.iter().position(|selected| *selected == index) {
                selected.remove(position);
            } else {
                selected.push(index);
                selected.sort_unstable();
            }
        });
    }

    pub fn review_with_context(&self) {
        if self.review_busy_elsewhere.get_untracked() {
            self.notify_review_waiting();
            return;
        }
        self.context_open.set(false);
        self.start_review();
    }
}
