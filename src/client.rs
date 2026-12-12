mod mutation;
pub use mutation::PreparedMutation;

use crate::config::{ConfigClient, ConfigError, DefinitionIssue};
use crate::{
    ApiError, AuthValidation, CancellationToken, ClientError, CustomTypes, Definitions, ListQuery,
    Member, MemberPage, MemberQuery, Record, RecordPage, ResponseMetadata, SecretString, Target,
    TransportErrorKind, API_VERSION, DEFAULT_BASE_URL,
};
use reqwest::{
    header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE},
    Method,
};
use secrecy::ExposeSecret;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{
    fmt,
    ops::Deref,
    time::{Duration, Instant},
};
use url::{Host, Url};

const MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum RequestContext {
    Record,
    WorkspaceConfig,
    DefinitionWrite,
    PipelineUpdate,
}

/// Explicit credentials; construction never discovers keys or loads environment files.
/// Production proxy and certificate behavior follow reqwest/platform defaults.
#[derive(Clone)]
pub struct ClientConfig {
    /// HTTPS origin to which the bearer credential is sent. Use only a trusted endpoint.
    pub base_url: String,
    /// Value of the Lightfield-Version header. Defaults to [`API_VERSION`].
    pub api_version: String,
    /// User-Agent header identifying this client. Keep secrets out of this value.
    pub user_agent: String,
    /// Connection deadline, five seconds by default. Cannot exceed the request timeout.
    pub connect_timeout: Duration,
    /// Overall deadline, including the response body. Defaults to 30 seconds.
    pub request_timeout: Duration,
    /// Maximum bytes read from one response body. Defaults to 8 MiB.
    pub max_response_bytes: usize,
    /// Maximum encoded bytes in one request body. Defaults to 32 MiB and accepts up to 64 MiB.
    pub max_request_bytes: usize,
    allow_loopback_http: bool,
}

impl fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Even rejected configuration can contain a credential in a URL/header.
        f.debug_struct("ClientConfig")
            .field("base_url", &"[REDACTED]")
            .field("api_version", &"[REDACTED]")
            .field("user_agent", &"[REDACTED]")
            .field("connect_timeout", &self.connect_timeout)
            .field("request_timeout", &self.request_timeout)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("max_request_bytes", &self.max_request_bytes)
            .field("allow_loopback_http", &self.allow_loopback_http)
            .finish()
    }
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            api_version: API_VERSION.to_owned(),
            user_agent: concat!("lightfield-client-rust/", env!("CARGO_PKG_VERSION")).to_owned(),
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(30),
            max_response_bytes: 8 * 1024 * 1024,
            max_request_bytes: 32 * 1024 * 1024,
            allow_loopback_http: false,
        }
    }
}

impl ClientConfig {
    /// Explicit opt-in for tests. Plain HTTP is limited to literal loopback IPs.
    pub fn for_test_server(base_url: impl Into<String>) -> Result<Self, ClientError> {
        let config = Self {
            base_url: base_url.into(),
            allow_loopback_http: true,
            ..Self::default()
        };
        config.validated_url()?;
        Ok(config)
    }

    fn validated_url(&self) -> Result<Url, ClientError> {
        let url = Url::parse(&self.base_url)
            .map_err(|_| configuration("base URL must be a valid origin"))?;
        if url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(configuration(
                "base URL must be an origin without credentials, path, query, or fragment",
            ));
        }
        let loopback = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if url.scheme() != "https"
            && !(self.allow_loopback_http && url.scheme() == "http" && loopback)
        {
            return Err(configuration(
                "HTTPS is required; test HTTP must use a literal loopback IP",
            ));
        }
        if self.connect_timeout.is_zero()
            || self.request_timeout.is_zero()
            || self.connect_timeout > self.request_timeout
            || self.request_timeout > Duration::from_secs(300)
        {
            return Err(configuration(
                "timeouts must be positive, connect <= request, and request <= 300 seconds",
            ));
        }
        if !(1..=MAX_BYTES).contains(&self.max_response_bytes)
            || !(1..=MAX_BYTES).contains(&self.max_request_bytes)
        {
            return Err(configuration(
                "body limits must be between 1 byte and 64 MiB",
            ));
        }
        Ok(url)
    }
}

