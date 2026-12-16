//! The request-lifecycle vocabulary: one ticket type for latest-wins async
//! work, one slot type for an in-flight request, and the one pending consent a
//! model request waits behind.
//!
//! The lifecycle of every request the app starts is `Idle ->
//! AwaitingConsent(prepared, origin tab) -> InFlight(ticket, owner, cancel) ->
//! Idle` ([`RequestSlot`] covers idle and in-flight; the waiting half is the
//! one [`PendingConsent`]). A late answer is applied only while its ticket is
//! still the slot's, so a cancelled, superseded or replaced request can never
//! write. `busy` and `busy_elsewhere` are derived from the slots and the
//! active tab, not stored.

use super::*;

/// One request's ticket. Minting a newer ticket from its [`TicketSlot`]
/// supersedes every earlier one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ticket(u64);

impl Ticket {
    /// The number behind the ticket, for probes that count requests.
    #[cfg(test)]
    pub(crate) fn value(self) -> u64 {
        self.0
    }
}

/// The latest ticket minted for one request kind. It is a signal because the
/// status line's fade reads its counter; every other use only compares.
#[derive(Clone, Copy)]
pub(crate) struct TicketSlot {
    next: Signal<u64>,
}

impl TicketSlot {
    pub(crate) fn new() -> Self {
        Self {
            next: signal(0_u64),
        }
    }

    /// Mint the newest ticket: every earlier one is superseded.
    pub(crate) fn begin(&self) -> Ticket {
        let next = self.next.get_untracked().wrapping_add(1);
        self.next.set(next);
        Ticket(next)
    }

    /// The newest ticket, without minting one.
    pub(crate) fn latest(&self) -> Ticket {
        Ticket(self.next.get_untracked())
    }

    /// [`latest`](Self::latest), subscribing the caller.
    pub(crate) fn latest_tracked(&self) -> Ticket {
        Ticket(self.next.get())
    }

    /// Whether `ticket` is still the newest. A disposed slot — its closed
    /// tab's owner — accepts nothing.
    pub(crate) fn accepts(&self, ticket: Ticket) -> bool {
        self.next.try_get().is_some_and(|latest| latest == ticket.0)
    }

    /// Advance past every minted ticket without starting one, so a late
    /// answer is refused.
    pub(crate) fn supersede(&self) -> Ticket {
        self.begin()
    }

    /// Whether the slot's signal still lives; false once its closed tab's
    /// owner was disposed.
    #[cfg(test)]
    pub(crate) fn is_live(&self) -> bool {
        self.next.try_get().is_some()
    }
}

/// Which model request a waiting consent or an in-flight slot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestKind {
    Review,
    Revision,
    Translation,
    AgentEdit,
}

/// One model request's phase: idle, waiting for consent, or in flight. The
/// waiting half is the shared [`PendingConsent`]; the in-flight half is the
/// kind's [`RequestSlot`].
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestPhase {
    Idle,
    AwaitingConsent,
    InFlight,
}

/// One outbound request in flight: its ticket, the owner that decides where
/// its result may land and whether it is "elsewhere", and — where the
/// transport can be stopped on request — its cancellation token.
struct InFlight<T> {
    ticket: Ticket,
    owner: T,
    cancel: Option<Arc<AtomicBool>>,
}

/// One request kind's in-flight slot: idle, or the one request out now. The
/// waiting phase is [`PendingConsent`]; this type owns idle and in-flight.
#[derive(Clone, Copy)]
pub(crate) struct RequestSlot<T: 'static> {
    next: Signal<u64>,
    entry: Signal<Option<InFlight<T>>>,
}

