//! `Answer::Live`: events are framed one at a time as the handler makes them, and each is
//! checked first. An event that is not the operation's stream message or that breaks the stream
//! rules (HOA-023) ends the stream with a `-32603` event and is never sent (RFC-0007).

#[cfg(test)]
mod live {
    use core::future::{Future, ready};
    use core::task::{Context, Poll, Waker};
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use hoa_a2a_server::{Answer, Body, Capabilities, EventSource, Handler, dispatch};
    use hoa_a2a_types::operations::{ErrorCode, Operation};
    use hoa_a2a_types::wire::A2aObject;
    use hoa_core::ResourceLimits;

    const TASK: &str =
        r#"{"task":{"id":"t","contextId":"c","status":{"state":"TASK_STATE_WORKING"}}}"#;
    const DONE: &str = r#"{"statusUpdate":{"taskId":"t","contextId":"c","status":{"state":"TASK_STATE_COMPLETED"}}}"#;
    const BARE_TASK: &str = r#"{"id":"t","contextId":"c","status":{"state":"TASK_STATE_WORKING"}}"#;

    /// Hands its items over one per poll, after one `Pending` before each.
    #[derive(Debug)]
    struct Script {
        items: VecDeque<A2aObject>,
        stalled: bool,
    }

    impl EventSource for Script {
        fn poll_event(&mut self, cx: &mut Context<'_>) -> Poll<Option<A2aObject>> {
            self.stalled = !self.stalled;
            if self.stalled {
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            Poll::Ready(self.items.pop_front())
        }
    }

    struct Live(Mutex<Option<Vec<(&'static str, &'static str)>>>);

    impl Handler for Live {
        fn handle(
            &self,
            _op: &'static Operation,
            _params: A2aObject,
        ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
            let items = self.0.lock().unwrap().take().unwrap();
            let items = items
                .into_iter()
                .map(|(message, raw)| {
                    A2aObject::decode(message, raw.as_bytes(), ResourceLimits::JEV_REQUEST).unwrap()
                })
                .collect();
            ready(Ok(Answer::Live(Box::new(Script {
                items,
                stalled: false,
            }))))
        }
    }

    const STREAM: &str = r#"{"jsonrpc":"2.0","id":7,"method":"SendStreamingMessage","params":{"message":{"messageId":"m","role":"ROLE_USER","parts":[{"text":"x"}]}}}"#;

    /// Every frame of the live answer to `items`, polling as an executor would.
    fn frames(items: Vec<(&'static str, &'static str)>) -> Vec<String> {
        let handler = Live(Mutex::new(Some(items)));
        let caps = Capabilities {
            streaming: true,
            ..Capabilities::default()
        };
        let mut cx = Context::from_waker(Waker::noop());
        let mut fut = Box::pin(dispatch(
            &handler,
            caps,
            Some("1.0"),
            STREAM.as_bytes(),
            ResourceLimits::JEV_REQUEST,
        ));
        let Poll::Ready(response) = fut.as_mut().poll(&mut cx) else {
            panic!("dispatch did not answer");
        };
        assert_eq!(response.content_type, "text/event-stream");
        let Body::Events(mut events) = response.body else {
            panic!("a live answer came back whole");
        };
        let mut out = Vec::new();
        for _ in 0..64 {
            match events.poll_frame(&mut cx) {
                Poll::Ready(Some(frame)) => out.push(String::from_utf8(frame).unwrap()),
                Poll::Ready(None) => return out,
                Poll::Pending => {}
            }
        }
        panic!("the stream did not end: {out:?}");
    }

    fn refused(frames: &[String]) -> bool {
        frames
            .last()
            .is_some_and(|f| f.contains(r#""error":{"code":-32603"#))
    }

    #[test]
    fn events_go_out_one_frame_each_in_order() {
        let got = frames(vec![("StreamResponse", TASK), ("StreamResponse", DONE)]);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(
            got[0].starts_with(r#"data: {"jsonrpc":"2.0","id":7,"result":{"task":"#),
            "{got:?}"
        );
        assert!(
            got[1].contains("TASK_STATE_COMPLETED") && got[1].ends_with("}\n\n"),
            "{got:?}"
        );
    }

    #[test]
    fn an_event_of_the_wrong_message_ends_the_stream_unsent() {
        let got = frames(vec![
            ("StreamResponse", TASK),
            ("Task", BARE_TASK),
            ("StreamResponse", DONE),
        ]);
        assert_eq!(got.len(), 2, "live_event_unchecked: {got:?}");
        assert!(refused(&got), "live_event_unchecked: {got:?}");
    }

    #[test]
    fn an_event_that_breaks_the_stream_rules_ends_it_unsent() {
        let got = frames(vec![("StreamResponse", DONE)]);
        assert_eq!(got.len(), 1, "live_event_unchecked: {got:?}");
        assert!(refused(&got), "live_event_unchecked: {got:?}");
        let after_end = frames(vec![
            ("StreamResponse", TASK),
            ("StreamResponse", DONE),
            ("StreamResponse", DONE),
        ]);
        assert_eq!(after_end.len(), 3, "live_event_unchecked: {after_end:?}");
        assert!(refused(&after_end), "live_event_unchecked: {after_end:?}");
    }

    #[test]
    fn a_stream_that_ends_empty_is_an_error() {
        let got = frames(vec![]);
        assert_eq!(got.len(), 1, "live_event_unchecked: {got:?}");
        assert!(refused(&got), "live_event_unchecked: {got:?}");
    }
}
