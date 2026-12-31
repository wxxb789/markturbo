//! Link activations from the web preview: which bridge messages count, and
//! the one system-browser open they cause.

use std::cell::Cell;
use std::time::{Duration, Instant};

use url::Url;

// Goal 19 clause 4: at most one system open per 500 ms.
pub(crate) const OPEN_INTERVAL: Duration = Duration::from_millis(500);

const OPEN_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

pub(crate) fn target(message: &str) -> Option<Url> {
    if message.len() > nsh_core::open_url::MAX_URL_LEN
        || message.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = Url::parse(message).ok()?;
    if !OPEN_SCHEMES.contains(&url.scheme()) {
        return None;
    }
    if matches!(url.scheme(), "http" | "https") && url.host_str().is_none_or(str::is_empty) {
        return None;
    }
    Some(url)
}

pub(crate) struct Opener {
    last: Cell<Option<Instant>>,
    open: Box<dyn Fn(&str)>,
}

impl Opener {
    pub(crate) fn new(open: impl Fn(&str) + 'static) -> Self {
        Self {
            last: Cell::new(None),
            open: Box::new(open),
        }
    }

    pub(crate) fn activated(&self, message: &str, now: Instant) -> bool {
        let Some(url) = target(message) else {
            return false;
        };
        if self
            .last
            .get()
            .is_some_and(|last| now.saturating_duration_since(last) < OPEN_INTERVAL)
        {
            return false;
        }
        self.last.set(Some(now));
        (self.open)(url.as_str());
        true
    }
}

thread_local! {
    static PREVIEW_OPENER: Opener = Opener::new(|url| {
        drop(nsh_core::element::open_url(url.to_owned()));
    });
}

pub(crate) fn preview_message(message: &str) {
    PREVIEW_OPENER.with(|opener| opener.activated(message, Instant::now()));
}
