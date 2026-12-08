use nsh_base::editor::editor;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_platform_windows::DWriteTextEngine;
use nsh_testing::Headless;

use crate::ui::{fonts, prims, tokens};

const RULER: usize = 60;
/// `―` (U+2015): 1.0 em in both DengXian cuts vs 0.448 em in Microsoft YaHei UI.
const DASH_RULER: usize = 20;
/// `ǔ` (U+01D4): 0.5508 em in DengXian vs 0.5352 em in DengXian Light.
const PINYIN_RULER: usize = 60;

#[derive(Clone, Copy)]
struct FontTrial {
    label: &'static str,
    family: &'static str,
    weight: u16,
}

const LATIN_TRIALS: [FontTrial; 11] = [
    FontTrial {
        label: "FONT_UI",
        family: tokens::FONT_UI,
        weight: 400,
    },
    FontTrial {
        label: "FONT_MODEL",
        family: tokens::FONT_MODEL,
        weight: 300,
    },
    FontTrial {
        label: "FONT_MEDIUM",
        family: tokens::FONT_MEDIUM,
        weight: 500,
    },
    FontTrial {
        label: "FONT_SOURCE",
        family: tokens::FONT_SOURCE,
        weight: 400,
    },
    FontTrial {
        label: "Std Rg",
        family: "Martian Grotesk Std Rg",
        weight: 400,
    },
    FontTrial {
        label: "Std Lt",
        family: "Martian Grotesk Std Lt",
        weight: 300,
    },
    FontTrial {
        label: "Std Md",
        family: "Martian Grotesk Std Md",
        weight: 500,
    },
    FontTrial {
        label: "Cn Rg",
        family: "Martian Mono Cn Rg",
        weight: 400,
    },
    FontTrial {
        label: "Consolas",
        family: "Consolas",
        weight: 400,
    },
    FontTrial {
        label: "DengXian",
        family: "DengXian",
        weight: 400,
    },
    FontTrial {
        label: "absent",
        family: "No Such Family 12345",
        weight: 400,
    },
];

const CJK_TRIALS: [FontTrial; 8] = [
    FontTrial {
        label: "FONT_UI",
        family: tokens::FONT_UI,
        weight: 400,
    },
    FontTrial {
        label: "FONT_MODEL",
        family: tokens::FONT_MODEL,
        weight: 300,
    },
    FontTrial {
        label: "FONT_SOURCE",
        family: tokens::FONT_SOURCE,
        weight: 400,
    },
    FontTrial {
        label: "DengXian",
        family: "DengXian",
        weight: 400,
    },
    FontTrial {
        label: "DengXian Light",
        family: "DengXian Light",
        weight: 300,
    },
    FontTrial {
        label: "Microsoft YaHei UI",
        family: "Microsoft YaHei UI",
        weight: 400,
    },
    FontTrial {
        label: "Microsoft YaHei UI 300",
        family: "Microsoft YaHei UI",
        weight: 300,
    },
    FontTrial {
        label: "absent",
        family: "No Such Family 12345",
        weight: 400,
    },
];

const PINYIN_TRIALS: [FontTrial; 8] = [
    FontTrial {
        label: "FONT_UI",
        family: tokens::FONT_UI,
        weight: 400,
    },
    FontTrial {
        label: "FONT_MODEL",
        family: tokens::FONT_MODEL,
        weight: 300,
    },
    FontTrial {
        label: "FONT_SOURCE",
        family: tokens::FONT_SOURCE,
        weight: 400,
    },
    FontTrial {
        label: "Source Han Sans CN VF",
        family: "Source Han Sans CN VF",
        weight: 400,
    },
    FontTrial {
        label: "Source Han Sans CN VF 300",
        family: "Source Han Sans CN VF",
        weight: 300,
    },
    FontTrial {
        label: "absent",
        family: "No Such Family 12345",
        weight: 400,
    },
    FontTrial {
        label: "DengXian",
        family: "DengXian",
        weight: 400,
    },
    FontTrial {
        label: "DengXian Light",
        family: "DengXian Light",
        weight: 300,
    },
];

#[component]
fn FontProbe() -> impl IntoElement {
    let ruler_m: SharedString = "M".repeat(RULER).into();
    let ruler_i: SharedString = "i".repeat(RULER).into();
    let mut probe = view()
        .test_id("font-probe")
        .flex_col()
        .w(px(760.0))
        .h(px(700.0));
    for trial in LATIN_TRIALS {
        probe = probe.child(font_editor(trial, ruler_m.clone()));
    }
    probe.child(font_editor(
        FontTrial {
            label: "FONT_SOURCE-i",
            family: tokens::FONT_SOURCE,
            weight: 400,
        },
        ruler_i,
    ))
}

