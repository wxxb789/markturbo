//! Owner lane: document.
//!
//! The reading side of the stage: full Preview, a labelled Split, or their
//! Web compatibility renderer.
//!
//! Contract: [`column`] and [`field`] draw the rendered document — the shell
//! places whichever the pane asks for; [`AppState::preview_open`] tells the
//! shell whether the field is showing a preview at all. [`web`] is the
//! compatibility pane.
//!
//! The preview body uses [`tokens::FONT_UI`], which leads with the Regular
//! instance's legacy family so DirectWrite finds the registered face.
//! The Windows editor probe (`document::tests::fonts::the_editor_draws_the_registered_source_font`)
//! measured 60 `M`s at 14 px in editor rows, not in the preview's TextView:
//! 884 for both `FONT_UI` and the registered Regular face, 755 for a missing
//! family, and 727 for DengXian.

mod preprocess;
mod schedule;
mod web_pane;

#[cfg(test)]
mod tests;

use std::cell::Cell;

use mt_core::{rendering::RenderOutcome, settings::Language};
use nsh_base::{TextViewMath, TextViewPart, TextViewParts, text_view};
use nsh_core::{
    element::{ImageSrc, StyleRefinement},
    prelude::*,
};

use crate::{
    i18n::{self, Key},
    state::{AppState, Pane, Tab, View as DocumentView},
    ui::{
        prims,
        tokens::{self, WEIGHT_MEDIUM},
    },
};

use self::preprocess::renderer;
pub use self::web_pane::web;

/// The preview's first heading: 20/28, two steps under the model's 22/30.
const PREVIEW_H1: f32 = 20.0;
const PREVIEW_H1_LINE: f32 = 28.0;
/// The second heading, one step above the body.
const PREVIEW_H2: f32 = 18.0;
/// A task's box: a 12px square.
const TASK_BOX: f32 = 12.0;

/// The rendered document, in the column.
pub fn column(state: AppState, language: Language) -> impl IntoElement {
    reading_frame(&state, state.active.get_untracked(), "preview-column")
        .child(rendered(state, language))
}

fn reading_frame(state: &AppState, tab: Option<u64>, id: &str) -> View {
    let reference = element_ref();
    if let Some(tab) = tab {
        state.attach_reading_view(tab, reference);
    }
    let state = state.clone();
    let first_layout = Cell::new(true);
    view()
        .test_id(id)
        .element_ref(&reference)
        .focusable(true)
        .flex_1()
        .min_h(px(0.0))
        .h(relative(1.0))
        .on_layout(move |_: &Bounds<Points>| {
            if first_layout.replace(false)
                && let Some(tab) = tab
            {
                state.focus_on_document_mount(tab);
            }
        })
}

/// The split caption moves independently of the reading body. A pane or
/// layout change keeps the same scroll view or WebView until its renderer or
/// the tab changes, or the dock stops showing the preview altogether.
pub fn field(state: AppState, language: Language) -> AnyElement {
    let tabs = state.clone();
    let last = Cell::new(None);
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .child(each(
            move || {
                tabs.active_tab()
                    .map(|tab| {
                        let pane = tab.pane.get();
                        // During the run back to Edit, keep what was on screen.
                        let pane = if pane.view() == DocumentView::Edit {
                            last.get().filter(|(id, _)| *id == tab.id).map_or_else(
                                || Pane::from_view(DocumentView::Split, tab.web_compat()),
                                |(_, pane)| pane,
                            )
                        } else {
                            pane
                        };
                        last.set(Some((tab.id, pane)));
                        (tab.id, pane)
                    })
                    .into_iter()
                    .collect::<Vec<_>>()
            },
            |(id, pane)| (*id, pane.web()),
            move |row: ReadSignal<(u64, Pane)>, _| {
                let web = row.get_untracked().1.web();
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex_col()
                    .child(when(
                        move || row.get().1.view() == DocumentView::Split,
                        move || {
                            view()
                                .test_id("preview-field")
                                .pb(px(tokens::SPACE_3))
                                .child(quiet_label(move || {
                                    SharedString::from(i18n::t(
                                        language,
                                        if web { Key::ModeWeb } else { Key::ModeNative },
                                    ))
                                }))
                        },
                    ))
                    .child(if web {
                        self::web(state.clone(), language)
                    } else {
                        column(state.clone(), language).into_element()
                    })
            },
        ))
        .into_element()
}

/// A quiet label for a surface that has nothing else to say.
fn quiet_label(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view().pt(px(tokens::SPACE_2)).child(prims::rest(label))
}

fn empty_preview(language: Language) -> AnyElement {
    view()
        .test_id("preview-empty")
        .flex_1()
        .min_h(px(0.0))
        .p(px(tokens::SPACE_4))
        .child(prims::faint(SharedString::from(i18n::t(
            language,
            Key::PreviewEmpty,
        ))))
        .into_element()
}

