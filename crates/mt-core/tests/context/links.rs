use super::*;

#[test]
fn marker_metadata_errors_warn_and_continue_without_discarding_project_sources() {
    let mut fixture = Fixture::load("deep");
    let cycle = fixture.input.cwd.join("marker-cycle");
    directory_alias(&cycle, &cycle);
    fixture.input.project_root_markers =
        vec!["marker-cycle/marker".to_string(), ".git".to_string()];
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.project_root, Some(fixture.input.workspace.clone()));
    assert_eq!(context.sources.len(), 2);
    assert!(
        context
            .sources
            .iter()
            .all(|source| source.content_index.is_some())
    );
    assert!(
        context
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.source == "context.cyclic-discovery"
                && diagnostic.severity == Severity::Warning)
    );
    assert!(!has_diagnostic(&context, "context.project-unavailable"));
    assert!(
        context
            .select_sources(&[0, 1])
            .expect("chain after ignored marker error")
            .revalidate()
            .is_ok()
    );
    remove_directory_alias(&cycle);
}

#[test]
fn root_marker_strings_are_verbatim_including_empty_and_parent_segments() {
    for marker in ["", "../marker-sentinel"] {
        let mut fixture = Fixture::load("deep");
        if !marker.is_empty() {
            write(
                &fixture
                    .input
                    .cwd
                    .parent()
                    .expect("marker parent")
                    .join("marker-sentinel"),
                "VERBATIM_MARKER_SENTINEL",
            );
        }
        fixture.input.project_root_markers = vec![marker.to_string()];
        let context = fixture.resolve();
        assert_eq!(context.status, ResolutionStatus::Resolved);
        assert_eq!(context.project_root, Some(fixture.input.cwd.clone()));
        assert!(!has_diagnostic(
            &context,
            "context.unsupported-configuration"
        ));
        if marker.is_empty() {
            assert!(
                !context.watch_directories().contains(
                    &fixture
                        .input
                        .cwd
                        .parent()
                        .expect("cwd parent")
                        .to_path_buf()
                )
            );
        }
    }
    let mut fixture = Fixture::load("deep");
    let marker_dir = fixture.input.workspace.join("nested/ marker-dir");
    write(&marker_dir.join(".git"), "VERBATIM_MARKER_SENTINEL");
    fixture.input.project_root_markers = vec![" marker-dir/.git".to_string()];
    let context = fixture.resolve();
    assert_eq!(
        context.project_root,
        Some(fixture.input.workspace.join("nested"))
    );
    assert_eq!(context.sources.len(), 1);
    assert!(context.watch_directories().contains(&marker_dir));
}

#[test]
fn shadowed_content_changes_do_not_change_discovery_digest_or_selection() {
    let mut fixture = Fixture::load("precedence");
    fixture.input.fallback_filenames = vec!["TEAM.md".to_string()];
    let context = fixture.resolve();
    let selected = context
        .select_sources(&[0, 1])
        .expect("winning sources only");
    for path in [
        fixture.input.codex_home.join("AGENTS.md"),
        fixture.input.workspace.join("AGENTS.md"),
        fixture.input.workspace.join("TEAM.md"),
    ] {
        write(&path, "SHADOWED_BODY_SENTINEL");
    }
    let current = fixture.resolve();
    assert_eq!(current.status, ResolutionStatus::Resolved);
    assert_eq!(current.discovery_digest, context.discovery_digest);
    assert!(!current.automatic_text().contains("SHADOWED_BODY_SENTINEL"));
    assert!(selected.revalidate().is_ok());
}

#[cfg(windows)]
#[test]
fn unreadable_shadowed_global_and_project_files_are_not_probed_or_read() {
    use std::os::windows::fs::OpenOptionsExt;

    let mut fixture = Fixture::load("precedence");
    fixture.input.fallback_filenames = vec!["TEAM.md".to_string()];
    let fallback = fixture.input.workspace.join("TEAM.md");
    write(&fallback, "SHADOWED_FALLBACK_SENTINEL");
    let context = fixture.resolve();
    let selected = context.select_sources(&[0, 1]).expect("winning sources");
    let _locks: Vec<_> = [
        fixture.input.codex_home.join("AGENTS.md"),
        fixture.input.workspace.join("AGENTS.md"),
        fallback,
    ]
    .into_iter()
    .map(|path| {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .expect("exclusive shadowed file lock")
    })
    .collect();
    let current = fixture.resolve();
    assert_eq!(current.status, ResolutionStatus::Resolved);
    assert_eq!(current.discovery_digest, context.discovery_digest);
    assert!(!has_diagnostic(&current, "context.global-read"));
    assert!(!has_diagnostic(&current, "context.project-read"));
    assert!(selected.revalidate().is_ok());
}