/// Parsed data plus rate-limit/request metadata, on reads as well as writes.
#[derive(Debug, Clone)]
pub struct ApiResponse<T> {
    /// Decoded payload. For list operations this is one page.
    pub data: T,
    /// HTTP status, timing and selected headers for this attempt.
    pub metadata: ResponseMetadata,
}
impl<T> ApiResponse<T> {
    pub(crate) fn ensure(
        self,
        message: &'static str,
        valid: impl FnOnce(&T) -> bool,
    ) -> Result<Self, ClientError> {
        if valid(&self.data) {
            Ok(self)
        } else {
            Err(ClientError::Decode {
                message,
                metadata: self.metadata,
            })
        }
    }

    pub(crate) fn check_schema_target(
        self,
        target: &Target,
        object_type: impl FnOnce(&T) -> &str,
    ) -> ClientResult<T> {
        self.ensure(
            "returned definitions object type does not match the requested target",
            |schema| target.matches_object_type(object_type(schema)),
        )
    }

    pub(crate) fn map<U>(self, f: impl FnOnce(T) -> U) -> ApiResponse<U> {
        ApiResponse {
            data: f(self.data),
            metadata: self.metadata,
        }
    }
}

impl ApiResponse<Vec<u8>> {
    pub(crate) fn decode<T: DeserializeOwned>(self) -> ClientResult<T> {
        let Self { data, metadata } = self;
        match serde_json::from_slice(&data) {
            Ok(data) => Ok(ApiResponse { data, metadata }),
            Err(_) => Err(ClientError::Decode {
                message: "invalid JSON or incompatible response shape",
                metadata,
            }),
        }
    }
}

impl<T> Deref for ApiResponse<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.data
    }
}
/// Record returned by a successful write, together with HTTP metadata.
pub type MutationResponse = ApiResponse<Record>;
type ClientResult<T> = Result<ApiResponse<T>, ClientError>;

impl ApiResponse<Record> {
    fn check_id(self, expected: Option<&str>) -> ClientResult<Record> {
        self.ensure("missing or unexpected record ID", |record| {
            expected.is_none_or(|id| record.id() == id)
        })
    }
}

