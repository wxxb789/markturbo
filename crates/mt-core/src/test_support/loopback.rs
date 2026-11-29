//! One bounded loopback model-endpoint fake.
//!
//! Every mt-core test that needs a real HTTP peer uses this endpoint instead
//! of a private accept loop: the accept and each stream read are bounded, the
//! request is parsed once, and the response is a canned value the test chose.
//! A stalled or cancelled client therefore cannot pin the fake thread.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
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
    /// Read the request, then hold the connection open until the client
    /// closes it: the shape of a cancelled or timed-out request.
    Hold,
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
pub struct LoopbackEndpoint {
    base_url: String,
    requests: Receiver<LoopbackRequest>,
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

    /// The base URL and the request channel.
    pub fn into_parts(self) -> (String, Receiver<LoopbackRequest>) {
        (self.base_url, self.requests)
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
/// [`ACCEPT_DEADLINE`] without one; every stream read stops after
/// [`IO_TIMEOUT`], so a stalled client can never pin the fake thread.
pub fn serve<F>(count: usize, respond: F) -> LoopbackEndpoint
where
    F: FnMut(usize, &LoopbackRequest) -> CannedResponse + Send + 'static,
{
    serve_bounded(count, ACCEPT_DEADLINE, IO_TIMEOUT, respond).0
}

fn serve_bounded<F>(
    count: usize,
    accept_deadline: Duration,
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
    let handle = std::thread::spawn(move || {
        let mut served = 0;
        let mut deadline = Instant::now() + accept_deadline;
        while served < count {
            match listener.accept() {
                Ok((stream, _)) => {
                    if !serve_one(&stream, served, io_timeout, &mut respond, &sender) {
                        break;
                    }
                    served += 1;
                    deadline = Instant::now() + accept_deadline;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(POLL_INTERVAL);
                }
                Err(_) => break,
            }
        }
    });
    (
        LoopbackEndpoint {
            base_url: format!("http://{address}/v1/"),
            requests,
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
    match respond(index, &request) {
        CannedResponse::Hold => {
            let mut reader = stream;
            let mut discarded = [0_u8; 1];
            while reader.read(&mut discarded).unwrap_or(0) != 0 {}
        }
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
    true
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
            Duration::from_millis(50),
            Duration::from_millis(50),
            |_, _| CannedResponse::Hold,
        );
        assert!(endpoint.base_url().starts_with("http://127.0.0.1:"));
        handle.join().expect("the accept loop ends on its deadline");
    }

    #[test]
    fn a_stalled_connection_cannot_pin_the_server() {
        let (endpoint, handle) = serve_bounded(
            1,
            Duration::from_millis(50),
            Duration::from_millis(50),
            |_, _| CannedResponse::Hold,
        );
        let _client = TcpStream::connect(address(&endpoint)).expect("the fake accepts");
        drop(endpoint);
        handle
            .join()
            .expect("the read deadline ends the connection");
    }
}
