use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::diagnostic::{Diagnostic, Severity};

use super::discovery::{
    CachedRoot, DiscoveryCache, FingerprintBuilder, Found, KeyedSkill, PathStamp, RootFingerprint,
    cached_root, discover_from_roots, discover_uncached, load_with_origin_recorded,
    publish_root_scan,
};
use super::parse::{DESCRIPTION_MAX, parse, suggest_name};
use super::{Origin, Skill, SkillMeta};

fn errors(diags: &[Diagnostic]) -> Vec<&str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.as_str())
        .collect()
}

#[test]
fn parses_a_valid_skill() {
    let src = "---\nname: pdf-tools\ndescription: Extract text from PDFs.\nlicense: MIT\nallowed-tools: Read Write Bash\ncompatibility: any agent\nmetadata:\n  version: \"1.0\"\n  internal: true\n---\n\n# PDF Tools\n";
    let (meta, diags) = parse(src, "pdf-tools");
    assert_eq!(errors(&diags), Vec::<&str>::new());
    assert_eq!(meta.name.as_deref(), Some("pdf-tools"));
    assert_eq!(meta.description.as_deref(), Some("Extract text from PDFs."));
    assert_eq!(meta.license.as_deref(), Some("MIT"));
    assert_eq!(meta.allowed_tools, vec!["Read", "Write", "Bash"]);
    assert_eq!(
        meta.metadata.get("version").map(String::as_str),
        Some("1.0")
    );
    assert_eq!(
        meta.metadata.get("internal").map(String::as_str),
        Some("true")
    );
}

#[test]
fn missing_description_is_an_error() {
    let (_, diags) = parse("---\nname: demo\n---\n\nbody\n", "demo");
    assert!(errors(&diags).iter().any(|m| m.contains("`description`")));
}

#[test]
fn missing_name_warns_and_falls_back() {
    let (meta, diags) = parse("---\ndescription: A demo.\n---\n", "my-skill");
    assert!(meta.name.is_none());
    assert_eq!(errors(&diags), Vec::<&str>::new(), "must not be fatal");
    assert!(diags.iter().any(|d| d.message.contains("my-skill")));
}

#[test]
fn no_frontmatter_is_an_error() {
    let (_, diags) = parse("# Just a heading\n", "demo");
    assert!(errors(&diags)[0].contains("must start with YAML frontmatter"));
}

#[test]
fn unclosed_frontmatter_says_so() {
    let (_, diags) = parse("---\nname: demo\n# body\n", "demo");
    assert!(errors(&diags)[0].contains("not properly closed"));
}

#[test]
fn malformed_yaml_is_an_error_not_a_panic() {
    let (_, diags) = parse("---\nname: [unclosed\n---\n", "demo");
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].severity, Severity::Error);
}

#[test]
fn non_mapping_frontmatter_is_rejected() {
    let (_, diags) = parse("---\n- a\n- b\n---\n", "demo");
    assert!(errors(&diags)[0].contains("must be a YAML mapping"));
}

#[test]
fn name_rules() {
    let bad = |name: &str, dir: &str| {
        let src = format!("---\nname: {name}\ndescription: d\n---\n");
        let (_, d) = parse(&src, dir);
        errors(&d).iter().map(|s| s.to_string()).collect::<Vec<_>>()
    };
    assert!(bad("-lead", "-lead")[0].contains("start or end with a hyphen"));
    assert!(bad("trail-", "trail-")[0].contains("start or end with a hyphen"));
    assert!(bad("a--b", "a--b")[0].contains("consecutive hyphens"));
    assert!(bad("Upper", "Upper")[0].contains("lowercase"));
    assert!(bad("has space", "has space")[0].contains("only letters, digits and hyphens"));
    assert!(bad(&"x".repeat(65), "x")[0].contains("1-64"));
}

#[test]
fn an_invalid_character_explains_the_rule_and_suggests_a_name() {
    let src = "---\nname: _my-commit-push-pr\ndescription: d\n---\n";
    let (_, diags) = parse(src, "_my-commit-push-pr");
    let message = errors(&diags)
        .into_iter()
        .find(|m| m.contains("letters, digits and hyphens"))
        .expect("the name rule must be stated");
    assert!(message.contains('_'), "must name the offending character");
    assert!(
        message.contains("`my-commit-push-pr`"),
        "must suggest a conformant name, got {message}"
    );
}

