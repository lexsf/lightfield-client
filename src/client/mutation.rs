use super::{invalid, LightfieldClient, MutationResponse, RequestContext};
use crate::{CancellationToken, ClientError, MutationRequest, Record};
use serde::Serialize;
use std::{
    fmt,
    io::{self, Write},
};

/// A validated record operation ready for dispatch through its originating client.
/// The method, URL, idempotency key and encoded body are fixed during preparation.
pub struct PreparedMutation<'a> {
    client: &'a LightfieldClient,
    request: reqwest::Request,
    expected_id: Option<String>,
}

impl fmt::Debug for PreparedMutation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedMutation").finish_non_exhaustive()
    }
}

impl PreparedMutation<'_> {
    /// The exact JSON bytes to be sent, or None for a bodyless operation.
    pub fn body(&self) -> Option<&[u8]> {
        self.request.body().and_then(reqwest::Body::as_bytes)
    }

    /// Make one attempt with the prepared bytes. The caller decides whether replay is safe.
    pub async fn submit(&self) -> Result<MutationResponse, ClientError> {
        self.submit_cancellable(&CancellationToken::new()).await
    }

    /// Make one cancellable attempt. Cancellation after dispatch can leave the outcome unknown.
    pub async fn submit_cancellable(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<MutationResponse, ClientError> {
        // Buffered reqwest bodies share their bytes when the request is cloned.
        let request = self
            .request
            .try_clone()
            .ok_or_else(|| invalid("prepared request must have a reusable body"))?;
        self.client
            .execute_request(request, cancellation, RequestContext::Record)
            .await
            .map_err(|error| *error.source)?
            .decode::<Record>()?
            .check_id(self.expected_id.as_deref())?
            .ensure(
                "mutation returned a restricted record instead of a usable receipt",
                |record| !record.is_restricted(),
            )
    }
}

impl LightfieldClient {
    /// Validate and encode a mutation locally using this client's request-size limit.
    /// The resulting handle can outlive the input, so callers can verify and reuse its bytes.
    pub fn prepare(&self, request: &MutationRequest) -> Result<PreparedMutation<'_>, ClientError> {
        let path = request.path_segments().map_err(invalid)?;
        let body = request
            .checked_body()
            .map_err(invalid)?
            .map(|value| self.encode_body(&value, "cannot encode request JSON"))
            .transpose()?;
        let http = self.build_request(
            request.http_method().clone(),
            path,
            vec![],
            body,
            request.idempotency_key(),
        )?;
        Ok(PreparedMutation {
            client: self,
            request: http,
            expected_id: request.expected_id().map(str::to_owned),
        })
    }

    /// Prepare and send one mutation. Reconcile an uncertain outcome before attempting a replay.
    pub async fn submit(&self, request: &MutationRequest) -> Result<MutationResponse, ClientError> {
        self.prepare(request)?.submit().await
    }

    /// Cancel waiting/submission, without claiming that a sent mutation was rolled back.
    pub async fn submit_cancellable(
        &self,
        request: &MutationRequest,
        cancellation: &CancellationToken,
    ) -> Result<MutationResponse, ClientError> {
        if cancellation.is_cancelled() {
            request.validate().map_err(invalid)?;
            return Err(ClientError::Cancelled { metadata: None });
        }
        self.prepare(request)?
            .submit_cancellable(cancellation)
            .await
    }

    pub(crate) fn encode_body(
        &self,
        input: &impl Serialize,
        encoding_error: &'static str,
    ) -> Result<Vec<u8>, ClientError> {
        let mut buffer = LimitedBuffer {
            bytes: Vec::new(),
            limit: self.max_request_bytes,
        };
        serde_json::to_writer(&mut buffer, input).map_err(|error| match error.io_error_kind() {
            Some(io::ErrorKind::FileTooLarge) => invalid("request exceeds configured byte limit"),
            Some(io::ErrorKind::OutOfMemory) => invalid("unable to allocate request body"),
            _ => invalid(encoding_error),
        })?;
        Ok(buffer.bytes)
    }
}

// Reject a write before allocating for it. Keep geometric growth bounded by the configured limit.
struct LimitedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for LimitedBuffer {
    fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
        let len = self.bytes.len();
        if chunk.len() > self.limit - len {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let needed = len + chunk.len();
        let capacity = self.bytes.capacity();
        if needed > capacity {
            let next = needed.max(capacity + capacity / 2).max(128).min(self.limit);
            self.bytes
                .try_reserve_exact(next - len)
                .map_err(|_| io::ErrorKind::OutOfMemory)?;
        }
        self.bytes.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
