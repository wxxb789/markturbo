//! Full-text search over documents.
//!
//! Pure text and filesystem work, no GPUI: the view decides *which* documents
//! are in scope — the open tabs, a folder, the discovered harness — and this
//! decides what matches inside them.
//!
//! Two entry points rather than one, because the two sources differ in a way
//! that matters. An open tab's authoritative text is the editor's buffer, which
//! may hold unsaved edits; everything else has to be read from disk. Searching
//! the file for a tab the user has been typing in would report matches that are
//! no longer there and miss the ones that are, so [`search_text`] takes the
//! text it is given and [`search_files`] reads.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::DocType;
use crate::document::lifecycle::DocumentId;

/// What to look for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    /// Off by default: a search for `todo` should find `TODO`, which is how
    /// the word is actually written in the documents this app opens.
    pub case_sensitive: bool,
}

impl Query {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            case_sensitive: false,
        }
    }

    pub fn case_sensitive(mut self, yes: bool) -> Self {
        self.case_sensitive = yes;
        self
    }

    /// Whether this query is worth running.
    ///
    /// A blank query matches at every byte offset in every document, which is
    /// not a useful result — it is a hang with a progress bar.
    pub fn is_runnable(&self) -> bool {
        !self.text.trim().is_empty()
    }
}

/// One hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// Shared among matches from the same searched document.
    pub path: Arc<PathBuf>,
    /// Where navigation should go. A file target uses `path`; an open-document
    /// target identifies the in-memory document even when its display path is
    /// also the path of a different file.
    pub target: SearchTarget,
    /// Byte offset of the match in the document, for [`crate::Document`]-style
    /// navigation.
    pub offset: usize,
    /// 1-based, as every editor counts them.
    pub line: usize,
    /// 1-based column, in characters rather than bytes — a byte column is
    /// wrong the moment a line contains anything non-ASCII.
    pub column: usize,
    /// The whole line the match is on, for the result row.
    pub line_text: String,
    /// Character offset of the match within `line_text`, so the row can
    /// highlight it without searching the line again.
    pub line_offset: usize,
}

/// The identity to reveal for a search result.
///
/// `File` intentionally carries no path: [`Match::path`] is both its displayed
/// path and its file navigation target. Recovered open documents need a
/// separate identity because their display path may name a different disk
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTarget {
    File,
    OpenDocument(DocumentId),
}

/// How many results to collect before stopping.
///
/// A cap rather than a warning: a two-letter query against a large vault
/// matches hundreds of thousands of times, and neither the list nor the person
/// reading it wants them. [`Results::truncated`] is what says the cap was hit,
/// so the UI can say so rather than presenting a partial answer as complete.
pub const DEFAULT_LIMIT: usize = 500;

/// Files above this size are skipped.
///
/// A document this large is a generated artifact or a database dump, not
/// something a person is searching for a phrase in — and reading it costs more
/// than every real document in the folder combined.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Longest line kept in a result row.
///
/// A minified file is one line of a megabyte. Without this the row itself
/// becomes the memory problem the file-size cap was meant to prevent.
const MAX_LINE_CHARS: usize = 300;

/// The share of the result cap any one file may take, as a divisor.
///
/// Measured on this repository, where the corpus is 1,070 files: without this,
/// a single vendored `Cargo.lock` took **430 of 500** results for `name` and
/// **478 of 500** for `version`, and the user's own `crates/` contributed
/// **nothing at all**. [`document_paths`] sorts for stability, so the walk is
/// alphabetical and one large generated file reached early spends the whole
/// budget before anything after it is read.
///
/// Deliberately not a denylist of `Cargo.lock` and friends: the failure is
/// monopolization, not file identity, and the next generated file has a
/// different name. A tenth of the cap spreads the same 500 results over at
/// least ten files while still showing more of any one file than a person
/// scrolls before refining the query.
const PER_FILE_SHARE: usize = 10;

/// How many results one file may contribute out of `limit`.
fn per_file_limit(limit: usize) -> usize {
    (limit / PER_FILE_SHARE).max(1)
}

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Results {
    pub matches: Vec<Match>,
    /// True when the limit stopped the search before it ran out of documents.
    pub truncated: bool,
    /// How many distinct documents contributed a match.
    pub files: usize,
}

impl Results {
    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }
}

