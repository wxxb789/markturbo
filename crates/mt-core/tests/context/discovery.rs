use super::*;

#[test]
fn deep_root_nested_order_uses_cwd_not_target_ancestors() {
    let fixture = Fixture::load("deep");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.project_root, Some(fixture.input.workspace.clone()));
    assert_eq!(
        context
            .sources
            .iter()
            .map(|source| &source.path)
            .collect::<Vec<_>>(),
        vec![
            &fixture.input.workspace.join("AGENTS.md"),
            &fixture.input.workspace.join("nested/AGENTS.md"),
        ]
    );
    assert_eq!(context.automatic_text(), "ROOT_SENTINEL\n\nNESTED_SENTINEL");
    assert_eq!(
        context.sources[1].scope,
        fixture.input.workspace.join("nested")
    );
    assert_eq!(
        context.sources[1].project_bytes_before,
        "ROOT_SENTINEL".len()
    );
    assert_eq!(context.input, fixture.input);
}

#[test]
fn sibling_instruction_is_excluded_even_when_target_is_in_sibling() {
    let fixture = Fixture::load("deep");
    let context = fixture.resolve();
    assert!(!context.sources.iter().any(|source| {
        source
            .path
            .starts_with(fixture.input.workspace.join("sibling"))
    }));
    assert!(!context.automatic_text().contains("SIBLING_SENTINEL"));
}

#[test]
fn outside_target_and_cwd_are_rejected_by_physical_membership() {
    let mut fixture = Fixture::load("outside");
    fixture.input.target = fixture.temp.path().join("outside.md");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::InvalidInput);
    assert!(has_diagnostic(&context, "context.outside-workspace"));
    assert!(context.sources.is_empty());
    fixture.input.target = fixture.input.workspace.join("task.md");
    fixture.input.cwd = fixture.temp.path().to_path_buf();
    assert_eq!(fixture.resolve().status, ResolutionStatus::InvalidInput);
    let outside = fixture.temp.path().join("outside-directory");
    write(&outside.join("task.md"), "OUTSIDE_SENTINEL");
    let alias = fixture.input.workspace.join("external-alias");
    directory_alias(&outside, &alias);
    fixture.input.cwd = fixture.input.workspace.clone();
    fixture.input.target = alias.join("task.md");
    assert!(has_diagnostic(
        &fixture.resolve(),
        "context.outside-workspace"
    ));
    fixture.input.target = fixture.input.workspace.join("task.md");
    fixture.input.cwd = alias.clone();
    assert!(has_diagnostic(
        &fixture.resolve(),
        "context.outside-workspace"
    ));
    remove_directory_alias(&alias);
}

#[test]
fn workspace_alias_uses_physical_membership_without_rewriting_lexical_cwd() {
    let mut fixture = Fixture::load("deep");
    let workspace = fixture.input.workspace.clone();
    let alias = fixture.temp.path().join("workspace-alias");
    directory_alias(&workspace, &alias);
    fixture.input.workspace = alias.clone();
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.input.cwd, workspace.join("nested/deep"));
    assert_eq!(context.project_root, Some(workspace.clone()));
    assert_eq!(context.sources[0].scope, workspace);
    assert!(
        context
            .select_sources(&[0, 1])
            .expect("physical workspace alias selection")
            .revalidate()
            .is_ok()
    );
    remove_directory_alias(&alias);
}

#[test]
fn missing_removed_and_renamed_sources_invalidate_selection() {
    for rename in [false, true] {
        let fixture = Fixture::load("removed");
        let context = fixture.resolve();
        let selected = context.select_sources(&[0]).expect("named source");
        assert!(selected.revalidate().is_ok());
        let source = fixture.input.workspace.join("AGENTS.md");
        if rename {
            fs::rename(&source, source.with_file_name("RENAMED.md")).expect("rename instruction");
        } else {
            fs::remove_file(&source).expect("remove instruction");
        }
        assert!(selected.revalidate().is_err());
        let current = fixture.resolve();
        assert!(current.sources.is_empty());
        assert!(has_diagnostic(&current, "context.no-instructions"));
        assert_eq!(current.status, ResolutionStatus::Resolved);
    }
}