impl<T: 'static> RequestSlot<T> {
    pub(crate) fn new() -> Self {
        Self {
            next: signal(0_u64),
            entry: signal_with(None, SignalEquals::Never),
        }
    }

    /// Mint a ticket and take the slot for `owner`.
    pub(crate) fn begin(&self, owner: T, cancel: Option<Arc<AtomicBool>>) -> Ticket {
        let ticket = self.mint();
        self.entry.set(Some(InFlight {
            ticket,
            owner,
            cancel,
        }));
        ticket
    }

    fn mint(&self) -> Ticket {
        let ticket = Ticket(self.next.get_untracked().wrapping_add(1));
        self.next.set(ticket.0);
        ticket
    }

    /// Whether the slot still holds `ticket`: the late answer of a
    /// superseded or cancelled request writes nothing.
    pub(crate) fn owns(&self, ticket: Ticket) -> bool {
        self.entry
            .with_untracked(|entry| entry.as_ref().is_some_and(|entry| entry.ticket == ticket))
    }

    /// Release the slot when `ticket` still owns it; false when a newer
    /// request took it, whose `busy` the old answer must not clear.
    pub(crate) fn finish(&self, ticket: Ticket) -> bool {
        if !self.owns(ticket) {
            return false;
        }
        self.entry.set(None);
        true
    }

    /// Release the slot whatever ticket holds it, for probes. Production
    /// paths use [`finish`](Self::finish).
    #[cfg(test)]
    pub(crate) fn finish_any(&self) -> bool {
        let held = self.entry.with_untracked(|entry| entry.is_some());
        if held {
            self.entry.set(None);
        }
        held
    }

    /// Withdraw whatever is out and refuse its late answer, returning the
    /// transport's cancellation token when it has one.
    pub(crate) fn cancel(&self) -> Option<Arc<AtomicBool>> {
        let cancel = self.cancel_token();
        self.entry.set(None);
        self.mint();
        cancel
    }

    pub(crate) fn cancel_token(&self) -> Option<Arc<AtomicBool>> {
        self.entry
            .with_untracked(|entry| entry.as_ref().and_then(|entry| entry.cancel.clone()))
    }

    /// Whether a request is out, subscribing the caller.
    pub(crate) fn in_flight(&self) -> bool {
        self.entry.with(|entry| entry.is_some())
    }

    /// The owner while a request is out, subscribing the caller.
    pub(crate) fn owner_tracked(&self) -> Option<T>
    where
        T: Clone,
    {
        self.entry
            .with(|entry| entry.as_ref().map(|entry| entry.owner.clone()))
    }

    /// The owner while a request is out, without subscribing.
    pub(crate) fn owner(&self) -> Option<T>
    where
        T: Clone,
    {
        self.entry
            .with_untracked(|entry| entry.as_ref().map(|entry| entry.owner.clone()))
    }

    /// The counter's value, for probes that count requests; subscribing the
    /// caller, so a probe that displays it redraws on the next mint.
    #[cfg(test)]
    pub(crate) fn ticket(&self) -> u64 {
        self.next.get()
    }
}

/// What one waiting consent holds: the prepared request, behind
/// `Rc<RefCell<..>>` because the signal must clone its handle without
/// cloning the request the send consumes.
enum RequestPayload {
    Review {
        bound: PreparedDocumentReviewRequest,
        origin: ReviewOrigin,
    },
    Revision {
        tab_id: u64,
        bound: PreparedRevisionRequest,
    },
    Translation(PendingTranslation),
    /// One prepared local CLI run waiting behind the card.
    AgentEdit(Rc<RefCell<Option<PendingAgentEdit>>>),
    /// A payload taken for its send. It is never observed: the pending value
    /// is cleared in the same step.
    Taken,
}

/// The one model request waiting for consent. At most one waits at a time,
/// because the card is modal; the kind decides the copy, the binding and the
/// cancel behaviour.
#[derive(Clone)]
pub(crate) struct PendingConsent {
    kind: RequestKind,
    disclosure: SharedString,
    /// The structured manifest the card's rows are built from; `None` for a
    /// card a probe shows without one.
    manifest: Option<OutboundConsent>,
    payload: Rc<RefCell<RequestPayload>>,
}

