use nsh_core::prelude::{SharedString, apple_keys};

/// A shortcut as the menu names it: `Ctrl+S`, `Ctrl+Shift+S`; `⌘S`, `⇧⌘S`
/// where `mod` is Command.
pub(crate) fn shortcut(shift: bool, key: &str) -> SharedString {
    SharedString::from(match (apple_keys(), shift) {
        (true, false) => format!("\u{2318}{key}"),
        (true, true) => format!("\u{21E7}\u{2318}{key}"),
        (false, false) => format!("Ctrl+{key}"),
        (false, true) => format!("Ctrl+Shift+{key}"),
    })
}
