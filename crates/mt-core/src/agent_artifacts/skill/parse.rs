//! `SKILL.md` frontmatter parsing, line anchoring, and conformance validation.

use std::collections::BTreeMap;

use crate::diagnostic::Diagnostic;
use crate::document::frontmatter;

use super::SkillMeta;

/// Spec limits, quoted from <https://agentskills.io/specification>.
pub const NAME_MAX: usize = 64;
pub const DESCRIPTION_MAX: usize = 1024;
pub const COMPATIBILITY_MAX: usize = 500;

/// Fields the spec allows in `SKILL.md` frontmatter.
pub const ALLOWED_FIELDS: &[&str] = &[
    "name",
    "description",
    "license",
    "allowed-tools",
    "metadata",
    "compatibility",
];

/// Parse `SKILL.md` source into metadata plus validation diagnostics.
///
/// `dir_name` is the containing directory's name, needed for the spec's
/// name-must-match-directory rule and as the fallback name.
pub fn parse(source: &str, dir_name: &str) -> (SkillMeta, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let mut meta = SkillMeta::default();

    let (fm, _) = frontmatter::split(source);
    let Some(fm) = fm else {
        diags.push(Diagnostic::error(
            "skill",
            if frontmatter::has_unterminated_fence(source) {
                "SKILL.md frontmatter not properly closed with ---"
            } else {
                "SKILL.md must start with YAML frontmatter (---)"
            },
        ));
        return (meta, diags);
    };

    // Where each top-level key sits in the file, so a diagnostic can point at
    // the line the user has to edit rather than just naming the field.
    let lines = KeyLines::of(source, &fm);

    let value = match frontmatter::parse_yaml(&fm.raw) {
        Ok(value) => value,
        Err(diag) => {
            diags.push(diag);
            return (meta, diags);
        }
    };

    let Some(map) = value.as_mapping() else {
        diags.push(Diagnostic::error(
            "skill",
            "SKILL.md frontmatter must be a YAML mapping",
        ));
        return (meta, diags);
    };

    for (key, val) in map {
        let Some(key) = key.as_str() else {
            diags.push(Diagnostic::warning(
                "skill",
                "non-string frontmatter key ignored",
            ));
            continue;
        };
        match key {
            "name" => meta.name = scalar(val),
            "description" => meta.description = scalar(val),
            "license" => meta.license = scalar(val),
            "compatibility" => meta.compatibility = scalar(val),
            "allowed-tools" => {
                meta.allowed_tools = match val {
                    // The spec says space-separated string; accept a YAML list
                    // too since several published skills use one.
                    serde_yaml::Value::Sequence(items) => items.iter().filter_map(scalar).collect(),
                    other => scalar(other)
                        .unwrap_or_default()
                        .split_whitespace()
                        .map(str::to_string)
                        .collect(),
                };
            }
            "metadata" => match val.as_mapping() {
                Some(m) => {
                    for (k, v) in m {
                        if let (Some(k), Some(v)) = (k.as_str(), scalar(v)) {
                            meta.metadata.insert(k.to_string(), v);
                        }
                    }
                }
                None => diags.push(lines.attach(
                    Diagnostic::warning(
                        "skill",
                        "`metadata` must be a map from string keys to string values",
                    ),
                    "metadata",
                )),
            },
            other => {
                if let Some(v) = scalar(val) {
                    meta.extra.insert(other.to_string(), v);
                } else {
                    meta.extra.insert(other.to_string(), "…".to_string());
                }
                diags.push(lines.attach(
                    Diagnostic::warning(
                        "skill",
                        format!(
                            "unexpected field `{other}`; the spec allows only {}",
                            ALLOWED_FIELDS.join(", ")
                        ),
                    ),
                    other,
                ));
            }
        }
    }

    validate(&meta, dir_name, &lines, &mut diags);
    (meta, diags)
}

/// The 1-based line of each top-level frontmatter key.
///
/// Scanned from the raw text rather than taken from the YAML parse:
/// `serde_yaml` discards spans by the time a `Mapping` is handed back.
#[derive(Debug, Default)]
struct KeyLines {
    lines: BTreeMap<String, usize>,
    /// Line of the opening `---`, used when a rule is about the block as a
    /// whole (a missing required field has no line of its own).
    fence: usize,
}

impl KeyLines {
    fn of(source: &str, fm: &frontmatter::Frontmatter) -> Self {
        let fence = line_of(source, fm.body_start).saturating_sub(1).max(1);
        let mut lines = BTreeMap::new();
        for (offset, raw) in fm.raw.split_inclusive('\n').enumerate() {
            let text = raw.trim_end_matches(['\n', '\r']);
            // Top-level keys only: an indented line belongs to the key above it,
            // and `metadata:`'s children must not shadow their parent.
            if !text.starts_with([' ', '\t', '#'])
                && let Some((key, _)) = text.split_once(':')
                && !key.is_empty()
            {
                lines
                    .entry(key.trim().to_string())
                    .or_insert(fence + 1 + offset);
            }
        }
        Self { lines, fence }
    }