#[test]
fn local_discovery_digest_round_trips_without_entering_assumptions() {
    let fixture = Fixture::load("deep");
    let context = fixture.resolve();
    let selected = context
        .select_sources(&[0])
        .expect("local named-source selection");
    assert!(context.discovery_digest.is_some());
    assert_eq!(selected.discovery_digest(), context.discovery_digest);
    let wire = serde_json::to_value(&selected).expect("local selection wire");
    assert_eq!(
        wire["discovery_digest"],
        serde_json::to_value(context.discovery_digest).expect("local digest wire")
    );
    let snapshot: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../assets/context-profiles/codex-agents-md-2026-08-29.json"
    ))
    .expect("frozen assumptions");
    assert_eq!(wire["assumptions"], snapshot["assumptions"]);
    let decoded: mt_core::agent_artifacts::context::SelectedContext =
        serde_json::from_value(wire).expect("local selection decode");
    assert_eq!(decoded, selected);
    assert!(decoded.revalidate().is_ok());
}

#[test]
fn broken_directory_alias_candidates_are_missing_and_fallback_applies() {
    let mut fixture = Fixture::load("removed");
    fs::remove_file(fixture.input.workspace.join("AGENTS.md")).expect("remove built-in candidate");
    let target = fixture.temp.path().join("removed-alias-target");
    write(&target.join("AGENTS.md"), "REMOVED_TARGET_SENTINEL");
    let alias = fixture.input.cwd.join("broken");
    directory_alias(&target, &alias);
    fs::remove_file(target.join("AGENTS.md")).expect("remove alias target source");
    fs::remove_dir(&target).expect("leave a genuinely broken alias");
    fixture.input.fallback_filenames = vec!["broken/AGENTS.md".to_string(), "TEAM.md".to_string()];
    write(&fixture.input.cwd.join("TEAM.md"), "FALLBACK_SENTINEL");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources.len(), 1);
    assert_eq!(context.sources[0].rule, InclusionRule::ProjectFallback);
    assert_eq!(context.sources[0].path, fixture.input.cwd.join("TEAM.md"));
    assert!(!has_diagnostic(&context, "context.project-read"));
    assert!(!has_diagnostic(&context, "context.cyclic-discovery"));
    assert_eq!(context.automatic_text(), "FALLBACK_SENTINEL");
    assert!(
        context
            .select_sources(&[0])
            .expect("fallback after missing alias")
            .revalidate()
            .is_ok()
    );
    remove_directory_alias(&alias);
}

#[test]
fn unsupported_profile_configuration_and_explicit_invalid_home_are_diagnosed() {
    let mut fixture = Fixture::load("removed");
    fixture.input.profile_id = "other-harness".to_string();
    assert_eq!(fixture.resolve().status, ResolutionStatus::InventoryOnly);
    fixture.input.profile_id = CODEX_PROFILE_ID.to_string();
    fixture.input.codex_home = fixture.temp.path().join("nonexistent-home");
    assert_eq!(fixture.resolve().status, ResolutionStatus::InvalidInput);
    fixture.input.codex_home = fixture.temp.path().join("home");
    fixture.input.fallback_filenames = vec!["../outside.md".to_string()];
    assert!(has_diagnostic(
        &fixture.resolve(),
        "context.unsupported-configuration"
    ));
    fixture.input.fallback_filenames.clear();
    for claim in ["layered_config", "sandbox", "environments", "plugins"] {
        let mut value = serde_json::to_value(&fixture.input).expect("input wire");
        value[claim] = serde_json::json!(true);
        assert!(serde_json::from_value::<ContextInput>(value).is_err());
    }
}

