//! One bounded loopback model-endpoint fake.
//!
//! Every mt-core test that needs a real HTTP peer uses this endpoint instead
//! of a private accept loop: the accept and each stream read are bounded by
//! default, the request is parsed once, and the response is a canned value the
//! test chose.
//! A response may be gated ([`CannedResponse::Gated`]): the connection waits
//! on its own thread for [`LoopbackEndpoint::release`] of its request index,
//! so another connection can be served while it waits.
//! A stalled or cancelled client therefore cannot pin the fake thread.
//! The endpoint owns the accept loop: dropping it, or the guard
//! [`LoopbackEndpoint::into_parts`] hands out, stops the loop, and
//! [`LoopbackEndpoint::settle`] is a sync point for the connections a test
//! expects the app not to have made.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long [`serve`] waits for the next connection before it stops accepting.
const ACCEPT_DEADLINE: Duration = Duration::from_secs(20);
/// How long one stream read may block before the fake gives up on it.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a [`CannedResponse::Gated`] connection waits for its release
/// before it closes unanswered.
const GATED_RELEASE_DEADLINE: Duration = Duration::from_secs(60);
/// How often the non-blocking accept loop retries.
const POLL_INTERVAL: Duration = Duration::from_millis(2);
/// How long [`LoopbackEndpoint::settle`] waits for the loop's drain report.
const SETTLE_DEADLINE: Duration = Duration::from_secs(5);

/// One parsed HTTP request the fake received.
#[derive(Debug, Clone)]
pub struct LoopbackRequest {
    /// The request line, without its trailing CRLF.
    pub request_line: String,
    /// Header names lowercased and values trimmed.
    pub headers: BTreeMap<String, String>,
    /// The `content-length` body.
    pub body: Vec<u8>,
}

impl LoopbackRequest {
    /// Split the request into its request line, headers and body.
    pub fn into_parts(self) -> (String, BTreeMap<String, String>, Vec<u8>) {
        (self.request_line, self.headers, self.body)
    }
}

/// One canned HTTP response.
#[derive(Debug, Clone)]
pub enum CannedResponse {
    /// Write this response, then close.
    Reply {
        status: String,
        headers: Vec<(String, String)>,
        content_type: &'static str,
        body: Vec<u8>,
    },
    /// Read the request, then hold the connection open until the client
    /// closes it or the fake's own read times out: the shape of a cancelled
    /// or timed-out request. The reason it ended arrives on
    /// [`LoopbackEndpoint::held_outcomes`].
    Hold,
    /// Wait for [`LoopbackEndpoint::release`] of this connection's request
    /// index, then write `inner` on a thread of its own, so a connection the
    /// test holds open does not stop the fake from accepting the next one.
    Gated(Box<CannedResponse>),
}

impl CannedResponse {
    /// A `200 OK` response with a JSON body.
    pub fn json(body: impl Into<Vec<u8>>) -> Self {
        Self::Reply {
            status: "200 OK".to_owned(),
            headers: Vec::new(),
            content_type: "application/json",
            body: body.into(),
        }
    }

    /// A `200 OK` response with an SSE body.
    pub fn sse(body: impl Into<Vec<u8>>) -> Self {
        Self::Reply {
            status: "200 OK".to_owned(),
            headers: Vec::new(),
            content_type: "text/event-stream",
            body: body.into(),
        }
    }

    /// Hold `inner` until the test releases this connection's request index.
    pub fn gated(inner: CannedResponse) -> Self {
        Self::Gated(Box::new(inner))
    }

    /// A response with an explicit status line and headers, JSON content type.
    pub fn status(
        status: impl Into<String>,
        headers: Vec<(String, String)>,
        body: impl Into<Vec<u8>>,
    ) -> Self {
        Self::Reply {
            status: status.into(),
            headers,
            content_type: "application/json",
            body: body.into(),
        }
    }
}

/// A running loopback endpoint: its base URL, every parsed request and the
/// connections it accepted. Dropping it stops the accept loop;
/// [`LoopbackEndpoint::into_parts`] hands the caller the same guard.
pub struct LoopbackEndpoint {
    base_url: String,
    requests: Receiver<LoopbackRequest>,
    connections: Arc<AtomicUsize>,
    gate: Arc<Gate>,
    held: Receiver<HoldOutcome>,
    settle: Arc<Settle>,
    guard: LoopGuard,
}

