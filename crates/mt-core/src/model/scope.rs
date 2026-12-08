use std::fmt;
use std::sync::Arc;

use super::agent_skill::AgentSkillInventory;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutboundScopeKind {
    Selection,
    Block,
    Document,
    DocumentWithEffectiveAgentContext,
    AgentSkillPackage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OutboundScopeDetails {
    Selection {
        byte_size: u64,
    },
    Block {
        byte_size: u64,
    },
    Document {
        byte_size: u64,
    },
    DocumentWithEffectiveAgentContext {
        document_byte_size: u64,
        sources: Vec<String>,
        canonical_source_digest: Option<[u8; 32]>,
    },
    AgentSkillPackage {
        inventory: AgentSkillInventory,
        effective_context_sources: Vec<String>,
        canonical_source_digest: Option<[u8; 32]>,
    },
}

#[derive(Clone)]
pub(super) struct ScopeBinding(Arc<()>);

impl PartialEq for ScopeBinding {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ScopeBinding {}

/// Exact displayed content scope for one disclosure/request flow.
#[derive(Clone, PartialEq, Eq)]
pub struct OutboundScope {
    binding: ScopeBinding,
    details: OutboundScopeDetails,
}

impl OutboundScope {
    pub fn selection(byte_size: u64) -> Self {
        Self::new(OutboundScopeDetails::Selection { byte_size })
    }

    pub fn document(byte_size: u64) -> Self {
        Self::new(OutboundScopeDetails::Document { byte_size })
    }

    pub fn block(byte_size: u64) -> Self {
        Self::new(OutboundScopeDetails::Block { byte_size })
    }

    pub fn document_with_effective_agent_context<I, S>(
        document_byte_size: u64,
        sources: I,
    ) -> Result<Self, OutboundScopeError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let sources = normalize_effective_context_sources(sources)?;
        Ok(Self::new(
            OutboundScopeDetails::DocumentWithEffectiveAgentContext {
                document_byte_size,
                sources,
                canonical_source_digest: None,
            },
        ))
    }

    pub(super) fn agent_skill_package(inventory: AgentSkillInventory) -> Self {
        Self::new(OutboundScopeDetails::AgentSkillPackage {
            inventory,
            effective_context_sources: Vec::new(),
            canonical_source_digest: None,
        })
    }

    fn new(details: OutboundScopeDetails) -> Self {
        Self {
            binding: ScopeBinding(Arc::new(())),
            details,
        }
    }

    pub(super) fn scope_binding(&self) -> &ScopeBinding {
        &self.binding
    }

    /// Decorate an Agent Skill package scope with explicitly selected Review
    /// context sources and their frozen digest while keeping the same scope
    /// binding identity.
    pub(super) fn attach_skill_effective_context(
        &mut self,
        sources: Vec<String>,
        digest: [u8; 32],
    ) -> Result<(), OutboundScopeError> {
        let sources = normalize_effective_context_sources(sources)?;
        let OutboundScopeDetails::AgentSkillPackage {
            effective_context_sources,
            canonical_source_digest,
            ..
        } = &mut self.details
        else {
            unreachable!("Agent Skill requests own package scopes");
        };
        *effective_context_sources = sources;
        *canonical_source_digest = Some(digest);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn push_unbound_skill_context_source_for_test(&mut self, source: String) {
        if let OutboundScopeDetails::AgentSkillPackage {
            effective_context_sources,
            ..
        } = &mut self.details
        {
            effective_context_sources.push(source);
        }
    }

    pub const fn kind(&self) -> OutboundScopeKind {
        match self.details {
            OutboundScopeDetails::Selection { .. } => OutboundScopeKind::Selection,
            OutboundScopeDetails::Block { .. } => OutboundScopeKind::Block,
            OutboundScopeDetails::Document { .. } => OutboundScopeKind::Document,
            OutboundScopeDetails::DocumentWithEffectiveAgentContext { .. } => {
                OutboundScopeKind::DocumentWithEffectiveAgentContext
            }
            OutboundScopeDetails::AgentSkillPackage { .. } => OutboundScopeKind::AgentSkillPackage,
        }
    }

    pub const fn primary_content_byte_size(&self) -> u64 {
        match &self.details {
            OutboundScopeDetails::Selection { byte_size }
            | OutboundScopeDetails::Block { byte_size }
            | OutboundScopeDetails::Document { byte_size } => *byte_size,
            OutboundScopeDetails::DocumentWithEffectiveAgentContext {
                document_byte_size, ..
            } => *document_byte_size,
            OutboundScopeDetails::AgentSkillPackage { inventory, .. } => {
                inventory.total_byte_size()
            }
        }
    }

    pub fn effective_context_sources(&self) -> &[String] {
        match &self.details {
            OutboundScopeDetails::DocumentWithEffectiveAgentContext { sources, .. } => sources,
            OutboundScopeDetails::AgentSkillPackage {
                effective_context_sources,
                ..
            } => effective_context_sources,
            _ => &[],
        }
    }

    /// Only the frozen Review boundary can bind the displayed sources to the
    /// exact document and selected-context frames that will leave the device.
    pub(crate) fn bind_effective_context_request(mut self, digest: [u8; 32]) -> Self {
        if let OutboundScopeDetails::DocumentWithEffectiveAgentContext {
            canonical_source_digest,
            ..
        } = &mut self.details
        {
            *canonical_source_digest = Some(digest);
        }
        self
    }

    pub const fn review_request_digest(&self) -> Option<[u8; 32]> {
        match &self.details {
            OutboundScopeDetails::DocumentWithEffectiveAgentContext {
                canonical_source_digest,
                ..
            }
            | OutboundScopeDetails::AgentSkillPackage {
                canonical_source_digest,
                ..
            } => *canonical_source_digest,
            _ => None,
        }
    }

    pub fn agent_skill_inventory(&self) -> Option<&AgentSkillInventory> {
        match &self.details {
            OutboundScopeDetails::AgentSkillPackage { inventory, .. } => Some(inventory),
            _ => None,
        }
    }

    /// Named context alone grants no Review authority. Its exact selected
    /// projection must first be bound by the frozen Review request boundary.
    pub const fn permits_review(&self) -> bool {
        match &self.details {
            OutboundScopeDetails::DocumentWithEffectiveAgentContext {
                canonical_source_digest: None,
                ..
            } => false,
            OutboundScopeDetails::AgentSkillPackage {
                effective_context_sources,
                canonical_source_digest,
                ..
            } => effective_context_sources.is_empty() || canonical_source_digest.is_some(),
            _ => true,
        }
    }

    /// Goal 07 Revision may disclose only a document, selection, or frozen
    /// Agent Skill package. Blocks and Effective Agent Context are separate
    /// flows and cannot inherit Revision consent.
    pub const fn permits_revision(&self) -> bool {
        match &self.details {
            OutboundScopeDetails::Selection { .. } | OutboundScopeDetails::Document { .. } => true,
            OutboundScopeDetails::AgentSkillPackage {
                effective_context_sources,
                ..
            } => effective_context_sources.is_empty(),
            _ => false,
        }
    }
}

impl fmt::Debug for OutboundScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OutboundScope")
            .field("details", &self.details)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboundScopeError {
    MissingEffectiveContextSources,
    EmptyEffectiveContextSource,
}

impl fmt::Display for OutboundScopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutboundScopeError::MissingEffectiveContextSources => {
                formatter.write_str("effective-context scope must name at least one source")
            }
            OutboundScopeError::EmptyEffectiveContextSource => {
                formatter.write_str("effective-context source names cannot be empty")
            }
        }
    }
}

impl std::error::Error for OutboundScopeError {}

fn normalize_effective_context_sources<I, S>(sources: I) -> Result<Vec<String>, OutboundScopeError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut sources = sources
        .into_iter()
        .map(Into::into)
        .map(|source: String| source.trim().to_owned())
        .collect::<Vec<_>>();
    if sources.iter().any(String::is_empty) {
        return Err(OutboundScopeError::EmptyEffectiveContextSource);
    }
    sources.sort();
    sources.dedup();
    if sources.is_empty() {
        return Err(OutboundScopeError::MissingEffectiveContextSources);
    }
    Ok(sources)
}
