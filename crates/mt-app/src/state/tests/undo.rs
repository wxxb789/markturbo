//! The per-tab undo history: writing, the save mark, reload, and its rules
//! beside a live Revision.
//!
//! Signals live on the engine thread, so every scenario runs inside a probe
//! component under `Headless`, as the other state probes do. A probe reports
//! named checks through [`publish`]; an assertion inside the component would
//! only panic the engine thread, so the test asserts the published checks
//! (and the missing panel fails a probe that panicked early).

use super::*;

type Checks = Vec<(&'static str, bool)>;

static OUTCOME: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<&'static str, Checks>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn publish(probe: &'static str, checks: Checks) {
    OUTCOME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(probe, checks);
}

fn start<C: Component>()
where
    C::Props: Default,
{
    let mut app = nsh_testing::Headless::start(nsh_engine::EngineConfig::new(
        nsh_testing::windowed_root::<C>(),
    ))
    .expect("start the probe");
    app.first_render().expect("render the probe");
    app.settle();
    std::mem::drop(app);
}

fn checks(probe: &'static str) -> Checks {
    OUTCOME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(probe)
        .expect("the probe reached its checks")
}

fn assert_checks(checks: Checks) {
    for (what, held) in checks {
        assert!(held, "{what}");
    }
}

/// The tab for a new file: `open_file` is asynchronous, and a probe needs its
/// tab in the same turn it opens it.
fn file_tab(state: &AppState, name: &str, text: &str) -> (tempfile::TempDir, PathBuf, Tab) {
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join(name);
    std::fs::write(&path, text).expect("the fixture");
    let loaded = mt_core::document::io::load(&path).expect("the fixture reads");
    let id = state.add_tab_with(loaded, false);
    let tab = state.tab(id).expect("the opened tab");
    (directory, path, tab)
}

#[component]
fn UndoWalkProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    let (_directory, path, tab) = file_tab(&state, "rules.md", "one\n");

    state.write_model_text(&tab, "one\ntwo\n".to_owned());
    let dirty_after_edit = tab.dirty.get();
    let undone = state.undo_active();
    let text_after_undo = read_text(&tab);
    let clean_after_undo = !tab.dirty.get();
    let redone = state.redo_active();
    let text_after_redo = read_text(&tab);

    state.save_active();
    let disk_after_save = std::fs::read_to_string(&path).unwrap_or_default();
    let clean_after_save = !tab.dirty.get();

    state.write_model_text(&tab, "one\ntwo\nthree\n".to_owned());
    let dirty_after_save_edit = tab.dirty.get();
    let back_to_save = state.undo_active();
    let clean_at_save = !tab.dirty.get();
    let past_save = state.undo_active();
    let dirty_past_save = tab.dirty.get();
    let text_past_save = read_text(&tab);
    let disk_after_undo = std::fs::read_to_string(&path).unwrap_or_default();

    publish(
        "undo_walk",
        vec![
            ("an edit after the load is dirty", dirty_after_edit),
            ("undo walks the edit", undone),
            (
                "undo returns to the loaded text",
                text_after_undo == "one\n",
            ),
            ("undo to the loaded text is clean", clean_after_undo),
            ("redo walks forward", redone),
            ("redo returns the edit", text_after_redo == "one\ntwo\n"),
            (
                "a verified save writes the text",
                disk_after_save == "one\ntwo\n",
            ),
            ("a verified save is clean", clean_after_save),
            ("an edit after the save is dirty", dirty_after_save_edit),
            ("undo back to the save runs", back_to_save),
            ("undo back to the save is clean", clean_at_save),
            ("undo past the save runs", past_save),
            ("undo past the save is dirty", dirty_past_save),
            (
                "undo past the save leaves the prior text",
                text_past_save == "one\n",
            ),
            (
                "an undo never writes the disk",
                disk_after_undo == "one\ntwo\n",
            ),
        ],
    );
    view()
}

#[test]
fn undo_walks_the_edits_and_the_save_mark_tracks_dirty() {
    start::<UndoWalkProbe>();
    assert_checks(checks("undo_walk"));
}

