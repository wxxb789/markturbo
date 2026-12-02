use std::future::Future;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use genai::adapter::AdapterKind;
use genai::chat::{ChatOptions, ChatRequest, ChatResponse, ChatStreamEvent, StreamChunk};
use genai::resolver::{AuthData, Endpoint};
use genai::{Client, ModelIden, ServiceTarget};
use smol::stream::StreamExt as _;

use super::{EndpointIdentity, EndpointLocation, ModelCallError, ModelConfig, Provider};

pub(crate) fn provider_adapter(provider: Provider) -> AdapterKind {
    match provider {
        Provider::AnthropicMessages => AdapterKind::Anthropic,
        Provider::OpenAiChat => AdapterKind::OpenAI,
        Provider::OpenAiResponses => AdapterKind::OpenAIResp,
    }
}

pub(crate) fn service_target(config: &ModelConfig, credential: &str) -> ServiceTarget {
    ServiceTarget {
        endpoint: Endpoint::from_owned(config.endpoint().base_url()),
        auth: AuthData::Key(credential.to_owned()),
        model: ModelIden::new(
            provider_adapter(config.provider()),
            config.model().to_owned(),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProxyPolicy {
    System,
    Disabled,
}

pub(crate) fn proxy_policy(endpoint: &EndpointIdentity) -> ProxyPolicy {
    if endpoint.location() == EndpointLocation::Local {
        ProxyPolicy::Disabled
    } else {
        ProxyPolicy::System
    }
}

pub(crate) fn client_for_endpoint(endpoint: &EndpointIdentity) -> Result<&'static Client, ()> {
    static SYSTEM_CLIENT: LazyLock<Result<Client, ()>> =
        LazyLock::new(|| build_client(ProxyPolicy::System));
    static NO_PROXY_CLIENT: LazyLock<Result<Client, ()>> =
        LazyLock::new(|| build_client(ProxyPolicy::Disabled));

    let client = match proxy_policy(endpoint) {
        ProxyPolicy::System => &*SYSTEM_CLIENT,
        ProxyPolicy::Disabled => &*NO_PROXY_CLIENT,
    };
    client.as_ref().map_err(|_| ())
}

fn build_client(proxy_policy: ProxyPolicy) -> Result<Client, ()> {
    let reqwest = http_client_builder(proxy_policy)
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| ())?;
    Ok(Client::builder().with_reqwest(reqwest).build())
}

/// The reqwest client every outbound request starts from: the pure-Rust TLS
/// provider installed, redirects never followed, and the proxy policy applied.
pub(crate) fn http_client_builder(proxy_policy: ProxyPolicy) -> reqwest::ClientBuilder {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    if proxy_policy == ProxyPolicy::Disabled {
        builder.no_proxy()
    } else {
        builder
    }
}

pub(crate) fn request_failure_hint(error: &genai::Error) -> &'static str {
    use genai::webc::Error as WebError;

    if let Some(hint) = stream_failure_hint(error) {
        return hint;
    }
    let web_error = match error {
        genai::Error::WebAdapterCall { webc_error, .. }
        | genai::Error::WebModelCall { webc_error, .. } => Some(webc_error),
        _ => None,
    };
    match web_error {
        Some(WebError::ResponseFailedStatus { status, .. }) => status_failure_hint(*status),
        Some(WebError::Reqwest(error)) if error.is_timeout() => {
            "the connection timed out; verify endpoint reachability."
        }
        Some(WebError::Reqwest(error)) if error.is_connect() => {
            "the connection could not be established; verify endpoint reachability and proxy settings."
        }
        Some(WebError::ResponseFailedNotJson { .. })
        | Some(WebError::ResponseFailedInvalidJson { .. }) => {
            "the endpoint returned a non-JSON response; verify the API base path and wire format."
        }
        _ => "verify the endpoint, model, credential, and network access.",
    }
}

fn status_failure_hint(status: reqwest::StatusCode) -> &'static str {
    if status.is_redirection() {
        "the endpoint returned a redirect, which markturbo does not follow; verify the configured base URL."
    } else if matches!(status.as_u16(), 401 | 403) {
        "the endpoint rejected authentication; replace or verify the credential."
    } else if status.as_u16() == 404 {
        "the endpoint path was not found; verify the API base path and wire format."
    } else if status.as_u16() == 429 {
        "the endpoint rate-limited the request; retry after the provider's stated delay."
    } else if status.is_server_error() {
        "the endpoint reported a server failure; retry later or inspect the provider separately."
    } else {
        "the endpoint rejected the request; verify the model, endpoint, and credential."
    }
}

fn stream_failure_hint(error: &genai::Error) -> Option<&'static str> {
    match error {
        genai::Error::HttpError { status, .. } => Some(status_failure_hint(*status)),
        genai::Error::WebStream { error, .. } => error
            .downcast_ref::<genai::Error>()
            .and_then(stream_failure_hint),
        _ => None,
    }
}

