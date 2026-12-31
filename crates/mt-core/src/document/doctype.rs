//! Document type recognition for the document model.
//!
//! v0.1 only needs recognition + labeling. The important architectural property
//! is that recognition is a pure function of a path, so a future "effective
//! agent context" resolver can reuse it without touching the UI.

use std::path::Path;

/// The extensions of ordinary Markdown, the document kind MarkTurbo exists
/// for. `DocType::of` classifies exactly these as [`DocType::Markdown`], and
/// the app claims them as its file types (`nsh.json` `fileTypes`), so a
/// double-clicked file and an opened one are the same kind.
pub const MARKDOWN_EXTENSIONS: [&str; 4] = ["md", "markdown", "mdown", "mkd"];

/// What kind of artifact a file is, from the perspective of human-agent work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocType {
    /// Ordinary Markdown.
    Markdown,
    /// MDX: Markdown + JSX + ESM.
    Mdx,
    /// `SKILL.md` — the entry document of an Agent Skill.
    Skill,
    /// `AGENTS.md` — cross-vendor agent instructions.
    Agents,
    /// `CLAUDE.md` / `CLAUDE.local.md`.
    Claude,
    /// A `.cursor/rules/*` rule file.
    CursorRule,
    /// `*.instructions.md` (Copilot-style scoped instructions).
    Instructions,
    /// Source, config or log text — openable in Source, never rendered.
    Text,
    /// `.html` / `.htm` — openable in Web and Source, never rendered natively.
    Html,
    /// Not openable. Everything the allowlist did not recognize lands here.
    Other,
}

impl DocType {
    /// Human-facing label, used for tab badges and the inspector.
    pub fn label(self) -> &'static str {
        match self {
            DocType::Markdown => "Markdown",
            DocType::Mdx => "MDX",
            DocType::Skill => "Agent Skill",
            DocType::Agents => "Agent Instructions",
            DocType::Claude => "Claude Instructions",
            DocType::CursorRule => "Cursor Rule",
            DocType::Instructions => "Scoped Instructions",
            DocType::Text => "Text",
            DocType::Html => "HTML",
            DocType::Other => "Unknown",
        }
    }

    /// Whether this document participates in the agent-instruction ecosystem.
    ///
    /// Kept as a predicate rather than a separate enum so a future "effective
    /// context" view can filter without a second classification pass.
    pub fn is_agent_artifact(self) -> bool {
        matches!(
            self,
            DocType::Skill
                | DocType::Agents
                | DocType::Claude
                | DocType::CursorRule
                | DocType::Instructions
        )
    }

    /// Whether MDX constructs should be enabled when parsing.
    pub fn is_mdx(self) -> bool {
        self == DocType::Mdx
    }

    /// Classify a path. Specialized names win over the generic extension so
    /// `AGENTS.md` is an agent artifact rather than plain Markdown.
    pub fn of(path: &Path) -> Self {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        if ext == "mdx" {
            return DocType::Mdx;
        }

        // Specialized Markdown names. Compared case-insensitively because
        // Windows and macOS filesystems are typically case-insensitive, so a
        // `Agents.md` on disk is the same artifact.
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "skill.md" => return DocType::Skill,
            "agents.md" => return DocType::Agents,
            "claude.md" | "claude.local.md" => return DocType::Claude,
            ".cursorrules" => return DocType::CursorRule,
            _ => {}
        }

        if lower.ends_with(".instructions.md") {
            return DocType::Instructions;
        }

        if is_cursor_rule(path) {
            return DocType::CursorRule;
        }

        if MARKDOWN_EXTENSIONS.contains(&ext.as_str()) {
            return DocType::Markdown;
        }

        if matches!(ext.as_str(), "html" | "htm") {
            return DocType::Html;
        }

        // `.env.local` and `.env.production` read the same as `.env`, so the
        // dotfile names match by prefix as well as exactly.
        if TEXT_EXTS.contains(&ext.as_str())
            || TEXT_NAMES.contains(&lower.as_str())
            || lower.starts_with(".env.")
        {
            return DocType::Text;
        }

        DocType::Other
    }

    /// Whether this document can be opened at all. Used by the file tree,
    /// drag-and-drop and the folder search to decide what to admit.
    pub fn is_document(self) -> bool {
        self != DocType::Other
    }

    /// Whether a native rendered preview means anything for this document.
    ///
    /// Only the Markdown family goes through the parse-and-render pipeline.
    /// `Text` is source, `Html` belongs to the WebView, and neither has a
    /// meaningful native render — offering one shows an empty pane.
    pub fn renders(self) -> bool {
        matches!(
            self,
            DocType::Markdown
                | DocType::Mdx
                | DocType::Skill
                | DocType::Agents
                | DocType::Claude
                | DocType::CursorRule
                | DocType::Instructions
        )
    }
}

/// Extensions we are willing to read as text.
///
/// This is an allowlist and must stay one. A denylist would classify every
/// unknown extension as openable, and the first `.png`, `.exe` or `.zip` in the
/// tree would be loaded into an editor as mojibake — or, at repository scale,
/// megabytes of binary walked by the folder search. Anything not listed here
/// stays [`DocType::Other`], which is the "we will not open this" case.
const TEXT_EXTS: &[&str] = &[
    "rs",
    "toml",
    "json",
    "jsonc",
    "yaml",
    "yml",
    "py",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "txt",
    "text",
    "log",
    "csv",
    "tsv",
    "ini",
    "cfg",
    "conf",
    "env",
    "css",
    "scss",
    "less",
    "xml",
    "svg",
    "sql",
    "go",
    "rb",
    "java",
    "kt",
    "kts",
    "c",
    "h",
    "cpp",
    "hpp",
    "cs",
    "swift",
    "php",
    "lua",
    "r",
    "jl",
    "zig",
    "dockerfile",
    "gitignore",
    "gitattributes",
    "editorconfig",
    "lock",
    "properties",
    "gradle",
    "make",
    "mk",
    "cmake",
    "proto",
    "graphql",
    "gql",
    "vue",
    "svelte",
    "astro",
    "diff",
    "patch",
];

/// Conventional file names the extension allowlist cannot reach.
///
/// Matched against the whole file name, because `Path::extension` returns
/// `None` both for `Makefile` and for a leading-dot name like `.gitignore` —
/// Rust does not treat the leading dot as an extension separator.
const TEXT_NAMES: &[&str] = &[
    "makefile",
    "dockerfile",
    "license",
    "licence",
    "copying",
    "notice",
    "authors",
    "changelog",
    "readme",
    "todo",
    "rakefile",
    "gemfile",
    "procfile",
    "justfile",
    "codeowners",
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".env",
];

/// True when `path` sits under a `.cursor/rules` directory.
///
/// Cursor rules are `.mdc` today but `.md` files under that directory are still
/// treated as rules by several tools, so match on location rather than
/// extension.
fn is_cursor_rule(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "mdc" | "md" | "markdown") {
        return false;
    }

    let components: Vec<String> = path
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(|s| s.to_ascii_lowercase())
        .collect();

    components
        .windows(2)
        .any(|w| w[0] == ".cursor" && w[1] == "rules")
}