/// Reusable asynchronous client. Each method makes at most one HTTP attempt.
pub struct LightfieldClient {
    http: reqwest::Client,
    max_request_bytes: usize,
    max_response_bytes: usize,
    origin: Url,
    credential: SecretString,
}
impl fmt::Debug for LightfieldClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LightfieldClient")
            .field("credential", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl LightfieldClient {
    /// Maximum encoded bytes allowed in one request body for this client.
    pub fn max_request_bytes(&self) -> usize {
        self.max_request_bytes
    }

    /// Manage workspace configuration using this client's credential and transport.
    pub fn config(&self) -> ConfigClient<'_> {
        ConfigClient::new(self)
    }

    /// Build the HTTP client with a caller-supplied key. Construction makes no requests.
    pub fn new(config: ClientConfig, api_key: SecretString) -> Result<Self, ClientError> {
        let origin = config.validated_url()?;
        let secret = api_key.expose_secret();
        if secret.is_empty() || !secret.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(configuration(
                "API key must contain nonempty visible ASCII without whitespace",
            ));
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {secret}"))
            .map_err(|_| configuration("API key is not valid header data"))?;
        authorization.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, authorization);
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(
            "Lightfield-Version",
            HeaderValue::from_str(&config.api_version)
                .map_err(|_| configuration("API version is not valid header data"))?,
        );
        if config.api_version.is_empty() || config.user_agent.is_empty() {
            return Err(configuration(
                "API version and user agent must not be empty",
            ));
        }
        let mut builder = reqwest::Client::builder()
            .default_headers(headers)
            .user_agent(&config.user_agent)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout);
        if config.allow_loopback_http {
            builder = builder.no_proxy();
        }
        let http = builder
            .build()
            .map_err(|_| configuration("unable to configure HTTP transport"))?;
        Ok(Self {
            http,
            max_request_bytes: config.max_request_bytes,
            max_response_bytes: config.max_response_bytes,
            origin,
            credential: api_key,
        })
    }

    /// Check the credential. Inspect `active` even when the request succeeds.
    pub async fn validate_auth(&self) -> ClientResult<AuthValidation> {
        self.get(path(["v1", "auth", "validate"]), vec![]).await
    }

    /// Discover custom objects. Use each returned `object_type` as the custom target slug.
    pub async fn list_custom_types(&self) -> ClientResult<CustomTypes> {
        self.get(path(["v1", "objects"]), vec![]).await
    }

    /// Read field and relationship definitions for interpreting records on this target.
    pub async fn definitions(&self, target: &Target) -> ClientResult<Definitions> {
        self.get::<Definitions>(target.definitions_segments().map_err(invalid)?, vec![])
            .await?
            .check_schema_target(target, |schema| &schema.object_type)
    }

    /// Fetch one record page. Pass its total count to [`ListQuery::advance`] even on empty pages.
    pub async fn list(&self, target: &Target, query: &ListQuery) -> ClientResult<RecordPage> {
        let pairs = query.pairs_for(target).map_err(invalid)?;
        self.get(target.list_segments().map_err(invalid)?, pairs)
            .await
    }

    /// Fetch one record by ID. Match [`Record::Restricted`] before interpreting missing fields.
    pub async fn retrieve(&self, target: &Target, id: &str) -> ClientResult<Record> {
        self.get::<Record>(target.record_segments(id).map_err(invalid)?, vec![])
            .await?
            .check_id(Some(id))
    }

    /// Fetch one page of workspace members. Continue with [`MemberQuery::advance`].
    pub async fn list_members(&self, query: &MemberQuery) -> ClientResult<MemberPage> {
        self.get(path(["v1", "members"]), query.pairs().map_err(invalid)?)
            .await
    }

    /// Look up a workspace member by ID before using it for an assignment.
    pub async fn retrieve_member(&self, id: &str) -> ClientResult<Member> {
        self.get::<Member>(path(["v1", "members", id]), vec![])
            .await?
            .ensure("returned member ID does not match request", |member| {
                member.id == id
            })
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: Vec<String>,
        query: Vec<(String, String)>,
    ) -> ClientResult<T> {
        self.execute(
            Method::GET,
            path,
            query,
            None,
            &CancellationToken::new(),
            RequestContext::Record,
        )
        .await
        .map_err(|error| *error.source)?
        .decode()
    }

    pub(crate) async fn execute(
        &self,
        method: Method,
        path: Vec<String>,
        query: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        cancellation: &CancellationToken,
        context: RequestContext,
    ) -> Result<ApiResponse<Vec<u8>>, ConfigError> {
        if cancellation.is_cancelled() {
            return Err(ClientError::Cancelled { metadata: None }.into());
        }
        let request = self.build_request(method, path, query, body, None)?;
        self.execute_request(request, cancellation, context).await
    }

    async fn execute_request(
        &self,
        request: reqwest::Request,
        cancellation: &CancellationToken,
        context: RequestContext,
    ) -> Result<ApiResponse<Vec<u8>>, ConfigError> {
        let response = self.send(request, cancellation).await?;
        if (200..300).contains(&response.metadata.status) {
            return Ok(response);
        }
        let json = serde_json::from_slice::<Value>(&response.data).unwrap_or(Value::Null);
        Err(self.api_error(&json["error"], response.metadata, context))
    }

    fn build_request(
        &self,
        method: Method,
        path: Vec<String>,
        query: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        idempotency_key: Option<&str>,
    ) -> Result<reqwest::Request, ClientError> {
        let mut url = self.origin.clone();
        for segment in &path {
            crate::resources::validate_segment(segment).map_err(invalid)?;
        }
        url.path_segments_mut()
            .map_err(|_| configuration("base URL cannot hold path segments"))?
            .clear()
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let mut request = self.http.request(method, url);
        if let Some(key) = idempotency_key {
            let mut value = HeaderValue::from_str(key)
                .map_err(|_| invalid("invalid idempotency key header"))?;
            value.set_sensitive(true);
            request = request.header("Idempotency-Key", value);
        }
        if let Some(bytes) = body {
            request = request.header(CONTENT_TYPE, "application/json").body(bytes);
        }
        request
            .build()
            .map_err(|_| invalid("unable to build HTTP request"))
    }

    async fn send(
        &self,
        request: reqwest::Request,
        cancellation: &CancellationToken,
    ) -> ClientResult<Vec<u8>> {
        let started = Instant::now();
        let mut response = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(ClientError::Cancelled { metadata: None }),
            result = self.http.execute(request) => result.map_err(transport)?,
        };
        let metadata = |response: &reqwest::Response| self.metadata(response, started.elapsed());
        let limit = self.max_response_bytes;
        if response
            .content_length()
            .is_some_and(|len| len > limit as u64)
        {
            return Err(ClientError::ResponseTooLarge {
                metadata: metadata(&response),
            });
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(ClientError::Cancelled { metadata: Some(metadata(&response)) }),
            result = response.chunk() => result.map_err(|error| ClientError::ResponseBody {
                kind: transport_kind(&error), metadata: metadata(&response),
            })?,
        } {
            if chunk.len() > limit - bytes.len() {
                return Err(ClientError::ResponseTooLarge {
                    metadata: metadata(&response),
                });
            }
            bytes.extend_from_slice(&chunk);
            #[cfg(test)]
            let _ = tests::CANCEL_AFTER_BODY_CHUNK.try_with(CancellationToken::cancel);
        }
        Ok(ApiResponse {
            data: bytes,
            metadata: metadata(&response),
        })
    }

    fn redact(&self, text: &str) -> String {
        text.replace(self.credential.expose_secret(), "[REDACTED]")
    }
    fn metadata(&self, response: &reqwest::Response, elapsed: Duration) -> ResponseMetadata {
        let value = |key: &str| {
            response
                .headers()
                .get(key)
                .and_then(|v| v.to_str().ok())
                .map(|s| self.redact(s))
        };
        ResponseMetadata {
            status: response.status().as_u16(),
            request_id: value("x-request-id").or_else(|| value("request-id")),
            retry_after: value("retry-after"),
            rate_limits: [
                "x-ratelimit-limit",
                "x-ratelimit-remaining",
                "x-ratelimit-reset",
            ]
            .into_iter()
            .filter_map(|key| value(key).map(|v| (key.to_owned(), v)))
            .collect(),
            elapsed,
        }
    }
    fn api_error(
        &self,
        error: &Value,
        metadata: ResponseMetadata,
        context: RequestContext,
    ) -> ConfigError {
        let text = |value: &Value| value.as_str().map(|s| self.redact(s));
        let code = text(&error["code"]);
        let (param, message) = match context {
            RequestContext::Record => (
                text(&error["param"]),
                text(&error["message"]).unwrap_or_else(|| {
                    "The service returned an unsuccessful response without a structured error."
                        .into()
                }),
            ),
            // A configuration error can echo stored credentials even on a read.
            _ => (None, "The service returned a configuration error.".into()),
        };
        let stage_removal = matches!(context, RequestContext::PipelineUpdate)
            && metadata.status == 409
            && code.as_deref() == Some("crm.pipeline.stage_removal_unconfirmed");
        let api_error = ApiError {
            kind: text(&error["type"]).unwrap_or_else(|| "http_error".into()),
            code,
            param,
            message,
        };
        let mut failure = ConfigError::from(ClientError::Api {
            error: Box::new(api_error),
            metadata,
        });
        if stage_removal {
            failure.stage_removal_id_hints = text(&error["message"])
                .as_deref()
                .and_then(stage_removal_id_hints)
                .unwrap_or_default();
        }
        if matches!(context, RequestContext::DefinitionWrite) {
            failure.issues = parse_list(&error["issues"], |item| {
                Some(DefinitionIssue {
                    code: text(&item["code"])?,
                    path: text(&item["path"])?,
                    message: text(&item["message"])?,
                })
            });
            failure.applied = parse_list(&error["applied"], text);
        }
        failure
    }
}