/// Search `text`, attributing every match to `path`.
///
/// Case-insensitivity is done by lowercasing both sides. That is not a Unicode
/// case-folding — `ß` does not match `SS` — but it is what every editor's
/// "ignore case" does, and the alternative pulls in a full folding table for a
/// difference nobody searching a Markdown file will notice.
pub fn search_text(path: &Path, text: &str, query: &Query, limit: usize, out: &mut Results) {
    search_text_with_target(path, SearchTarget::File, text, query, limit, out);
}

/// Search an open in-memory document, keeping its navigation identity apart
/// from the path shown in the result row.
pub fn search_open_document(
    id: DocumentId,
    display_path: &Path,
    text: &str,
    query: &Query,
    limit: usize,
    out: &mut Results,
) {
    search_text_with_target(
        display_path,
        SearchTarget::OpenDocument(id),
        text,
        query,
        limit,
        out,
    );
}

fn search_text_with_target(
    path: &Path,
    target: SearchTarget,
    text: &str,
    query: &Query,
    limit: usize,
    out: &mut Results,
) {
    if !query.is_runnable() || out.matches.len() >= limit {
        return;
    }
    let needle = if query.case_sensitive {
        query.text.clone()
    } else {
        query.text.to_lowercase()
    };
    let before = out.matches.len();
    let mut result_path: Option<Arc<PathBuf>> = None;

    // One pass over the lines rather than over the whole text: the line number,
    // the column and the row's own text all come from the line we are already
    // holding, so searching the document as one string would mean finding the
    // enclosing line again for every hit.
    //
    // The line number is carried rather than recomputed. Counting newlines from
    // the start of the document per line is the obvious spelling and makes the
    // whole search quadratic — on a 100K-line document that is the difference
    // between milliseconds and minutes.
    let mut offset = 0usize;
    for (index, line_text) in text.split_inclusive('\n').enumerate() {
        let line_number = index + 1;
        // `Cow`, not `String`: a case-sensitive search needs no copy at all —
        // it can search the borrowed line directly — and an all-ASCII line
        // with no uppercase already *is* its own lowercase. Only a line that
        // actually changes under `to_lowercase` gets allocated. The old
        // spelling allocated a `String` per line in both branches, which on a
        // 100K-line document is 100K allocations to find nothing.
        let borrowable = query.case_sensitive
            || (line_text.is_ascii() && !line_text.bytes().any(|b| b.is_ascii_uppercase()));
        let haystack: std::borrow::Cow<'_, str> = if borrowable {
            std::borrow::Cow::Borrowed(line_text)
        } else {
            std::borrow::Cow::Owned(line_text.to_lowercase())
        };

        // Byte indices into the lowercased line map back onto the original only
        // when lowercasing preserved every byte length. It does not in general
        // (`İ` lowercases to two chars), so a shifted index is caught here and
        // the line is reported once at its start rather than at a wrong column.
        let aligned = haystack.len() == line_text.len();

        let mut from = 0usize;
        while let Some(found) = haystack[from..].find(&needle) {
            let at = from + found;
            let (column, line_offset, byte_at) = if aligned {
                let chars_before = line_text[..at].chars().count();
                (chars_before + 1, chars_before, at)
            } else {
                (1, 0, 0)
            };
            let matched_path =
                Arc::clone(result_path.get_or_insert_with(|| Arc::new(path.to_path_buf())));
            out.matches.push(Match {
                path: matched_path,
                target,
                offset: offset + byte_at,
                line: line_number,
                column,
                line_text: clip(line_text.trim_end_matches(['\n', '\r'])),
                line_offset,
            });
            if out.matches.len() >= limit {
                out.truncated = true;
                break;
            }
            // Advance past this match, never by zero: an empty needle is
            // rejected by `is_runnable`, but a defensive step keeps a future
            // caller from spinning here forever.
            from = at + needle.len().max(1);
            if from >= haystack.len() {
                break;
            }
            if !aligned {
                // The column was already reported as the line start; reporting
                // the same line again would just repeat that row.
                break;
            }
        }

        if out.matches.len() >= limit {
            out.truncated = true;
            break;
        }
        offset += line_text.len();
    }

    if out.matches.len() > before {
        out.files += 1;
    }
}

