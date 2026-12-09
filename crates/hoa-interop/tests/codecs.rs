//! RFC-0014 codecs against the reference's derived fixtures (`tools/interop_fixtures.py`).
//!
//! Each artifact fixture names a Jev request and what a server sent back. The real
//! `JevClient` sends the request to a local server that answers with exactly that, and the
//! artifact made from what the client returned must be the reference's, byte for byte.
//! Decoding it must give back the same response or the same error (HOA-038). Each message
//! fixture's envelope verdict must be the reference's (HOA-037, HOA-039).

#[cfg(test)]
mod codecs {
    use core::num::{NonZeroU64, NonZeroUsize};
    use std::path::{Path, PathBuf};

    use hoa_a2a_types::wire::A2aObject;
    use hoa_core::ResourceLimits;
    use hoa_core::json::{Object, Value, decode};
    use hoa_interop::InteropError;
    use hoa_interop::artifact::{self, Outcome};
    use hoa_interop::envelope::{self, Envelope};
    use hoa_jev_client::JevClient;
    use hoa_jev_types::{RequestOptions, validate_request};
    use hoa_transport::credentials::Credentials;
    use hoa_transport::http1::{Connector, Limits, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const MAX_BYTES: usize = 1 << 20;

    fn fixtures(dir: &str) -> Vec<(String, Object)> {
        // Relative to the package, where cargo runs tests (see hoa-a2a-client tests/card.rs).
        let root = Path::new("../../verification/fixtures/interop");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        paths
            .into_iter()
            .map(|p| {
                let raw = std::fs::read(&p).unwrap();
                match decode(&raw, ResourceLimits::JEV_REQUEST).unwrap() {
                    Value::Object(o) => (p.file_stem().unwrap().to_str().unwrap().into(), o),
                    other => panic!("{other:?}"),
                }
            })
            .collect()
    }

    fn text<'a>(o: &'a Object, key: &str) -> Option<&'a str> {
        match o.get(key) {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(text.get(i..i + 2).unwrap(), 16).unwrap())
            .collect()
    }

    /// Answers one exchange on `listener` with `status`, `body` and `Retry-After`.
    async fn serve(listener: TcpListener, status: u16, body: &[u8], retry: Option<&str>) {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut seen = Vec::new();
        let mut buf = [0_u8; 4096];
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            assert!(n > 0, "client closed early");
            seen.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&seen).to_lowercase();
            if let Some(end) = text.find("\r\n\r\n") {
                let length: usize = text
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .map_or(0, |v| v.trim().parse().unwrap());
                if seen.len() >= end + 4 + length {
                    break;
                }
            }
        }
        let retry = retry.map_or(String::new(), |r| format!("Retry-After: {r}\r\n"));
        let head = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{retry}Connection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        socket.shutdown().await.unwrap();
    }

    fn client(port: u16) -> JevClient {
        let ms = |v| NonZeroU64::new(v).unwrap();
        let limits = Limits {
            timeouts: Timeouts {
                connect: ms(2_000),
                tls: ms(2_000),
                response_header: ms(2_000),
                total: ms(5_000),
                stream_idle: ms(2_000),
            },
            max_response_bytes: NonZeroUsize::new(MAX_BYTES).unwrap(),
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
        let credentials = Credentials::bearer("fixture-key").unwrap();
        JevClient::with_target(Connector::plain(), target, credentials, limits)
    }

    #[tokio::test]
    async fn every_result_artifact_is_the_reference_s_and_decodes_to_what_the_client_returned() {
        let cases = fixtures("artifacts");
        assert!(cases.len() >= 35, "{}", cases.len());
        for (name, case) in cases {
            let raw = hex(text(&case, "request_hex").unwrap());
            let body = text(&case, "body").unwrap().as_bytes().to_vec();
            let status = match case.get("status") {
                Some(Value::Number(n)) => n.text().parse().unwrap(),
                _ => 200,
            };
            let retry = text(&case, "retry_after");
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let jev = client(listener.local_addr().unwrap().port());
            let sent = validate_request(&raw, RequestOptions::default()).is_ok();
            let answer = async {
                if sent {
                    serve(listener, status, &body, retry).await;
                }
            };
            let ((), outcome) = tokio::join!(answer, jev.infer(&raw, RequestOptions::default()));
            let made = artifact::encode(&format!("req-{name}"), &outcome).unwrap();
            let want = text(&case, "artifact").unwrap();
            assert_eq!(
                String::from_utf8(made.encode()).unwrap(),
                want,
                "artifact_field_lost: {name}"
            );
            let decoded = artifact::decode(&made).unwrap();
            assert_eq!(&*decoded.request_id, format!("req-{name}"), "{name}");
            match (&outcome, &decoded.outcome) {
                (Ok(sent), Outcome::Answered(_)) => {
                    let request = validate_request(&raw, RequestOptions::default()).unwrap();
                    let back = decoded.response(&request, MAX_BYTES).unwrap().unwrap();
                    let same = back.requested() == sent.requested()
                        && back.model() == sent.model()
                        && back.usage() == sent.usage()
                        && back.answers().eq(sent.answers());
                    assert!(same, "artifact_field_lost: {name}");
                }
                (Err(error), Outcome::Failed(fields)) => {
                    assert_eq!(
                        artifact::error_body(fields).unwrap(),
                        &*error.raw,
                        "artifact_field_lost: {name}"
                    );
                }
                other => panic!("artifact_field_lost: {name}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_result_artifact_with_another_identifier_is_refused_not_read() {
        let case = fixtures("artifacts")
            .into_iter()
            .find(|(n, _)| n == "choice")
            .unwrap()
            .1;
        let want = text(&case, "artifact").unwrap();
        for other in [
            "urn:hoa:jev:inference-result:2",
            "urn:hoa:jev:inference-result:10",
        ] {
            let raw = want.replace("urn:hoa:jev:inference-result:1", other);
            let object = A2aObject::decode("Artifact", raw.as_bytes(), artifact::limits()).unwrap();
            assert_eq!(
                artifact::decode(&object),
                Err(InteropError::UnsupportedVersion(other.into()))
            );
        }
    }

    fn verdict(message: &Object) -> Result<Option<Envelope>, InteropError> {
        envelope::find(message)
    }

    #[test]
    fn every_message_gets_the_reference_s_envelope_verdict() {
        let cases = fixtures("messages");
        assert!(cases.len() >= 13);
        for (name, case) in cases {
            let Some(Value::Object(message)) = case.get("message") else {
                panic!("{name}")
            };
            let wire = hoa_core::json::encode(&Value::Object(message.clone()));
            let checked = A2aObject::decode("Message", &wire, ResourceLimits::JEV_REQUEST).unwrap();
            let Value::Object(message) = checked.document() else {
                panic!("{name}")
            };
            let got = verdict(message);
            match case.get("expect") {
                Some(Value::String(none)) if &**none == "none" => {
                    assert_eq!(got, Ok(None), "inference_without_envelope: {name}");
                }
                Some(Value::Object(want)) if want.get("refused").is_some() => {
                    let kind = text(want, "refused").unwrap();
                    match got {
                        Err(e) => assert_eq!(e.kind().name(), kind, "{name}"),
                        Ok(found) => panic!("envelope_version_unchecked: {name}: {found:?}"),
                    }
                }
                Some(Value::Object(want)) => {
                    let found = got.unwrap().unwrap();
                    assert_eq!(Some(&*found.request_id), text(want, "request_id"), "{name}");
                    assert_eq!(
                        Some(core::str::from_utf8(&found.request).unwrap()),
                        text(want, "request"),
                        "{name}"
                    );
                }
                other => panic!("{name}: {other:?}"),
            }
        }
    }
}
