//! A language change rebuilds labels, not the live credential form state.

mod support;

#[test]
fn language_switch_keeps_the_unsubmitted_credential() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:shell").expect("shell");
    // The settings page lives behind the title row's gear.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:api-key").expect("credential field");
    app.type_text("id:api-key", "synthetic-key")
        .expect("type credential");

    app.press("id:settings-language-chinese")
        .expect("switch language");
    app.wait_for("text:界面语言").expect("Chinese settings");
    let value = app
        .screen()
        .input_text("id:api-key")
        .expect("read credential field")
        .unwrap_or_default();
    assert_eq!(value, "synthetic-key");
}
