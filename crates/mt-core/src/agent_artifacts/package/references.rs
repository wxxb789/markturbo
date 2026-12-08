//! Missing relative Markdown reference disclosure for Agent Skill packages.

use std::borrow::Cow;

use crate::review::{SkillFilePayload, SkillPackageFile, SkillPackageOmission};

use super::source::MAX_AGENT_SKILL_INVENTORY_ENTRIES;

/// The reason a supporting file that `SKILL.md` links to, but that is not in
/// the inventory, is disclosed as an omission.
const MISSING_REFERENCE_REASON: &str = "referenced file not found";

/// Disclose every relative file the entrypoint links to that the inventory
/// does not hold, so a package missing a normally in-scope supporting file is
/// partial rather than presented as complete. Links with a scheme, absolute
/// or escaping paths, fragments and percent-encoded targets are not package
/// files and are left alone. A link resolves as the platform's file system
/// resolves it: without regard to case on Windows and macOS. The disclosures
/// never take the inventory to its entry bound; a package that reaches it is
/// already partial.
pub(super) fn disclose_missing_references(
    files: &[SkillPackageFile],
    omissions: &mut Vec<SkillPackageOmission>,
) {
    let Some(entrypoint) = files.iter().find(|file| file.path == "SKILL.md") else {
        return;
    };
    let SkillFilePayload::Utf8 { content } = &entrypoint.payload else {
        return;
    };
    let targets = relative_link_targets(content);
    if targets.is_empty() {
        return;
    }
    fn fold(path: &str) -> Cow<'_, str> {
        if cfg!(any(windows, target_os = "macos")) {
            Cow::Owned(path.to_lowercase())
        } else {
            Cow::Borrowed(path)
        }
    }
    fn path_covers(folded_path: &str, folded_target: &str) -> bool {
        folded_path == folded_target
            || folded_path
                .strip_prefix(folded_target)
                .is_some_and(|rest| rest.starts_with('/'))
    }
    let mut folded_files: Option<Vec<Cow<'_, str>>> = None;
    let mut folded_omissions: Option<Vec<String>> = None;
    for target in targets {
        if files.len().saturating_add(omissions.len()) >= MAX_AGENT_SKILL_INVENTORY_ENTRIES - 1 {
            break;
        }
        let Ok(omission) = SkillPackageOmission::new(&target, MISSING_REFERENCE_REASON, false)
        else {
            continue;
        };
        let folded_files =
            folded_files.get_or_insert_with(|| files.iter().map(|file| fold(&file.path)).collect());
        let folded_omissions = folded_omissions.get_or_insert_with(|| {
            omissions
                .iter()
                .map(|existing| fold(&existing.path).into_owned())
                .collect()
        });
        let folded_target = fold(&omission.path);
        if folded_files
            .iter()
            .any(|file| path_covers(file.as_ref(), folded_target.as_ref()))
            || folded_omissions
                .iter()
                .any(|existing| path_covers(existing, folded_target.as_ref()))
        {
            continue;
        }
        folded_omissions.push(folded_target.into_owned());
        omissions.push(omission);
    }
    omissions.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
}

/// The link and image destinations of a Markdown entrypoint that can name a
/// file inside the package, without fragment or query.
fn relative_link_targets(markdown_source: &str) -> Vec<String> {
    fn walk(node: &markdown::mdast::Node, targets: &mut Vec<String>) {
        use markdown::mdast::Node;
        let url = match node {
            Node::Link(link) => Some(link.url.as_str()),
            Node::Image(image) => Some(image.url.as_str()),
            Node::Definition(definition) => Some(definition.url.as_str()),
            _ => None,
        };
        if let Some(url) = url {
            let path = url.split(['#', '?']).next().unwrap_or_default();
            if !path.is_empty() && !path.contains([':', '%']) && !path.starts_with(['/', '\\']) {
                targets.push(path.to_owned());
            }
        }
        for child in node.children().into_iter().flatten() {
            walk(child, targets);
        }
    }
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.frontmatter = true;
    let mut targets = Vec::new();
    if let Ok(tree) = markdown::to_mdast(markdown_source, &options) {
        walk(&tree, &mut targets);
    }
    targets
}