fn parse_list<T>(value: &Value, item: impl FnMut(&Value) -> Option<T>) -> Option<Vec<T>> {
    value.as_array()?.iter().map(item).collect()
}

pub(crate) fn path<const N: usize>(segments: [&str; N]) -> Vec<String> {
    segments.into_iter().map(str::to_owned).collect()
}

// The pipeline guide shows a list of `"label" (opt_...)` entries in error.message.
// Even a complete parse yields only hints because labels can mimic entry boundaries.
fn stage_removal_id_hints(message: &str) -> Option<Vec<String>> {
    const PREFIX: &str = "This update would delete the following pipeline stages and clear them from any records that use them: ";
    const SUFFIX: &str = ". To confirm, send the same request with force=true.";
    let mut entries = message
        .strip_prefix(PREFIX)
        .and_then(|list| list.strip_suffix(SUFFIX))
        .or_else(|| message.strip_suffix('.'))?;
    let mut ids = Vec::new();
    loop {
        let mut label = serde_json::Deserializer::from_str(entries).into_iter::<String>();
        label.next()?.ok()?;
        let (id, rest) = entries[label.byte_offset()..]
            .strip_prefix(" (")?
            .split_once(')')?;
        let suffix = id.strip_prefix("opt_")?;
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return None;
        }
        ids.push(id.to_owned());
        if rest.is_empty() {
            return Some(ids);
        }
        entries = rest.strip_prefix(", ")?;
    }
}

