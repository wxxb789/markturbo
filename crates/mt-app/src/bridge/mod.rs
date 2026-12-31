use nsh_core::{
    element::{Owner, create_root},
    prelude::*,
};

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
mod ui;
mod welcome;

pub(crate) fn register(registry: &mut Registry) {
    ui::register(registry);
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

fn view_model<T: Clone + PartialEq + 'static>(build: impl Fn() -> T + 'static) -> Memo<T> {
    let slot = global::<Option<Memo<T>>>();
    if let Some(memo) = slot.get_untracked() {
        return memo;
    }
    let (_, memo) = Owner::detached().run(|| create_root(|| computed(build)));
    slot.set(Some(memo));
    memo
}