/// The active document, rendered: Markdown with its diagrams inlined, in
/// Martian Grotesk 16/27, selectable, scrolling on its own.
fn rendered(state: AppState, language: Language) -> impl IntoElement {
    // Which document is on screen is read here, not where the surface is
    // built: a tab opens on a task, and the preview has to appear with it.
    let state_for_tabs = state.clone();
    each(
        move || state_for_tabs.active_tab().into_iter().collect::<Vec<_>>(),
        |tab: &Tab| tab.id,
        move |tab: ReadSignal<Tab>, _| {
            let tab = tab.get();
            schedule::attach(&state, &tab, language);
            let progress_state = state.clone();
            let preview = tab.preview;
            let text = tab.text;
            provide_context(preview_parts());
            view()
                .test_id("preview")
                .flex_1()
                .min_h(px(0.0))
                .h(relative(1.0))
                .child(
                    when(
                        move || text.get().trim().is_empty(),
                        move || empty_preview(language),
                    )
                    .otherwise(move || {
                        scroll()
                            .test_id("preview-text")
                            .label(SharedString::from(i18n::t(language, Key::ModeNative)))
                            .on_scroll(move |event: &ScrollEvent| {
                                // How far down the rendered document the reader is:
                                // the hand-off into editing maps it to a source line.
                                let room =
                                    (event.content_size.height.0 - event.size.height.0).max(1.0);
                                progress_state
                                    .reading_progress
                                    .set((event.offset.y.0 / room).clamp(0.0, 1.0));
                            })
                            .flex_1()
                            .child(
                                text_view()
                                    .markdown(move || Some(preview.get()))
                                    .selectable(true)
                                    .render_math(move |math: &TextViewMath| {
                                        render_diagram("math", "Math", math.tex.as_ref(), language)
                                    })
                                    .font_family(tokens::FONT_UI)
                                    .text_size(px(tokens::TYPE_PREVIEW))
                                    .line_height(px(tokens::TYPE_PREVIEW_LINE))
                                    .text_color(move || tokens::palette().ink)
                                    .pb(px(tokens::SPACE_7)),
                            )
                            .into_element()
                    }),
                )
                .into_element()
        },
    )
}

/// The preview's calm typography: the model's 22px light stays the only large
/// size in the app, so headings step up from the 16/27 body by size and the
/// Medium instance, never by a synthetic bold.
///
/// * H1 is 20/28, H2 18/27, the rest at the body's 16/27 — all Martian
///   Grotesk Medium (500), with no tracking of their own;
/// * strong text is Medium (500), not text_view's semibold;
/// * inline code is at the source's size: text_view's own is 13pt, a step
///   below the source column. Its face is the theme's `font-mono`
///   (theme.json), the source's Martian Mono;
/// * a task's box is a 12px square, radius 0 like every corner here, centred
///   on the body's first line.
pub(super) fn preview_parts() -> TextViewParts {
    let medium = |style: StyleRefinement| {
        style
            .font_family(tokens::FONT_MEDIUM)
            .font_weight(WEIGHT_MEDIUM)
    };
    // Every heading is Medium at the body's size; the level's own part
    // comes after it and lifts H1 and H2.
    TextViewParts::new()
        .part(TextViewPart::Heading, move |style| {
            medium(style)
                .text_size(px(tokens::TYPE_PREVIEW))
                .line_height(px(tokens::TYPE_PREVIEW_LINE))
                .letter_spacing(px(0.0))
        })
        .part(TextViewPart::Heading1, |style| {
            style
                .text_size(px(PREVIEW_H1))
                .line_height(px(PREVIEW_H1_LINE))
        })
        .part(TextViewPart::Heading2, |style| {
            style.text_size(px(PREVIEW_H2))
        })
        .part(TextViewPart::Strong, medium)
        .part(TextViewPart::Code, |style| {
            style.text_size(px(tokens::TYPE_SOURCE))
        })
        .part(TextViewPart::TaskMarker, |style| {
            style
                .size(px(TASK_BOX))
                .mt(px((tokens::TYPE_PREVIEW_LINE - TASK_BOX) / 2.0))
                .rounded(px(0.0))
                .border(px(tokens::HAIRLINE))
        })
}

/// Hand a finished parse to the preview with `ticket`, as the scheduler does when
/// it lands: the coalescing tests drive an older generation here to prove a
/// late answer never overwrites the newer preview.
#[cfg(test)]
pub(crate) fn commit_preview_for_test(
    tab: &Tab,
    ticket: crate::state::Ticket,
    source: &str,
) -> bool {
    schedule::commit(
        tab,
        ticket,
        &SharedString::from(source.to_owned()),
        Language::English,
        String::from("<stale>"),
    )
}

pub(super) fn render_diagram(
    kind: &str,
    label: &str,
    source: &str,
    language: Language,
) -> AnyElement {
    match renderer().render(kind, source) {
        RenderOutcome::Svg(markup) => svg(ImageSrc::svg_markup(&markup)).into_element(),
        RenderOutcome::Failed(_) => view()
            .test_id("diagram-failure")
            .flex_col()
            .gap(px(tokens::SPACE_2))
            .child(prims::faint(i18n::diagram_failure_label(language, label)))
            .child(prims::source_ink(source.to_owned(), move || {
                tokens::palette().ink_rest
            }))
            .into_element(),
    }
}
