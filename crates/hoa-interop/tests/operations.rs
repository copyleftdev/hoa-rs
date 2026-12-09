//! Every operation of the table, end to end (HOA-020): `hoa-a2a-client` over HTTP/1.1 to a local
//! server that hands each request to `hoa_a2a_server::dispatch`.

#[cfg(test)]
mod operations {
    use core::future::{Future, ready};
    use core::num::{NonZeroU64, NonZeroUsize};
    use core::time::Duration;
    use std::sync::Mutex;

    use hoa_a2a_client::feed::FeedLimits;
    use hoa_a2a_client::{A2aClient, A2aError, Answer as Got};
    use hoa_a2a_server::{Answer, Capabilities, Handler, dispatch};
    use hoa_a2a_types::operations::{ErrorCode, OPERATIONS, Operation, Reply};
    use hoa_a2a_types::wire::A2aObject;
    use hoa_codec::sse::SseLimits;
    use hoa_core::ResourceLimits;
    use hoa_transport::http1::{Connector, Limits, Target};
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    const CARD: &str = r#"{"name":"a","description":"d","version":"1","capabilities":{},"defaultInputModes":[],"defaultOutputModes":[],"skills":[],"supportedInterfaces":[{"url":"http://127.0.0.1/a2a","protocolBinding":"JSONRPC","protocolVersion":"1.0"}]}"#;

    fn object(message: &str, raw: &str) -> A2aObject {
        A2aObject::decode(message, raw.as_bytes(), ResourceLimits::JEV_REQUEST).unwrap()
    }

    /// Minimal valid params for each request message.
    fn params(op: &Operation) -> A2aObject {
        let raw = match op.request {
            "SendMessageRequest" => {
                r#"{"message":{"messageId":"m1","role":"ROLE_USER","parts":[{"text":"hi"}]}}"#
            }
            "TaskPushNotificationConfig" => r#"{"taskId":"t1","url":"https://hook.test/"}"#,
            "GetTaskPushNotificationConfigRequest" | "DeleteTaskPushNotificationConfigRequest" => {
                r#"{"taskId":"t1","id":"c1"}"#
            }
            "ListTaskPushNotificationConfigsRequest" => r#"{"taskId":"t1"}"#,
            "ListTasksRequest" | "GetExtendedAgentCardRequest" => "{}",
            _ => r#"{"id":"t1"}"#,
        };
        object(op.request, raw)
    }