#[test]
fn suggested_names_are_themselves_valid() {
    for input in [
        "_my-commit-push-pr",
        "My Skill",
        "foo.bar",
        "__a__b__",
        "a_",
    ] {
        let suggested = suggest_name(input);
        assert!(!suggested.is_empty(), "{input} produced nothing");
        assert!(
            !suggested.starts_with('-') && !suggested.ends_with('-'),
            "{input} -> {suggested} has an edge hyphen"
        );
        assert!(!suggested.contains("--"), "{input} -> {suggested}");
        assert!(
            suggested.chars().all(|c| c.is_alphanumeric() || c == '-'),
            "{input} -> {suggested}"
        );
        assert_eq!(suggested, suggested.to_lowercase());
    }
}

#[test]
fn diagnostics_point_at_the_offending_line() {
    let src = "---\nname: Bad_Name\nlicense: MIT\nmodel: opus\n---\n\n# body\n";
    let (_, diags) = parse(src, "Bad_Name");
    for diag in &diags {
        assert!(
            diag.line.is_some(),
            "every field diagnostic needs a line: {diag:?}"
        );
    }
    let name_lines: Vec<_> = diags
        .iter()
        .filter(|d| d.message.starts_with("`name`"))
        .filter_map(|d| d.line)
        .collect();
    assert!(
        !name_lines.is_empty() && name_lines.iter().all(|l| *l == 2),
        "name rules must point at line 2, got {name_lines:?}"
    );
    let unexpected = diags
        .iter()
        .find(|d| d.message.contains("unexpected field"))
        .expect("model is not a spec field");
    assert_eq!(unexpected.line, Some(4));
}

#[test]
fn a_missing_field_points_at_the_frontmatter_fence() {
    let (_, diags) = parse("---\nname: demo\n---\n", "demo");
    let missing = diags
        .iter()
        .find(|d| d.message.contains("`description`"))
        .expect("description is required");
    assert_eq!(missing.line, Some(1));
}

#[test]
fn nested_metadata_keys_do_not_shadow_top_level_ones() {
    let src = "---\nmetadata:\n  name: nested\ndescription: d\nname: Bad\n---\n";
    let (_, diags) = parse(src, "Bad");
    let name_diag = diags
        .iter()
        .find(|d| d.message.contains("lowercase"))
        .expect("Bad is not lowercase");
    assert_eq!(name_diag.line, Some(5), "the top-level `name:` is line 5");
}

#[test]
fn unicode_names_are_valid() {
    let (_, diags) = parse(
        "---\nname: 日本語-skill\ndescription: d\n---\n",
        "日本語-skill",
    );
    assert_eq!(errors(&diags), Vec::<&str>::new());
}

#[test]
fn directory_mismatch_is_a_warning_not_an_error() {
    let (_, diags) = parse("---\nname: alpha\ndescription: d\n---\n", "beta");
    assert_eq!(errors(&diags), Vec::<&str>::new());
    assert!(diags.iter().any(|d| d.message.contains("must match")));
}

#[test]
fn fullwidth_dir_name_matches_after_folding() {
    let (_, diags) = parse("---\nname: demo\ndescription: d\n---\n", "ｄｅｍｏ");
    assert!(!diags.iter().any(|d| d.message.contains("must match")));
}

#[test]
fn unknown_fields_warn_but_do_not_fail() {
    let (meta, diags) = parse(
        "---\nname: demo\ndescription: d\nmodel: opus\n---\n",
        "demo",
    );
    assert_eq!(errors(&diags), Vec::<&str>::new());
    assert_eq!(meta.extra.get("model").map(String::as_str), Some("opus"));
    assert!(diags.iter().any(|d| d.message.contains("unexpected field")));
}

#[test]
fn description_length_limit() {
    let long = "x".repeat(DESCRIPTION_MAX + 1);
    let src = format!("---\nname: demo\ndescription: {long}\n---\n");
    let (_, diags) = parse(&src, "demo");
    assert!(errors(&diags)[0].contains("1-1024"));
}

#[test]
fn allowed_tools_accepts_a_yaml_list() {
    let (meta, _) = parse(
        "---\nname: demo\ndescription: d\nallowed-tools:\n  - Read\n  - Write\n---\n",
        "demo",
    );
    assert_eq!(meta.allowed_tools, vec!["Read", "Write"]);
}