impl LoopbackEndpoint {
    /// The `http://127.0.0.1:<port>/v1/` base URL to configure.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The requests the fake received so far.
    pub fn requests(&self) -> &Receiver<LoopbackRequest> {
        &self.requests
    }

    /// Why each [`CannedResponse::Hold`] connection ended, in the order the
    /// holds ended.
    pub fn held_outcomes(&self) -> &Receiver<HoldOutcome> {
        &self.held
    }

    /// How many connections the fake accepted so far, whether or not the
    /// client wrote a parseable request on any of them.
    pub fn accepted_connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// Return once the accept loop has finished one full non-blocking drain
    /// of its backlog, on a pass that started after this call: a connection
    /// made before the call is accepted and counted by the time it returns.
    /// Panics when the loop does not report the drain within
    /// [`SETTLE_DEADLINE`], or when it stopped before it reported the drain.
    pub fn settle(&self) {
        let epoch = self.request_settle();
        await_settle(&self.settle, epoch);
    }

    /// Ask the accept loop for a drain, before waiting for its report.
    fn request_settle(&self) -> usize {
        self.settle.requested.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The base URL, the request channel and the guard that keeps the accept
    /// loop running: the loop stops when the guard drops.
    pub fn into_parts(self) -> (String, Receiver<LoopbackRequest>, LoopGuard) {
        (self.base_url, self.requests, self.guard)
    }

    /// Let the gated response for the connection whose request index is
    /// `index` go out. A release before the wait is remembered.
    pub fn release(&self, index: usize) {
        self.gate.release(index);
    }
}

/// Why a [`CannedResponse::Hold`] connection ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldOutcome {
    /// The client closed the connection: EOF or reset.
    ClientClosed,
    /// The fake gave up after [`IO_TIMEOUT`] without an EOF.
    ServerTimeout,
    /// The read failed with an error that is neither a timeout nor a client
    /// close, reported with its own kind.
    SocketError(ErrorKind),
}

/// Keeps the accept loop running while it lives: dropping it stops the loop
/// at its next poll.
pub struct LoopGuard {
    stop: Arc<AtomicBool>,
}

impl LoopGuard {
    fn new() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Drop for LoopGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The drains [`LoopbackEndpoint::settle`] asked for and the reports the
/// accept loop gave back.
#[derive(Default)]
struct Settle {
    requested: AtomicUsize,
    reported: AtomicUsize,
    finished: AtomicBool,
}

impl Settle {
    /// The epoch of the drain the loop still owes, if any.
    fn outstanding(&self) -> Option<usize> {
        let requested = self.requested.load(Ordering::SeqCst);
        (requested != self.reported.load(Ordering::SeqCst)).then_some(requested)
    }

    /// Record the drain of `epoch` as complete.
    fn report(&self, epoch: usize) {
        self.reported.store(epoch, Ordering::SeqCst);
    }

