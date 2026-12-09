//! The adapters (RFC-0014): `InferenceServiceAdapter` behind `hoa_a2a_server::dispatch`, and
//! `InferenceClientAdapter` calling it over HTTP, with a local Jev server that counts the
//! calls it gets.
//!
//! HOA-037: for every message fixture, the number of Jev calls is one when the reference finds
//! an envelope and zero otherwise; a message without an envelope is answered without a call.

#[cfg(test)]
mod adapter {
    use core::cell::Cell;
    use core::num::{NonZeroU64, NonZeroUsize};
    use std::path::{Path, PathBuf};

    use hoa_a2a_client::A2aClient;
    use hoa_a2a_server::{Capabilities, dispatch};
    use hoa_a2a_types::wire::A2aObject;
    use hoa_core::ResourceLimits;
    use hoa_core::json::{Object, Value, decode, encode};
    use hoa_interop::artifact::{self, Outcome, error_body};
    use hoa_interop::client::{CallError, InferenceClientAdapter};
    use hoa_interop::service::{InferenceServiceAdapter, NO_ENVELOPE};
    use hoa_jev_client::JevClient;
    use hoa_jev_types::{RequestOptions, validate_request};
    use hoa_transport::credentials::Credentials;
    use hoa_transport::http1::{Connector, Limits, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    /// A valid Jev answer to the PRD envelope's request (`classification`, options a and b).
    const ANSWER: &str = r#"{"model":"jev-1.14.0","answers":{"classification":{"type":"choice","choice":"a","confidence":0.6,"probabilities":{"a":0.6,"b":0.4}}},"usage":{"input_tokens":9,"output_tokens":1}}"#;
    const CAPS: Capabilities = Capabilities {
        streaming: true,
        push_notifications: false,
        extended_agent_card: false,
    };

    fn limits() -> Limits {
        let ms = |v| NonZeroU64::new(v).unwrap();
        Limits {
            timeouts: Timeouts {
                connect: ms(2_000),
                tls: ms(2_000),
                response_header: ms(2_000),
                total: ms(5_000),
                stream_idle: ms(2_000),
            },
            max_response_bytes: NonZeroUsize::new(1 << 20).unwrap(),
        }
    }

    fn target(port: u16, path: &str) -> Target {
        let key = PoolKey {
            scheme: Scheme::Http,
            host: "127.0.0.1".into(),
            port,
            tls: TlsProfile(0),
            credential: CredentialScope(0),
        };
        Target {
            key,
            path: path.into(),
        }
    }

    fn service(jev_port: u16) -> InferenceServiceAdapter {
        let credentials = Credentials::bearer("fixture-key").unwrap();
        let jev = JevClient::with_target(
            Connector::plain(),
            target(jev_port, "/v1/systemone"),
            credentials,
            limits(),
        );
        InferenceServiceAdapter::new(jev, RequestOptions::default())
    }

    /// One HTTP request off `socket`: its head and body.
    async fn read_request(socket: &mut TcpStream) -> (String, Vec<u8>) {
        let mut raw = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "the client closed before a whole request");
            raw.extend_from_slice(&chunk[..n]);
            if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .map_or(0, |v| v.trim().parse().unwrap());
                let body = raw.split_off(end + 4);
                let mut body = body;
                while body.len() < length {
                    let n = socket.read(&mut chunk).await.unwrap();
                    assert!(n > 0);
                    body.extend_from_slice(&chunk[..n]);
                }
                return (head, body);
            }
        }
    }

    async fn respond(socket: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        socket.shutdown().await.unwrap();
    }

    /// A Jev server answering every call with `status` and `body`, counting the calls.
    async fn jev_server(listener: TcpListener, calls: &Cell<usize>, status: u16, body: &str) {
        for _ in 0..64 {
            let (mut socket, _) = listener.accept().await.unwrap();
            calls.set(calls.get() + 1);
            let _request = read_request(&mut socket).await;
            respond(&mut socket, status, "application/json", body.as_bytes()).await;
        }
    }

    /// An A2A server handing every request to `dispatch` over `handler`.
    async fn a2a_server(listener: TcpListener, handler: &InferenceServiceAdapter) {
        for _ in 0..64 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (head, body) = read_request(&mut socket).await;
            let version = head
                .lines()
                .find_map(|l| l.strip_prefix("a2a-version:"))
                .map(str::trim);
            let got = dispatch(handler, CAPS, version, &body, ResourceLimits::JEV_REQUEST).await;
            respond(
                &mut socket,
                200,
                got.content_type,
                got.body.whole().unwrap(),
            )
            .await;
        }
    }

    fn messages() -> Vec<(String, Object)> {
        // Relative to the package, where cargo runs tests (see hoa-a2a-client tests/card.rs).
        let dir = Path::new("../../verification/fixtures/interop/messages");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        paths
            .into_iter()
            .map(
                |p| match decode(&std::fs::read(&p).unwrap(), ResourceLimits::JEV_REQUEST) {
                    Ok(Value::Object(o)) => (p.file_stem().unwrap().to_str().unwrap().into(), o),
                    other => panic!("{other:?}"),
                },
            )
            .collect()
    }

    fn get<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
        path.iter().fold(value, |v, key| match v {
            Value::Object(o) => o.get(key).unwrap_or_else(|| panic!("no {key} in {v:?}")),
            other => panic!("{other:?} has no {key}"),
        })
    }

    fn reply(body: &[u8]) -> Value {
        decode(body, ResourceLimits::JEV_REQUEST).unwrap()
    }

    #[tokio::test]
    async fn jev_is_called_once_per_envelope_and_never_without_one() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let handler = service(listener.local_addr().unwrap().port());
        let calls = Cell::new(0);
        let cases = messages();
        assert!(cases.len() >= 13);
        let run = async {
            for (name, case) in &cases {
                let message = case.get("message").unwrap();
                let params = format!(
                    r#"{{"jsonrpc":"2.0","id":1,"method":"SendMessage","params":{{"message":{}}}}}"#,
                    String::from_utf8(encode(message)).unwrap()
                );
                let before = calls.get();
                let got = dispatch(
                    &handler,
                    CAPS,
                    Some("1.0"),
                    params.as_bytes(),
                    ResourceLimits::JEV_REQUEST,
                )
                .await;
                let made = calls.get() - before;
                let body = reply(got.body.whole().unwrap());
                let expect = case.get("expect").unwrap();
                match expect {
                    Value::Object(want) if want.get("request_id").is_some() => {
                        assert_eq!(made, 1, "{name}: one envelope, one call");
                        let task = get(&body, &["result", "task"]);
                        assert_eq!(
                            get(task, &["status", "state"]),
                            &Value::String("TASK_STATE_COMPLETED".into()),
                            "{name}"
                        );
                        let Value::Array(artifacts) = get(task, &["artifacts"]) else {
                            panic!("{name}")
                        };
                        let object =
                            A2aObject::from_value("Artifact", artifacts[0].clone()).unwrap();
                        let decoded = artifact::decode(&object).unwrap();
                        assert_eq!(
                            decoded.outcome,
                            Outcome::Answered(ANSWER.as_bytes().to_vec()),
                            "{name}"
                        );
                    }
                    Value::String(none) if &**none == "none" => {
                        assert_eq!(made, 0, "inference_without_envelope: {name}");
                        let parts = get(&body, &["result", "message", "parts"]);
                        assert!(format!("{parts:?}").contains(NO_ENVELOPE), "{name}");
                    }
                    _ => {
                        assert_eq!(made, 0, "inference_without_envelope: {name}");
                        let code = get(&body, &["error", "code"]);
                        assert!(
                            matches!(code, Value::Number(n) if n.text() == "-32602"),
                            "{name}: {code:?}"
                        );
                    }
                }
            }
        };
        tokio::select! {
            () = run => {}
            () = jev_server(listener, &calls, 200, ANSWER) => panic!("the Jev server stopped"),
        }
    }

    async fn through_both_adapters(
        status: u16,
        body: &str,
        request: &[u8],
    ) -> (Result<artifact::Decoded, CallError>, usize) {
        let jev = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let handler = service(jev.local_addr().unwrap().port());
        let a2a = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = A2aClient::new(
            Connector::plain(),
            target(a2a.local_addr().unwrap().port(), "/"),
            None,
            limits(),
        );
        let adapter = InferenceClientAdapter::new(peer, RequestOptions::default());
        let calls = Cell::new(0);
        let got = tokio::select! {
            got = adapter.infer("req-e2e", "m-e2e", request) => got,
            () = a2a_server(a2a, &handler) => panic!("the A2A server stopped"),
            () = jev_server(jev, &calls, status, body) => panic!("the Jev server stopped"),
        };
        (got, calls.get())
    }

    const REQUEST: &[u8] = br#"{"model":"jev-latest","state":{"value":"Example input"},"questions":{"classification":{"type":"choice","instructions":"Classify the input","criteria":{"a":"Category A","b":"Category B"}}}}"#;

    #[tokio::test]
    async fn a_client_gets_the_jev_response_back_through_an_agent_bit_for_bit() {
        let (got, calls) = through_both_adapters(200, ANSWER, REQUEST).await;
        assert_eq!(calls, 1);
        let decoded = got.unwrap();
        assert_eq!(&*decoded.request_id, "req-e2e");
        assert_eq!(decoded.requested_model.as_deref(), Some("jev-latest"));
        let request = validate_request(REQUEST, RequestOptions::default()).unwrap();
        let response = decoded.response(&request, 1 << 20).unwrap().unwrap();
        assert_eq!(response.raw(), ANSWER.as_bytes(), "artifact_field_lost");
        assert_eq!(response.model().as_str(), "jev-1.14.0");
    }

    #[tokio::test]
    async fn a_jev_error_comes_back_as_a_failed_result_with_its_body() {
        let body = r#"{"error":{"type":"rate_limit"}}"#;
        let (got, calls) = through_both_adapters(429, body, REQUEST).await;
        assert_eq!(calls, 1);
        let Outcome::Failed(error) = got.unwrap().outcome else {
            panic!("expected a failed result")
        };
        assert_eq!(
            error.get("kind"),
            Some(&Value::String("RateLimited".into()))
        );
        assert_eq!(error_body(&error).unwrap(), body.as_bytes());
    }

    #[tokio::test]
    async fn a_request_the_contract_refuses_is_never_sent() {
        let bad = br#"{"model":"jev-latest","state":"x","questions":{}}"#;
        let (got, calls) = through_both_adapters(200, ANSWER, bad).await;
        assert!(matches!(got, Err(CallError::Request(_))), "{got:?}");
        assert_eq!(calls, 0);
    }
}
