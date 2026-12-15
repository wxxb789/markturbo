//! Block-aligned bilingual translation.
//!
//! A [`BilingualDocument`] pairs every top-level document block with the exact
//! source bytes it covers. Verbatim-only blocks (code, math, diagrams, HTML,
//! MDX, frontmatter and the whitespace between blocks) need no model call and
//! pass through byte-identically. Prose blocks carry the same lossless
//! [`Segment`] tiling as whole-document translation, so an adversarial provider
//! cannot corrupt link targets, inline code, or Markdown structure.
//!
//! [`BilingualRequest`] freezes only the uncached blocks' prose inputs. A
//! caller merges the cached block values with the provider output and
//! [`BilingualDocument::assemble`] rebuilds both panes from the same spans.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::document::doc::Document;
use crate::translate::{
    Segment, TRANSLATION_REQUEST_TIMEOUT, TranslationService, segment_is_input, segment_range,
};

/// One top-level block, or one verbatim gap between blocks, of a bilingual
/// document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BilingualBlock {
    /// Stable zero-based position in the document.
    pub index: usize,
    /// Absolute byte range in the source.
    pub range: std::ops::Range<usize>,
    /// The exact source slice for this block.
    pub source: String,
    /// The block's segment tiling, in source order.
    pub segments: Vec<Segment>,
    /// Whether any segment is an outbound translation input.
    pub translatable: bool,
}

impl BilingualBlock {
    /// The indices of the segments that enter a translation request.
    pub fn input_indices(&self) -> Vec<usize> {
        self.segments
            .iter()
            .enumerate()
            .filter(|(_, segment)| segment_is_input(segment))
            .map(|(index, _)| index)
            .collect()
    }

    /// The exact outbound prose bytes of this block, excluding verbatim
    /// Markdown, code, math, frontmatter and link targets.
    pub fn input_bytes(&self) -> usize {
        self.input_indices()
            .into_iter()
            .map(|index| self.segments[index].text.len())
            .sum()
    }

    /// This block's Markdown with the given prose replacements applied.
    ///
    /// `translations[i]` belongs to the block's `i`-th input segment, in
    /// [`Self::input_indices`] order.
    pub fn translated_markdown(&self, translations: &[String]) -> String {
        let input_indices = self.input_indices();
        let replacements = input_indices
            .iter()
            .copied()
            .zip(translations.iter().cloned())
            .collect::<HashMap<_, _>>();
        let mut out = String::with_capacity(self.source.len());
        for (index, segment) in self.segments.iter().enumerate() {
            match replacements.get(&index) {
                Some(translated) => {
                    out.push_str(&preserve_whitespace(&segment.text, translated));
                }
                None => out.push_str(&segment.text),
            }
        }
        out
    }
}

/// One document, split into aligned source and translation blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BilingualDocument {
    source: String,
    blocks: Vec<BilingualBlock>,
}