#[test]
fn multiple_discovery_aliases_preserve_occurrences_and_physical_identity() {
    let mut fixture = Fixture::load("aliases");
    let alias = fixture.temp.path().join("home-alias");
    directory_alias(&fixture.input.workspace, &alias);
    fixture.input.codex_home = alias.clone();
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources.len(), 2);
    assert_eq!(context.contents.len(), 1);
    assert_eq!(context.sources[0].path, alias.join("AGENTS.md"));
    assert_eq!(
        context.sources[1].path,
        fixture.input.workspace.join("AGENTS.md")
    );
    assert_eq!(
        context.sources[0].physical_path,
        context.sources[1].physical_path
    );
    assert_eq!(context.sources[1].project_bytes_before, 0);
    assert_eq!(context.sources[1].included_bytes, "SHARED_SENTINEL".len());
    assert_eq!(
        context.automatic_text(),
        "SHARED_SENTINEL\n\n--- project-doc ---\n\nSHARED_SENTINEL"
    );
    let selected = context
        .select_sources(&[0, 1])
        .expect("explicit alias selection");
    assert_eq!(selected.sources().len(), 2);
    assert_eq!(selected.contents().len(), 1);
    assert!(selected.revalidate().is_ok());
    remove_directory_alias(&alias);
    directory_alias(&fixture.temp.path().join("alternate"), &alias);
    assert!(selected.revalidate().is_err());
    remove_directory_alias(&alias);
}

#[test]
fn lexical_execution_cwd_is_preserved_through_directory_alias() {
    let mut fixture = Fixture::load("deep");
    let alias = fixture.input.workspace.join("execution-alias");
    directory_alias(&fixture.input.workspace.join("nested"), &alias);
    fixture.input.cwd = alias.join("deep");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.input.cwd, fixture.input.cwd);
    assert_eq!(context.sources[1].path, alias.join("AGENTS.md"));
    assert_eq!(context.sources[1].scope, alias);
    assert_eq!(
        context.sources[1].physical_path,
        Some(
            fs::canonicalize(fixture.input.workspace.join("nested/AGENTS.md"))
                .expect("physical identity")
        )
    );
    assert!(
        context
            .select_sources(&[0, 1])
            .expect("lexical alias selection")
            .revalidate()
            .is_ok()
    );
    remove_directory_alias(&alias);
}

#[test]
fn global_lossy_utf8_tracks_raw_included_bytes_without_projection_failure() {
    let fixture = Fixture::load("removed");
    write(
        &fixture.input.codex_home.join("AGENTS.md"),
        [b' ', 0xff, b' '],
    );
    let context = fixture.resolve();
    assert_eq!(context.sources[0].raw_bytes, 3);
    assert_eq!(context.sources[0].included_bytes, 1);
    assert_eq!(context.contents[0].text, "\u{fffd}");
    assert!(
        context
            .select_sources(&[0])
            .expect("lossy global selection")
            .revalidate()
            .is_ok()
    );
}

#[test]
fn duplicate_content_and_directives_report_all_provenance_after_budget() {
    let mut fixture = Fixture::load("duplicates");
    let context = fixture.resolve();
    assert_eq!(context.sources.len(), 3);
    assert_eq!(context.contents.len(), 2);
    assert_eq!(
        context
            .sources
            .iter()
            .map(|source| &source.path)
            .collect::<Vec<_>>(),
        vec![
            &fixture.input.workspace.join("AGENTS.md"),
            &fixture.input.workspace.join("nested/AGENTS.md"),
            &fixture.input.workspace.join("nested/deep/AGENTS.md"),
        ]
    );
    assert_eq!(
        context.sources[0].content_index,
        context.sources[1].content_index
    );
    assert_eq!(
        context.sources[1].project_bytes_before,
        "DUP_SENTINEL".len()
    );
    assert_eq!(
        context.sources[2].project_bytes_before,
        2 * "DUP_SENTINEL".len()
    );
    assert!(has_diagnostic(&context, "context.duplicate-source"));
    let duplicates: Vec<_> = context
        .diagnostics
        .iter()
        .filter(|d| d.source == "context.duplicate-directive")
        .collect();
    assert_eq!(duplicates.len(), 2);
    assert!(duplicates.iter().all(|d| d.line == Some(1)));
    assert!(
        duplicates[0]
            .message
            .contains(&context.sources[1].path.display().to_string())
    );
    assert!(
        duplicates[1]
            .message
            .contains(&context.sources[2].path.display().to_string())
    );
    assert_eq!(context.diagnostics, fixture.resolve().diagnostics);
    fixture.input.project_doc_max_bytes = 2 * "DUP_SENTINEL".len();
    let budgeted = fixture.resolve();
    assert_eq!(budgeted.sources.len(), 2);
    assert_eq!(budgeted.contents.len(), 1);
    assert_eq!(
        budgeted
            .sources
            .iter()
            .map(|source| source.included_bytes)
            .sum::<usize>(),
        fixture.input.project_doc_max_bytes
    );
}

