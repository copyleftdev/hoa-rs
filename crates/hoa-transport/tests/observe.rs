//! Observability carries no payload (RFC-0021, HOA-053). A capture subscriber records every
//! event and span field while exchanges run against a local server, then searches the record
//! for seeded text placed in the request's state and instructions, the credentials and the
//! response body.

#[cfg(test)]
mod capture {
    use core::fmt::{self, Write as _};
    use core::num::{NonZeroU64, NonZeroUsize};
    use std::sync::{Arc, Mutex};

    use hoa_transport::credentials::Credentials;
    use hoa_transport::http1::{Connector, Limits, Method, Outgoing, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    const SEED: &str = "hoa-seed-payload-41c7e2";

    /// Every field and message, as text.
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<String>>);

    struct Text<'a>(&'a mut String);

    impl Visit for Text<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            write!(self.0, "{}={value:?};", field.name()).unwrap();
        }

        fn record_str(&mut self, field: &Field, value: &str) {
            write!(self.0, "{}={value};", field.name()).unwrap();
        }
    }

    impl Capture {
        fn take(&self, visit: impl FnOnce(&mut Text<'_>)) {
            let mut text = self.0.lock().unwrap();
            visit(&mut Text(&mut text));
            text.push('\n');
        }

        fn text(&self) -> String {
            self.0.lock().unwrap().clone()
        }
    }

    impl Subscriber for Capture {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, span: &Attributes<'_>) -> Id {
            self.take(|t| span.record(t));
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, values: &Record<'_>) {
            self.take(|t| values.record(t));
        }

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            self.take(|t| {
                write!(t.0, "{} ", event.metadata().name()).unwrap();
                event.record(t);
            });
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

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

    async fn exchange(reply: String, max: usize) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = Target {
            key: PoolKey {
                scheme: Scheme::Http,
                host: "127.0.0.1".into(),
                port,
                tls: TlsProfile(0),
                credential: CredentialScope(0),
            },
            path: "/v1/systemone".into(),
        };
        let credentials = Credentials::bearer(&format!("{SEED}-credential")).unwrap();
        let body = format!(
            r#"{{"model":"jev-latest","state":{{"note":"{SEED}-state"}},"instructions":"{SEED}-instructions"}}"#
        );
        let out = Outgoing {
            method: Method::Post,
            target: &target,
            body: body.as_bytes(),
            content_type: Some("application/json"),
            credentials: Some(&credentials),
            headers: &[],
        };
        let serve = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0_u8; 4096];
            let read = socket.read(&mut buf).await.unwrap();
            assert!(read > 0, "the request arrives");
            socket.write_all(reply.as_bytes()).await.unwrap();
        };
        let connector = Connector::plain();
        let ((), _result) = tokio::join!(serve, connector.exchange(out, limits(max)));
    }

    fn reply(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn no_event_carries_payload_state_instructions_or_credentials() {
        let capture = Capture::default();
        let _guard = tracing::subscriber::set_default(capture.clone());
        let answer = format!(r#"{{"model":"jev-1.14.0","answers":{{"{SEED}-answer":1}}}}"#);
        exchange(reply("200 OK", &answer), 4096).await;
        exchange(reply("500 Internal Server Error", &answer), 4096).await;
        exchange(reply("200 OK", &answer), 16).await;
        let text = capture.text();
        for name in [
            "RequestEncoded",
            "ResponseHeadersReceived",
            "RequestCompleted",
            "RequestFailed",
            "ResourceLimitReached",
        ] {
            assert!(text.contains(name), "event_missing: {name}\n{text}");
        }
        assert!(!text.contains(SEED), "payload_in_event\n{text}");
    }
}
