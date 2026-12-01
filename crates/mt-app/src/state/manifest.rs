//! Outbound manifest projection: pure functions from a bound request, its
//! display roots and the resolved Effective Agent Context to the items one
//! consent card discloses. The output is byte-identical to the rows the card
//! showed before this module existed; only the inputs are explicit now, so the
//! projection is unit-testable without a Headless mount.

use super::*;

/// The values a manifest projection reads from application state: where a
/// path is displayed from, and which Effective Agent Context is resolved and
/// selected. Borrowed, so a projection clones nothing it does not emit.
pub(crate) struct ManifestSources<'a> {
    pub(crate) root: Option<&'a Path>,
    pub(crate) home: Option<&'a Path>,
    pub(crate) context: Option<&'a ResolvedContext>,
    pub(crate) selected: &'a [usize],
}

impl ManifestSources<'_> {
    /// A path as a manifest row shows it: relative to the workspace root
    /// when it is inside it, shortened under the home directory, else
    /// itself.
    pub(crate) fn display_path(&self, path: &Path) -> String {
        let slash = |path: &Path| path.to_string_lossy().replace('\\', "/");
        if let Some(root) = self.root
            && let Ok(relative) = path.strip_prefix(root)
        {
            return slash(relative);
        }
        if let Some(home) = self.home
            && let Ok(relative) = path.strip_prefix(home)
        {
            return format!("~/{}", slash(relative));
        }
        slash(path)
    }

    /// The resolved Effective Agent Context sources that are not in the
    /// scope: what stays behind, for the consent card's `Stays here`. With
    /// the context left out of the binding, every resolved source stays, the
    /// selected ones included.
    pub(crate) fn excluded_sources(
        &self,
        target: &Path,
        context_included: bool,
    ) -> Vec<OutboundItem> {
        let Some(context) = self.context else {
            return Vec::new();
        };
        if context.input.target != target {
            return Vec::new();
        }
        context
            .sources
            .iter()
            .enumerate()
            .filter(|(index, _)| !context_included || !self.selected.contains(index))
            .map(|(_, source)| OutboundItem {
                origin: OutboundOrigin::ExcludedSource,
                path: Some(self.display_path(&source.path)),
                reason: None,
                bytes: u64::try_from(source.included_bytes).unwrap_or(u64::MAX),
                content_leaves: false,
            })
            .collect()
    }

    /// What one bound Review discloses: the document and its named sources,
    /// or every file of the Agent Skill package, plus the items that stay.
    pub(crate) fn review_manifest(
        &self,
        bound: &PreparedDocumentReviewRequest,
        path: Option<&Path>,
        excluded: Vec<OutboundItem>,
    ) -> OutboundConsent {
        let disclosure = bound.disclosure().clone();
        let (items, mut stays) = self.scope_items(bound.request(), disclosure.scope(), path);
        stays.extend(excluded);
        OutboundConsent {
            disclosure,
            items,
            stays,
        }
    }

    /// What one bound Revision discloses: the reviewed document, the Review
    /// it builds on and the answers it carries.
    pub(crate) fn revision_manifest(
        &self,
        bound: &PreparedRevisionRequest,
        path: Option<&Path>,
    ) -> OutboundConsent {
        let disclosure = bound.disclosure().clone();
        // A Revision of an Agent Skill package resends the whole package; an
        // ordinary one resends the document the Review covered.
        let items = match disclosure.scope().kind() {
            OutboundScopeKind::AgentSkillPackage => {
                self.scope_items(bound.request(), disclosure.scope(), path)
                    .0
            }
            _ => vec![OutboundItem {
                origin: OutboundOrigin::Document,
                path: path.map(|path| self.display_path(path)),
                reason: None,
                bytes: disclosure.scope().primary_content_byte_size(),
                content_leaves: true,
            }],
        };
        self.with_revision_transport_items(items, &disclosure)
    }

    /// What one bound Translation discloses: the document it reads.
    pub(crate) fn translation_manifest(
        &self,
        bound: &PreparedTranslationRequest,
        path: &Path,
    ) -> OutboundConsent {
        let disclosure = bound.disclosure().clone();
        OutboundConsent {
            items: vec![OutboundItem {
                origin: OutboundOrigin::Document,
                path: Some(self.display_path(path)),
                reason: None,
                bytes: disclosure.scope().primary_content_byte_size(),
                content_leaves: true,
            }],
            stays: Vec::new(),
            disclosure,
        }
    }

    fn with_revision_transport_items(
        &self,
        mut items: Vec<OutboundItem>,
        disclosure: &ModelRequestDisclosure,
    ) -> OutboundConsent {
        if let Some(details) = disclosure.revision_details() {
            items.push(OutboundItem {
                origin: OutboundOrigin::ReviewContext,
                path: None,
                reason: None,
                bytes: details.review_context_bytes(),
                content_leaves: true,
            });
            items.push(OutboundItem {
                origin: OutboundOrigin::Answers,
                path: None,
                reason: None,
                bytes: details.answers_bytes(),
                content_leaves: true,
            });
        }
        OutboundConsent {
            disclosure: disclosure.clone(),
            items,
            stays: Vec::new(),
        }
    }

    /// What one bound scope discloses: the document and its named sources, or
    /// every file of an Agent Skill package — plus the items that stay.
    fn scope_items(
        &self,
        request: &ReviewRequest,
        scope: &OutboundScope,
        path: Option<&Path>,
    ) -> (Vec<OutboundItem>, Vec<OutboundItem>) {
        let mut items = Vec::new();
        let mut stays = Vec::new();
        if scope.kind() == OutboundScopeKind::AgentSkillPackage {
            let inventory = scope
                .agent_skill_inventory()
                .expect("an Agent Skill scope owns an inventory");
            let package = request.source.package();
            for file in inventory.files() {
                // A binary entry whose raw bytes were not explicitly selected
                // leaves as path, size and hash only.
                let content_leaves = package
                    .and_then(|package| {
                        package
                            .files()
                            .iter()
                            .find(|entry| entry.path == file.normalized_relative_path())
                    })
                    .is_none_or(|entry| {
                        matches!(
                            entry.payload,
                            SkillFilePayload::Utf8 { .. } | SkillFilePayload::RawBinary { .. }
                        )
                    });
                items.push(OutboundItem {
                    origin: OutboundOrigin::PackageFile,
                    path: Some(file.normalized_relative_path().to_owned()),
                    reason: Some(file.inclusion_reason().to_owned()),
                    bytes: file.byte_size(),
                    content_leaves,
                });
            }
            if let Some(package) = package {
                stays.extend(package.omissions().iter().map(|omission| OutboundItem {
                    origin: OutboundOrigin::Omission,
                    path: Some(omission.path.clone()),
                    reason: Some(omission.reason.clone()),
                    bytes: 0,
                    content_leaves: false,
                }));
            }
            // A package reviewed with Effective Agent Context leaves those
            // sources too: they are named beside its files.
            items.extend(self.context_items(request.effective_agent_context.as_ref()));
        } else {
            if let Some(path) = path {
                items.push(OutboundItem {
                    origin: if scope.kind() == OutboundScopeKind::Selection {
                        OutboundOrigin::Selection
                    } else {
                        OutboundOrigin::Document
                    },
                    path: Some(self.display_path(path)),
                    reason: None,
                    bytes: scope.primary_content_byte_size(),
                    content_leaves: true,
                });
            }
            items.extend(self.context_items(request.effective_agent_context.as_ref()));
        }
        (items, stays)
    }

    /// The named Effective Agent Context sources of a binding, in order.
    /// Aliases of one content are counted once, on the first occurrence that
    /// carries it.
    fn context_items(&self, context: Option<&SelectedContext>) -> Vec<OutboundItem> {
        let Some(context) = context else {
            return Vec::new();
        };
        let mut counted: Vec<usize> = Vec::new();
        context
            .sources()
            .iter()
            .map(|source| {
                let occurrence = source.occurrence();
                let first = occurrence.content_index.is_some_and(|index| {
                    if counted.contains(&index) {
                        false
                    } else {
                        counted.push(index);
                        true
                    }
                });
                OutboundItem {
                    origin: OutboundOrigin::NamedSource,
                    path: Some(self.display_path(&occurrence.path)),
                    reason: None,
                    bytes: if first {
                        u64::try_from(occurrence.included_bytes).unwrap_or(u64::MAX)
                    } else {
                        0
                    },
                    content_leaves: true,
                }
            })
            .collect()
    }
}

impl AppState {
    /// Run `f` over the borrowed values a manifest projection reads.
    pub(super) fn manifest_sources<R>(&self, f: impl FnOnce(&ManifestSources<'_>) -> R) -> R {
        self.root.with_untracked(|root| {
            self.context_resolved.with_untracked(|context| {
                self.context_selected.with_untracked(|selected| {
                    let home = dirs::home_dir();
                    let sources = ManifestSources {
                        root: root.as_deref(),
                        home: home.as_deref(),
                        context: context.as_ref(),
                        selected,
                    };
                    f(&sources)
                })
            })
        })
    }
}