#[test]
fn malformed_metadata_import_and_scope_remain_opaque_with_diagnostics() {
    let fixture = Fixture::load("opaque");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources[0].scope, fixture.input.workspace);
    assert!(context.automatic_text().contains("OPAQUE_SENTINEL"));
    for code in [
        "context.unsupported-metadata",
        "context.malformed-metadata",
        "context.unsupported-import",
        "context.unsupported-scope",
    ] {
        assert!(
            has_diagnostic(&context, code),
            "missing diagnostic code {code}"
        );
    }
    assert!(
        context
            .diagnostics
            .iter()
            .any(|d| d.source == "context.unsupported-scope" && d.line == Some(3))
    );
}

#[test]
fn global_override_and_project_precedence_use_frozen_separators() {
    let fixture = Fixture::load("precedence");
    let context = fixture.resolve();
    assert_eq!(
        context.sources.iter().map(|s| s.rule).collect::<Vec<_>>(),
        vec![
            InclusionRule::GlobalOverride,
            InclusionRule::ProjectOverride,
            InclusionRule::ProjectAgents,
        ]
    );
    assert_eq!(
        context.sources.iter().map(|s| s.origin).collect::<Vec<_>>(),
        vec![Origin::Global, Origin::Workspace, Origin::Workspace]
    );
    assert_eq!(
        context.automatic_text(),
        "GLOBAL_OVERRIDE_SENTINEL\n\n--- project-doc ---\n\nROOT_OVERRIDE_SENTINEL\n\nNESTED_SENTINEL"
    );
    assert_eq!(
        context.sources[0].included_bytes,
        "GLOBAL_OVERRIDE_SENTINEL".len()
    );
    assert_eq!(context.sources[1].project_bytes_before, 0);
}

#[test]
fn unsupported_local_and_remote_imports_are_not_followed() {
    let fixture = Fixture::load("import");
    let context = fixture.resolve();
    assert_eq!(context.sources.len(), 1);
    assert!(!context.automatic_text().contains("NOT_IMPORTED_SENTINEL"));
    assert_eq!(
        context
            .diagnostics
            .iter()
            .filter(|d| d.source == "context.unsupported-import")
            .map(|d| d.line)
            .collect::<Vec<_>>(),
        vec![Some(1), Some(2)]
    );
}

#[test]
fn platform_case_and_separators_follow_filesystem_identity() {
    let mut fixture = Fixture::load("platform");
    #[cfg(windows)]
    let workspace_is_alias = {
        fixture.input.workspace = PathBuf::from(
            fixture
                .input
                .workspace
                .to_string_lossy()
                .to_ascii_uppercase()
                .replace('\\', "/"),
        );
        fixture.input.target =
            PathBuf::from(fixture.input.target.to_string_lossy().replace('\\', "/"));
        true
    };
    #[cfg(not(windows))]
    let workspace_is_alias = {
        let alternate = fixture.temp.path().join("WORKSPACE");
        let is_alias = match fs::create_dir(&alternate) {
            Ok(()) => false,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => true,
            Err(error) => panic!("case directory probe failed: {error}"),
        };
        fixture.input.workspace = alternate;
        is_alias
    };

    let context = fixture.resolve();
    if workspace_is_alias {
        assert_eq!(context.status, ResolutionStatus::Resolved);
        assert_eq!(context.input, fixture.input);
        assert_eq!(
            context.sources[0].scope,
            fixture.input.cwd.parent().expect("lexical root")
        );
        assert!(
            context
                .select_sources(&[0])
                .expect("case alias selection")
                .revalidate()
                .is_ok()
        );
    } else {
        // A distinct, differently cased existing directory is not an alias.
        assert_eq!(context.status, ResolutionStatus::InvalidInput);
        assert!(has_diagnostic(&context, "context.outside-workspace"));
    }
}