/// The one shared async runtime. HTTP clients are cached separately by proxy
/// policy so loopback no-proxy behavior cannot bleed into remote traffic.
pub(crate) fn runtime() -> std::io::Result<&'static tokio::runtime::Runtime> {
    static RUNTIME: LazyLock<std::io::Result<tokio::runtime::Runtime>> = LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("markturbo-model")
            .enable_all()
            .build()
    });
    match &*RUNTIME {
        Ok(runtime) => Ok(runtime),
        Err(error) => Err(std::io::Error::new(
            error.kind(),
            "model runtime unavailable",
        )),
    }
}

/// A model target frozen before consent: endpoint, credential-bound client,
/// provider and requested model never change once prepared.
///
/// Review, Revision and Translation all build this one value, so the three
/// operations cannot drift in client selection or model identity.
#[cfg(feature = "model-transport")]
pub(crate) struct PreparedModel {
    target: ServiceTarget,
    client: Client,
    provider: Provider,
    endpoint: EndpointIdentity,
    requested_model: String,
}

/// One bounded provider exchange outcome: the exact decoded text and the
/// provider-reported model identity.
#[cfg(feature = "model-transport")]
pub(crate) struct ExchangeResponse {
    pub(crate) text: String,
    pub(crate) model_name: String,
}

/// The one content-free transport error every operation maps onto its own
/// public taxonomy. It never carries source, credential or response content.
#[cfg(feature = "model-transport")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExchangeError {
    Call(ModelCallError),
    MalformedResponse,
}

#[cfg(feature = "model-transport")]
impl From<ModelCallError> for ExchangeError {
    fn from(error: ModelCallError) -> Self {
        Self::Call(error)
    }
}

#[cfg(feature = "model-transport")]
impl PreparedModel {
    /// Build the runtime, proxy-policy client and credential-bound target once.
    pub(crate) fn new(config: &ModelConfig, credential: &str) -> Result<Self, ()> {
        runtime().map_err(|_| ())?;
        let client = client_for_endpoint(config.endpoint())?.clone();
        let target = service_target(config, credential);
        Ok(Self {
            target,
            client,
            provider: config.provider(),
            endpoint: config.endpoint().clone(),
            requested_model: config.model().to_owned(),
        })
    }

    pub(crate) const fn provider(&self) -> Provider {
        self.provider
    }

    pub(crate) fn endpoint(&self) -> &EndpointIdentity {
        &self.endpoint
    }

    /// The model identity requested by the user; never the response identity.
    pub(crate) fn requested_model(&self) -> &str {
        &self.requested_model
    }

    /// One exchange over the frozen target. `stream` selects incremental
    /// reassembly; `response_byte_limit` caps the decoded text either way.
    pub(crate) fn exchange(
        &self,
        request: ChatRequest,
        options: ChatOptions,
        stream: bool,
        cancelled: &AtomicBool,
        timeout: Duration,
        response_byte_limit: usize,
    ) -> Result<ExchangeResponse, ExchangeError> {
        if stream {
            self.exchange_stream(request, options, cancelled, timeout, response_byte_limit)
        } else {
            self.exchange_once(request, options, cancelled, timeout, response_byte_limit)
        }
    }

    /// One decoded exchange whose text is discarded: the credential probe
    /// passes on any successfully decoded response.
    pub(crate) fn probe(
        &self,
        request: ChatRequest,
        options: ChatOptions,
        cancelled: &AtomicBool,
        timeout: Duration,
    ) -> Result<(), ExchangeError> {
        await_chat(
            || {
                self.client
                    .exec_chat(self.target.clone(), request, Some(&options))
            },
            cancelled,
            timeout,
        )
        .map(|_| ())
    }

    fn exchange_once(
        &self,
        request: ChatRequest,
        options: ChatOptions,
        cancelled: &AtomicBool,
        timeout: Duration,
        response_byte_limit: usize,
    ) -> Result<ExchangeResponse, ExchangeError> {
        let response = await_chat(
            || {
                self.client
                    .exec_chat(self.target.clone(), request, Some(&options))
            },
            cancelled,
            timeout,
        )?;
        let model_name = response.provider_model_iden.model_name.to_string();
        let text = response
            .into_first_text()
            .ok_or(ModelCallError::MissingResponseText)?;
        if text.len() > response_byte_limit {
            return Err(ModelCallError::ResponseTooLarge {
                byte_size: text.len(),
                limit: response_byte_limit,
            }
            .into());
        }
        Ok(ExchangeResponse { text, model_name })
    }