impl PendingConsent {
    pub(super) fn review(
        bound: PreparedDocumentReviewRequest,
        origin: ReviewOrigin,
        disclosure: SharedString,
        manifest: OutboundConsent,
    ) -> Self {
        Self {
            kind: RequestKind::Review,
            disclosure,
            manifest: Some(manifest),
            payload: Rc::new(RefCell::new(RequestPayload::Review { bound, origin })),
        }
    }

    pub(super) fn revision(
        tab_id: u64,
        bound: PreparedRevisionRequest,
        disclosure: SharedString,
        manifest: OutboundConsent,
    ) -> Self {
        Self {
            kind: RequestKind::Revision,
            disclosure,
            manifest: Some(manifest),
            payload: Rc::new(RefCell::new(RequestPayload::Revision { tab_id, bound })),
        }
    }

    pub(super) fn translation(
        pending: PendingTranslation,
        disclosure: SharedString,
        manifest: OutboundConsent,
    ) -> Self {
        Self {
            kind: RequestKind::Translation,
            disclosure,
            manifest: Some(manifest),
            payload: Rc::new(RefCell::new(RequestPayload::Translation(pending))),
        }
    }

    pub(super) fn agent_edit(pending: PendingAgentEdit, disclosure: SharedString) -> Self {
        Self {
            kind: RequestKind::AgentEdit,
            disclosure,
            manifest: None,
            payload: Rc::new(RefCell::new(RequestPayload::AgentEdit(Rc::new(
                RefCell::new(Some(pending)),
            )))),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        kind: RequestKind,
        disclosure: SharedString,
        manifest: OutboundConsent,
    ) -> Self {
        Self {
            kind,
            disclosure,
            manifest: Some(manifest),
            payload: Rc::new(RefCell::new(RequestPayload::Taken)),
        }
    }
}

impl AppState {
    /// Whether a consent card is waiting. While one is open it is modal in
    /// full: the room's shortcuts are inert, no background result moves the
    /// keyboard, and the card's own handlers are the only ones that act.
    pub fn consent_open(&self) -> bool {
        self.pending_consent.with(|slot| slot.is_some())
    }

    /// The kind of the waiting consent, when one waits.
    pub(crate) fn pending_consent_kind(&self) -> Option<RequestKind> {
        self.pending_consent
            .with(|slot| slot.as_ref().map(|pending| pending.kind))
    }

    /// [`pending_consent_kind`](Self::pending_consent_kind) without
    /// subscribing the caller: a card must not rebuild from the consent it
    /// is drawing.
    pub(crate) fn pending_consent_kind_untracked(&self) -> Option<RequestKind> {
        self.pending_consent
            .with_untracked(|slot| slot.as_ref().map(|pending| pending.kind))
    }

    /// The waiting consent's disclosure text, in the language it was
    /// prepared under.
    pub(crate) fn pending_consent_disclosure(&self) -> Option<SharedString> {
        self.pending_consent
            .with(|slot| slot.as_ref().map(|pending| pending.disclosure.clone()))
    }

    /// The waiting consent's structured manifest, when it has one.
    pub(crate) fn pending_consent_manifest(&self) -> Option<OutboundConsent> {
        self.pending_consent
            .with(|slot| slot.as_ref().and_then(|pending| pending.manifest.clone()))
    }

    /// Take the waiting consent for its send; the signal is cleared in the
    /// same step, so no reader can observe a half-taken value.
    pub(super) fn take_pending_consent(&self) -> Option<PendingConsent> {
        let taken = self.pending_consent.with(|slot| slot.clone());
        if taken.is_some() {
            self.pending_consent.set(None);
        }
        taken
    }

    /// Take the waiting consent's prepared request out; `None` when nothing
    /// waits. The caller has already checked the kind.
    fn take_pending_payload(&self) -> Option<(PendingConsent, RequestPayload)> {
        let pending = self.take_pending_consent()?;
        let payload = std::mem::replace(&mut *pending.payload.borrow_mut(), RequestPayload::Taken);
        Some((pending, payload))
    }