impl BilingualDocument {
    /// Split `doc` at its top-level block spans.
    ///
    /// Blocks and the gaps between them tile the entire source, including YAML
    /// frontmatter, blank lines and trailing text.
    pub fn new(doc: &Document) -> Self {
        let source = doc.source();
        let mut blocks = Vec::new();
        let mut cursor = 0;
        for block in doc.blocks() {
            let start = block.range.start.min(source.len());
            let end = block.range.end.min(source.len());
            if start > cursor && source.is_char_boundary(cursor) && source.is_char_boundary(start) {
                push_gap(&mut blocks, source, cursor..start);
            }
            if start < end && source.is_char_boundary(start) && source.is_char_boundary(end) {
                push_block(&mut blocks, doc, start..end);
            }
            cursor = cursor.max(end);
        }
        if cursor < source.len() && source.is_char_boundary(cursor) {
            push_gap(&mut blocks, source, cursor..source.len());
        }
        Self {
            source: source.to_owned(),
            blocks,
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn blocks(&self) -> &[BilingualBlock] {
        &self.blocks
    }

    /// The blocks that require model translation.
    pub fn translatable_blocks(&self) -> Vec<usize> {
        self.blocks
            .iter()
            .filter(|block| block.translatable)
            .map(|block| block.index)
            .collect()
    }

    pub fn block(&self, index: usize) -> Option<&BilingualBlock> {
        self.blocks.get(index)
    }

    /// Rebuild the whole translated Markdown: `translated` holds the final
    /// Markdown of the blocks that were translated or served from cache.
    pub fn assemble(&self, translated: &HashMap<usize, String>) -> String {
        let mut out = String::with_capacity(self.source.len());
        for block in &self.blocks {
            match translated.get(&block.index) {
                Some(markdown) => out.push_str(markdown),
                None => out.push_str(&block.source),
            }
        }
        out
    }
}

/// One frozen bilingual request: only the uncached blocks' prose inputs.
pub struct BilingualRequest {
    document: BilingualDocument,
    pending: Vec<PendingBlock>,
    inputs: Vec<String>,
}

struct PendingBlock {
    index: usize,
    /// `(segment index, input ordinal)` for each outbound segment.
    links: Vec<(usize, usize)>,
}

impl BilingualRequest {
    /// Freeze `pending_blocks` (block indices, in any order) for one request.
    pub fn prepare(document: BilingualDocument, pending_blocks: &[usize]) -> Self {
        let mut pending = Vec::new();
        let mut inputs = Vec::new();
        let mut ordered = pending_blocks.to_vec();
        ordered.sort_unstable();
        ordered.dedup();
        for index in ordered {
            let Some(block) = document.block(index) else {
                continue;
            };
            let links = block
                .input_indices()
                .into_iter()
                .map(|segment| {
                    let ordinal = inputs.len();
                    inputs.push(block.segments[segment].text.clone());
                    (segment, ordinal)
                })
                .collect::<Vec<_>>();
            if !links.is_empty() {
                pending.push(PendingBlock { index, links });
            }
        }
        Self {
            document,
            pending,
            inputs,
        }
    }

    pub fn document(&self) -> &BilingualDocument {
        &self.document
    }

    /// The exact strings that leave the device.
    pub fn inputs(&self) -> &[String] {
        &self.inputs
    }

    pub fn input_bytes(&self) -> usize {
        self.inputs.iter().map(String::len).sum()
    }

    pub fn input_count(&self) -> usize {
        self.inputs.len()
    }

    /// The uncached blocks this request sends.
    pub fn block_indices(&self) -> Vec<usize> {
        self.pending.iter().map(|block| block.index).collect()
    }

    pub fn block_input_bytes(&self) -> Vec<(usize, u64)> {
        self.pending
            .iter()
            .map(|pending| {
                let bytes = pending
                    .links
                    .iter()
                    .map(|(segment, _)| {
                        self.document.blocks[pending.index].segments[*segment]
                            .text
                            .len() as u64
                    })
                    .sum();
                (pending.index, bytes)
            })
            .collect()
    }

    pub fn execute(
        self,
        target_lang: &str,
        service: &dyn TranslationService,
    ) -> anyhow::Result<BilingualOutput> {
        self.execute_with(
            target_lang,
            service,
            &AtomicBool::new(false),
            TRANSLATION_REQUEST_TIMEOUT,
        )
    }

    /// Execute through the bounded service path and reassemble every pending
    /// block.
    pub fn execute_with(
        self,
        target_lang: &str,
        service: &dyn TranslationService,
        cancelled: &AtomicBool,
        timeout: Duration,
    ) -> anyhow::Result<BilingualOutput> {
        let Self {
            document,
            pending,
            inputs,
        } = self;
        if inputs.is_empty() {
            let markdown = document.source().to_owned();
            return Ok(BilingualOutput {
                document,
                blocks: HashMap::new(),
                markdown,
                segment_count: 0,
            });
        }
        let outputs = service.translate_with(&inputs, target_lang, cancelled, timeout)?;
        anyhow::ensure!(
            outputs.len() == inputs.len(),
            "translation service returned {} results for {} inputs",
            outputs.len(),
            inputs.len()
        );

        let mut translated = HashMap::new();
        for block in pending {
            let mut replacements = vec![String::new(); block.links.len()];
            for (slot, (_, ordinal)) in block.links.iter().enumerate() {
                replacements[slot] = outputs[*ordinal].clone();
            }
            let markdown = document.blocks[block.index].translated_markdown(&replacements);
            translated.insert(block.index, markdown);
        }
        let markdown = document.assemble(&translated);
        Ok(BilingualOutput {
            document,
            blocks: translated,
            markdown,
            segment_count: inputs.len(),
        })
    }
}

/// One completed bilingual translation pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BilingualOutput {
    pub document: BilingualDocument,
    /// Finished Markdown by block index, for the blocks this pass translated.
    pub blocks: HashMap<usize, String>,
    /// The full document Markdown with these blocks applied.
    pub markdown: String,
    /// How many prose segments the provider translated.
    pub segment_count: usize,
}

fn push_gap(blocks: &mut Vec<BilingualBlock>, source: &str, range: std::ops::Range<usize>) {
    let text = &source[range.clone()];
    if text.is_empty() {
        return;
    }
    blocks.push(BilingualBlock {
        index: blocks.len(),
        range: range.clone(),
        source: text.to_owned(),
        segments: vec![Segment {
            range,
            text: text.to_owned(),
            translatable: false,
        }],
        translatable: false,
    });
}

fn push_block(blocks: &mut Vec<BilingualBlock>, doc: &Document, range: std::ops::Range<usize>) {
    let source = &doc.source()[range.clone()];
    let segments = segment_range(doc, range.clone());
    let translatable = segments.iter().any(segment_is_input);
    blocks.push(BilingualBlock {
        index: blocks.len(),
        range,
        source: source.to_owned(),
        segments,
        translatable,
    });
}

fn preserve_whitespace(original: &str, translated: &str) -> String {
    let lead: String = original.chars().take_while(|c| c.is_whitespace()).collect();
    let trail: String = original
        .chars()
        .rev()
        .take_while(|c| c.is_whitespace())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{lead}{}{trail}", translated.trim())
}

#[cfg(test)]
mod tests;