#[component]
fn CjkProbe() -> impl IntoElement {
    let dash: SharedString = "―".repeat(DASH_RULER).into();
    let pinyin: SharedString = "ǔ".repeat(PINYIN_RULER).into();
    let mut probe = view()
        .test_id("cjk-probe")
        .flex_col()
        .w(px(760.0))
        .h(px(700.0));
    for trial in CJK_TRIALS {
        probe = probe.child(font_editor(trial, dash.clone()));
    }
    for trial in PINYIN_TRIALS {
        probe = probe.child(font_editor(trial, pinyin.clone()));
    }
    probe
}

fn font_editor(trial: FontTrial, text: SharedString) -> impl IntoElement {
    view().test_id(trial.label).w_full().h(px(56.0)).child(
        editor()
            .default_value(text)
            .font_family(trial.family)
            .font_weight(nsh_core::element::FontWeight(trial.weight))
            .font_size(px(14.0))
            .line_height(px(24.0))
            .soft_wrap(false)
            .line_numbers(false)
            .folding(false)
            .indent_guides(false)
            .active_line(false)
            .w_full()
            .h(relative(1.0)),
    )
}

fn ruler_widths(app: &Headless, line: &str) -> Vec<(f32, f32)> {
    let mut widths: Vec<(f32, f32)> = app
        .screen()
        .layout_nodes()
        .iter()
        .filter(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == line)
        })
        .map(|node| (node.bounds.origin.y.0, node.bounds.size.width.0))
        .collect();
    widths.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("finite y"));
    widths
}

fn font_app(root: Root, ready: &str) -> Headless {
    let mut root = root;
    for face in fonts::faces() {
        root = root.font(face);
    }
    let mut app =
        Headless::start_with_text_engine(EngineConfig::new(root), DWriteTextEngine::default)
            .expect("start the probe");
    app.wait_for(ready).expect("the probe renders");
    app.settle();
    app
}

#[component]
fn CountWidths() -> impl IntoElement {
    view()
        .test_id("count-widths")
        .flex_row()
        .child(tokens::mono_count(prims::rest("111")))
        .child(tokens::mono_count(prims::rest("000")))
}

#[test]
fn mono_counts_keep_equal_width_for_ones_and_zeroes() {
    let app = font_app(
        nsh_testing::windowed_root::<CountWidths>(),
        "id:count-widths",
    );
    let [(_, ones)] = ruler_widths(&app, "111")[..] else {
        panic!("expected one text node for 111");
    };
    let [(_, zeroes)] = ruler_widths(&app, "000")[..] else {
        panic!("expected one text node for 000");
    };
    assert!(
        ones > 0.0 && (ones - zeroes).abs() < 0.01,
        "{ones} vs {zeroes}"
    );
}

fn widths_by_label(app: &Headless, trials: &[FontTrial], ruler: &str) -> Vec<(&'static str, f32)> {
    let widths = ruler_widths(app, ruler);
    assert_eq!(
        widths.len(),
        trials.len(),
        "one {ruler:?} ruler per trial: {widths:?}"
    );
    trials
        .iter()
        .zip(&widths)
        .map(|(trial, (_, width))| (trial.label, *width))
        .collect()
}