#[cfg(windows)]
#[test]
fn explicit_remote_inputs_and_references_are_rejected_before_filesystem_probes() {
    // Embedded NUL keeps UNC and redirector cases offline even if the guard
    // regresses: Windows cannot open these names. The diagnostic code must come
    // from the remote guard, not from the filesystem's invalid-name error.
    for remote in [
        "https://offline.invalid/AGENTS.md",
        "smb://offline.invalid/share/AGENTS.md",
        "file://offline.invalid/share/AGENTS.md",
        "\\\\offline\0\\share\\AGENTS.md",
        "//offline\0/share/AGENTS.md",
        "\\\\?\\UNC\\offline\0\\share\\AGENTS.md",
        "//?/UNC/offline\0/share/AGENTS.md",
        "\\\\?\\unc\\offline\0\\share\\AGENTS.md",
        "\\\\?\\GLOBALROOT\\Device\\Mup\\offline\0\\share\\AGENTS.md",
        "\\\\.\\GLOBALROOT\\Device\\Mup\\offline\0\\share\\AGENTS.md",
        "//?/GLOBALROOT/Device/Mup/offline\0/share/AGENTS.md",
        "//./GLOBALROOT/Device/Mup/offline\0/share/AGENTS.md",
        "\\\\?\\globalroot\\device\\mup\\offline\0\\share\\AGENTS.md",
        "\\\\.\\globalroot\\device\\mup\\offline\0\\share\\AGENTS.md",
        "\\\\?\\GlObAlRoOt/DeViCe\\MuP/offline\0\\share/AGENTS.md",
        "//./GlObAlRoOt\\DeViCe/MuP\\offline\0/share\\AGENTS.md",
        "\\\\?\\GLOBALROOT\\Device\\LanmanRedirector\\offline\0\\share\\AGENTS.md",
        "//./globalroot/device/lanmanredirector/offline\0/share/AGENTS.md",
        "\\\\?\\GLOBALROOT\\Device\\WebDavRedirector\\offline\0\\share\\AGENTS.md",
        "//./globalroot/device/webdavredirector/offline\0/share/AGENTS.md",
    ] {
        for field in ["workspace", "target", "cwd", "home", "fallback", "marker"] {
            let mut fixture = Fixture::load("removed");
            // Even later references must be rejected before an earlier local
            // metadata failure; no resolution or watcher I/O is needed.
            fixture.input.workspace = fixture.temp.path().join("missing-workspace");
            fixture.input.codex_home = fixture.temp.path().join("missing-home");
            match field {
                "workspace" => fixture.input.workspace = PathBuf::from(remote),
                "target" => fixture.input.target = PathBuf::from(remote),
                "cwd" => fixture.input.cwd = PathBuf::from(remote),
                "home" => fixture.input.codex_home = PathBuf::from(remote),
                "fallback" => fixture.input.fallback_filenames = vec![format!(" {remote} ")],
                "marker" => fixture.input.project_root_markers = vec![remote.to_string()],
                _ => unreachable!("fixed input fields"),
            }
            let context = fixture.resolve();
            assert_eq!(context.status, ResolutionStatus::InvalidInput);
            assert_eq!(context.diagnostics.len(), 1);
            assert_eq!(
                context.diagnostics[0].source, "context.unsupported-remote",
                "{field}: {remote:?}"
            );
            assert_eq!(context.diagnostics[0].severity, Severity::Error);
            assert!(context.sources.is_empty());
            assert!(context.contents.is_empty());
            assert!(context.discovery_digest.is_none());
            assert!(context.watch_paths().is_empty());
            assert!(context.watch_directories().is_empty());
        }
    }
}

#[cfg(windows)]
#[test]
fn verbatim_local_drive_inputs_preserve_discovery_and_revalidation() {
    let mut fixture = Fixture::load("deep");
    fixture.input.workspace = fs::canonicalize(&fixture.input.workspace).expect("local workspace");
    fixture.input.target = fs::canonicalize(&fixture.input.target).expect("local target");
    fixture.input.cwd = fs::canonicalize(&fixture.input.cwd).expect("local cwd");
    fixture.input.codex_home = fs::canonicalize(&fixture.input.codex_home).expect("local home");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.input, fixture.input);
    assert_eq!(context.sources.len(), 2);
    assert_eq!(context.automatic_text(), "ROOT_SENTINEL\n\nNESTED_SENTINEL");
    assert!(context.watch_paths().contains(&fixture.input.cwd));
    assert!(
        context
            .watch_directories()
            .contains(&fixture.input.workspace)
    );
    assert!(
        context
            .select_sources(&[0, 1])
            .expect("local drive selection")
            .revalidate()
            .is_ok()
    );
}