    fn exchange_stream(
        &self,
        request: ChatRequest,
        options: ChatOptions,
        cancelled: &AtomicBool,
        timeout: Duration,
        response_byte_limit: usize,
    ) -> Result<ExchangeResponse, ExchangeError> {
        if cancelled.load(Ordering::Acquire) {
            return Err(ModelCallError::Cancelled.into());
        }
        let future = self
            .client
            .exec_chat_stream(self.target.clone(), request, Some(&options));
        let result = runtime()
            .map_err(|_| ModelCallError::TransportUnavailable)?
            .block_on(async {
                tokio::time::timeout(timeout, async {
                    let response = tokio::select! {
                        biased;
                        _ = wait_for_cancel(cancelled) => {
                            return Err(ModelCallError::Cancelled.into());
                        }
                        response = future => response.map_err(|error| ModelCallError::RequestFailed {
                            hint: request_failure_hint(&error),
                        })?,
                    };
                    let model_name = response.model_iden.model_name.to_string();
                    let mut stream = response.stream;
                    let mut text = String::new();
                    loop {
                        let event = tokio::select! {
                            value = stream.next() => value,
                            _ = wait_for_cancel(cancelled) => {
                                return Err(ModelCallError::Cancelled.into());
                            }
                        };
                        match event {
                            Some(Ok(ChatStreamEvent::Start)) => {}
                            Some(Ok(ChatStreamEvent::Chunk(StreamChunk { content }))) => {
                                let next_len = text.len().checked_add(content.len()).ok_or(
                                    ModelCallError::ResponseTooLarge {
                                        byte_size: usize::MAX,
                                        limit: response_byte_limit,
                                    },
                                )?;
                                if next_len > response_byte_limit {
                                    return Err(ModelCallError::ResponseTooLarge {
                                        byte_size: next_len,
                                        limit: response_byte_limit,
                                    }
                                    .into());
                                }
                                text.push_str(&content);
                            }
                            Some(Ok(ChatStreamEvent::End(_))) => break,
                            None => {
                                return Err(ModelCallError::RequestFailed {
                                    hint: "the streaming response ended before completion",
                                }
                                .into());
                            }
                            Some(Ok(ChatStreamEvent::ReasoningChunk(_)))
                            | Some(Ok(ChatStreamEvent::ThoughtSignatureChunk(_))) => {}
                            Some(Ok(ChatStreamEvent::ToolCallChunk(_))) => {
                                return Err(ExchangeError::MalformedResponse);
                            }
                            Some(Err(error)) => {
                                return Err(ModelCallError::RequestFailed {
                                    hint: request_failure_hint(&error),
                                }
                                .into());
                            }
                        }
                    }
                    if text.is_empty() {
                        return Err(ModelCallError::MissingResponseText.into());
                    }
                    Ok(ExchangeResponse { text, model_name })
                })
                .await
            });
        match result {
            Ok(response) => response,
            Err(_) => Err(ModelCallError::Timeout.into()),
        }
    }
}

#[cfg(feature = "model-transport")]
fn await_chat<F, Fut>(
    make_future: F,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<ChatResponse, ExchangeError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = genai::Result<ChatResponse>>,
{
    if cancelled.load(Ordering::Acquire) {
        return Err(ModelCallError::Cancelled.into());
    }
    let result = runtime()
        .map_err(|_| ModelCallError::TransportUnavailable)?
        .block_on(async {
            let future = make_future();
            tokio::time::timeout(timeout, async {
                tokio::select! {
                    biased;
                    _ = wait_for_cancel(cancelled) => Err(ModelCallError::Cancelled.into()),
                    response = future => response.map_err(|error| ModelCallError::RequestFailed {
                        hint: request_failure_hint(&error),
                    }.into()),
                }
            })
            .await
        });
    match result {
        Ok(response) => response,
        Err(_) => Err(ModelCallError::Timeout.into()),
    }
}

#[cfg(feature = "model-transport")]
async fn wait_for_cancel(cancelled: &AtomicBool) {
    while !cancelled.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(all(test, feature = "model-transport"))]
mod tests {
    use std::future;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::{ExchangeError, ModelCallError, await_chat};

    #[test]
    fn a_pre_cancelled_exchange_never_builds_the_request_future() {
        for _ in 0..100 {
            let futures_built = Arc::new(AtomicUsize::new(0));
            let cancelled = AtomicBool::new(true);
            let result = await_chat(
                || {
                    futures_built.fetch_add(1, Ordering::AcqRel);
                    future::pending::<genai::Result<genai::chat::ChatResponse>>()
                },
                &cancelled,
                Duration::from_secs(5),
            );
            assert!(matches!(
                result,
                Err(ExchangeError::Call(ModelCallError::Cancelled))
            ));
            assert_eq!(
                futures_built.load(Ordering::Acquire),
                0,
                "the request future was built after cancellation"
            );
        }
    }
}