    /// Record that the accept loop is gone: no further report can come.
    fn finish(&self) {
        self.finished.store(true, Ordering::SeqCst);
    }
}

/// Wait until `settle` reports the drain of `epoch`, or its accept loop has
/// stopped for good.
///
/// `finished` is loaded before `reported`: the loop publishes a report
/// before the stop that can follow it (both `SeqCst`), so a stop observed
/// here can never hide a report published first. In the opposite order, a
/// waiter that read `reported` just before the report and `finished` just
/// after the stop would fail a drain that did happen.
fn await_settle(settle: &Settle, epoch: usize) {
    let deadline = Instant::now() + SETTLE_DEADLINE;
    loop {
        let finished = settle.finished.load(Ordering::SeqCst);
        if settle.reported.load(Ordering::SeqCst) >= epoch {
            return;
        }
        assert!(
            !finished,
            "the accept loop stopped before it reported the requested drain"
        );
        assert!(
            Instant::now() < deadline,
            "the accept loop did not settle within {SETTLE_DEADLINE:?}"
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// The gated responses a test has released, by request index, with the wakeup
/// the waiting connection threads need.
#[derive(Default)]
struct Gate {
    released: Mutex<BTreeSet<usize>>,
    woke: Condvar,
}

impl Gate {
    fn release(&self, index: usize) {
        self.released
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(index);
        self.woke.notify_all();
    }

    /// Whether `index` is released, waiting up to `deadline` for it.
    fn wait(&self, index: usize, deadline: Instant) -> bool {
        let mut released = self
            .released
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if released.contains(&index) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, _) = self
                .woke
                .wait_timeout(released, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            released = guard;
        }
    }
}

/// Serve one response for one connection.
pub fn serve_once(response: CannedResponse) -> LoopbackEndpoint {
    serve(1, move |_, _| response.clone())
}

/// Serve exactly `count` connections on an ephemeral loopback port.
///
/// Each connection is parsed into a [`LoopbackRequest`] and answered by
/// `respond(index, request)`. The accept loop stops after `count` requests or
/// [`ACCEPT_DEADLINE`] without one, and when the endpoint drops; every stream
/// read stops after [`IO_TIMEOUT`], so a stalled client can never pin the
/// fake thread.
pub fn serve<F>(count: usize, respond: F) -> LoopbackEndpoint
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse + Send + 'static,
{
    serve_bounded(count, Some(ACCEPT_DEADLINE), IO_TIMEOUT, respond).0
}

/// Serve exactly `count` connections on an ephemeral loopback port with no
/// idle deadline: the fake keeps accepting until every connection is served,
/// or the endpoint drops, so a test whose client connects only after long
/// user-visible setup cannot lose the endpoint in between.
pub fn serve_without_idle_limit<F>(count: usize, respond: F) -> LoopbackEndpoint
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse + Send + 'static,
{
    serve_bounded(count, None, IO_TIMEOUT, respond).0
}

fn serve_bounded<F>(
    count: usize,
    accept_deadline: Option<Duration>,
    io_timeout: Duration,
    mut respond: F,
) -> (LoopbackEndpoint, JoinHandle<()>)
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse + Send + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a free loopback port");
    let address = listener.local_addr().expect("a bound loopback address");
    listener
        .set_nonblocking(true)
        .expect("a non-blocking loopback listener");
    let (sender, requests) = mpsc::channel();
    let (held_sender, held) = mpsc::channel();
    let connections = Arc::new(AtomicUsize::new(0));
    let accepted = Arc::clone(&connections);
    let gate = Arc::new(Gate::default());
    let accepted_gate = Arc::clone(&gate);
    let guard = LoopGuard::new();
    let stopped = Arc::clone(&guard.stop);
    let settle = Arc::new(Settle::default());
    let watched_settle = Arc::clone(&settle);
    let handle = std::thread::spawn(move || {
        let mut served = 0;
        let mut deadline = accept_deadline.map(|limit| Instant::now() + limit);
        'accept: while served < count && !stopped.load(Ordering::SeqCst) {
            let settling = watched_settle.outstanding();
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        accepted.fetch_add(1, Ordering::SeqCst);
                        if !serve_one(
                            &stream,
                            served,
                            io_timeout,
                            &mut respond,
                            &sender,
                            &accepted_gate,
                            &held_sender,
                        ) {
                            break 'accept;
                        }
                        served += 1;
                        deadline = accept_deadline.map(|limit| Instant::now() + limit);
                        if settling.is_none() || served >= count {
                            break;
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => break 'accept,
                }
            }
            if let Some(epoch) = settling {
                watched_settle.report(epoch);
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                break;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        watched_settle.finish();
    });
    (
        LoopbackEndpoint {
            base_url: format!("http://{address}/v1/"),
            requests,
            connections,
            gate,
            held,
            settle,
            guard,
        },
        handle,
    )
}

fn serve_one<F>(
    stream: &TcpStream,
    index: usize,
    io_timeout: Duration,
    respond: &mut F,
    sender: &Sender<LoopbackRequest>,
    gate: &Arc<Gate>,
    held: &Sender<HoldOutcome>,
) -> bool
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse,
{
    // An accepted socket inherits the non-blocking listener mode on Windows;
    // the bounded reads below need a blocking socket to honor their timeout.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(io_timeout));
    let _ = stream.set_write_timeout(Some(io_timeout));
    let Some(request) = read_request(stream) else {
        return false;
    };
    if sender.send(request.clone()).is_err() {
        return false;
    }
    let response = respond(index, &request);
    if let CannedResponse::Gated(inner) = response {
        let stream = stream.try_clone().expect("a clone of the gated connection");
        let gate = Arc::clone(gate);
        let held = held.clone();
        std::thread::spawn(move || {
            if gate.wait(index, Instant::now() + GATED_RELEASE_DEADLINE) {
                write_response(&stream, *inner, &held);
            }
        });
        return true;
    }
    write_response(stream, response, held);
    true
}

fn write_response(stream: &TcpStream, response: CannedResponse, held: &Sender<HoldOutcome>) {
    match response {
        CannedResponse::Hold => {
            let mut reader = stream;
            let mut discarded = [0_u8; 1];
            let outcome = loop {
                match reader.read(&mut discarded) {
                    Ok(0) => break HoldOutcome::ClientClosed,
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => break hold_read_outcome(&error),
                }
            };
            let _ = held.send(outcome);
        }
        CannedResponse::Gated(inner) => write_response(stream, *inner, held),
        CannedResponse::Reply {
            status,
            headers,
            content_type,
            body,
        } => {
            let mut response = format!("HTTP/1.1 {status}\r\n");
            for (name, value) in headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            response.push_str(&format!(
                "content-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len(),
            ));
            let mut writer = stream;
            let _ = writer.write_all(response.as_bytes());
            let _ = writer.write_all(&body);
            let _ = writer.flush();
        }
    }
}

fn hold_read_outcome(error: &std::io::Error) -> HoldOutcome {
    match error.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => HoldOutcome::ServerTimeout,
        ErrorKind::ConnectionReset => HoldOutcome::ClientClosed,
        kind => HoldOutcome::SocketError(kind),
    }
}

fn read_request(stream: &TcpStream) -> Option<LoopbackRequest> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }
    let request_line = request_line.trim_end().to_owned();
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(LoopbackRequest {
        request_line,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;

    fn address(endpoint: &LoopbackEndpoint) -> SocketAddr {
        endpoint
            .base_url()
            .strip_prefix("http://")
            .and_then(|rest| rest.strip_suffix("/v1/"))
            .expect("the base URL carries its address")
            .parse()
            .expect("the base URL carries a socket address")
    }

    #[test]
    fn a_canned_response_round_trips_with_the_parsed_request() {
        let endpoint = serve_once(CannedResponse::json("{\"ok\":true}"));
        let mut client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        client
            .write_all(b"POST /v1/test HTTP/1.1\r\nx-test: yes\r\ncontent-length: 2\r\n\r\n{}")
            .expect("the request is written");
        let mut response = String::new();
        BufReader::new(&client)
            .read_to_string(&mut response)
            .expect("the response is read");

        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with("{\"ok\":true}"));
        let request = endpoint
            .requests()
            .recv_timeout(Duration::from_secs(2))
            .expect("the parsed request arrives");
        assert_eq!(request.request_line, "POST /v1/test HTTP/1.1");
        assert_eq!(request.headers["x-test"], "yes");
        assert_eq!(request.body, b"{}");
    }

    #[test]
    fn an_empty_endpoint_stops_accepting_after_its_deadline() {
        let (endpoint, handle) = serve_bounded(
            1,
            Some(Duration::from_millis(50)),
            Duration::from_millis(50),
            |_, _| CannedResponse::Hold,
        );
        assert!(endpoint.base_url().starts_with("http://127.0.0.1:"));
        handle.join().expect("the accept loop ends on its deadline");
    }

    #[test]
    fn a_connection_dropped_before_any_request_is_still_reported() {
        let (endpoint, handle) = serve_bounded(
            1,
            Some(Duration::from_secs(2)),
            Duration::from_millis(50),
            |_, _| CannedResponse::json("{}"),
        );
        let client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        drop(client);
        let deadline = Instant::now() + Duration::from_secs(1);
        while endpoint.accepted_connections() == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            endpoint.accepted_connections(),
            1,
            "a connection that wrote nothing was not reported"
        );
        handle
            .join()
            .expect("the empty connection ends the accept loop");
    }

    #[test]
    fn without_an_idle_limit_the_fake_waits_past_any_deadline() {
        let (endpoint, handle) = serve_bounded(1, None, Duration::from_millis(50), |_, _| {
            CannedResponse::json("{}")
        });
        std::thread::sleep(Duration::from_millis(150));
        let mut client =
            TcpStream::connect(address(&endpoint)).expect("the fake is still listening");
        client
            .write_all(b"POST /v1/late HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the late request is written");
        let mut response = String::new();
        BufReader::new(&client)
            .read_to_string(&mut response)
            .expect("the late response is read");
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        handle
            .join()
            .expect("the served connection ends the accept loop");
    }

    #[test]
    fn a_gated_response_does_not_stop_the_next_connection() {
        let endpoint = serve(2, |index, _| match index {
            0 => CannedResponse::gated(CannedResponse::json("{\"late\":true}")),
            _ => CannedResponse::json("{\"early\":true}"),
        });
        let mut gated = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        gated
            .write_all(b"POST /v1/first HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the first request is written");
        let mut next = TcpStream::connect(address(&endpoint)).expect("the second connection");
        next.write_all(b"POST /v1/second HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the second request is written");
        let mut response = String::new();
        BufReader::new(&next)
            .read_to_string(&mut response)
            .expect("the second response arrives while the first is gated");
        assert!(response.contains("{\"early\":true}"), "{response}");

        gated
            .set_read_timeout(Some(Duration::from_millis(500)))
            .expect("a bounded read");
        let mut held = [0_u8; 1];
        assert_eq!(
            gated.read(&mut held).unwrap_or(0),
            0,
            "the gated response was written before its release"
        );
        endpoint.release(0);
        let mut response = String::new();
        BufReader::new(&gated)
            .read_to_string(&mut response)
            .expect("the released response arrives");
        assert!(response.contains("{\"late\":true}"), "{response}");
    }

    #[test]
    fn a_release_before_the_wait_is_remembered() {
        let endpoint = serve_once(CannedResponse::gated(CannedResponse::json("{\"ok\":true}")));
        endpoint.release(0);
        let mut client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        client
            .write_all(b"POST /v1/test HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the request is written");
        let mut response = String::new();
        BufReader::new(&client)
            .read_to_string(&mut response)
            .expect("the released response arrives");
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.ends_with("{\"ok\":true}"));
    }

    #[test]
    fn a_stalled_connection_cannot_pin_the_server() {
        let (endpoint, handle) = serve_bounded(
            1,
            Some(Duration::from_millis(50)),
            Duration::from_millis(50),
            |_, _| CannedResponse::Hold,
        );
        let _client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        drop(endpoint);
        handle
            .join()
            .expect("the read deadline ends the connection");
    }

    #[test]
    fn a_hold_reports_the_client_that_closed_it() {
        let endpoint = serve_once(CannedResponse::Hold);
        let mut client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        client
            .write_all(b"POST /v1/test HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the request is written");
        drop(client);
        assert_eq!(
            endpoint
                .held_outcomes()
                .recv_timeout(Duration::from_secs(2))
                .expect("the hold ended"),
            HoldOutcome::ClientClosed
        );
    }

    #[test]
    fn a_hold_reports_the_fake_that_timed_out() {
        let (endpoint, handle) = serve_bounded(
            1,
            Some(Duration::from_secs(2)),
            Duration::from_millis(50),
            |_, _| CannedResponse::Hold,
        );
        let mut client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        client
            .write_all(b"POST /v1/test HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the request is written");
        assert_eq!(
            endpoint
                .held_outcomes()
                .recv_timeout(Duration::from_secs(2))
                .expect("the hold timed out"),
            HoldOutcome::ServerTimeout
        );
        drop(client);
        handle
            .join()
            .expect("the served connection ends the accept loop");
    }

    #[test]
    fn settle_returns_after_draining_the_backlog() {
        let (endpoint, handle) = serve_bounded(3, None, Duration::from_secs(10), |index, _| {
            if index == 0 {
                CannedResponse::Hold
            } else {
                CannedResponse::json("{}")
            }
        });
        let mut held = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        held.write_all(b"POST /v1/held HTTP/1.1\r\ncontent-length: 0\r\n\r\n")
            .expect("the held request is written");
        endpoint
            .requests()
            .recv_timeout(Duration::from_secs(2))
            .expect("the loop is inside the hold");
        let mut queued = Vec::new();
        for path in ["/v1/second", "/v1/third"] {
            let mut client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
            client
                .write_all(format!("POST {path} HTTP/1.1\r\ncontent-length: 0\r\n\r\n").as_bytes())
                .expect("the queued request is written");
            queued.push(client);
        }

        let (requested, signal) = mpsc::channel();
        let awaiting = std::thread::spawn(move || {
            let epoch = endpoint.request_settle();
            requested.send(epoch).expect("the settle is signalled");
            await_settle(&endpoint.settle, epoch);
            endpoint
        });
        signal
            .recv_timeout(Duration::from_secs(2))
            .expect("the settle is requested");
        drop(held);
        let endpoint = awaiting.join().expect("the settle request returns");
        assert_eq!(
            endpoint.accepted_connections(),
            3,
            "the drain stopped before the backlog was empty"
        );
        drop(queued);
        handle
            .join()
            .expect("the drained connections end the accept loop");
    }

    /// The direct-state twin of the drain above: the report is already
    /// published and the loop then stopped, which is the ordering the real
    /// test hits only when its last drain lands between two loads. The wait
    /// must return that reported drain, never read it as a stop before the
    /// report.
    #[test]
    fn a_reported_drain_is_not_mistaken_for_a_stopped_loop() {
        let settle = Settle {
            requested: AtomicUsize::new(1),
            reported: AtomicUsize::new(1),
            finished: AtomicBool::new(true),
        };
        await_settle(&settle, 1);
    }

    #[test]
    #[should_panic(expected = "the accept loop stopped before it reported the requested drain")]
    fn settling_an_endpoint_whose_accept_loop_already_stopped_fails() {
        let (endpoint, handle) = serve_bounded(
            1,
            Some(Duration::from_millis(50)),
            Duration::from_millis(50),
            |_, _| CannedResponse::Hold,
        );
        handle
            .join()
            .expect("the accept loop ends on its own deadline");
        endpoint.settle();
    }

    /// The direct-state twin of the stop above: a stop with a report older
    /// than the requested epoch is still a failure, so the strict check
    /// stays.
    #[test]
    #[should_panic(expected = "the accept loop stopped before it reported the requested drain")]
    fn a_stop_behind_the_requested_epoch_still_fails() {
        let settle = Settle {
            requested: AtomicUsize::new(2),
            reported: AtomicUsize::new(1),
            finished: AtomicBool::new(true),
        };
        await_settle(&settle, 2);
    }

    #[test]
    fn only_a_client_close_counts_as_a_client_close() {
        for (kind, expected) in [
            (ErrorKind::ConnectionReset, HoldOutcome::ClientClosed),
            (
                ErrorKind::ConnectionAborted,
                HoldOutcome::SocketError(ErrorKind::ConnectionAborted),
            ),
            (
                ErrorKind::NotConnected,
                HoldOutcome::SocketError(ErrorKind::NotConnected),
            ),
            (ErrorKind::TimedOut, HoldOutcome::ServerTimeout),
            (ErrorKind::WouldBlock, HoldOutcome::ServerTimeout),
        ] {
            assert_eq!(
                hold_read_outcome(&std::io::Error::from(kind)),
                expected,
                "{kind:?} was classified as {expected:?}"
            );
        }
    }

    #[test]
    fn dropping_the_endpoint_stops_an_idle_accept_loop() {
        let (endpoint, handle) = serve_bounded(1, None, Duration::from_millis(50), |_, _| {
            CannedResponse::json("{}")
        });
        drop(endpoint);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(POLL_INTERVAL);
        }
        assert!(
            handle.is_finished(),
            "the accept loop outlived its endpoint"
        );
        handle
            .join()
            .expect("the accept loop stops when its endpoint drops");
    }
}