fn width_of(table: &[(&'static str, f32)], label: &str) -> f32 {
    table
        .iter()
        .find(|(trial, _)| *trial == label)
        .map(|(_, width)| *width)
        .unwrap_or_else(|| panic!("trial {label} in {table:?}"))
}

fn table_text(table: &[(&'static str, f32)]) -> String {
    table
        .iter()
        .map(|(label, width)| format!("{label}: {width}"))
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn the_editor_draws_the_registered_source_font() {
    let app = font_app(nsh_testing::windowed_root::<FontProbe>(), "id:font-probe");
    let m = widths_by_label(&app, &LATIN_TRIALS, &"M".repeat(RULER));
    let i = ruler_widths(&app, &"i".repeat(RULER));
    assert_eq!(i.len(), 1, "the mono's second ruler: {i:?}");
    let table = table_text(&m);
    println!("ruler widths: {table}");

    let source = width_of(&m, "FONT_SOURCE");
    assert!(
        (source - width_of(&m, "Cn Rg")).abs() <= 0.5,
        "the source editor does not draw the registered mono: {source} vs \
         {}; {table}",
        width_of(&m, "Cn Rg")
    );
    assert!(
        (source - i[0].1).abs() <= 0.5,
        "the source editor is not monospaced: {RULER} M's are {source} wide, \
         {RULER} i's are {}; {table}",
        i[0].1
    );
    for face in ["Consolas", "DengXian", "absent"] {
        assert!(
            (source - width_of(&m, face)).abs() > 0.5,
            "the source editor fell through to {face}: {table}"
        );
    }
}

#[test]
fn the_ui_and_model_lists_resolve_to_martian() {
    let app = font_app(nsh_testing::windowed_root::<FontProbe>(), "id:font-probe");
    let table = widths_by_label(&app, &LATIN_TRIALS, &"M".repeat(RULER));
    println!("ruler widths: {}", table_text(&table));

    let (lt, rg, md) = (
        width_of(&table, "Std Lt"),
        width_of(&table, "Std Rg"),
        width_of(&table, "Std Md"),
    );
    assert!(
        lt < rg && rg < md,
        "the instances' rulers must differ: {lt} / {rg} / {md}"
    );
    for (list, face) in [
        ("FONT_UI", "Std Rg"),
        ("FONT_MODEL", "Std Lt"),
        ("FONT_MEDIUM", "Std Md"),
        ("FONT_SOURCE", "Cn Rg"),
    ] {
        let (width, expected) = (width_of(&table, list), width_of(&table, face));
        assert!(
            (width - expected).abs() <= 0.5,
            "{list} resolves to {width}, not {face}'s {expected}: {}",
            table_text(&table)
        );
        for fallback in ["Consolas", "DengXian", "absent"] {
            assert!(
                (width - width_of(&table, fallback)).abs() > 0.5,
                "{list} resolves like {fallback}: {}",
                table_text(&table)
            );
        }
    }
}

#[test]
fn the_cjk_fallback_takes_the_first_available_face() {
    let app = font_app(nsh_testing::windowed_root::<CjkProbe>(), "id:cjk-probe");
    let dash = widths_by_label(&app, &CJK_TRIALS, &"―".repeat(DASH_RULER));
    let pinyin = widths_by_label(&app, &PINYIN_TRIALS, &"ǔ".repeat(PINYIN_RULER));
    println!("dash widths: {}", table_text(&dash));
    println!("pinyin widths: {}", table_text(&pinyin));

    let companion = width_of(&pinyin, "Source Han Sans CN VF");
    if (companion - width_of(&pinyin, "absent")).abs() > 0.5 {
        for (list, face) in [
            ("FONT_UI", "Source Han Sans CN VF"),
            ("FONT_MODEL", "Source Han Sans CN VF 300"),
            ("FONT_SOURCE", "Source Han Sans CN VF"),
        ] {
            assert!(
                (width_of(&pinyin, list) - width_of(&pinyin, face)).abs() <= 0.5,
                "{list}'s CJK is not {face}: {}",
                table_text(&pinyin)
            );
        }
        return;
    }

    let dengxian = width_of(&dash, "DengXian");
    let yahei = |list: &str| {
        width_of(
            &dash,
            if list == "FONT_MODEL" {
                "Microsoft YaHei UI 300"
            } else {
                "Microsoft YaHei UI"
            },
        )
    };
    // DengXian is optional on Windows Server CI runners; fall through to YaHei.
    let fonts = std::path::Path::new(&std::env::var("WINDIR").unwrap_or_default()).join("Fonts");
    if !["Deng.ttf", "Dengl.ttf"]
        .iter()
        .all(|file| fonts.join(file).is_file())
    {
        for list in ["FONT_UI", "FONT_MODEL", "FONT_SOURCE"] {
            let (taken, yahei) = (width_of(&dash, list), yahei(list));
            assert!(
                (taken - yahei).abs() <= 0.5,
                "without DengXian, {list}'s CJK is not YaHei's: {taken} against {yahei}: {}",
                table_text(&dash)
            );
        }
        return;
    }
    for list in ["FONT_UI", "FONT_MODEL", "FONT_SOURCE"] {
        let (taken, yahei) = (width_of(&dash, list), yahei(list));
        assert!(
            (taken - dengxian).abs() <= 0.5 && (taken - yahei).abs() > 0.5,
            "{list}'s CJK is not DengXian's: {taken} against {dengxian} / {yahei}: {}",
            table_text(&dash)
        );
    }

    let regular = width_of(&pinyin, "DengXian");
    let light = width_of(&pinyin, "DengXian Light");
    assert!(
        regular - light > 1.0,
        "the cuts' rulers must differ: {regular} / {light}"
    );
    for (list, cut, width) in [
        ("FONT_MODEL", "DengXian Light", light),
        ("FONT_UI", "DengXian", regular),
        ("FONT_SOURCE", "DengXian", regular),
    ] {
        assert!(
            (width_of(&pinyin, list) - width).abs() <= 0.5,
            "{list}'s CJK is not the {cut} cut: {}",
            table_text(&pinyin)
        );
    }
}
