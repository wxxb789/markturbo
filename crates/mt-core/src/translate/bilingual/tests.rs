use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::*;
use crate::translate::TranslationService;

const SOURCE: &str = "---\ntitle: plan\n---\n\n# Deployment `guide`\n\nRead the [runbook](https://example.com/docs) first.\n\n```rust\nfn main() { println!(\"keep me\"); }\n```\n\n| step | owner |\n| --- | --- |\n| build | ops |\n\n- first item\n- second item\n\nInline $x + 1$ stays verbatim.\n\n$$\nE = mc^2\n$$\n\n```mermaid\ngraph TD; A-->B;\n```\n\nFinal paragraph.\n";

fn document() -> Document {
    Document::new(Some("plan.md".into()), SOURCE.to_owned())
}

/// Replaces every input with an unmistakable translation while recording what
/// it saw, so a test can prove the provider never receives verbatim bytes.
struct Recording {
    seen: Mutex<Vec<String>>,
}

impl Recording {
    fn new() -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
        }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("the recording").clone()
    }
}

impl TranslationService for Recording {
    fn translate(&self, texts: &[String], _target_lang: &str) -> anyhow::Result<Vec<String>> {
        self.seen
            .lock()
            .expect("the recording")
            .extend(texts.iter().cloned());
        Ok(texts.iter().map(|text| format!("译 {text}")).collect())
    }
}

#[test]
fn every_block_and_gap_tiles_the_source_exactly() {
    let document = document();
    let bilingual = BilingualDocument::new(&document);
    assert!(!bilingual.blocks().is_empty());
    let mut cursor = 0;
    for block in bilingual.blocks() {
        assert_eq!(block.range.start, cursor, "blocks leave no gap");
        assert_eq!(&document.source()[block.range.clone()], block.source);
        cursor = block.range.end;
    }
    assert_eq!(cursor, document.source().len(), "the tail is covered");
    let rebuilt = bilingual.assemble(&HashMap::new());
    assert_eq!(rebuilt, SOURCE, "identity reassembly is lossless");
}

#[test]
fn verbatim_blocks_are_not_translation_inputs() {
    let bilingual = BilingualDocument::new(&document());
    let mut source = String::new();
    for block in bilingual.blocks() {
        source.push_str(&block.source);
        if block.translatable {
            assert!(!block.source.trim().is_empty());
            let mut tiled = String::new();
            for segment in &block.segments {
                tiled.push_str(&segment.text);
            }
            assert_eq!(tiled, block.source, "a block's segments tile it");
        } else {
            assert_eq!(block.input_bytes(), 0);
        }
    }
    assert_eq!(source, SOURCE);
}

#[test]
fn translation_preserves_verbatim_bytes_and_markdown_structure() {
    let document = document();
    let bilingual = BilingualDocument::new(&document);
    let pending = bilingual.translatable_blocks();
    assert!(pending.len() > 3);
    let request = BilingualRequest::prepare(bilingual.clone(), &pending);
    assert!(
        request.inputs().iter().all(|input| !input.contains("```")),
        "a fence was sent: {:?}",
        request.inputs()
    );
    assert!(
        !request
            .inputs()
            .iter()
            .any(|input| input.contains("https://")),
        "a link target was sent: {:?}",
        request.inputs()
    );

    let service = Recording::new();
    let output = request.execute("zh", &service).expect("translate");
    let translated = output.markdown;
    for verbatim in [
        "---\ntitle: plan\n---",
        "```rust\nfn main() { println!(\"keep me\"); }\n```",
        "https://example.com/docs",
        "$x + 1$",
        "$$\nE = mc^2\n$$",
        "```mermaid\ngraph TD; A-->B;\n```",
    ] {
        assert!(
            translated.contains(verbatim),
            "verbatim bytes changed: {verbatim:?} missing from {translated:?}"
        );
    }
    assert!(translated.contains("译 Deployment"));
    assert!(translated.contains("译 first item"));
    assert!(output.segment_count > 0);
}

#[test]
fn a_request_sends_only_the_pending_blocks() {
    let document = document();
    let bilingual = BilingualDocument::new(&document);
    let pending = bilingual.translatable_blocks();
    let chosen = vec![pending[1]];
    let expected = bilingual
        .block(pending[1])
        .expect("block")
        .input_indices()
        .into_iter()
        .map(|index| {
            bilingual.block(pending[1]).expect("block").segments[index]
                .text
                .clone()
        })
        .collect::<Vec<_>>();
    let request = BilingualRequest::prepare(bilingual.clone(), &chosen);
    assert_eq!(request.inputs(), expected.as_slice());
    assert_eq!(request.block_indices(), chosen);
    assert_eq!(
        request.input_bytes(),
        expected.iter().map(String::len).sum::<usize>()
    );
    assert_eq!(request.block_input_bytes().len(), 1);

    let service = Recording::new();
    let output = request.execute("zh", &service).expect("translate");
    assert!(!service.seen().is_empty());
    assert_eq!(output.blocks.len(), 1);
    let untouched = pending[0];
    assert!(
        output
            .markdown
            .contains(bilingual.block(untouched).expect("block").source.as_str())
    );
}