    fn attach(&self, diag: Diagnostic, key: &str) -> Diagnostic {
        diag.at_line(self.lines.get(key).copied().unwrap_or(self.fence))
    }
}

fn line_of(source: &str, offset: usize) -> usize {
    source[..offset.min(source.len())].matches('\n').count() + 1
}

fn validate(meta: &SkillMeta, dir_name: &str, lines: &KeyLines, diags: &mut Vec<Diagnostic>) {
    let at_name = |d: Diagnostic| lines.attach(d, "name");

    match meta.name.as_deref().map(str::trim) {
        None => diags.push(at_name(Diagnostic::warning(
            "skill",
            format!("missing `name`; defaulting to directory name `{dir_name}`"),
        ))),
        Some("") => diags.push(at_name(Diagnostic::error(
            "skill",
            "`name` must not be empty",
        ))),
        Some(name) => {
            let chars = name.chars().count();
            if chars > NAME_MAX {
                diags.push(at_name(Diagnostic::error(
                    "skill",
                    format!("`name` must be 1-{NAME_MAX} characters (got {chars})"),
                )));
            }
            if name != name.to_lowercase() {
                diags.push(at_name(Diagnostic::error(
                    "skill",
                    "`name` must be lowercase",
                )));
            }
            // Unicode alphanumeric, matching the reference validator: `café-tools`
            // and `日本語-skill` are conformant.
            if let Some(bad) = name.chars().find(|c| !(c.is_alphanumeric() || *c == '-')) {
                diags.push(at_name(Diagnostic::error(
                    "skill",
                    format!(
                        "`name` may contain only letters, digits and hyphens — \
                         found `{bad}` in `{name}`. Rename it to `{}`.",
                        suggest_name(name)
                    ),
                )));
            }
            if name.starts_with('-') || name.ends_with('-') {
                diags.push(at_name(Diagnostic::error(
                    "skill",
                    "Skill name cannot start or end with a hyphen",
                )));
            }
            if name.contains("--") {
                diags.push(at_name(Diagnostic::error(
                    "skill",
                    "Skill name cannot contain consecutive hyphens",
                )));
            }
            if !nfkc_eq(name, dir_name) {
                diags.push(at_name(Diagnostic::warning(
                    "skill",
                    format!("Directory name '{dir_name}' must match skill name '{name}'"),
                )));
            }
        }
    }

    match meta.description.as_deref().map(str::trim) {
        None | Some("") => diags.push(lines.attach(
            Diagnostic::error("skill", "`description` is required and must not be empty"),
            "description",
        )),
        Some(d) => {
            let chars = d.chars().count();
            if chars > DESCRIPTION_MAX {
                diags.push(lines.attach(
                    Diagnostic::error(
                        "skill",
                        format!(
                            "`description` must be 1-{DESCRIPTION_MAX} characters (got {chars})"
                        ),
                    ),
                    "description",
                ));
            }
        }
    }

    if let Some(compat) = meta.compatibility.as_deref() {
        let chars = compat.chars().count();
        if chars > COMPATIBILITY_MAX {
            diags.push(lines.attach(
                Diagnostic::error(
                    "skill",
                    format!("`compatibility` must be at most {COMPATIBILITY_MAX} characters (got {chars})"),
                ),
                "compatibility",
            ));
        }
    }
}

/// A conformant name derived from a rejected one, for the diagnostic to offer.
pub(super) fn suggest_name(name: &str) -> String {
    let lowered = name.to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    for c in lowered.chars() {
        let mapped = if c.is_alphanumeric() { c } else { '-' };
        if mapped == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(mapped);
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Compare two names the way the spec's reference validator does.
///
/// Approximates NFKC for fullwidth ASCII forms and common dash variants without
/// pulling in a full Unicode normalization crate.
fn nfkc_eq(a: &str, b: &str) -> bool {
    fn fold(s: &str) -> impl Iterator<Item = char> + '_ {
        s.trim().chars().map(|c| match c {
            // Fullwidth ASCII block -> ASCII.
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            // Dash variants -> hyphen-minus.
            '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' => '-',
            other => other,
        })
    }
    fold(a).eq(fold(b))
}

/// Render a YAML scalar as a string, matching `strictyaml`'s everything-is-a-string
/// behavior so `version: 1.0` and `version: "1.0"` agree.
fn scalar(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}