#[test]
fn empty_project_override_suppresses_fallback_but_empty_global_override_does_not() {
    let fixture = Fixture::load("fallback");
    let context = fixture.resolve();
    assert_eq!(context.sources.len(), 3);
    assert_eq!(context.sources[0].rule, InclusionRule::GlobalAgents);
    assert_eq!(context.sources[1].rule, InclusionRule::ProjectOverride);
    assert_eq!(context.sources[1].raw_bytes, 3);
    assert_eq!(context.sources[1].included_bytes, 0);
    assert_eq!(context.sources[1].content_index, None);
    assert_eq!(context.sources[2].rule, InclusionRule::ProjectFallback);
    assert_eq!(
        context.sources[2].path,
        fixture.input.workspace.join("nested/TEAM.md")
    );
    assert_eq!(context.sources[2].project_bytes_before, 0);
    assert_eq!(
        context.automatic_text(),
        "GLOBAL_FALLBACK_SENTINEL\n\n--- project-doc ---\n\nTEAM_SENTINEL"
    );
}

#[test]
fn whitespace_normalized_nested_fallback_resolves_selects_and_round_trips() {
    let fixture = Fixture::load("nested-fallback");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources.len(), 2);
    assert!(
        context
            .sources
            .iter()
            .all(|source| source.rule == InclusionRule::ProjectFallback)
    );
    assert_eq!(context.sources[0].scope, fixture.input.workspace);
    assert_eq!(
        context.sources[1].scope,
        fixture.input.workspace.join("nested")
    );
    for source in &context.sources {
        assert_eq!(source.path, source.scope.join("docs/TEAM.md"));
        assert_ne!(source.path.parent(), Some(source.scope.as_path()));
    }
    let selected = context
        .select_sources(&[0, 1])
        .expect("nested fallback sources are selectable");
    let wire = serde_json::to_vec(&selected).expect("local selected fallback wire");
    let decoded: mt_core::agent_artifacts::context::SelectedContext =
        serde_json::from_slice(&wire).expect("nested fallback decode");
    assert_eq!(decoded, selected);
    assert!(decoded.revalidate().is_ok());
}

#[test]
fn raw_byte_truncation_is_lossy_and_global_and_separators_do_not_consume_budget() {
    let mut fixture = Fixture::load("budget");
    fixture.input.project_doc_max_bytes = 2;
    let context = fixture.resolve();
    assert_eq!(context.sources.len(), 2);
    assert_eq!(context.sources[1].included_bytes, 2);
    assert_eq!(context.sources[1].raw_bytes, "\u{20ac}ROOT_SENTINEL".len());
    assert!(context.sources[1].is_truncated());
    assert_eq!(
        context.contents[context.sources[1].content_index.expect("truncated content")].text,
        "\u{fffd}"
    );
    assert_eq!(context.sources[0].included_bytes, "GLOBAL_SENTINEL".len());
    assert_eq!(
        context.automatic_text(),
        "GLOBAL_SENTINEL\n\n--- project-doc ---\n\n\u{fffd}"
    );
    let selected = context.select_sources(&[1]).expect("truncated source");
    write(
        &fixture.input.workspace.join("AGENTS.md"),
        "\u{20ac}CHANGED_SUFFIX_SENTINEL",
    );
    assert!(selected.revalidate().is_err());
}