#[cfg(unix)]
#[test]
fn known_remote_link_targets_are_not_followed_for_inputs_candidates_or_markers() {
    let mut fixture = Fixture::load("removed");
    let alias = fixture.input.cwd.join("remote-alias");
    std::os::unix::fs::symlink(r"\\offline.invalid\share", &alias)
        .expect("offline remote spelling");
    fixture.input.fallback_filenames = vec!["remote-alias/AGENTS.md".to_string()];
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Partial);
    assert!(has_diagnostic(&context, "context.unsupported-remote"));
    assert!(has_diagnostic(&context, "context.project-unavailable"));
    assert!(context.contents.is_empty());
    assert!(
        !context
            .watch_paths()
            .iter()
            .any(|path| path.starts_with(r"\\offline.invalid\share"))
    );

    fixture.input.fallback_filenames.clear();
    fixture.input.project_root_markers =
        vec!["remote-alias/marker".to_string(), ".git".to_string()];
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources.len(), 1);
    assert!(context.diagnostics.iter().any(|diagnostic| {
        diagnostic.source == "context.unsupported-remote"
            && diagnostic.severity == Severity::Warning
    }));
    assert!(
        context
            .select_sources(&[0])
            .expect("local source after rejected marker")
            .revalidate()
            .is_ok()
    );

    fixture.input.cwd = alias;
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::InvalidInput);
    assert!(has_diagnostic(&context, "context.unsupported-remote"));
    assert!(context.sources.is_empty());
}

#[cfg(unix)]
#[test]
fn chained_remote_links_and_target_ancestors_are_rejected_offline() {
    use std::os::unix::fs::symlink;

    for kind in ["file", "directory", "target-ancestor"] {
        let mut fixture = Fixture::load("removed");
        let remote = fixture.input.cwd.join("remote-alias");
        let local = fixture.input.cwd.join("local-alias");
        // Backslashes are ordinary filename bytes on Unix, so even a broken
        // guard cannot reach a network filesystem through this fixture.
        symlink(r"\\offline.invalid\share", &remote).expect("offline remote spelling");
        let target = if kind == "target-ancestor" {
            "remote-alias/child"
        } else {
            "remote-alias"
        };
        symlink(target, &local).expect("relative local-looking hop");
        if kind == "file" {
            symlink("local-alias", fixture.input.cwd.join("AGENTS.md"))
                .expect("built-in instruction link");
        } else {
            fixture.input.fallback_filenames = vec!["local-alias/AGENTS.md".to_string()];
        }
        let context = fixture.resolve();
        assert_eq!(context.status, ResolutionStatus::Partial, "{kind}");
        assert!(
            context.diagnostics.iter().any(|diagnostic| {
                diagnostic.source == "context.unsupported-remote"
                    && diagnostic.severity == Severity::Error
            }),
            "{kind}"
        );
        assert!(has_diagnostic(&context, "context.project-unavailable"));
        assert!(context.contents.is_empty());
        assert!(
            !context
                .watch_paths()
                .iter()
                .any(|path| path.starts_with(r"\\offline.invalid\share"))
        );
        assert!(
            !context
                .watch_directories()
                .iter()
                .any(|path| path.starts_with(r"\\offline.invalid\share"))
        );

        if kind == "file" {
            fs::remove_file(fixture.input.cwd.join("AGENTS.md")).expect("remove instruction link");
        }
        fixture.input.fallback_filenames.clear();
        fixture.input.project_root_markers =
            vec!["local-alias/marker".to_string(), ".git".to_string()];
        let context = fixture.resolve();
        assert_eq!(context.status, ResolutionStatus::Resolved);
        assert!(context.diagnostics.iter().any(|diagnostic| {
            diagnostic.source == "context.unsupported-remote"
                && diagnostic.severity == Severity::Warning
        }));
        assert!(
            context
                .select_sources(&[0])
                .expect("local source after remote marker")
                .revalidate()
                .is_ok()
        );

        fixture.input.project_root_markers = vec![".git".to_string()];
        symlink(&local, fixture.input.codex_home.join("AGENTS.md")).expect("global linked source");
        let context = fixture.resolve();
        assert_eq!(context.status, ResolutionStatus::Resolved);
        assert!(context.diagnostics.iter().any(|diagnostic| {
            diagnostic.source == "context.unsupported-remote"
                && diagnostic.severity == Severity::Warning
        }));
        assert_eq!(context.automatic_text(), "REMOVABLE_SENTINEL");

        for field in ["workspace", "target", "cwd", "home"] {
            let mut input = fixture.input.clone();
            match field {
                "workspace" => input.workspace = local.clone(),
                "target" => input.target = local.join("task.md"),
                "cwd" => input.cwd = local.clone(),
                "home" => input.codex_home = local.clone(),
                _ => unreachable!("fixed input fields"),
            }
            let context = resolve(&input, &[]);
            assert_eq!(
                context.status,
                ResolutionStatus::InvalidInput,
                "{kind}: {field}"
            );
            assert!(
                has_diagnostic(&context, "context.unsupported-remote"),
                "{kind}: {field}"
            );
            assert!(context.sources.is_empty());
        }
    }
}