    /// Put a refused send's card back without its prepared request, as the
    /// pre-unification signals left it: the disclosure stays on screen, and
    /// holding again cannot send.
    pub(super) fn restore_pending_card(&self, pending: PendingConsent) {
        self.pending_consent.set(Some(pending));
    }

    /// Show a prepared consent card: the one request waiting for its hold.
    pub(super) fn show_pending_consent(&self, pending: PendingConsent) {
        self.pending_consent.set(Some(pending));
    }

    /// Take the waiting Review request and the tab it was prepared for,
    /// when a Review is what waits. A card a test showed without a prepared
    /// request is left waiting: a send that cannot go out must not take the
    /// card down.
    pub(super) fn take_pending_review(
        &self,
    ) -> Option<(PendingConsent, PreparedDocumentReviewRequest, ReviewOrigin)> {
        if !self.pending_payload_is(RequestKind::Review, |payload| {
            matches!(payload, RequestPayload::Review { .. })
        }) {
            return None;
        }
        match self.take_pending_payload()? {
            (pending, RequestPayload::Review { bound, origin }) => Some((pending, bound, origin)),
            _ => None,
        }
    }

    /// Take the waiting Revision request and its tab, when a Revision is what
    /// waits.
    pub(super) fn take_pending_revision(
        &self,
    ) -> Option<(PendingConsent, u64, PreparedRevisionRequest)> {
        if !self.pending_payload_is(RequestKind::Revision, |payload| {
            matches!(payload, RequestPayload::Revision { .. })
        }) {
            return None;
        }
        match self.take_pending_payload()? {
            (pending, RequestPayload::Revision { tab_id, bound }) => Some((pending, tab_id, bound)),
            _ => None,
        }
    }

    /// Take the waiting Translation, when a Translation is what waits.
    pub(super) fn take_pending_translation(&self) -> Option<PendingTranslation> {
        if !self.pending_payload_is(RequestKind::Translation, |payload| {
            matches!(payload, RequestPayload::Translation(_))
        }) {
            return None;
        }
        match self.take_pending_payload()? {
            (_, RequestPayload::Translation(pending)) => Some(pending),
            _ => None,
        }
    }

    /// Take the waiting inline agent run, when an inline agent edit is what
    /// waits.
    pub(super) fn take_pending_agent_edit(&self) -> Option<PendingAgentEdit> {
        if !self.pending_payload_is(RequestKind::AgentEdit, |payload| {
            matches!(payload, RequestPayload::AgentEdit(_))
        }) {
            return None;
        }
        match self.take_pending_payload()? {
            (_, RequestPayload::AgentEdit(pending)) => pending.borrow_mut().take(),
            _ => None,
        }
    }

    /// Whether the waiting consent is `kind` and its payload has the shape a
    /// send for that kind consumes.
    fn pending_payload_is(
        &self,
        kind: RequestKind,
        shape: impl FnOnce(&RequestPayload) -> bool,
    ) -> bool {
        self.pending_consent.with(|slot| {
            let Some(slot) = slot else {
                return false;
            };
            slot.kind == kind && shape(&slot.payload.borrow())
        })
    }

    /// Read the waiting Review's frozen request and its origin, without
    /// taking it. The kind is checked before the closure runs, so `f` only
    /// sees a Review.
    pub(super) fn with_pending_review<R>(
        &self,
        f: impl FnOnce(&PreparedDocumentReviewRequest, ReviewOrigin) -> R,
    ) -> Option<R> {
        self.pending_consent.with(|slot| {
            let slot = slot.as_ref()?;
            if slot.kind != RequestKind::Review {
                return None;
            }
            match &*slot.payload.borrow() {
                RequestPayload::Review { bound, origin } => Some(f(bound, *origin)),
                _ => None,
            }
        })
    }

    /// Read the waiting Revision's frozen request and tab, without taking
    /// them.
    pub(super) fn with_pending_revision<R>(
        &self,
        f: impl FnOnce(u64, &PreparedRevisionRequest) -> R,
    ) -> Option<R> {
        self.pending_consent.with(|slot| {
            let slot = slot.as_ref()?;
            if slot.kind != RequestKind::Revision {
                return None;
            }
            match &*slot.payload.borrow() {
                RequestPayload::Revision { tab_id, bound } => Some(f(*tab_id, bound)),
                _ => None,
            }
        })
    }