#[test]
fn untrusted_and_zero_budget_retain_global_but_never_skill_bodies() {
    for untrusted in [false, true] {
        let mut fixture = Fixture::load("budget");
        if untrusted {
            fixture.input.project_trust = ProjectTrust::Untrusted;
        } else {
            fixture.input.project_doc_max_bytes = 0;
        }
        let dir = fixture.input.workspace.join(".agents/skills/demo");
        let skill = Skill {
            entry: dir.join("SKILL.md"),
            root: dir.parent().expect("catalog root").to_path_buf(),
            dir,
            origin: Origin::Workspace,
            aliases: Vec::new(),
            name: "demo".to_string(),
            meta: SkillMeta::default(),
            diagnostics: Vec::new(),
            support_dirs: Vec::new(),
        };
        let context = resolve(&fixture.input, std::slice::from_ref(&skill));
        assert_eq!(context.status, ResolutionStatus::Resolved);
        assert_eq!(context.sources.len(), 1);
        assert_eq!(context.automatic_text(), "GLOBAL_SENTINEL");
        assert_eq!(context.available_skills, vec![skill]);
        assert!(
            context
                .select_sources(&[0])
                .expect("global selection")
                .revalidate()
                .is_ok()
        );
    }
}

#[test]
fn skill_catalog_alone_never_includes_bodies_but_explicit_filename_fallback_does() {
    for filename in ["SKILL.md", "skill.md"] {
        let mut fixture = Fixture::load("removed");
        let entry = fixture.input.cwd.join(filename);
        write(&entry, "SKILL_BODY_SENTINEL");
        let skill = Skill {
            dir: fixture.input.cwd.clone(),
            entry: entry.clone(),
            root: fixture.input.workspace.clone(),
            origin: Origin::Workspace,
            aliases: Vec::new(),
            name: "demo".to_string(),
            meta: SkillMeta::default(),
            diagnostics: Vec::new(),
            support_dirs: Vec::new(),
        };
        let context = resolve(&fixture.input, std::slice::from_ref(&skill));
        assert_eq!(context.available_skills, vec![skill.clone()]);
        assert!(!context.automatic_text().contains("SKILL_BODY_SENTINEL"));
        fs::remove_file(fixture.input.workspace.join("AGENTS.md"))
            .expect("remove built-in candidate");
        fixture.input.fallback_filenames = vec![filename.to_string()];
        let fallback = resolve(&fixture.input, std::slice::from_ref(&skill));
        assert_eq!(fallback.status, ResolutionStatus::Resolved);
        assert_eq!(fallback.sources.len(), 1);
        assert_eq!(fallback.sources[0].rule, InclusionRule::ProjectFallback);
        assert_eq!(fallback.sources[0].path, entry);
        assert_eq!(fallback.automatic_text(), "SKILL_BODY_SENTINEL");
        assert_eq!(fallback.available_skills, vec![skill]);
        assert!(
            fallback
                .select_sources(&[0])
                .expect("explicit instruction fallback selection")
                .revalidate()
                .is_ok()
        );
    }
}

#[test]
fn no_marker_empty_markers_and_nearest_marker_use_execution_cwd() {
    let mut fixture = Fixture::load("deep");
    fs::remove_file(fixture.input.workspace.join(".git")).expect("remove root marker");
    assert_eq!(
        fixture.resolve().project_root,
        Some(fixture.input.cwd.clone())
    );
    assert!(fixture.resolve().sources.is_empty());
    write(&fixture.input.workspace.join(".git"), "MARKER_SENTINEL");
    fixture.input.project_root_markers.clear();
    assert_eq!(
        fixture.resolve().project_root,
        Some(fixture.input.cwd.clone())
    );
    fixture.input.project_root_markers.push(".git".to_string());
    write(
        &fixture.input.workspace.join("nested/.git"),
        "NEAREST_MARKER_SENTINEL",
    );
    let context = fixture.resolve();
    assert_eq!(
        context.project_root,
        Some(fixture.input.workspace.join("nested"))
    );
    assert_eq!(context.sources.len(), 1);
}