#[component]
fn ReloadResetProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    let (_directory, path, tab) = file_tab(&state, "rules.md", "original\n");
    state.write_model_text(&tab, "edited\n".to_owned());
    let undone = state.undo_active();
    let restored = read_text(&tab);

    let loaded = mt_core::document::io::load(&path).expect("the disk version");
    state.adopt_disk_version(&tab, loaded);
    let undo_after_reload = state.undo_active();
    let text_after_reload = read_text(&tab);
    publish(
        "reload",
        vec![
            ("undo before the reload runs", undone),
            (
                "undo before the reload restores the text",
                restored == "original\n",
            ),
            ("reload leaves nothing to undo", !undo_after_reload),
            (
                "the adopted text is still the disk text",
                text_after_reload == "original\n",
            ),
        ],
    );
    view()
}

#[test]
fn a_reload_resets_the_history_so_undo_cannot_resurrect_old_bytes() {
    start::<ReloadResetProbe>();
    assert_checks(checks("reload"));
}

#[component]
fn DirtyBufferProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the untitled tab");
    state.reset_history(tab.id, false);
    state.write_model_text(&tab, "recovered".to_owned());
    let undone = state.undo_active();
    let second_undo = state.undo_active();
    let dirty = tab.dirty.get();
    publish(
        "dirty_buffer",
        vec![
            ("the recovered insertion is undoed", undone),
            ("the whole insertion is one step", !second_undo),
            ("an undone recovered buffer is still dirty", dirty),
        ],
    );
    view()
}

#[test]
fn a_buffer_marked_dirty_without_a_clean_position_stays_dirty() {
    start::<DirtyBufferProbe>();
    assert_checks(checks("dirty_buffer"));
}

/// A one-change proposal over [`SOURCE`], as the Revision field receives it.
fn tighten_proposal() -> RevisionProposal {
    let start = SOURCE.find(" but").expect("in the source") as u64;
    let range = ByteRange::new(start, start + 4).expect("a range");
    let change = RevisionChange::new("Tighten.", vec![RevisionEdit::new(range, " but", ", but")]);
    RevisionProposal::validate(
        SOURCE,
        SourceSnapshot::new(0, 0),
        vec![change],
        RevisionLimits::default(),
    )
    .expect("a valid proposal")
}

#[component]
fn TouchedHunkProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(SOURCE));
    state.present_revision(tighten_proposal());

    let accepted = state.set_revision_change_applied(0, true);
    let accepted_text = read_text(&tab);

    // An edit over the accepted hunk's own bytes: the ledger can no longer
    // place it, so the reversal is refused and the buffer stays as typed.
    state.write_model_text(&tab, "compiles; but no check\n".to_owned());
    let refused = !state.set_revision_change_applied(0, false);
    let text_after_refusal = read_text(&tab);

    // The tab's own history is untouched by the refusal: its undo takes the
    // manual edit back to the accepted text.
    let history_undo = state.undo_active();
    let text_after_history_undo = read_text(&tab);
    let still_refused = !state.set_revision_change_applied(0, false);
    publish(
        "touched_hunk",
        vec![
            ("the change is accepted", accepted),
            (
                "the accepted text enters the buffer",
                accepted_text == "compiles, but no check\n",
            ),
            ("a touched hunk is refused", refused),
            (
                "the refusal leaves the buffer as typed",
                text_after_refusal == "compiles; but no check\n",
            ),
            ("the tab history still undoes", history_undo),
            (
                "the tab history restores the accepted text",
                text_after_history_undo == "compiles, but no check\n",
            ),
            ("the hunk stays lost after the undo", still_refused),
        ],
    );
    view()
}

#[test]
fn a_touched_revision_hunk_is_refused_and_the_history_stays_usable() {
    start::<TouchedHunkProbe>();
    assert_checks(checks("touched_hunk"));
}

#[component]
fn RevisionOwnsUndoProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(SOURCE));
    let before_proposal = state.revision_undo_owns_key();
    state.present_revision(tighten_proposal());
    let before_decision = state.revision_undo_owns_key();
    let accepted = state.set_revision_change_applied(0, true);
    let after_direct_write = state.revision_undo_owns_key();
    state.toggle_revision_hunk(0);
    let after_decision = state.revision_undo_owns_key();
    publish(
        "revision_undo",
        vec![
            ("no proposal means no Revision undo", !before_proposal),
            (
                "a proposal with no decision leaves undo to the tab",
                !before_decision,
            ),
            (
                "a direct write is not a decision",
                accepted && !after_direct_write,
            ),
            ("a decided proposal owns undo", after_decision),
        ],
    );
    view()
}

