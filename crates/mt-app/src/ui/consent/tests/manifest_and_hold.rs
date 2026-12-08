use mt_core::model::{
    EndpointIdentity, ModelOperation, ModelRequestDisclosure, OutboundScope, Provider,
};
use mt_core::settings::Language;

use super::*;

#[test]
fn the_total_is_the_sum_of_the_rows_on_screen() {
    let consent = OutboundConsent {
        disclosure: disclosure(OutboundScope::document(600)),
        items: vec![
            item(OutboundOrigin::Document, "plan.md", 600, true),
            item(OutboundOrigin::NamedSource, "~/AGENTS.md", 200, true),
        ],
        stays: Vec::new(),
    };
    let rows = rows(&consent, Language::English);
    assert_eq!(rows.total, 800);
    assert_eq!(
        rows.leaving.iter().map(|row| row.bytes).sum::<u64>(),
        rows.total,
        "the printed total is the sum of the rows above it"
    );
}

#[test]
fn a_metadata_only_entry_is_listed_but_never_counted() {
    let consent = OutboundConsent {
        disclosure: disclosure(OutboundScope::document(2_140)),
        items: vec![
            item(OutboundOrigin::PackageFile, "SKILL.md", 2_140, true),
            item(OutboundOrigin::PackageFile, "scripts/run.py", 1_388, true),
            item(
                OutboundOrigin::PackageFile,
                "assets/logo.png",
                12_004,
                false,
            ),
        ],
        stays: vec![item(OutboundOrigin::Omission, "notes/old.md", 0, false)],
    };
    let rows = rows(&consent, Language::English);
    assert_eq!(rows.total, 3_528, "the package's content");
    assert_eq!(
        rows.leaving.iter().map(|row| row.bytes).sum::<u64>(),
        rows.total,
        "the total is the rows above it"
    );
    assert_eq!(rows.metadata.len(), 1, "the binary is its own group");
    assert_eq!(rows.metadata[0].bytes, 12_004, "its disclosed size stays");
    assert!(
        !rows.leaving.iter().any(|row| row.label.contains("logo")),
        "its size is not part of the total"
    );
    assert_eq!(rows.stays.len(), 1);
}

#[test]
fn a_revision_lists_only_its_items() {
    let consent = OutboundConsent {
        disclosure: ModelRequestDisclosure::new(
            ModelOperation::Revision,
            EndpointIdentity::parse(Provider::OpenAiResponses, None).expect("endpoint"),
            OutboundScope::document(400),
        ),
        items: vec![
            item(OutboundOrigin::Document, "plan.md", 400, true),
            item(OutboundOrigin::ReviewContext, "Review context", 900, true),
            item(OutboundOrigin::Answers, "Answers", 120, true),
        ],
        stays: Vec::new(),
    };
    let rows = rows(&consent, Language::English);
    assert_eq!(rows.total, 1_420);
}

#[test]
fn a_manifest_taller_than_the_card_scrolls_and_hides_no_file() {
    let consent = large_consent();
    let budget = (rows_max_h(800.0 * CARD_MAX_FRACTION) / ROW_H) as usize;
    assert!(
        consent.items.len() + consent.stays.len() > budget,
        "the manifest overflows the {budget}-row region"
    );
    let mut app = start_harness();
    app.press("id:harness-large")
        .expect("open the large manifest");
    app.wait_for("text:skills/file39.md")
        .expect("the last file that leaves");
    for item in consent.items.iter().chain(&consent.stays) {
        let path = item.path.as_deref().expect("a path");
        assert!(app.shows(path), "{path} is on the card");
    }
    assert!(app.shows("4,000 B"), "the total is every leaving row");
    assert!(app.shows("Hold to send"), "the hold stays on the card");
    assert!(
        app.wait_for("id:consent-rows-scroll").is_ok(),
        "the rows scroll in place"
    );
}

#[test]
fn a_tap_can_never_complete_a_hold() {
    let tapped = charged(0.0, 50.0);
    assert!(
        remaining_ms(tapped) > 0.0,
        "a single tap leaves charge to hold for"
    );
}

#[test]
fn a_release_leaves_no_charge_a_new_press_could_resume() {
    let released = charged(0.0, 500.0);
    assert!(
        remaining_ms(released) > 0.0 && remaining_ms(released) < motion::FILAMENT_CHARGE_MS,
        "half a hold is a real, unfinished charge"
    );
    assert_eq!(
        remaining_ms(0.0),
        motion::FILAMENT_CHARGE_MS,
        "a new press always starts the full hold"
    );
}

#[test]
fn the_bytes_column_reads_like_the_spec() {
    assert_eq!(bytes_label(640), "640 B");
    assert_eq!(bytes_label(2_140), "2,140 B");
    assert_eq!(bytes_label(5_072), "5,072 B");
    assert_eq!(bytes_label(0), "0 B");
}

#[test]
fn a_loopback_endpoint_is_labelled_unencrypted() {
    let endpoint = EndpointIdentity::parse(
        Provider::OpenAiResponses,
        Some("http://127.0.0.1:8080/custom/v1/"),
    )
    .expect("loopback endpoint");
    let terms = destination(Language::English, &endpoint)
        .map(|(term, value)| (term.text(Language::English), value));
    assert_eq!(
        terms,
        [
            ("To", "Local model · 127.0.0.1:8080".to_owned()),
            ("Transport", "HTTP (not encrypted)".to_owned()),
            ("API", "OpenAI Responses /custom/v1".to_owned()),
            ("Proxy", "disabled".to_owned()),
        ],
        "every fact, in the order the line had them"
    );
}

#[test]
fn a_remote_endpoint_discloses_the_location_and_the_proxy() {
    let endpoint =
        EndpointIdentity::parse(Provider::OpenAiResponses, None).expect("the default endpoint");
    let [to, transport, _, proxy] = destination(Language::English, &endpoint);
    assert!(to.1.starts_with("Remote · "), "{to:?}");
    assert_eq!(transport.1, "HTTPS");
    assert_eq!(proxy.1, "may use the configured system proxy");
}

#[test]
fn the_reduced_motion_steps_are_thirds_of_the_charge() {
    assert_eq!(reduced_step(0.0), 0, "nothing yet");
    assert_eq!(reduced_step(0.32), 0, "just short of the first third");
    assert_eq!(reduced_step(1.0 / 3.0), 1, "the first third");
    assert_eq!(reduced_step(0.65), 1, "just short of the second");
    assert_eq!(reduced_step(2.0 / 3.0), 2, "the second third");
    assert_eq!(reduced_step(1.0), 2, "the third step is the send itself");
}