#[test]
fn no_marker_watches_probed_ancestors_until_a_new_marker_expands_the_chain() {
    let mut fixture = Fixture::load("deep");
    // A fixture-specific name makes this independent of markers above the
    // platform temp directory, without changing the process's filesystem.
    let marker = format!(
        ".context-root-{}",
        fixture
            .temp
            .path()
            .file_name()
            .expect("unique fixture name")
            .to_string_lossy()
    );
    fixture.input.project_root_markers = vec![marker.clone()];
    fixture.input.fallback_filenames = vec!["docs/TEAM.md".to_string()];
    fs::create_dir(fixture.input.workspace.join("docs")).expect("ancestor fallback directory");
    write(&fixture.input.cwd.join("AGENTS.md"), "CWD_SENTINEL");
    let context = fixture.resolve();
    assert_eq!(context.project_root, Some(fixture.input.cwd.clone()));
    assert_eq!(context.automatic_text(), "CWD_SENTINEL");
    let selected = context.select_sources(&[0]).expect("cwd-only selection");
    let paths = context.watch_paths();
    let directories = context.watch_directories();
    for ancestor in fixture.input.cwd.ancestors() {
        assert!(paths.contains(&ancestor.join(&marker)));
        assert!(directories.contains(&ancestor.to_path_buf()));
    }
    assert!(!paths.contains(&fixture.input.workspace.join("AGENTS.md")));
    assert!(!paths.contains(&fixture.input.workspace.join("docs/TEAM.md")));
    assert!(!directories.contains(&fixture.input.workspace.join("docs")));

    let new_marker = fixture.input.workspace.join(&marker);
    write(&new_marker, "NEW_MARKER_SENTINEL");
    assert!(
        paths.contains(&new_marker),
        "marker creation must be an exact context event"
    );
    assert!(selected.revalidate().is_err());
    let current = fixture.resolve();
    assert_eq!(current.project_root, Some(fixture.input.workspace.clone()));
    assert_eq!(
        current.automatic_text(),
        "ROOT_SENTINEL\n\nNESTED_SENTINEL\n\nCWD_SENTINEL"
    );
    assert!(
        !current
            .watch_paths()
            .contains(&fixture.temp.path().join(&marker))
    );
    assert!(
        !current
            .watch_directories()
            .contains(&fixture.temp.path().to_path_buf())
    );
}

#[test]
fn empty_marker_configuration_adds_no_ancestor_marker_or_instruction_watches() {
    let mut fixture = Fixture::load("deep");
    fixture.input.project_root_markers.clear();
    let context = fixture.resolve();
    let paths = context.watch_paths();
    assert!(
        fixture
            .input
            .cwd
            .ancestors()
            .all(|ancestor| !paths.contains(&ancestor.join(".git")))
    );
    assert!(!paths.contains(&fixture.input.workspace.join("AGENTS.md")));
    assert!(
        !context
            .watch_directories()
            .contains(&fixture.temp.path().to_path_buf())
    );
}

#[test]
fn discovery_candidates_content_and_root_changes_invalidate_same_input_selection() {
    for change in ["override", "fallback", "root", "content", "global"] {
        let mut fixture = Fixture::load("removed");
        fixture.input.fallback_filenames = vec!["TEAM.md".to_string()];
        let selected = fixture
            .resolve()
            .select_sources(&[0])
            .expect("frozen selection");
        assert!(selected.revalidate().is_ok());
        let path = match change {
            "override" => fixture.input.workspace.join("AGENTS.override.md"),
            "fallback" => fixture.input.cwd.join("TEAM.md"),
            "root" => fixture.input.cwd.join(".git"),
            "content" => fixture.input.workspace.join("AGENTS.md"),
            "global" => fixture.input.codex_home.join("AGENTS.md"),
            _ => unreachable!("fixed fixture changes"),
        };
        write(&path, "CHANGED_SENTINEL");
        assert!(
            selected.revalidate().is_err(),
            "change not detected: {change}"
        );
    }
}