    /// Read the waiting inline agent run without taking it.
    pub(super) fn with_pending_agent_edit<R>(
        &self,
        f: impl FnOnce(&PendingAgentEdit) -> R,
    ) -> Option<R> {
        self.pending_consent.with(|slot| {
            let slot = slot.as_ref()?;
            if slot.kind != RequestKind::AgentEdit {
                return None;
            }
            match &*slot.payload.borrow() {
                RequestPayload::AgentEdit(pending) => pending.borrow().as_ref().map(f),
                _ => None,
            }
        })
    }

    /// Cancel the waiting consent when `kind` is what waits, without
    /// requiring a prepared payload: a card a test showed with none still
    /// closes.
    pub(super) fn cancel_pending_consent_of(&self, kind: RequestKind) {
        if self.pending_consent_kind() == Some(kind) {
            self.take_pending_consent();
        }
    }

    /// A Review is in flight on the active tab: the field is the loading
    /// state, and Escape cancels it.
    pub fn review_busy(&self) -> bool {
        self.review_request_slot()
            .owner_tracked()
            .is_some_and(|origin| self.active_id() == Some(origin.tab_id))
    }

    /// A Review is in flight on a tab other than the active one: the room's
    /// Review entry points wait for it and say why.
    pub fn review_busy_elsewhere(&self) -> bool {
        self.review_request_slot()
            .owner_tracked()
            .is_some_and(|origin| self.active_id() != Some(origin.tab_id))
    }

    /// A Revision is in flight on the active tab.
    pub fn revision_busy(&self) -> bool {
        self.revision_request_slot()
            .owner_tracked()
            .is_some_and(|owner| self.active_id() == Some(owner))
    }

    /// A Revision is in flight on a tab other than the active one: another
    /// tab's `Prepare revision` waits for it and says why.
    pub fn revision_busy_elsewhere(&self) -> bool {
        self.revision_request_slot()
            .owner_tracked()
            .is_some_and(|owner| self.active_id() != Some(owner))
    }

    /// A Translation request is out, wherever its origin tab is.
    pub fn translation_busy(&self) -> bool {
        self.translation_request_slot().in_flight()
    }

    /// The local Effective Agent Context scan is running.
    pub fn context_busy(&self) -> bool {
        self.context_request_slot().in_flight()
    }

    /// A workspace search is walking.
    pub fn search_busy(&self) -> bool {
        self.search_request_slot().in_flight()
    }

    /// The Review slot freed: clear the wait notice that belongs to it.
    pub(super) fn review_slot_idle(&self) {
        if !self.review_request_slot().in_flight() {
            self.clear_review_wait_notice();
        }
    }

    /// Arm `kind`'s request as in flight for a probe, as a sent request
    /// would, with no provider. The owner is `tab_id`, as the send path
    /// records it.
    #[cfg(test)]
    pub(crate) fn arm_request_for_test(&self, kind: RequestKind, tab_id: u64) {
        match kind {
            RequestKind::Review => {
                self.review_request_slot().begin(
                    ReviewOrigin {
                        tab_id,
                        snapshot: SourceSnapshot::new(0, 0),
                    },
                    None,
                );
            }
            RequestKind::Revision => {
                self.revision_request_slot()
                    .begin(tab_id, Some(Arc::new(AtomicBool::new(false))));
            }
            RequestKind::Translation => {
                self.translation_request_slot().begin((), None);
            }
            RequestKind::AgentEdit => {
                self.agent_edit_request.begin(
                    AgentEditOrigin {
                        tab_id,
                        snapshot: SourceSnapshot::new(0, 0),
                    },
                    Some(Arc::new(AtomicBool::new(false))),
                );
            }
        }
    }

