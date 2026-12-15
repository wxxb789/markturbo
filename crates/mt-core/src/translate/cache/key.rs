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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ModelConfig, Provider};

    fn identity(endpoint: Option<&str>, model: &str) -> CacheIdentity {
        let config = ModelConfig::new(Provider::OpenAiChat, Some(model), endpoint).expect("config");
        CacheIdentity::new(&config, "zh")
    }

    fn key(identity: &CacheIdentity, block: &str) -> [u8; 32] {
        identity.block_key(block.as_bytes())
    }

    #[test]
    fn the_same_block_and_identity_hash_to_the_same_key() {
        let first = identity(Some("http://127.0.0.1:8000/v1"), "model-a");
        let second = identity(Some("http://127.0.0.1:8000/v1/"), "model-a");
        assert_eq!(key(&first, "# Title"), key(&second, "# Title"));
    }

    #[test]
    fn switching_the_endpoint_or_model_isolates_the_key() {
        let base = identity(Some("http://127.0.0.1:8000/v1"), "model-a");
        let other_endpoint = identity(Some("http://127.0.0.1:8001/v1"), "model-a");
        let other_model = identity(Some("http://127.0.0.1:8000/v1"), "model-b");
        let block = "# Title\n";
        assert_ne!(key(&base, block), key(&other_endpoint, block));
        assert_ne!(key(&base, block), key(&other_model, block));
    }

    #[test]
    fn a_different_block_isolates_the_key() {
        let identity = identity(Some("http://127.0.0.1:8000/v1"), "model-a");
        assert_ne!(key(&identity, "one"), key(&identity, "two"));
        assert_ne!(key(&identity, "one"), key(&identity, "one "));
    }

    #[test]
    fn target_language_isolates_the_key() {
        let config = ModelConfig::new(Provider::OpenAiChat, Some("model-a"), None).expect("config");
        let chinese = CacheIdentity::new(&config, "zh");
        let japanese = CacheIdentity::new(&config, " ja ");
        assert_ne!(key(&chinese, "hello"), key(&japanese, "hello"));
    }

    #[test]
    fn adjacent_fields_cannot_be_reinterpreted() {
        let first = derive_key(&[b"ab", b"c"]);
        let second = derive_key(&[b"a", b"bc"]);
        assert_ne!(first, second);
        assert_ne!(first, derive_key(&[b"abc"]));
        assert_ne!(first, derive_key(&[b"ab", b"c", b""]));
    }
}
