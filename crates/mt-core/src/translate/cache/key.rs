//! Unambiguous content addresses for cached translation blocks.
//!
//! Every field is length-prefixed so adjacent fields can never be reinterpreted:
//! provider `ab` with endpoint `c` and provider `a` with endpoint `bc` hash
//! differently. The fixed domain tag versions the whole layout, so a future
//! cache format starts from a clean namespace instead of colliding with v1.

use sha2::{Digest, Sha256};

use crate::model::ModelConfig;

const DOMAIN: &[u8] = b"markturbo.translation-cache.v1";

/// The non-secret translation identity a block's cache key is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheIdentity {
    provider: String,
    endpoint: String,
    model: String,
    target_language: String,
}

impl CacheIdentity {
    pub fn new(config: &ModelConfig, target_language: &str) -> Self {
        Self {
            provider: config.provider().key().to_owned(),
            endpoint: config.endpoint().normalized_identity(),
            model: config.model().to_owned(),
            target_language: target_language.trim().to_lowercase(),
        }
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn target_language(&self) -> &str {
        &self.target_language
    }

    /// The content address of one source block's translation.
    pub fn block_key(&self, source_block: &[u8]) -> [u8; 32] {
        derive_key(&[
            self.provider.as_bytes(),
            self.endpoint.as_bytes(),
            self.model.as_bytes(),
            self.target_language.as_bytes(),
            source_block,
        ])
    }
}

fn derive_key(fields: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update((DOMAIN.len() as u32).to_be_bytes());
    hasher.update(DOMAIN);
    for field in fields {
        hasher.update((field.len() as u32).to_be_bytes());
        hasher.update(field);
    }
    hasher.finalize().into()
}
