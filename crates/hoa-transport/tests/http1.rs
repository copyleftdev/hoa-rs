//! The HTTP/1.1 adapter against a local server (RFC-0009, RFC-0010, RFC-0020). Server and
//! client run joined in one task; nothing is spawned.

#[cfg(test)]
mod exchange {
    use core::num::{NonZeroU64, NonZeroUsize};
    use core::time::Duration;

    use hoa_core::ExecutionCertainty;
    use hoa_transport::credentials::Credentials;
    use hoa_transport::http1::{
        Connector, Failure, HttpError, Limits, Method, Outgoing, Received, Target,
    };
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::{TimeoutClass, Timeouts};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SECRET: &str = "hoa-test-secret-7f3c9a";

    fn limits(max: usize) -> Limits {
        let ms = |v| NonZeroU64::new(v).unwrap();
        Limits {
            timeouts: Timeouts {
                connect: ms(2_000),
                tls: ms(2_000),
                response_header: ms(150),
                total: ms(5_000),
                stream_idle: ms(150),
            },
            max_response_bytes: NonZeroUsize::new(max).unwrap(),
        }
    }

    fn target(port: u16) -> Target {
        let key = PoolKey {
            scheme: Scheme::Http,
            host: "127.0.0.1".into(),
            port,
            tls: TlsProfile(0),
            credential: CredentialScope(0),
        };
        Target {
            key,
            path: "/v1/systemone".into(),
        }
    }

    /// Serves one connection: reads the request head, writes `reply` in parts with `pause` between
    /// them, then holds the socket for `hold`. Returns the request head it read.
    async fn serve(
        listener: TcpListener,
        reply: Vec<&'static [u8]>,
        pause: Duration,
        hold: Duration,
    ) -> String {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
            if socket.read(&mut byte).await.unwrap() == 0 {
                break;
            }
            head.push(byte[0]);
        }
        for part in reply {
            socket.write_all(part).await.unwrap();
            tokio::time::sleep(pause).await;
        }
        tokio::time::sleep(hold).await;
        String::from_utf8(head).unwrap()
    }

    async fn run(
        reply: Vec<&'static [u8]>,
        pause: Duration,
        hold: Duration,
        max: usize,
    ) -> (String, Result<Received, HttpError>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let credentials = Credentials::bearer(SECRET).unwrap();
        let target = target(port);
        let out = Outgoing {
            method: Method::Post,
            target: &target,
            body: br#"{"model":"jev-latest"}"#,
            content_type: Some("application/json"),
            credentials: Some(&credentials),
            headers: &[],
        };
        let connector = Connector::plain();
        tokio::join!(
            serve(listener, reply, pause, hold),
            connector.exchange(out, limits(max))
        )
    }

    const NOW: Duration = Duration::ZERO;

    #[tokio::test]
    async fn a_whole_response_comes_back_exactly_and_the_secret_only_in_its_header() {
        let reply: Vec<&[u8]> = vec![b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"];
        let (head, got) = run(reply, NOW, NOW, 64).await;
        let got = got.unwrap();
        assert_eq!(
            (got.status, got.body.as_slice(), got.retry_after),
            (200, &b"hello"[..], None)
        );
        assert!(
            head.contains(&format!("authorization: Bearer {SECRET}\r\n")),
            "{head}"
        );
        assert!(
            head.starts_with("POST /v1/systemone HTTP/1.1\r\n")
                && head.contains("host: 127.0.0.1:")
        );
        let credentials = Credentials::bearer(SECRET).unwrap();
        assert!(!format!("{credentials:?}").contains(SECRET));
    }

    #[tokio::test]
    async fn retry_after_is_kept_exactly() {
        let reply: Vec<&[u8]> = vec![
            b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 7\r\nContent-Length: 2\r\n\r\n{}",
        ];
        let (_, got) = run(reply, NOW, NOW, 64).await;
        let got = got.unwrap();
        assert_eq!((got.status, got.retry_after.as_deref()), (429, Some("7")));
    }

    #[tokio::test]
    async fn a_declared_length_over_the_limit_is_refused_before_the_body() {
        let reply: Vec<&[u8]> = vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 65\r\n\r\n",
            &[b'x'; 65],
        ];
        let (_, got) = run(reply, NOW, NOW, 64).await;
        let err = got.expect_err("response_too_large_accepted");
        assert_eq!(
            err.failure,
            Failure::ResponseTooLarge { declared: Some(65) }
        );
        assert_eq!(
            (err.status, err.partial.len(), err.certainty),
            (Some(200), 0, ExecutionCertainty::Unknown)
        );
    }

    #[tokio::test]
    async fn a_streamed_body_is_cut_at_the_limit_and_keeps_only_that_much() {
        let reply: Vec<&[u8]> = vec![
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"28\r\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n",
            b"28\r\nbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\r\n",
            b"0\r\n\r\n",
        ];
        let (_, got) = run(reply, Duration::from_millis(10), NOW, 64).await;
        let err = got.expect_err("response_too_large_accepted");
        assert_eq!(err.failure, Failure::ResponseTooLarge { declared: None });
        assert_eq!(err.partial.len(), 64, "the first 64 bytes, never more");
        assert!(err.partial.starts_with(&[b'a'; 40]));
    }

    #[tokio::test]
    async fn a_silent_peer_hits_the_response_header_timeout() {
        let (_, got) = run(vec![], NOW, Duration::from_millis(600), 64).await;
        let err = got.unwrap_err();
        assert_eq!(err.failure, Failure::Timeout(TimeoutClass::ResponseHeader));
        assert_eq!(
            err.certainty,
            ExecutionCertainty::Unknown,
            "the request may have been read"
        );
    }

    #[tokio::test]
    async fn a_stream_that_stalls_after_its_first_frame_hits_stream_idle() {
        let reply: Vec<&[u8]> =
            vec![b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\ndata\r\n"];
        let (_, got) = run(reply, NOW, Duration::from_millis(600), 64).await;
        let err = got.unwrap_err();
        assert_eq!(err.failure, Failure::Timeout(TimeoutClass::StreamIdle));
        assert_eq!(err.partial, b"data");
        assert!(!format!("{err:?}").contains(SECRET));
    }

    #[tokio::test]
    async fn a_refused_connection_proves_nothing_was_sent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let target = target(port);
        let out = Outgoing {
            method: Method::Get,
            target: &target,
            body: b"",
            content_type: None,
            credentials: None,
            headers: &[],
        };
        let err = Connector::plain()
            .exchange(out, limits(64))
            .await
            .unwrap_err();
        assert_eq!(
            (err.failure, err.certainty),
            (Failure::Connect, ExecutionCertainty::NotTransmitted)
        );
        let mut https = target.clone();
        https.key.scheme = Scheme::Https;
        let out = Outgoing {
            method: Method::Get,
            target: &https,
            body: b"",
            content_type: None,
            credentials: None,
            headers: &[],
        };
        let err = Connector::plain()
            .exchange(out, limits(64))
            .await
            .unwrap_err();
        assert_eq!(
            err.failure,
            Failure::InvalidTarget,
            "https needs the consumer's TLS configuration"
        );
    }
}