fn write_skill(root: &Path, name: &str, description: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\n"),
    )
    .unwrap();
    dir
}

fn stub_skill(root: &Path, dir: &Path, aliases: Vec<PathBuf>) -> Skill {
    Skill {
        dir: dir.to_path_buf(),
        entry: dir.join("SKILL.md"),
        root: root.to_path_buf(),
        origin: Origin::Global,
        aliases,
        name: "alpha".to_string(),
        meta: SkillMeta::default(),
        diagnostics: Vec::new(),
        support_dirs: Vec::new(),
    }
}

#[test]
fn cached_root_merge_preserves_uncached_alias_semantics() {
    let root_one = PathBuf::from("one");
    let root_two = PathBuf::from("two");
    let primary = root_one.join("alpha");
    let second = root_two.join("alpha");
    let second_alias_one = root_two.join("alias-one");
    let second_alias_two = root_two.join("alias-two");
    let key = PathBuf::from("canonical-alpha");

    let mut uncached = Found::default();
    for dir in [
        &primary,
        &second,
        &second_alias_one,
        &primary,
        &second_alias_one,
        &second_alias_two,
    ] {
        uncached.insert_keyed(key.clone(), stub_skill(&root_one, dir, Vec::new()));
    }

    let mut cached = Found::default();
    cached.insert_keyed(key.clone(), stub_skill(&root_one, &primary, Vec::new()));
    cached.insert_keyed(
        key,
        stub_skill(
            &root_two,
            &second,
            vec![second_alias_one, primary.clone(), second_alias_two],
        ),
    );

    assert_eq!(
        cached.skills[0].aliases, uncached.skills[0].aliases,
        "a cached root must contribute its primary path and every nested alias exactly once"
    );
}

#[test]
fn cached_and_uncached_discovery_results_are_identical() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    write_skill(&global, "alpha", "first");
    let detour = global.join("detour");
    fs::create_dir_all(&detour).unwrap();
    let roots = vec![global.clone(), detour.join("..")];

    let uncached = discover_uncached(&[], &roots, false);
    let mut cache = DiscoveryCache::default();
    let cold = discover_from_roots(&[], &roots, false, &mut cache);
    let warm = discover_from_roots(&[], &roots, false, &mut cache);

    assert_eq!(cold, uncached);
    assert_eq!(warm, uncached);
    assert_eq!(uncached.len(), 1);
    assert_eq!(uncached[0].aliases, vec![roots[1].join("alpha")]);
}

#[test]
fn traversal_io_failure_is_never_cached() {
    let temp = tempdir().unwrap();
    let invalid_root = temp.path().join("invalid\0root");
    let mut cache = DiscoveryCache::default();

    let first = discover_from_roots(&[], std::slice::from_ref(&invalid_root), false, &mut cache);
    let second = discover_from_roots(&[], &[invalid_root], false, &mut cache);

    assert!(first.is_empty());
    assert!(second.is_empty());
    assert_eq!(
        cache.global_scans, 2,
        "an I/O failure must be retried instead of cached as a missing root"
    );
}

#[test]
fn entry_probe_io_failure_makes_the_root_uncacheable() {
    let temp = tempdir().unwrap();
    let invalid_dir = temp.path().join("invalid\0entry");
    let mut fingerprint = FingerprintBuilder::new(temp.path());

    let loaded = load_with_origin_recorded(
        temp.path(),
        &invalid_dir,
        Origin::Global,
        Some(&mut fingerprint),
    );

    assert!(loaded.is_none());
    assert!(
        fingerprint.finish().is_none(),
        "an entry probe error must prevent the partial root scan from being cached"
    );
}

#[test]
fn a_normally_missing_entry_keeps_an_empty_root_cacheable() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    fs::create_dir_all(global.join("empty")).unwrap();
    let mut cache = DiscoveryCache::default();

    let first = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    let second = discover_from_roots(&[], &[global], false, &mut cache);

    assert!(first.is_empty());
    assert!(second.is_empty());
    assert_eq!(cache.global_scans, 1);
}

