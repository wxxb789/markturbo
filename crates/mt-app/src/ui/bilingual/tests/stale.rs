//! The stale badge follows a manual edit without remounting the pane.

use std::sync::Arc;

use super::{Recording, SOURCE, Scenario, fresh_cache, lock, set_scenario, start, store_reads};

#[test]
fn a_manual_edit_shows_the_stale_badge_on_the_touched_block_only() {
    let _guard = lock();
    fresh_cache();
    let service = Arc::new(Recording::default());
    set_scenario(Scenario {
        source: SOURCE.to_owned(),
        cache: true,
        translate: true,
        fail_read: true,
        service: Some(service.clone()),
    });
    let mut app = start();
    app.wait_for("id:bilingual-surface")
        .expect("the bilingual surface");
    app.wait_for("id:bilingual-right-block-2 >> text:/缓存块/")
        .expect("the cache-hit translation");
    assert!(
        !app.screen()
            .matches("id:bilingual-right-stale-0")
            .expect("the stale selector"),
        "a fresh pane opened with a stale badge"
    );
    assert!(
        !app.screen().matches("id:bilingual-heat").expect("heat"),
        "a cache hit emitted heat"
    );

    // The source editor's caret starts at the head of the document: this
    // edits the first block only.
    app.type_text("label:Markdown source", " Edited.")
        .expect("edit the first block");
    app.wait_for("id:title-dirty").expect("the edit is dirty");
    app.wait_for("id:bilingual-right-stale-0")
        .expect("the touched block's stale badge never rendered");

    let badges = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| {
            node.test_id
                .as_deref()
                .is_some_and(|id| id.starts_with("bilingual-right-stale-"))
        })
        .count();
    assert_eq!(
        badges,
        1,
        "an untouched block showed a stale badge: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.screen()
            .matches("id:bilingual-right-stale-2")
            .expect("the untouched selector"),
        "the untouched translated block went stale"
    );
    assert!(
        !app.screen().matches("id:bilingual-heat").expect("heat"),
        "a manual edit ignited heat"
    );
    assert_eq!(
        service.call_count(),
        0,
        "a manual edit started a translation request"
    );
    assert_eq!(store_reads(), 0, "a manual edit read the credential store");
}