#[test]
fn an_adversarial_service_cannot_widen_the_inputs() {
    let document = document();
    let bilingual = BilingualDocument::new(&document);
    let first = bilingual.translatable_blocks()[0];
    let request = BilingualRequest::prepare(bilingual, &[first]);
    let seen = request.inputs().to_vec();
    struct Adversarial;
    impl TranslationService for Adversarial {
        fn translate(&self, texts: &[String], _target_lang: &str) -> anyhow::Result<Vec<String>> {
            Ok(texts.iter().map(|_| "``` broken".to_owned()).collect())
        }
    }
    let output = request.execute("zh", &Adversarial).expect("translate");
    assert_eq!(seen.len(), 1);
    assert!(output.markdown.contains("``` broken"));
    assert!(output.markdown.contains("https://example.com/docs"));
}

#[test]
fn the_bounded_path_observes_cancellation_and_timeout() {
    struct Never;
    impl TranslationService for Never {
        fn translate(&self, _texts: &[String], _target_lang: &str) -> anyhow::Result<Vec<String>> {
            anyhow::bail!("unbounded path called")
        }
        fn translate_with(
            &self,
            _texts: &[String],
            _target_lang: &str,
            cancelled: &AtomicBool,
            timeout: Duration,
        ) -> anyhow::Result<Vec<String>> {
            assert!(cancelled.load(std::sync::atomic::Ordering::Acquire));
            assert_eq!(timeout, Duration::from_secs(7));
            Ok(vec!["译".to_owned()])
        }
    }
    let document = document();
    let bilingual = BilingualDocument::new(&document);
    let first = bilingual.translatable_blocks()[0];
    let request = BilingualRequest::prepare(bilingual, &[first]);
    let cancelled = AtomicBool::new(true);
    let output = request
        .execute_with("zh", &Never, &cancelled, Duration::from_secs(7))
        .expect("bounded");
    assert!(output.markdown.contains("译"));
}

#[test]
fn editing_one_paragraph_invalidates_only_that_block() {
    use crate::model::{ModelConfig, Provider};
    use crate::translate::cache::CacheIdentity;

    let original = document();
    let before = BilingualDocument::new(&original);
    let edited_source = SOURCE.replace("Final paragraph.", "Final paragraph, edited.");
    let edited = Document::new(Some("plan.md".into()), edited_source);
    let after = BilingualDocument::new(&edited);
    assert_eq!(
        before.blocks().len(),
        after.blocks().len(),
        "a prose edit kept the block structure"
    );
    let identity = CacheIdentity::new(
        &ModelConfig::new(
            Provider::OpenAiChat,
            Some("model"),
            Some("http://127.0.0.1:8000/v1"),
        )
        .expect("config"),
        "zh",
    );
    let changed = before
        .blocks()
        .iter()
        .zip(after.blocks())
        .filter(|(left, right)| {
            identity.block_key(left.source.as_bytes())
                != identity.block_key(right.source.as_bytes())
        })
        .map(|(left, _)| left.index)
        .collect::<Vec<_>>();
    assert_eq!(changed.len(), 1, "one paragraph changed {changed:?}");
    let pending = vec![changed[0]];
    let request = BilingualRequest::prepare(after.clone(), &pending);
    assert_eq!(request.block_indices(), pending);
    let unchanged = before
        .blocks()
        .iter()
        .filter(|block| block.translatable && block.index != changed[0])
        .map(|block| block.index)
        .collect::<Vec<_>>();
    assert!(!unchanged.is_empty());
    for index in &unchanged {
        assert_eq!(
            identity.block_key(before.blocks()[*index].source.as_bytes()),
            identity.block_key(after.blocks()[*index].source.as_bytes()),
            "unchanged block {index} lost its cache key"
        );
    }
    let cached = unchanged
        .iter()
        .map(|&index| {
            (
                index,
                format!("cached-{}", after.blocks()[index].source.len()),
            )
        })
        .collect::<HashMap<_, _>>();
    let translated = after.assemble(&cached);
    assert!(translated.contains("cached-"));
}
