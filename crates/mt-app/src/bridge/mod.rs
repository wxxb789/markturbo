use nsh_core::prelude::Registry;

mod agent_edit;
mod artifacts;
mod context;
mod drop_screen;
mod guard;
mod notices;
mod rail;
mod reading;
mod review;
mod revision;
mod settings;
mod titlebar;
mod welcome;

pub(crate) fn register(registry: &mut Registry) {
    agent_edit::register(registry);
    artifacts::register(registry);
    context::register(registry);
    drop_screen::register(registry);
    guard::register(registry);
    notices::register(registry);
    rail::register(registry);
    reading::register(registry);
    review::register(registry);
    revision::register(registry);
    settings::register(registry);
    titlebar::register(registry);
    welcome::register(registry);
}