/// Truncate a result line so one minified file cannot dominate the list.
fn clip(line: &str) -> String {
    if line.chars().count() <= MAX_LINE_CHARS {
        return line.to_string();
    }
    let head: String = line.chars().take(MAX_LINE_CHARS).collect();
    format!("{head}…")
}

/// Search each of `paths`, reading from disk.
///
/// `skip` names documents whose text the caller already has — the open tabs,
/// whose unsaved edits make the file on disk the wrong thing to read. The
/// caller passes those to [`search_text`] instead.
///
/// No single file may take more than `per_file_limit` of the budget. Without
/// that, the result list is decided by walk order rather than by relevance:
/// [`document_paths`] sorts, so one large generated file early in the alphabet
/// fills the cap and every file after it is read but never seen. A file that
/// hits its share is logged and marks the results [`Results::truncated`], the
/// same signal the global cap uses — a bounded search that quietly returns less
/// than it found reads as "we searched everything" when it did not.
pub fn search_files(paths: &[PathBuf], query: &Query, limit: usize, out: &mut Results) {
    if !query.is_runnable() {
        return;
    }
    let share = per_file_limit(limit);
    for path in paths {
        if out.matches.len() >= limit {
            out.truncated = true;
            return;
        }
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        // The second half of the open gate, paid for here because the bytes
        // are already in hand. [`document_paths`] admits on the extension
        // allowlist alone, which is a name-level judgement: a NUL-filled
        // `.log` is on that allowlist, and searching it produces "matching
        // lines" that are runs of raw bytes clipped to 300 characters. The
        // file tree has always applied both halves; this is the same gate.
        if crate::workspace::walk::bytes_look_binary(&bytes) {
            continue;
        }
        // Lossy rather than skipping on invalid UTF-8: a legacy-encoded
        // document opens in this app — `crate::document::io::load` detects its encoding
        // and decodes properly — so it should still be findable here. A
        // mis-decoded byte costs a missed match on one line, which is a far
        // better failure than the whole file being unsearchable.
        let text = String::from_utf8_lossy(&bytes);
        let before = out.matches.len();
        search_text(path, &text, query, limit.min(before + share), out);
        if out.matches.len() - before >= share {
            log::debug!(
                "search: {} hit its {share}-result share; the rest of its matches are not listed",
                path.display()
            );
        }
    }
}

/// How deep to walk a folder looking for documents.
///
/// Deep enough for a real repository's `docs/guides/advanced/x.md`, bounded so
/// a search cannot wander into a vendored tree that the skip list missed.
const MAX_WALK_DEPTH: usize = 12;

/// Every candidate document under `root`, in a stable order.
///
/// Only what [`DocType::is_document`] accepts — Markdown, the agent artifacts,
/// HTML, and the source/config text the allowlist names. Searching a folder
/// means searching the readable files in it, and a binary that happens to
/// contain the query bytes is not a result anyone wants.
///
/// That exclusion is load-bearing and it rests on the allowlist being an
/// allowlist: `.png`, `.exe`, `.zip` are not rejected by any rule here, they
/// are simply never admitted. A denylist would admit every extension nobody
/// thought to name, which on a repository is where the megabytes are.
///
/// *Candidate*, because the name is only half the gate. A file wearing a text
/// extension can still be binary, and [`search_files`] settles that when it
/// reads the bytes. The sniff deliberately does not happen here: this walk
/// touches every entry in the tree and would have to open each one, which is
/// the cost [`crate::workspace::tree::read_dir`] measured at 4.36s against
/// 4.0ms over 5,000 files.
pub fn document_paths(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(root, 0, &mut found);
    // Sorted so the result list is the same across runs — `read_dir` order is
    // not guaranteed, and a search that reorders itself between two identical
    // queries reads as a bug.
    found.sort();
    found
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = crate::workspace::walk::entries(dir) else {
        return;
    };
    for entry in entries {
        // A symlinked directory is not followed: `file_type` does not traverse
        // the link, so a symlink reports `is_dir() == false` and simply falls
        // through to the file arm below, where `DocType::of` rejects it unless
        // it happens to look like a document — at which point it is one path,
        // not a subtree. That is what bounds a junction pointing at an
        // ancestor, which would otherwise be walked to the depth cap on every
        // branch.
        if entry.descends() {
            walk(&entry.path, depth + 1, out);
        } else if !entry.file_type.is_dir() && DocType::of(&entry.path).is_document() {
            out.push(entry.path);
        }
    }
}