#[test]
fn discovery_watches_stop_at_root_and_include_global_and_fallback_parents() {
    let mut fixture = Fixture::load("deep");
    fixture.input.fallback_filenames = vec!["docs/TEAM.md".to_string()];
    fs::create_dir(fixture.input.workspace.join("docs")).expect("fallback directory");
    let watches = fixture.resolve().watch_directories();
    for path in [
        &fixture.input.cwd,
        &fixture.input.workspace,
        &fixture.input.codex_home,
    ] {
        assert!(
            watches.contains(&path.to_path_buf()),
            "missing watch directory {}",
            path.display()
        );
    }
    assert!(watches.contains(&fixture.input.workspace.join("docs")));
    assert!(!watches.contains(&fixture.temp.path().to_path_buf()));
    assert!(watches.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn exact_watch_paths_include_missing_candidates_and_only_nearest_root_markers() {
    let mut fixture = Fixture::load("deep");
    fixture.input.fallback_filenames = vec![" docs/TEAM.md ".to_string()];
    let context = fixture.resolve();
    let paths = context.watch_paths();
    for directory in [
        &fixture.input.workspace,
        &fixture.input.workspace.join("nested"),
        &fixture.input.cwd,
    ] {
        assert!(paths.contains(&directory.join(".git")));
        assert!(paths.contains(&directory.join("AGENTS.override.md")));
    }
    assert!(paths.contains(&fixture.input.cwd.join("AGENTS.md")));
    assert!(paths.contains(&fixture.input.cwd.join("docs/TEAM.md")));
    assert!(paths.contains(&fixture.input.cwd.join("docs")));
    assert!(paths.contains(&fixture.input.codex_home.join("AGENTS.override.md")));
    assert!(paths.contains(&fixture.input.codex_home.join("AGENTS.md")));
    assert!(!paths.contains(&fixture.temp.path().join(".git")));
    assert!(!paths.contains(&fixture.input.workspace.join(".git/HEAD")));
    assert!(!paths.contains(&fixture.input.workspace.join("sibling/AGENTS.md")));
    assert!(!paths.contains(&fixture.input.workspace.join("docs/TEAM.md")));
    assert!(paths.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(paths, context.watch_paths());
}

#[test]
fn exact_watch_paths_preserve_aliases_and_exclude_shadowed_candidates() {
    let mut fixture = Fixture::load("aliases");
    let alias = fixture.temp.path().join("watch-home-alias");
    directory_alias(&fixture.input.workspace, &alias);
    fixture.input.codex_home = alias.clone();
    let paths = fixture.resolve().watch_paths();
    assert!(paths.contains(&alias));
    assert!(paths.contains(&alias.join("AGENTS.md")));
    assert!(paths.contains(&fixture.input.workspace.join("AGENTS.md")));
    assert!(
        paths.contains(
            &fs::canonicalize(fixture.input.workspace.join("AGENTS.md"))
                .expect("physical instruction identity")
        )
    );
    remove_directory_alias(&alias);

    let mut fixture = Fixture::load("precedence");
    fixture.input.fallback_filenames = vec!["TEAM.md".to_string()];
    let paths = fixture.resolve().watch_paths();
    assert!(paths.contains(&fixture.input.codex_home.join("AGENTS.override.md")));
    assert!(paths.contains(&fixture.input.workspace.join("AGENTS.override.md")));
    assert!(!paths.contains(&fixture.input.codex_home.join("AGENTS.md")));
    assert!(!paths.contains(&fixture.input.workspace.join("AGENTS.md")));
    assert!(!paths.contains(&fixture.input.workspace.join("TEAM.md")));
}

#[test]
fn markers_above_nearest_root_do_not_change_discovery_or_watches() {
    let fixture = Fixture::load("deep");
    let context = fixture.resolve();
    let selected = context
        .select_sources(&[0, 1])
        .expect("nearest-root selection");
    write(&fixture.temp.path().join(".git"), "DISTANT_MARKER_SENTINEL");
    let current = fixture.resolve();
    assert_eq!(current.project_root, context.project_root);
    assert_eq!(current.discovery_digest, context.discovery_digest);
    assert_eq!(current.watch_directories(), context.watch_directories());
    assert!(selected.revalidate().is_ok());
    fs::remove_file(fixture.input.workspace.join(".git")).expect("remove nearest marker");
    assert!(selected.revalidate().is_err());
}
