//! View-model projection from `AppState` / `ResolvedContext` into source,
//! inventory, and diagnostic rows.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use mt_core::{
    Severity,
    agent_artifacts::{
        context::{ResolutionStatus, ResolvedContext, SourceOccurrence},
        instruction::Instruction,
        skill::Origin,
    },
    settings::Language,
};
use nsh_core::prelude::SharedString;

use crate::state::AppState;

use super::copy::{S, diagnostic_message, s, scope_under};

#[derive(Clone, PartialEq)]
pub(crate) struct SourceRow {
    pub(crate) key: SharedString,
    pub(crate) index: usize,
    pub(crate) number: usize,
    pub(crate) path: PathBuf,
    pub(crate) path_label: SharedString,
    pub(crate) detail: SharedString,
    pub(crate) count: Option<SharedString>,
    pub(crate) includable: bool,
    pub(crate) preview: Option<SharedString>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct InventoryRow {
    pub(crate) key: SharedString,
    pub(crate) label: SharedString,
    pub(crate) origin: SharedString,
    pub(crate) path: PathBuf,
}

#[derive(Clone, PartialEq)]
pub(crate) struct DiagnosticRow {
    pub(crate) key: SharedString,
    pub(crate) message: SharedString,
    pub(crate) severity: Severity,
}

pub(crate) fn source_rows(state: &AppState, language: Language) -> Vec<SourceRow> {
    state.context_resolved.with(|resolved| {
        let Some(resolved) = resolved.as_ref() else {
            return Vec::new();
        };
        resolved
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| SourceRow::new(resolved, index, source, language))
            .collect()
    })
}

impl SourceRow {
    fn new(
        resolved: &ResolvedContext,
        index: usize,
        source: &SourceOccurrence,
        language: Language,
    ) -> Self {
        let content = source
            .content_index
            .and_then(|content| resolved.contents.get(content))
            .filter(|content| !content.text.trim().is_empty());
        let includable = content.is_some();
        let scope = scope_line(resolved, source, language);
        let detail = SharedString::from(if includable {
            format!("{scope} \u{b7} ")
        } else {
            format!(
                "{scope} \u{b7} {}",
                bytes_line(resolved, source, false, language)
            )
        });
        let count =
            includable.then(|| SharedString::from(bytes_line(resolved, source, true, language)));
        Self {
            key: SharedString::from(format!("{index}:{}", source.path.display())),
            index,
            number: index + 1,
            path: source.path.clone(),
            path_label: SharedString::from(display_path(resolved, source)),
            detail,
            count,
            includable,
            preview: content.map(|content| SharedString::from(preview_text(&content.text))),
        }
    }
}

pub(crate) fn instruction_rows(state: &AppState) -> Vec<InventoryRow> {
    let applied = state
        .context_resolved
        .with(|resolved| resolved.as_ref().map(applied_paths).unwrap_or_default());
    state.harness_instructions.with(|instructions| {
        instructions
            .iter()
            .filter(|instruction| !is_applied(&applied, instruction))
            .map(|instruction| InventoryRow {
                key: SharedString::from(format!("instruction:{}", instruction.path.display())),
                label: SharedString::from(instruction.label()),
                origin: SharedString::from(instruction.origin.label()),
                path: instruction.path.clone(),
            })
            .collect()
    })
}

pub(crate) fn skill_rows(state: &AppState) -> Vec<InventoryRow> {
    state.harness_skills.with(|skills| {
        skills
            .iter()
            .map(|skill| InventoryRow {
                key: SharedString::from(format!("skill:{}", skill.entry.display())),
                label: SharedString::from(skill.name.clone()),
                origin: SharedString::from(skill.origin.label()),
                path: skill.entry.clone(),
            })
            .collect()
    })
}

pub(crate) fn diagnostic_rows(state: &AppState, language: Language) -> Vec<DiagnosticRow> {
    state.context_resolved.with(|resolved| {
        let Some(resolved) = resolved.as_ref() else {
            return Vec::new();
        };
        resolved
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.severity != Severity::Info
                    || matches!(
                        diagnostic.source.as_str(),
                        "context.duplicate-source" | "context.duplicate-directive"
                    )
            })
            .map(|diagnostic| DiagnosticRow {
                key: SharedString::from(diagnostic.to_string()),
                message: SharedString::from(diagnostic_message(diagnostic, language)),
                severity: diagnostic.severity,
            })
            .collect()
    })
}

fn preview_text(text: &str) -> String {
    let mut chars = text.chars();
    let mut preview: String = chars.by_ref().take(400).collect();
    if chars.next().is_some() {
        preview.push('\u{2026}');
    }
    preview
}

fn applied_paths(resolved: &ResolvedContext) -> HashSet<PathBuf> {
    let mut applied = HashSet::new();
    for source in &resolved.sources {
        applied.insert(source.path.clone());
        if let Some(physical) = &source.physical_path {
            applied.insert(physical.clone());
        }
    }
    applied
}

fn is_applied(applied: &HashSet<PathBuf>, instruction: &Instruction) -> bool {
    applied.contains(&instruction.path)
        || instruction
            .aliases
            .iter()
            .any(|alias| applied.contains(alias))
}

fn scope_line(resolved: &ResolvedContext, source: &SourceOccurrence, language: Language) -> String {
    if source.origin == Origin::Global {
        return s(S::AppliesEverywhere, language).to_owned();
    }
    let root = project_root(resolved);
    match relative_display(&source.scope, &root) {
        Some(relative) if relative.is_empty() => s(S::AppliesFromRoot, language).to_owned(),
        Some(relative) => scope_under(language, &relative),
        None => scope_under(language, &display(&source.scope)),
    }
}

fn bytes_line(
    resolved: &ResolvedContext,
    source: &SourceOccurrence,
    includable: bool,
    language: Language,
) -> String {
    if !includable {
        return match (resolved.status, source.origin) {
            (ResolutionStatus::Partial, Origin::Workspace) => {
                s(S::ContentUnavailable, language).to_owned()
            }
            _ => s(S::Empty, language).to_owned(),
        };
    }
    if source.included_bytes == source.raw_bytes {
        format!("{} B", grouped(source.raw_bytes))
    } else {
        match language {
            Language::English => format!(
                "{} of {} B",
                grouped(source.included_bytes),
                grouped(source.raw_bytes)
            ),
            Language::Chinese => format!(
                "{} / {} B",
                grouped(source.included_bytes),
                grouped(source.raw_bytes)
            ),
        }
    }
}

fn display_path(resolved: &ResolvedContext, source: &SourceOccurrence) -> String {
    let base = match source.origin {
        Origin::Global => dirs::home_dir(),
        Origin::Workspace => Some(project_root(resolved)),
    };
    match base
        .as_deref()
        .and_then(|base| relative_display(&source.path, base))
    {
        Some(relative) if !relative.is_empty() => match source.origin {
            Origin::Global => format!("~/{relative}"),
            Origin::Workspace => relative,
        },
        _ => display(&source.path),
    }
}

fn display(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn relative_display(path: &Path, base: &Path) -> Option<String> {
    path.strip_prefix(base).ok().map(display)
}

fn project_root(resolved: &ResolvedContext) -> PathBuf {
    resolved
        .project_root
        .clone()
        .unwrap_or_else(|| resolved.input.workspace.clone())
}

fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}