    /// A valid answer for each reply.
    fn answer(op: &Operation) -> Answer {
        let one = |message: &str, raw: &str| Answer::Object(object(message, raw));
        match op.reply {
            Reply::Empty => Answer::Empty,
            Reply::Stream(message) => Answer::Stream(vec![
                object(
                    message,
                    r#"{"task":{"id":"t1","status":{"state":"TASK_STATE_SUBMITTED"}}}"#,
                ),
                object(
                    message,
                    r#"{"statusUpdate":{"taskId":"t1","contextId":"c1","status":{"state":"TASK_STATE_COMPLETED"}}}"#,
                ),
            ]),
            Reply::Message(m @ "SendMessageResponse") => one(
                m,
                r#"{"task":{"id":"t1","status":{"state":"TASK_STATE_COMPLETED"}}}"#,
            ),
            Reply::Message(m @ "Task") => {
                one(m, r#"{"id":"t1","status":{"state":"TASK_STATE_WORKING"}}"#)
            }
            Reply::Message(m @ "ListTasksResponse") => one(
                m,
                r#"{"tasks":[],"nextPageToken":"","pageSize":0,"totalSize":0}"#,
            ),
            Reply::Message(m @ "TaskPushNotificationConfig") => {
                one(m, r#"{"url":"https://hook.test/"}"#)
            }
            Reply::Message(m @ "AgentCard") => one(m, CARD),
            Reply::Message(m) => one(m, "{}"),
        }
    }

    /// Answers every operation validly, or with the wrong reply when `wrong` is set, and
    /// records the operations it was asked.
    struct Recorder {
        asked: Mutex<Vec<&'static str>>,
        wrong: bool,
    }

    impl Handler for Recorder {
        fn handle(
            &self,
            op: &'static Operation,
            params: A2aObject,
        ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
            assert_eq!(params.message(), op.request);
            self.asked.lock().unwrap().push(op.rpc);
            if self.wrong {
                return ready(Ok(Answer::Object(object(
                    "Task",
                    r#"{"id":"x","status":{"state":"TASK_STATE_WORKING"}}"#,
                ))));
            }
            ready(Ok(answer(op)))
        }
    }

    fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
        head.lines().find_map(|line| {
            let (n, v) = line.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }

    async fn serve_one(mut socket: TcpStream, handler: &Recorder, caps: Capabilities) {
        let mut raw = Vec::new();
        let mut chunk = [0_u8; 4096];
        let (head, length) = loop {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "the client closed before a whole request");
            raw.extend_from_slice(&chunk[..n]);
            if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&raw[..end]).into_owned();
                let length: usize = header(&head, "content-length").unwrap().parse().unwrap();
                raw = raw.split_off(end + 4);
                break (head, length);
            }
        };
        while raw.len() < length {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0);
            raw.extend_from_slice(&chunk[..n]);
        }
        let version = header(&head, "a2a-version");
        let got = dispatch(handler, caps, version, &raw, ResourceLimits::JEV_REQUEST).await;
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            got.content_type,
            got.body.whole().unwrap().len()
        );
        socket.write_all(reply.as_bytes()).await.unwrap();
        socket.write_all(got.body.whole().unwrap()).await.unwrap();
    }

    async fn serve(listener: TcpListener, handler: &Recorder, caps: Capabilities, count: usize) {
        for _ in 0..count {
            let accept = tokio::time::timeout(Duration::from_secs(2), listener.accept());
            let Ok(Ok((socket, _))) = accept.await else {
                return;
            };
            serve_one(socket, handler, caps).await;
        }
    }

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
            max_response_bytes: NonZeroUsize::new(65_536).unwrap(),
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

    const FEED: FeedLimits = FeedLimits {
        sse: SseLimits {
            max_event_bytes: 65_536,
            max_stream_buffer_bytes: 65_536,
        },
        json: ResourceLimits::JEV_REQUEST,
        max_events: NonZeroUsize::MAX,
    };

    /// Runs one operation; `Ok(n)` is the number of objects or events it answered with.
    async fn run(peer: &A2aClient, op: &Operation) -> Result<usize, A2aError> {
        let params = params(op);
        if matches!(op.reply, Reply::Stream(_)) {
            let events = peer.stream(op.rpc, &params, FEED).await?;
            assert!(events.iter().all(|d| d.problem.is_none()), "{events:?}");
            return Ok(events.len());
        }
        match peer.call(op.rpc, &params).await? {
            Got::Object(object) => {
                assert!(matches!(op.reply, Reply::Message(m) if m == object.message()));
                Ok(1)
            }
            Got::Empty => Ok(0),
        }
    }

    async fn every_operation(
        caps: Capabilities,
        wrong: bool,
    ) -> (Vec<Result<usize, A2aError>>, Vec<&'static str>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = client(listener.local_addr().unwrap().port());
        let handler = Recorder {
            asked: Mutex::new(Vec::new()),
            wrong,
        };
        let calls = async {
            let mut out = Vec::new();
            for op in OPERATIONS {
                out.push(run(&peer, op).await);
            }
            out
        };
        let (results, ()) = tokio::join!(calls, serve(listener, &handler, caps, OPERATIONS.len()));
        (results, handler.asked.into_inner().unwrap())
    }

    const ALL: Capabilities = Capabilities {
        streaming: true,
        push_notifications: true,
        extended_agent_card: true,
    };

    #[tokio::test]
    async fn every_rpc_runs_from_client_to_handler_and_back() {
        let (results, asked) = every_operation(ALL, false).await;
        for (op, got) in OPERATIONS.iter().zip(&results) {
            let want = match op.reply {
                Reply::Stream(_) => 2,
                Reply::Empty => 0,
                Reply::Message(_) => 1,
            };
            assert_eq!(
                got.as_ref().ok(),
                Some(&want),
                "rpc_unmapped: {} answered {got:?}",
                op.rpc
            );
        }
        let all: Vec<&str> = OPERATIONS.iter().map(|op| op.rpc).collect();
        assert_eq!(
            asked, all,
            "rpc_unmapped: the handler was not asked every operation"
        );
    }

    #[tokio::test]
    async fn a_missing_capability_is_refused_before_the_handler() {
        let (results, asked) = every_operation(Capabilities::default(), false).await;
        for (op, got) in OPERATIONS.iter().zip(&results) {
            let want = match op.capability {
                hoa_a2a_types::operations::Capability::None => None,
                hoa_a2a_types::operations::Capability::PushNotifications => {
                    Some(ErrorCode::PushNotificationNotSupported.code())
                }
                _ => Some(ErrorCode::UnsupportedOperation.code()),
            };
            assert_eq!(
                got.as_ref().err().and_then(|e| e.code),
                want,
                "capability_gate: {}",
                op.rpc
            );
        }
        assert_eq!(asked, ["SendMessage", "GetTask", "ListTasks", "CancelTask"]);
    }

    #[tokio::test]
    async fn a_reply_that_is_not_the_operations_is_never_sent() {
        let (results, _) = every_operation(ALL, true).await;
        for (op, got) in OPERATIONS.iter().zip(&results) {
            let fits = op.reply == Reply::Message("Task");
            let code = got.as_ref().err().and_then(|e| e.code);
            assert_eq!(code.is_none(), fits, "reply_unchecked: {} {got:?}", op.rpc);
            if !fits {
                assert_eq!(
                    code,
                    Some(ErrorCode::Internal.code()),
                    "reply_unchecked: {}",
                    op.rpc
                );
            }
        }
    }
}
