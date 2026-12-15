//! Manifest row projection, destination definition list, and card formatting.

use mt_core::{
    model::{EndpointIdentity, EndpointLocation, ProxyDisclosure, TransportEncryption},
    settings::Language,
};

use super::consent_copy::S;
use crate::state::{OutboundConsent, OutboundItem, OutboundOrigin};

/// Row height the scroll-budget calculation counts with (type plus its gap).
#[cfg(test)]
pub(super) const ROW_H: f32 = 22.0;
#[cfg(not(test))]
const ROW_H: f32 = 22.0;
/// Maximum fraction of the window height the card may occupy, and chrome height
/// reserved around the scrolling rows.
pub(super) const CARD_MAX_FRACTION: f32 = 0.80;
const CARD_CHROME_H: f32 = 320.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) origin: OutboundOrigin,
    pub(super) label: String,
    pub(super) reason: String,
    pub(super) bytes: u64,
    pub(super) has_bytes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rows {
    /// Items whose content leaves, in display order.
    pub(super) leaving: Vec<Row>,
    /// Package entries that leave as path, size and hash only: listed with
    /// their file size, not part of `total`.
    pub(super) metadata: Vec<Row>,
    /// Items that stay on this device.
    pub(super) stays: Vec<Row>,
    /// Exact sum of `leaving` content bytes. Request framing is not counted.
    pub(super) total: u64,
}

pub(super) fn rows(consent: &OutboundConsent, language: Language) -> Rows {
    let content_bytes = consent
        .items
        .iter()
        .filter(|item| item.content_leaves)
        .fold(0_u64, |sum, item| sum.saturating_add(item.bytes));
    let leaving = consent
        .items
        .iter()
        .filter(|item| item.content_leaves)
        .map(|item| row_of(item, language))
        .collect();
    let metadata = consent
        .items
        .iter()
        .filter(|item| !item.content_leaves)
        .map(|item| row_of(item, language))
        .collect();
    let stays = consent
        .stays
        .iter()
        .map(|item| row_of(item, language))
        .collect();
    Rows {
        leaving,
        metadata,
        stays,
        total: content_bytes,
    }
}

fn row_of(item: &OutboundItem, language: Language) -> Row {
    Row {
        origin: item.origin,
        label: item
            .path
            .clone()
            .unwrap_or_else(|| name(language, item.origin).to_owned()),
        reason: reason_of(language, item),
        bytes: item.bytes,
        has_bytes: item.bytes > 0,
    }
}

/// Maximum scroll-area height for manifest rows inside a card budgeted to
/// `height` points of the window (clamped between 2 and 64 rows).
pub(super) fn rows_max_h(height: f32) -> f32 {
    let rows = ((height - CARD_CHROME_H) / ROW_H).floor();
    let rows = if rows.is_finite() {
        rows.clamp(2.0, 64.0)
    } else {
        2.0
    };
    rows * ROW_H
}

fn name(language: Language, origin: OutboundOrigin) -> &'static str {
    match origin {
        OutboundOrigin::Document => S::DocumentName.text(language),
        OutboundOrigin::Selection => S::SelectionName.text(language),
        OutboundOrigin::NamedSource => S::NamedSourceName.text(language),
        OutboundOrigin::PackageFile => S::PackageFileName.text(language),
        OutboundOrigin::Omission => S::OmissionName.text(language),
        OutboundOrigin::ExcludedSource => S::ExcludedSourceName.text(language),
        OutboundOrigin::ReviewContext => S::ReviewContextName.text(language),
        OutboundOrigin::Answers => S::AnswersName.text(language),
        OutboundOrigin::TranslationBlock => S::TranslationBlockName.text(language),
    }
}

fn reason_of(language: Language, item: &OutboundItem) -> String {
    if let Some(reason) = &item.reason {
        return reason.clone();
    }
    match item.origin {
        OutboundOrigin::Document => S::DocumentReason.text(language).to_owned(),
        OutboundOrigin::Selection => S::SelectionReason.text(language).to_owned(),
        OutboundOrigin::NamedSource => S::NamedSourceReason.text(language).to_owned(),
        OutboundOrigin::PackageFile => S::PackageFileReason.text(language).to_owned(),
        OutboundOrigin::Omission => S::OmissionReason.text(language).to_owned(),
        OutboundOrigin::ExcludedSource => S::ExcludedSourceReason.text(language).to_owned(),
        OutboundOrigin::ReviewContext => S::ReviewContextReason.text(language).to_owned(),
        OutboundOrigin::Answers => S::AnswersReason.text(language).to_owned(),
        OutboundOrigin::TranslationBlock => S::TranslationBlockReason.text(language).to_owned(),
    }
}

pub(super) fn destination(language: Language, endpoint: &EndpointIdentity) -> [(S, String); 4] {
    let location = match endpoint.location() {
        EndpointLocation::Local => S::LocalModel.text(language),
        EndpointLocation::Remote => S::Remote.text(language),
    };
    let transport = if endpoint.transport().encryption() == TransportEncryption::Encrypted {
        "HTTPS"
    } else {
        S::Unencrypted.text(language)
    };
    let proxy = match endpoint.transport().proxy() {
        ProxyDisclosure::MayUseConfiguredProxy => S::ProxySystem.text(language),
        ProxyDisclosure::Disabled => S::ProxyDisabled.text(language),
    };
    [
        (
            S::To,
            format!(
                "{location} \u{00B7} {}:{}",
                endpoint.host(),
                endpoint.effective_port()
            ),
        ),
        (S::Transport, transport.to_owned()),
        (
            S::Api,
            format!(
                "{} {}",
                endpoint.provider().label(),
                endpoint.api_base_path().trim_end_matches('/')
            ),
        ),
        (S::Proxy, proxy.to_owned()),
    ]
}

pub(super) fn bytes_label(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3 + 2);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{grouped} B")
}

pub(super) fn hold_accessibility(language: Language, bytes: u64) -> String {
    format!("{} {}", S::HoldToSend.text(language), bytes_label(bytes))
}