fn configuration(message: &'static str) -> ClientError {
    ClientError::Configuration { message }
}
fn invalid(message: impl Into<String>) -> ClientError {
    ClientError::InvalidRequest {
        message: message.into(),
    }
}
fn transport(error: reqwest::Error) -> ClientError {
    ClientError::Transport {
        kind: transport_kind(&error),
    }
}
fn transport_kind(error: &reqwest::Error) -> TransportErrorKind {
    if error.is_timeout() {
        TransportErrorKind::Timeout
    } else if error.is_connect() {
        TransportErrorKind::Connection
    } else {
        TransportErrorKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    // Scope cancellation to one test future, after it has actually consumed body bytes.
    // A signal from the server that it wrote headers would race the client's header read.
    tokio::task_local! {
        pub(super) static CANCEL_AFTER_BODY_CHUNK: CancellationToken;
    }

    #[tokio::test]
    async fn config_cancellation_while_reading_a_partial_body_retains_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (release, hold) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            {
                let mut request = BufReader::new(&stream).lines();
                assert_eq!(
                    request.next().unwrap().unwrap(),
                    "DELETE /v1/objects/renewals HTTP/1.1"
                );
                for line in request {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nX-Request-Id: partial-archive\r\nRetry-After: 8\r\n\r\n{").unwrap();
            stream.flush().unwrap();
            hold.recv_timeout(Duration::from_secs(5)).unwrap();
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        });

        let client = LightfieldClient::new(
            ClientConfig::for_test_server(origin).unwrap(),
            SecretString::from("synthetic-key"),
        )
        .unwrap();
        let token = CancellationToken::new();
        let config = client.config().with_cancellation(token.clone());
        let error = CANCEL_AFTER_BODY_CHUNK
            .scope(token, config.archive_custom_type("renewals"))
            .await
            .unwrap_err();
        release.send(()).unwrap();
        server.join().unwrap();
        let ClientError::Cancelled {
            metadata: Some(metadata),
        } = *error.source
        else {
            panic!("expected explicit cancellation after headers")
        };
        assert_eq!(metadata.status, 200);
        assert_eq!(metadata.request_id.as_deref(), Some("partial-archive"));
        assert_eq!(metadata.retry_after.as_deref(), Some("8"));
    }
}