#[test]
fn failed_rescan_keeps_the_last_successful_snapshot_and_retries() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    fs::create_dir_all(&global).unwrap();
    let old_dir = global.join("old");
    let partial_dir = global.join("partial");
    let old = KeyedSkill {
        canonical_dir: old_dir.clone(),
        skill: stub_skill(&global, &old_dir, Vec::new()),
    };
    let partial = KeyedSkill {
        canonical_dir: partial_dir.clone(),
        skill: stub_skill(&global, &partial_dir, Vec::new()),
    };
    let mut cache = DiscoveryCache::default();
    cache.global_roots.insert(
        global.clone(),
        CachedRoot {
            fingerprint: RootFingerprint::Missing,
            skills: vec![old],
        },
    );

    let published = publish_root_scan(&global, &mut cache, vec![partial], None);

    assert_eq!(published.len(), 1);
    assert_eq!(published[0].skill.dir, old_dir);
    assert_eq!(cache.global_roots[&global].skills[0].skill.dir, old_dir);

    let retried = cached_root(&global, &mut cache);
    assert!(retried.is_empty());
    assert_eq!(cache.global_scans, 1);
}

#[test]
fn failed_initial_scan_publishes_nothing_and_can_retry() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    write_skill(&global, "alpha", "complete");
    let partial_dir = global.join("partial");
    let partial = KeyedSkill {
        canonical_dir: partial_dir.clone(),
        skill: stub_skill(&global, &partial_dir, Vec::new()),
    };
    let mut cache = DiscoveryCache::default();

    let published = publish_root_scan(&global, &mut cache, vec![partial], None);

    assert!(published.is_empty());
    assert!(!cache.global_roots.contains_key(&global));

    let retried = cached_root(&global, &mut cache);
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].skill.name, "alpha");
    assert_eq!(cache.global_scans, 1);
}

#[test]
fn unchanged_global_root_reuses_its_cached_scan() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    write_skill(&global, "alpha", "first");
    let mut cache = DiscoveryCache::default();

    let first = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    let second = discover_from_roots(&[], &[global], false, &mut cache);

    assert_eq!(first.len(), 1);
    assert_eq!(second.len(), 1);
    assert_eq!(
        cache.global_scans, 1,
        "the warm refresh must not walk the root again"
    );
}

#[test]
fn editing_a_skill_invalidates_the_cache_without_a_root_mtime_change() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    let skill_dir = write_skill(&global, "alpha", "first");
    let root_mtime = fs::metadata(&global).unwrap().modified().unwrap();
    let mut cache = DiscoveryCache::default();

    let first = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: alpha\ndescription: second and longer\n---\n",
    )
    .unwrap();
    assert_eq!(
        fs::metadata(&global).unwrap().modified().unwrap(),
        root_mtime,
        "editing a descendant must leave the root directory stamp unchanged for this proof"
    );

    let second = discover_from_roots(&[], &[global], false, &mut cache);

    assert_eq!(first[0].summary(), "first");
    assert_eq!(second[0].summary(), "second and longer");
    assert_eq!(
        cache.global_scans, 2,
        "the entry stamp must invalidate the root snapshot"
    );
}

#[test]
fn only_the_changed_global_root_is_rescanned() {
    let temp = tempdir().unwrap();
    let one = temp.path().join("one");
    let two = temp.path().join("two");
    write_skill(&one, "alpha", "first");
    let changed = write_skill(&two, "beta", "first");
    let mut cache = DiscoveryCache::default();

    let _ = discover_from_roots(&[], &[one.clone(), two.clone()], false, &mut cache);
    fs::write(
        changed.join("SKILL.md"),
        "---\nname: beta\ndescription: changed and longer\n---\n",
    )
    .unwrap();
    let skills = discover_from_roots(&[], &[one, two], false, &mut cache);

    assert_eq!(skills.len(), 2);
    assert_eq!(
        cache.global_scans, 3,
        "two cold roots plus the one dirty root"
    );
}

#[test]
fn category_directory_changes_invalidate_added_renamed_and_deleted_skills() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    let category = global.join("category");
    let alpha = write_skill(&category, "alpha", "first");
    let mut cache = DiscoveryCache::default();

    let initial = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    assert_eq!(initial.len(), 1);

    let beta = write_skill(&category, "beta", "second");
    let added = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    assert_eq!(
        added
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "beta"]
    );

    let renamed = category.join("renamed-alpha");
    fs::rename(&alpha, &renamed).unwrap();
    let after_rename = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    assert_eq!(after_rename.len(), 2);
    assert!(after_rename.iter().any(|skill| skill.dir == renamed));
    assert!(!after_rename.iter().any(|skill| skill.dir == alpha));

    fs::remove_dir_all(&beta).unwrap();
    let after_delete = discover_from_roots(&[], &[global], false, &mut cache);
    assert_eq!(after_delete.len(), 1);
    assert_eq!(after_delete[0].dir, renamed);
    assert_eq!(
        cache.global_scans, 4,
        "each category entry change must invalidate the cached root"
    );
}