#[test]
fn chained_local_directory_aliases_preserve_lexical_sources_and_revalidation() {
    let mut fixture = Fixture::load("deep");
    let second = fixture.temp.path().join("second-alias");
    let first = fixture.temp.path().join("first-alias");
    directory_alias(&fixture.input.workspace, &second);
    directory_alias(&second.join("nested"), &first);
    fixture.input.codex_home = first.clone();
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources[0].path, first.join("AGENTS.md"));
    assert_eq!(
        context.sources[0].physical_path,
        context.sources[2].physical_path
    );
    assert_eq!(
        context.automatic_text(),
        "NESTED_SENTINEL\n\n--- project-doc ---\n\nROOT_SENTINEL\n\nNESTED_SENTINEL"
    );
    assert!(
        context
            .select_sources(&[0, 1, 2])
            .expect("chained local aliases")
            .revalidate()
            .is_ok()
    );
    assert!(context.watch_paths().contains(&first.join("AGENTS.md")));
    remove_directory_alias(&first);
    remove_directory_alias(&second);
}

#[cfg(unix)]
#[test]
fn relative_link_targets_keep_parent_traversal_and_finite_repeated_links() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::load("removed");
    symlink("../AGENTS.md", fixture.input.cwd.join("relative-source"))
        .expect("relative instruction target");
    symlink("relative-source", fixture.input.cwd.join("AGENTS.md"))
        .expect("relative instruction chain");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources.len(), 2);
    assert_eq!(
        context.sources[0].physical_path,
        context.sources[1].physical_path
    );
    assert!(
        context
            .select_sources(&[0, 1])
            .expect("relative source chain")
            .revalidate()
            .is_ok()
    );

    fs::remove_file(fixture.input.cwd.join("AGENTS.md")).expect("remove relative source chain");
    symlink("..", fixture.input.cwd.join("parent-alias")).expect("relative parent directory link");
    symlink(
        "parent-alias/nested/parent-alias/AGENTS.md",
        fixture.input.cwd.join("AGENTS.md"),
    )
    .expect("finite repeated parent alias");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert_eq!(context.sources.len(), 2);
    assert!(!has_diagnostic(&context, "context.cyclic-discovery"));
}

#[cfg(unix)]
#[test]
fn chained_relative_cycles_and_broken_targets_keep_discovery_diagnostics() {
    use std::os::unix::fs::symlink;

    for cyclic in [false, true] {
        let mut fixture = Fixture::load("removed");
        fixture.input.fallback_filenames = vec!["TEAM.md".to_string()];
        write(&fixture.input.cwd.join("TEAM.md"), "FALLBACK_SENTINEL");
        symlink("first-link", fixture.input.cwd.join("AGENTS.md")).expect("instruction link");
        symlink("second-link", fixture.input.cwd.join("first-link")).expect("first local hop");
        let target = if cyclic {
            "../nested/first-link"
        } else {
            "missing/../TEAM.md"
        };
        symlink(target, fixture.input.cwd.join("second-link")).expect("second local hop");
        let context = fixture.resolve();
        assert!(!has_diagnostic(&context, "context.unsupported-remote"));
        if cyclic {
            assert_eq!(context.status, ResolutionStatus::Partial);
            assert!(has_diagnostic(&context, "context.cyclic-discovery"));
            assert!(has_diagnostic(&context, "context.project-unavailable"));
            assert!(context.contents.is_empty());
        } else {
            assert_eq!(context.status, ResolutionStatus::Resolved);
            assert!(!has_diagnostic(&context, "context.cyclic-discovery"));
            assert_eq!(
                context.automatic_text(),
                "REMOVABLE_SENTINEL\n\nFALLBACK_SENTINEL"
            );
            assert!(
                context
                    .select_sources(&[0, 1])
                    .expect("fallback after broken chain")
                    .revalidate()
                    .is_ok()
            );
        }
    }
}

