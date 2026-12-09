//! `hoa-a2a-client` against local servers (HOA-019): every request carries `A2A-Version: 1.0`,
//! `VersionNotSupportedError` ends the call `UnsupportedVersion`, and nothing is resent, with
//! another version or without the header. A card that declares no 1.0 interface yields none.

#[cfg(test)]
mod version {
    use core::num::{NonZeroU64, NonZeroUsize};
    use core::time::Duration;

    use hoa_a2a_client::version::{Binding, VERSION, VERSION_HEADER, select_interface};
    use hoa_a2a_client::{A2aClient, A2aError};
    use hoa_a2a_types::wire::A2aObject;
    use hoa_core::{ErrorKind, ExecutionCertainty, ResourceLimits};
    use hoa_transport::http1::{Connector, Limits, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const REQUEST: &[u8] = br#"{"jsonrpc":"2.0","id":1,"method":"SendMessage","params":{}}"#;
    const UNSUPPORTED: &str =
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32009,"message":"Version not supported"}}"#;
    const ANSWER: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"message":{"messageId":"m","role":"ROLE_AGENT","parts":[]}}}"#;

    fn client(port: u16) -> A2aClient {
        let ms = |v| NonZeroU64::new(v).unwrap();
        let limits = Limits {
            timeouts: Timeouts {
                connect: ms(2_000),
                tls: ms(2_000),
                response_header: ms(2_000),
                total: ms(5_000),
                stream_idle: ms(2_000),
            },
            max_response_bytes: NonZeroUsize::new(4096).unwrap(),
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
            path: "/a2a".into(),
        };
        A2aClient::new(Connector::plain(), target, None, limits)
    }

    fn reply(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    /// The `A2A-Version` header of a request head, `None` if absent.
    fn version_of(head: &str) -> Option<String> {
        head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case(VERSION_HEADER)
                .then(|| value.trim().to_owned())
        })
    }

    /// A server that speaks only `accepts`: it answers -32009 to any other A2A-Version (an
    /// absent header means 0.3, §3.6.2). It takes up to three requests and returns the
    /// A2A-Version each carried.
    async fn serve(listener: TcpListener, accepts: &'static str) -> Vec<Option<String>> {
        let mut seen = Vec::new();
        for _ in 0..3 {
            let accept = tokio::time::timeout(Duration::from_millis(300), listener.accept());
            let Ok(Ok((mut socket, _))) = accept.await else {
                break;
            };
            let mut raw = Vec::new();
            let mut chunk = [0_u8; 4096];
            while !raw.ends_with(b"}}") {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&raw).into_owned();
            let version = version_of(&head);
            let spoken = version.as_deref().unwrap_or("0.3");
            let body = if spoken == accepts {
                ANSWER
            } else {
                UNSUPPORTED
            };
            socket.write_all(reply(body).as_bytes()).await.unwrap();
            seen.push(version);
        }
        seen
    }

    async fn call(accepts: &'static str) -> (Result<Box<[u8]>, A2aError>, Vec<Option<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let peer = client(port);
        tokio::join!(peer.send(REQUEST), serve(listener, accepts))
    }

    #[tokio::test]
    async fn a_peer_without_1_0_ends_the_call_unsupported_and_nothing_is_resent() {
        let (got, seen) = call("0.3").await;
        assert!(
            got.is_err(),
            "version_fallback: the call succeeded after a resend, headers {seen:?}"
        );
        assert_eq!(
            seen,
            [Some(VERSION.to_owned())],
            "version_fallback: one request with A2A-Version 1.0 expected"
        );
        let err = got.unwrap_err();
        assert_eq!(
            (err.kind, err.certainty, err.code),
            (
                ErrorKind::UnsupportedVersion,
                ExecutionCertainty::RemoteRejected,
                Some(-32_009)
            )
        );
    }

    #[tokio::test]
    async fn a_1_0_peer_answers_and_the_request_carries_the_header() {
        let (got, seen) = call("1.0").await;
        assert_eq!(&*got.unwrap(), ANSWER.as_bytes());
        assert_eq!(seen, [Some(VERSION.to_owned())]);
    }

    fn card(interfaces: &str) -> A2aObject {
        let raw = format!(
            r#"{{"name":"a","description":"d","version":"1","capabilities":{{}},"defaultInputModes":[],"defaultOutputModes":[],"skills":[],"supportedInterfaces":[{interfaces}]}}"#
        );
        A2aObject::decode("AgentCard", raw.as_bytes(), ResourceLimits::JEV_REQUEST).unwrap()
    }

    #[test]
    fn a_card_declaring_only_0_3_yields_no_interface() {
        let only_03 =
            card(r#"{"url":"http://a/03","protocolBinding":"JSONRPC","protocolVersion":"0.3"}"#);
        assert_eq!(
            select_interface(&only_03, Binding::JsonRpc),
            None,
            "version_fallback"
        );
        let both = card(
            r#"{"url":"http://a/03","protocolBinding":"JSONRPC","protocolVersion":"0.3"},{"url":"http://a/10","protocolBinding":"JSONRPC","protocolVersion":"1.0.2"}"#,
        );
        assert_eq!(
            select_interface(&both, Binding::JsonRpc),
            Some("http://a/10")
        );
        assert_eq!(select_interface(&both, Binding::HttpJson), None);
    }
}