    /// Take `kind`'s request out of flight for a probe, as its task would
    /// when the answer lands.
    #[cfg(test)]
    pub(crate) fn finish_request_for_test(&self, kind: RequestKind, tab_id: u64) {
        match kind {
            RequestKind::Review => {
                self.review_request_slot().finish_any();
                self.review_slot_idle();
            }
            RequestKind::Revision => {
                if self.revision_request_slot().owner() == Some(tab_id) {
                    self.revision_request_slot().finish_any();
                }
            }
            RequestKind::Translation => {
                self.translation_request_slot().finish_any();
            }
            RequestKind::AgentEdit => {
                self.agent_edit_request.finish_any();
            }
        }
    }

    /// The phase `kind`'s lifecycle is in, for probes that map the state
    /// machine: idle, the shared waiting consent, or the kind's in-flight
    /// slot.
    #[cfg(test)]
    pub(crate) fn request_phase_for_test(&self, kind: RequestKind) -> RequestPhase {
        if self.pending_consent_kind() == Some(kind) {
            return RequestPhase::AwaitingConsent;
        }
        let in_flight = match kind {
            RequestKind::Review => self.review_request_slot().in_flight(),
            RequestKind::Revision => self.revision_request_slot().in_flight(),
            RequestKind::Translation => self.translation_request_slot().in_flight(),
            RequestKind::AgentEdit => self.agent_edit_request.in_flight(),
        };
        if in_flight {
            RequestPhase::InFlight
        } else {
            RequestPhase::Idle
        }
    }

    /// The newest ticket minted for `kind`, for probes that count requests.
    #[cfg(test)]
    pub(crate) fn request_ticket_for_test(&self, kind: RequestKind) -> u64 {
        match kind {
            RequestKind::Review => self.review_request_slot().ticket(),
            RequestKind::Revision => self.revision_request_slot().ticket(),
            RequestKind::Translation => self.translation_request_slot().ticket(),
            RequestKind::AgentEdit => self.agent_edit_request.ticket(),
        }
    }

    /// Whether a late answer carrying `ticket` would find its request: a
    /// probe cancels and then checks that the refusal held.
    #[cfg(test)]
    pub(crate) fn request_refused_for_test(&self, kind: RequestKind, ticket: u64) -> bool {
        match kind {
            RequestKind::Review => !self.review_request_slot().owns(Ticket(ticket)),
            RequestKind::Revision => !self.revision_request_slot().owns(Ticket(ticket)),
            RequestKind::Translation => !self.translation_request_slot().owns(Ticket(ticket)),
            RequestKind::AgentEdit => !self.agent_edit_request.owns(Ticket(ticket)),
        }
    }
}
#[cfg(test)]
impl AppState {
    /// Show a consent card for a test, with no prepared request behind it.
    pub(crate) fn show_consent_for_test(
        &self,
        kind: RequestKind,
        disclosure: impl Into<SharedString>,
        manifest: OutboundConsent,
    ) {
        self.pending_consent.set(Some(PendingConsent::for_test(
            kind,
            disclosure.into(),
            manifest,
        )));
    }

    /// Show a consent card for a test with only its disclosure, as a probe
    /// that never draws the manifest needs.
    pub(crate) fn show_bare_consent_for_test(
        &self,
        kind: RequestKind,
        disclosure: impl Into<SharedString>,
    ) {
        self.pending_consent.set(Some(PendingConsent {
            kind,
            disclosure: disclosure.into(),
            manifest: None,
            payload: Rc::new(RefCell::new(RequestPayload::Taken)),
        }));
    }

    /// Replace the waiting manifest, as the card's scope switch does.
    pub(crate) fn set_consent_manifest_for_test(&self, manifest: OutboundConsent) {
        self.pending_consent.update(|slot| {
            if let Some(pending) = slot {
                pending.manifest = Some(manifest.clone());
            }
        });
    }

    /// Take the card down.
    pub(crate) fn clear_consent_for_test(&self) {
        self.pending_consent.set(None);
    }
}
