use super::{ApiError, BackendClient};
use futures_util::StreamExt;
use roger_protocol::{SseParser, StreamCommand, StreamEvent};

impl BackendClient {
    /// why: dropping the future closes the connection.
    pub async fn stream(
        &self,
        command: &StreamCommand,
        mut on_event: impl FnMut(StreamEvent),
    ) -> Result<(), ApiError> {
        let request = command.request();
        let key = request.key();
        let failed = |error: reqwest::Error| ApiError::transport(&key, &error);
        let response = self.prepare(&request)?.send().await.map_err(failed)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.map_err(failed)?;
            return Err(ApiError::from_body(status.as_u16(), &body));
        }

        let mut body = response.bytes_stream();
        let mut parser = SseParser::default();
        let mut finished = false;
        let mut emit = |(name, data): (String, String)| match StreamEvent::parse(&name, &data) {
            Ok(event) => {
                if let StreamEvent::Unknown { name, .. } = &event {
                    tracing::warn!(event = %name, stream = %key, "ignoring an unknown stream event");
                }
                finished |= matches!(event, StreamEvent::Done { .. } | StreamEvent::Error(_));
                on_event(event);
            }
            Err(error) => {
                tracing::warn!(event = %name, stream = %key, %error, "ignoring a malformed stream event");
            }
        };
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(failed)?;
            parser.push(&chunk).into_iter().for_each(&mut emit);
        }
        parser.finish().into_iter().for_each(&mut emit);
        if finished {
            Ok(())
        } else {
            Err(ApiError::local(
                "The reply was cut off before it finished. Send your message again.",
            ))
        }
    }
}
