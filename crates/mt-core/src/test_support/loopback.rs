//! One bounded loopback model-endpoint fake.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// How long [`serve`] waits for the next connection before it stops accepting.
const ACCEPT_DEADLINE: Duration = Duration::from_secs(20);
/// How long one stream read may block before the fake gives up on it.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the non-blocking accept loop retries.
const POLL_INTERVAL: Duration = Duration::from_millis(2);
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

/// A running loopback endpoint: its base URL and every parsed request.
/// Dropping it stops the accept loop; [`LoopbackEndpoint::into_parts`] hands
/// the caller the same guard.
pub struct LoopbackEndpoint {
    base_url: String,
    requests: Receiver<LoopbackRequest>,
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

    /// The base URL, the request channel and the guard that keeps the accept
    /// loop running: the loop stops when the guard drops.
    pub fn into_parts(self) -> (String, Receiver<LoopbackRequest>, LoopGuard) {
        (self.base_url, self.requests, self.guard)
    }
}

/// Keeps the accept loop running while it lives: dropping it stops the loop
/// at its next poll.
pub struct LoopGuard {
    stop: Arc<AtomicBool>,
}

impl Drop for LoopGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Serve one response for one connection.
pub fn serve_once(response: CannedResponse) -> LoopbackEndpoint {
    serve(1, move |_, _| response.clone())
}

/// Serve exactly `count` connections on an ephemeral loopback port.
///
/// The accept loop stops after `count` requests or [`ACCEPT_DEADLINE`] without
/// one, and when the endpoint drops; every stream read stops after
/// [`IO_TIMEOUT`], so a stalled client can never pin the fake thread.
pub fn serve<F>(count: usize, mut respond: F) -> LoopbackEndpoint
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse + Send + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a free loopback port");
    let address = listener.local_addr().expect("a bound loopback address");
    listener
        .set_nonblocking(true)
        .expect("a non-blocking loopback listener");
    let (sender, requests) = mpsc::channel();
    let guard = LoopGuard {
        stop: Arc::new(AtomicBool::new(false)),
    };
    let stopped = Arc::clone(&guard.stop);
    std::thread::spawn(move || {
        let mut served = 0;
        let mut deadline = Instant::now() + ACCEPT_DEADLINE;
        while served < count && !stopped.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if !serve_one(&stream, served, &mut respond, &sender) {
                        break;
                    }
                    served += 1;
                    deadline = Instant::now() + ACCEPT_DEADLINE;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(POLL_INTERVAL);
                }
                Err(_) => break,
            }
        }
    });
    LoopbackEndpoint {
        base_url: format!("http://{address}/v1/"),
        requests,
        guard,
    }
}

fn serve_one<F>(
    stream: &TcpStream,
    index: usize,
    respond: &mut F,
    sender: &Sender<LoopbackRequest>,
) -> bool
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse,
{
    // An accepted socket inherits the non-blocking listener mode on Windows;
    // the bounded reads below need a blocking socket to honor their timeout.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Some(request) = read_request(stream) else {
        return false;
    };
    if sender.send(request.clone()).is_err() {
        return false;
    }
    write_response(stream, respond(index, &request));
    true
}

fn write_response(stream: &TcpStream, response: CannedResponse) {
    let CannedResponse::Reply {
        status,
        headers,
        content_type,
        body,
    } = response;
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