#[test]
fn the_revision_owns_undo_only_once_a_decision_exists() {
    start::<RevisionOwnsUndoProbe>();
    assert_checks(checks("revision_undo"));
}

#[component]
fn AsyncSaveRaceProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    let (_directory, _path, tab) = file_tab(&state, "race.md", "one\n");
    state.write_model_text(&tab, "one\ntwo\n".to_owned());
    let saved_revision = tab.revision.get_untracked();
    let saved_position = state.snapshot_history_position(tab.id);

    // The asynchronous save already holds "one\ntwo\n"; the user types on.
    state.write_model_text(&tab, "one\ntwo\nthree\n".to_owned());
    state.settle_saved_history(&tab, saved_revision, saved_position);
    let dirty_after_completion = tab.dirty.get();

    let back = state.undo_active();
    let text_after_undo = read_text(&tab);
    publish(
        "save_race",
        vec![
            (
                "an edit after the save snapshot is dirty",
                dirty_after_completion,
            ),
            ("undo back to the snapshot runs", back),
            (
                "undo returns to the saved text",
                text_after_undo == "one\ntwo\n",
            ),
            ("undo to the saved position clears dirty", !tab.dirty.get()),
            (
                "the saved position is the clean mark",
                state.snapshot_history_position(tab.id) == saved_position,
            ),
        ],
    );
    view()
}

#[test]
fn a_save_that_finishes_after_an_edit_keeps_the_newer_text_dirty() {
    start::<AsyncSaveRaceProbe>();
    assert_checks(checks("save_race"));
}

#[component]
fn RevisionUndoLeavesNoStepProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(SOURCE));
    state.present_revision(tighten_proposal());

    let accepted = state.revision_decide(true);
    let accepted_text = read_text(&tab);
    let ledger_undo = state.revision_undo();
    let reverted_text = read_text(&tab);
    let second_undo = state.undo_active();
    publish(
        "revision_undo_step",
        vec![
            ("the hunk is accepted", accepted),
            (
                "the accepted text enters the buffer",
                accepted_text == "compiles, but no check\n",
            ),
            ("the ledger takes the decision back", ledger_undo),
            (
                "the ledger restores the reviewed text",
                reverted_text == SOURCE,
            ),
            (
                "taking the acceptance back restores the saved dirty state",
                !tab.dirty.get(),
            ),
            (
                "a second undo has no accept step to replay",
                !second_undo && read_text(&tab) == SOURCE,
            ),
        ],
    );
    view()
}

#[test]
fn a_ledger_undo_leaves_no_step_the_next_undo_could_replay() {
    start::<RevisionUndoLeavesNoStepProbe>();
    assert_checks(checks("revision_undo_step"));
}

#[component]
fn RevisionUndoAfterAManualEditProbe() -> impl IntoElement {
    let state = state_with_test_vault();
    state.new_document();
    let tab = state.active_tab().expect("the new document");
    tab.text.set(SharedString::from(SOURCE));
    state.present_revision(tighten_proposal());

    let accepted = state.revision_decide(true);
    // Text outside the hunk: the ledger can still place it, and the accept
    // step is now below a user step.
    state.write_model_text(&tab, "compiles, but no check\nnote\n".to_owned());
    let ledger_undo = state.revision_undo();
    let after_ledger = read_text(&tab);
    let undo_note = state.undo_active();
    let after_note = read_text(&tab);
    let third_undo = state.undo_active();
    publish(
        "revision_undo_manual",
        vec![
            ("the hunk is accepted", accepted),
            ("the ledger takes its decision back", ledger_undo),
            (
                "the revert keeps the manual edit",
                after_ledger == "compiles but no check\nnote\n",
            ),
            ("the manual edit still undoes", undo_note),
            (
                "undoing the manual edit restores the reviewed text",
                after_note == SOURCE,
            ),
            (
                "nothing replays the reverted accept",
                !third_undo && read_text(&tab) == SOURCE,
            ),
        ],
    );
    view()
}

#[test]
fn a_ledger_undo_rebases_the_manual_edit_typed_after_the_accept() {
    start::<RevisionUndoAfterAManualEditProbe>();
    assert_checks(checks("revision_undo_manual"));
}
