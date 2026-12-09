//! `hoa-jev-client` against a local server (HOA-017, HOA-029, HOA-036, HOA-050).

#[cfg(test)]
mod client {
    use core::num::{NonZeroU64, NonZeroUsize};
    use core::time::Duration;

    use hoa_core::{ErrorKind, ExecutionCertainty};
    use hoa_jev_client::{JevClient, JevError};
    use hoa_jev_types::{RequestOptions, Response};
    use hoa_transport::credentials::Credentials;
    use hoa_transport::http1::{Connector, Failure, Limits, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A unique secret, searched for in every rendered form.
    const SECRET: &str = "hoa-leak-canary-1b7e44d2";
    const REQUEST: &[u8] = br#"{"model":"jev-latest","state":"I was charged twice.","questions":{"billing":{"type":"noul","instructions":"Is this message about billing?"}}}"#;
    const ANSWER: &str = r#"{"model":"jev-1.14.0","answers":{"billing":{"type":"noul","noul":0.98}},"usage":{"input_tokens":120,"output_tokens":12}}"#;

    fn client(port: u16, max: usize) -> JevClient {
        let ms = |v| NonZeroU64::new(v).unwrap();
        let limits = Limits {
            timeouts: Timeouts {
                connect: ms(2_000),
                tls: ms(2_000),
                response_header: ms(2_000),
                total: ms(5_000),
                stream_idle: ms(2_000),
            },
            max_response_bytes: NonZeroUsize::new(max).unwrap(),
        };
        let key = PoolKey {
            scheme: Scheme::Http,
            host: "127.0.0.1".into(),
            port,
            tls: TlsProfile(0),
            credential: CredentialScope(0),
        };
        let target = Target {
            key,
            path: "/v1/systemone".into(),
        };
        JevClient::with_target(
            Connector::plain(),
            target,
            Credentials::bearer(SECRET).unwrap(),
            limits,
        )
    }

    async fn serve(listener: TcpListener, reply: String) -> Vec<u8> {
        let Ok((mut socket, _)) = listener.accept().await else {
            return Vec::new();
        };
        let mut seen = Vec::new();
        let mut chunk = [0_u8; 4096];
        while !seen.ends_with(b"}") {
            let n = socket.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            seen.extend_from_slice(&chunk[..n]);
        }
        socket.write_all(reply.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        seen
    }

    fn reply(status: &str, extra: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    async fn exchange(
        raw: &[u8],
        reply: String,
        max: usize,
    ) -> (Vec<u8>, Result<Response, JevError>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = client(listener.local_addr().unwrap().port(), max);
        tokio::join!(
            serve(listener, reply),
            client.infer(raw, RequestOptions::default())
        )
    }

    #[tokio::test]
    async fn a_valid_answer_keeps_selector_model_usage_and_raw_bytes() {
        let (sent, got) = exchange(REQUEST, reply("200 OK", "", ANSWER), 4096).await;
        assert!(
            sent.ends_with(REQUEST),
            "the validated bytes are sent unchanged"
        );
        let response = got.unwrap();
        assert_eq!(
            (response.requested().as_str(), response.model().as_str()),
            ("jev-latest", "jev-1.14.0"),
            "model_not_preserved"
        );
        assert_eq!(response.raw(), ANSWER.as_bytes(), "raw_bytes_dropped");
        assert_eq!(response.usage().len(), 2, "model_not_preserved: usage");
    }

    #[tokio::test]
    async fn a_refused_response_keeps_its_exact_bytes() {
        let body =
            r#"{"model":"jev-1.14.0","answers":{},"usage":{"input_tokens":1,"output_tokens":1}}"#;
        let (_, got) = exchange(REQUEST, reply("200 OK", "", body), 4096).await;
        let err = got.unwrap_err();
        assert_eq!(&*err.raw, body.as_bytes(), "raw_bytes_dropped");
        assert_eq!(
            (err.kind, err.certainty, err.status),
            (
                ErrorKind::Validation,
                ExecutionCertainty::Unknown,
                Some(200)
            )
        );
        assert!(err.refusal.is_some());
        assert_eq!(
            err.requested.as_ref().map(|m| m.as_str()),
            Some("jev-latest")
        );
        assert_eq!(
            err.model.as_ref().map(|m| m.as_str()),
            Some("jev-1.14.0"),
            "model_not_preserved"
        );
        let usage = err
            .usage
            .as_ref()
            .map(|u| (u.get("input_tokens"), u.get("output_tokens")));
        assert!(
            matches!(usage, Some((Some(_), Some(_)))),
            "model_not_preserved: usage"
        );
    }

    #[tokio::test]
    async fn an_error_status_keeps_the_model_and_usage_its_body_carries() {
        let body = r#"{"error":{"type":"server_error"},"model":"jev-1.14.0","usage":{"input_tokens":7,"output_tokens":0}}"#;
        let (_, got) = exchange(REQUEST, reply("500 Internal Server Error", "", body), 4096).await;
        let err = got.unwrap_err();
        assert_eq!(err.status, Some(500));
        assert_eq!(
            err.model.as_ref().map(|m| m.as_str()),
            Some("jev-1.14.0"),
            "model_not_preserved"
        );
        assert_eq!(
            err.usage.as_ref().map(|u| u.len()),
            Some(2),
            "model_not_preserved: usage"
        );
        assert_eq!(&*err.raw, body.as_bytes(), "raw_bytes_dropped");
    }

    #[tokio::test]
    async fn an_error_body_without_a_model_reports_none_never_the_selector() {
        let (_, got) = exchange(REQUEST, reply("429 Too Many Requests", "", "{}"), 4096).await;
        let err = got.unwrap_err();
        assert_eq!((err.model, err.usage), (None, None), "model_not_preserved");
    }

    #[tokio::test]
    async fn a_body_past_the_limit_keeps_only_the_limit() {
        let (_, got) = exchange(REQUEST, reply("200 OK", "", ANSWER), 16).await;
        let err = got.unwrap_err();
        assert_eq!(err.kind, ErrorKind::ResourceExhausted);
        assert_eq!(
            err.failure,
            Some(Failure::ResponseTooLarge {
                declared: Some(u64::try_from(ANSWER.len()).unwrap())
            })
        );
        assert!(err.raw.len() <= 16);
    }

    #[tokio::test]
    async fn a_rate_limit_keeps_retry_after_and_proves_rejection() {
        let (_, got) = exchange(
            REQUEST,
            reply("429 Too Many Requests", "Retry-After: 12\r\n", "{}"),
            4096,
        )
        .await;
        let err = got.unwrap_err();
        assert_eq!(
            (err.kind, err.certainty),
            (ErrorKind::RateLimited, ExecutionCertainty::RemoteRejected)
        );
        assert_eq!(err.retry_after.as_deref(), Some("12"), "retry_after_lost");
        assert_eq!(&*err.raw, b"{}");
        let (_, got) = exchange(
            REQUEST,
            reply("500 Internal Server Error", "", "oops"),
            4096,
        )
        .await;
        let err = got.unwrap_err();
        assert_eq!(
            (err.kind, err.certainty, err.status),
            (ErrorKind::Remote, ExecutionCertainty::Unknown, Some(500))
        );
    }

    #[tokio::test]
    async fn a_refused_request_is_never_sent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let err = client(port, 4096)
            .infer(br#"{"model":"jev-latest"}"#, RequestOptions::default())
            .await
            .unwrap_err();
        assert_eq!(
            (err.kind, err.certainty),
            (ErrorKind::Validation, ExecutionCertainty::NotTransmitted)
        );
        assert!(err.failure.is_none(), "no connection was attempted");
        let err = client(port, 4096)
            .infer(REQUEST, RequestOptions::default())
            .await
            .unwrap_err();
        assert_eq!(
            (err.kind, err.failure),
            (ErrorKind::Transport, Some(Failure::Connect))
        );
    }

    #[tokio::test]
    async fn no_rendered_form_carries_the_credential() {
        let mut rendered = vec![
            format!("{:?}", client(1, 4096)),
            format!("{:?}", Credentials::bearer(SECRET).unwrap()),
        ];
        for (status, body) in [
            ("200 OK", "{}"),
            ("401 Unauthorized", "{}"),
            ("200 OK", ANSWER),
        ] {
            let (_, got) = exchange(REQUEST, reply(status, "", body), 4096).await;
            rendered.push(match got {
                Ok(response) => format!("{response:?}"),
                Err(err) => format!("{err:?}"),
            });
        }
        let err = client(1, 4096)
            .infer(REQUEST, RequestOptions::default())
            .await
            .unwrap_err();
        rendered.push(format!("{err:?} {err:#?}"));
        for text in &rendered {
            assert!(!text.contains(SECRET), "credential_leaked: {text}");
        }
        assert!(
            Credentials::bearer("a b").is_err()
                && Credentials::bearer("").is_err()
                && Credentials::bearer("x\r\n").is_err()
        );
    }
}