#[test]
fn category_entries_invalidate_when_the_directory_timestamp_does_not_change() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    let category = global.join("category");
    write_skill(&category, "alpha", "first");
    let mut before = PathStamp::directory(&category).unwrap();

    write_skill(&category, "beta", "second");
    let after = PathStamp::directory(&category).unwrap();
    before.modified = after.modified;

    assert_ne!(before.children, after.children);
    assert!(
        !before.matches_directory(),
        "the entry inventory must invalidate even when directory timestamps collide"
    );
}

#[test]
fn clearing_the_cache_forces_every_active_root_to_rescan() {
    let temp = tempdir().unwrap();
    let one = temp.path().join("one");
    let two = temp.path().join("two");
    write_skill(&one, "alpha", "first");
    write_skill(&two, "beta", "second");
    let roots = vec![one, two];
    let mut cache = DiscoveryCache::default();

    let initial = discover_from_roots(&[], &roots, false, &mut cache);
    let warm = discover_from_roots(&[], &roots, false, &mut cache);
    assert_eq!(initial, warm);
    assert_eq!(cache.global_scans, 2);

    cache.clear();
    let rescanned = discover_from_roots(&[], &roots, false, &mut cache);

    assert_eq!(rescanned, initial);
    assert_eq!(cache.global_scans, 4);
}

#[test]
fn restoring_an_evicted_global_root_rescans_only_that_root() {
    let temp = tempdir().unwrap();
    let one = temp.path().join("one");
    let two = temp.path().join("two");
    write_skill(&one, "alpha", "first");
    write_skill(&two, "beta", "second");
    let both = vec![one.clone(), two.clone()];
    let mut cache = DiscoveryCache::default();

    let initial = discover_from_roots(&[], &both, false, &mut cache);
    let reduced = discover_from_roots(&[], std::slice::from_ref(&one), false, &mut cache);
    let restored = discover_from_roots(&[], &both, false, &mut cache);

    assert_eq!(initial.len(), 2);
    assert_eq!(
        reduced
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha"]
    );
    assert_eq!(restored, initial);
    assert_eq!(
        cache.global_scans, 3,
        "the retained root stays warm while the restored root scans once"
    );
}

#[test]
fn disabling_global_discovery_keeps_the_cache_warm() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    write_skill(&global, "alpha", "first");
    let mut cache = DiscoveryCache::default();

    let _ = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    let hidden = discover_from_roots(&[], &[], false, &mut cache);
    let restored = discover_from_roots(&[], &[global], false, &mut cache);

    assert!(hidden.is_empty());
    assert_eq!(restored.len(), 1);
    assert_eq!(cache.global_scans, 1);
}

#[test]
fn internal_filtering_reuses_the_unfiltered_snapshot() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("global");
    let dir = write_skill(&global, "private", "hidden");
    fs::write(
        dir.join("SKILL.md"),
        "---\nname: private\ndescription: hidden\nmetadata:\n  internal: true\n---\n",
    )
    .unwrap();
    let mut cache = DiscoveryCache::default();

    let hidden = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    let shown = discover_from_roots(&[], &[global], true, &mut cache);

    assert!(hidden.is_empty());
    assert_eq!(shown.len(), 1);
    assert_eq!(cache.global_scans, 1);
}

#[test]
fn a_missing_global_root_is_rechecked_when_it_appears() {
    let temp = tempdir().unwrap();
    let global = temp.path().join("later");
    let mut cache = DiscoveryCache::default();

    let missing = discover_from_roots(&[], std::slice::from_ref(&global), false, &mut cache);
    write_skill(&global, "alpha", "appeared");
    let present = discover_from_roots(&[], &[global], false, &mut cache);

    assert!(missing.is_empty());
    assert_eq!(present.len(), 1);
    assert_eq!(cache.global_scans, 2);
}