#[test]
fn missing_default_codex_home_is_allowed_but_explicit_override_must_exist() {
    let mut fixture = Fixture::load("removed");
    fixture.input.codex_home = fixture.temp.path().join("missing-default-home");
    fixture.input.codex_home_override = false;
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Resolved);
    assert!(
        context
            .sources
            .iter()
            .all(|source| source.origin == Origin::Workspace)
    );
    let selected = context.select_sources(&[0]).expect("default home absence");
    assert!(selected.revalidate().is_ok());
    assert!(!selected.input().codex_home_override);
    fixture.input.codex_home_override = true;
    assert_eq!(fixture.resolve().status, ResolutionStatus::InvalidInput);
    fixture.input.codex_home_override = false;
    write(
        &fixture.input.codex_home.join("AGENTS.override.md"),
        "NEW_GLOBAL_SENTINEL",
    );
    assert!(selected.revalidate().is_err());
}

#[test]
fn cyclic_discovery_is_diagnosed_and_does_not_keep_a_project_prefix() {
    let mut fixture = Fixture::load("removed");
    let loop_path = fixture.input.cwd.join("loop");
    directory_alias(&loop_path, &loop_path);
    fixture.input.fallback_filenames = vec!["loop/AGENTS.md".to_string()];
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Partial);
    assert!(has_diagnostic(&context, "context.cyclic-discovery"));
    assert!(has_diagnostic(&context, "context.project-unavailable"));
    assert!(
        context
            .sources
            .iter()
            .all(|source| source.content_index.is_none())
    );
    remove_directory_alias(&loop_path);
}

#[cfg(windows)]
#[test]
fn project_read_io_failure_retains_global_and_discards_entire_project_chain() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::load("precedence");
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.input.workspace.join("nested/AGENTS.md"))
        .expect("exclusive content lock");
    let context = fixture.resolve();
    assert_eq!(context.status, ResolutionStatus::Partial);
    assert!(has_diagnostic(&context, "context.project-unavailable"));
    assert_eq!(context.automatic_text(), "GLOBAL_OVERRIDE_SENTINEL");
    assert!(
        context
            .sources
            .iter()
            .filter(|source| source.origin == Origin::Workspace)
            .all(|source| source.content_index.is_none())
    );
}

#[test]
fn fixtures_bind_to_embedded_profile_digest_and_all_ten_named_classes() {
    let snapshot = include_bytes!("../../assets/context-profiles/codex-agents-md-2026-08-29.json");
    let profile = ContextProfile::codex();
    assert_eq!(
        profile.content_digest,
        format!("{:x}", Sha256::digest(snapshot))
    );
    let map: serde_json::Value = serde_json::from_str(include_str!(
        "../fixtures/effective-context/assertion-map.json"
    ))
    .expect("assertion map");
    assert_eq!(map["profile_id"], CODEX_PROFILE_ID);
    assert_eq!(map["source_revision"], CODEX_SOURCE_REVISION);
    assert_eq!(map["retrieved_on"], profile.retrieved_on);
    assert_eq!(map["profile_content_digest"], profile.content_digest);
    let cases = map["cases"].as_array().expect("ten fixture classes");
    assert_eq!(cases.len(), 10);
    for (index, case) in cases.iter().enumerate() {
        assert_eq!(case["case"], index + 1);
        let fixture = case["fixture"].as_str().expect("fixture filename");
        assert!(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/effective-context")
                .join(fixture)
                .is_file()
        );
    }
}
