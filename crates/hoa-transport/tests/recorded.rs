//! `Connector::recorded` (RFC-0019, HOA-049): the whole exchange with no socket.

#[cfg(test)]
mod recorded {
    use core::num::{NonZeroU64, NonZeroUsize};
    use std::sync::Arc;

    use hoa_core::ExecutionCertainty;
    use hoa_transport::http1::{Connector, Failure, Limits, Method, Outgoing, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;

    fn limits(max: usize) -> Limits {
        let ms = |v| NonZeroU64::new(v).unwrap();
        Limits {
            timeouts: Timeouts {
                connect: ms(2_000),
                tls: ms(2_000),
                response_header: ms(2_000),
                total: ms(5_000),
                stream_idle: ms(2_000),
            },
            max_response_bytes: NonZeroUsize::new(max).unwrap(),
        }
    }

    /// An HTTPS target, which a socket would need TLS for: the recording needs neither.
    fn target() -> Target {
        Target {
            key: PoolKey {
                scheme: Scheme::Https,
                host: "api.typesafe.ai".into(),
                port: 443,
                tls: TlsProfile(0),
                credential: CredentialScope(0),
            },
            path: "/v1/systemone".into(),
        }
    }

    fn exchange(reply: &[u8], max: usize) -> Result<(u16, Vec<u8>), Failure> {
        let connector = Connector::recorded(Arc::from(reply));
        let target = target();
        let out = Outgoing {
            method: Method::Post,
            target: &target,
            body: b"{}",
            content_type: Some("application/json"),
            credentials: None,
            headers: &[],
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime
            .block_on(connector.exchange(out, limits(max)))
            .map(|got| (got.status, got.body))
            .map_err(|e| e.failure)
    }

    #[test]
    fn the_recorded_response_comes_back_whole() {
        let got = exchange(b"HTTP/1.1 200 OK\r\ncontent-length: 7\r\n\r\n{\"a\":1}", 64);
        assert_eq!(got, Ok((200, b"{\"a\":1}".to_vec())));
    }

    #[test]
    fn an_error_status_is_received_as_any_other() {
        let got = exchange(b"HTTP/1.1 529 Overloaded\r\ncontent-length: 0\r\n\r\n", 64);
        assert_eq!(got, Ok((529, Vec::new())));
    }

    #[test]
    fn the_response_limit_still_applies() {
        let got = exchange(b"HTTP/1.1 200 OK\r\ncontent-length: 7\r\n\r\n{\"a\":1}", 4);
        assert!(
            matches!(got, Err(Failure::ResponseTooLarge { .. })),
            "{got:?}"
        );
    }

    #[test]
    fn a_recording_cut_short_proves_nothing_about_execution() {
        let connector = Connector::recorded(Arc::from(
            &b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\n{"[..],
        ));
        let target = target();
        let out = Outgoing {
            method: Method::Post,
            target: &target,
            body: b"{}",
            content_type: None,
            credentials: None,
            headers: &[],
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = runtime
            .block_on(connector.exchange(out, limits(64)))
            .unwrap_err();
        assert_eq!(err.certainty, ExecutionCertainty::Unknown);
    }
}
