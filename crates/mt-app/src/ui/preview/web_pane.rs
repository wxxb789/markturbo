//! Web compatibility preview pane and deferred HTML document lifecycle.
//!
//! [`web`] mounts the WebView reading frame; [`WebDocument`] builds HTML from
//! an effect into a [`Signal<String>`] so WebView navigation never happens
//! during render.

use std::{path::PathBuf, time::Duration};

use mt_core::{Document, settings::Language};
use nsh_core::prelude::*;

use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::{motion, prims, tokens},
    web,
};

use super::{empty_preview, quiet_label, reading_frame, renderer};

/// The WebView status slot's height: one UI line and the message's padding,
/// kept whether the slot speaks or not.
const WEB_STATUS_H: f32 = tokens::TYPE_UI_LINE + 2.0 * tokens::SPACE_2;

pub fn web(state: AppState, language: Language) -> AnyElement {
    let Some(tab) = state.active_tab() else {
        return quiet_label(move || SharedString::from(i18n::t(language, Key::ModeWeb)))
            .into_element();
    };
    let tab_id = tab.id;
    let text = tab.text;
    let path = tab.path;
    reading_frame(&state, Some(tab_id), "web-pane")
        .child(
            when(
                move || text.get().trim().is_empty(),
                move || empty_preview(language),
            )
            .otherwise(move || {
                web_document(WebDocument::new(text, path.clone(), language), language)
            }),
        )
        .into_element()
}

fn web_load_message(test_id: &str, message: impl IntoElement) -> AnyElement {
    view()
        .test_id(test_id)
        .px(px(tokens::SPACE_4))
        .py(px(tokens::SPACE_2))
        .child(message)
        .into_element()
}

fn web_document(page: WebDocument, language: Language) -> AnyElement {
    let WebDocument {
        html,
        status,
        load_delay,
    } = page;
    // The status line reserves its height whether or not it is saying
    // anything: a navigation that starts while the document is on screen must
    // not resize the WebView below it.
    let waiting =
        computed(move || matches!(status.get(), WebLoadState::Loading | WebLoadState::Failed));
    let presence = motion::Presence::new(move || waiting.get());
    // The message last shown: it stays on screen through the exit fade.
    let shown = signal(None::<WebLoadState>);
    effect(move || {
        let state = status.get();
        if matches!(state, WebLoadState::Loading | WebLoadState::Failed) {
            shown.set(Some(state));
        }
    });
    // The message rises into its reserved line and settles back on the way
    // out; reduced motion keeps it still.
    let rise = animated_value(motion::CARD_RISE_PX);
    effect(move || {
        if motion::reduced_motion() {
            rise.set(0.0);
        } else if waiting.get() {
            rise.timing(0.0, motion::ENTER_MS, motion::EASE_OUT);
        } else {
            rise.timing(motion::CARD_RISE_PX, motion::EXIT_MS, motion::EASE_OUT);
        }
    });
    view()
        .test_id("web-content")
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .test_id("preview-status")
                .w_full()
                .h(px(WEB_STATUS_H))
                .flex_shrink_0()
                .overflow_hidden()
                .child(when(
                    move || presence.visible.get(),
                    move || {
                        view()
                            .w_full()
                            .h_full()
                            .bind_opacity(&presence.opacity)
                            .bind_translate_y(&rise)
                            .child(dynamic(move || match shown.get() {
                                Some(WebLoadState::Loading) => web_load_message(
                                    "preview-loading",
                                    prims::faint(i18n::t(language, Key::PreviewLoading)),
                                ),
                                Some(WebLoadState::Failed) => web_load_message(
                                    "web-preview-failed",
                                    prims::rest(i18n::t(language, Key::WebPreviewFailed))
                                        .text_color(move || tokens::palette().danger),
                                ),
                                _ => view().into_element(),
                            }))
                    },
                )),
        )
        .child(
            web_view_html(move || html.get(), None)
                .test_id("web-view")
                .label(SharedString::from(i18n::t(language, Key::ModeWeb)))
                .java_script_enabled(true)
                .on_message(crate::links::preview_message)
                .on_load_start(move |_: &WebNavigation| web_load_started(status, load_delay))
                .on_load(move |_: &WebNavigation| web_load_finished(status, load_delay))
                .on_error(move |_: &str| web_load_failed(status, load_delay))
                .flex_1(),
        )
        .into_element()
}

fn web_load_started(status: Signal<WebLoadState>, load_delay: Stored<Option<Spawned<()>>>) {
    load_delay.replace(None);
    status.set(WebLoadState::Pending);
    load_delay.replace(Some(set_timeout(
        Duration::from_millis(motion::LOAD_LABEL_DELAY_MS),
        move || {
            if status.get_untracked() == WebLoadState::Pending {
                status.set(WebLoadState::Loading);
            }
        },
    )));
}

fn web_load_finished(status: Signal<WebLoadState>, load_delay: Stored<Option<Spawned<()>>>) {
    load_delay.replace(None);
    status.set(WebLoadState::Ready);
}

fn web_load_failed(status: Signal<WebLoadState>, load_delay: Stored<Option<Spawned<()>>>) {
    load_delay.replace(None);
    status.set(WebLoadState::Failed);
}

/// The page a web pane shows: [`Self::html`] is what the web view binds, and
/// it is written only from an effect — never during render — once the
/// [`Page`] it was built from differs from the one on screen.
#[derive(Clone, Copy)]
struct WebDocument {
    /// What the web view binds; a new value reaches it at the next commit.
    html: Signal<String>,
    status: Signal<WebLoadState>,
    load_delay: Stored<Option<Spawned<()>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WebLoadState {
    Pending,
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, PartialEq)]
struct Page {
    text: String,
    dark: bool,
}

impl WebDocument {
    /// Writing from the effect defers WebView navigation until after render.
    fn new(text: Signal<SharedString>, path: PathBuf, language: Language) -> WebDocument {
        let html = signal(String::new());
        let status = signal(WebLoadState::Ready);
        let load_delay = stored(None::<Spawned<()>>);
        let written = signal(None::<Page>);
        effect(move || {
            let page = Page {
                text: text.get().to_string(),
                dark: dark(),
            };
            if written.get_untracked().as_ref() == Some(&page) {
                return;
            }
            let document = Document::new(Some(path.clone()), page.text.clone());
            let built = web::build_html_localized(&document, renderer(), page.dark, language);
            written.set(Some(page));
            html.set(built);
        });
        WebDocument {
            html,
            status,
            load_delay,
        }
    }
}
