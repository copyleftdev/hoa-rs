//! `dispatch` refuses in its stated order and calls the handler only for a request that passed
//! every check (HOA-019 server side, HOA-020).

#[cfg(test)]
mod dispatch {
    use core::future::{Future, ready};
    use std::sync::Mutex;

    use hoa_a2a_server::{Answer, Capabilities, Handler, dispatch};
    use hoa_a2a_types::operations::{ErrorCode, Operation};
    use hoa_a2a_types::wire::A2aObject;
    use hoa_core::ResourceLimits;

    const CARD: &str = r#"{"name":"a","description":"d","version":"1","capabilities":{},"defaultInputModes":[],"defaultOutputModes":[],"skills":[],"supportedInterfaces":[]}"#;

    struct Fixed {
        asked: Mutex<usize>,
        reply: Result<&'static str, ErrorCode>,
    }

    impl Handler for Fixed {
        fn handle(
            &self,
            _op: &'static Operation,
            _params: A2aObject,
        ) -> impl Future<Output = Result<Answer, ErrorCode>> + Send {
            *self.asked.lock().unwrap() += 1;
            let reply = self.reply.map(|raw| {
                let card =
                    A2aObject::decode("AgentCard", raw.as_bytes(), ResourceLimits::JEV_REQUEST);
                Answer::Object(card.unwrap())
            });
            ready(reply)
        }
    }

    const ALL: Capabilities = Capabilities {
        streaming: true,
        push_notifications: true,
        extended_agent_card: true,
    };

    async fn answer(
        version: Option<&str>,
        body: &str,
        reply: Result<&'static str, ErrorCode>,
    ) -> (String, usize) {
        let handler = Fixed {
            asked: Mutex::new(0),
            reply,
        };
        let got = dispatch(
            &handler,
            ALL,
            version,
            body.as_bytes(),
            ResourceLimits::JEV_REQUEST,
        )
        .await;
        let asked = *handler.asked.lock().unwrap();
        (
            String::from_utf8(got.body.whole().unwrap().to_vec()).unwrap(),
            asked,
        )
    }

    fn error(id: &str, code: ErrorCode, message: &str) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{},"message":"{message}"}}}}"#,
            code.code()
        )
    }

    const CARD_CALL: &str = r#"{"jsonrpc":"2.0","id":"r-1","method":"GetExtendedAgentCard"}"#;

    type Case = (Option<&'static str>, &'static str, String);

    fn malformed() -> Vec<Case> {
        let v = Some("1.0");
        let invalid = |id| {
            error(
                id,
                ErrorCode::InvalidRequest,
                "Request payload validation error",
            )
        };
        vec![
            (
                v,
                "{",
                error("null", ErrorCode::JsonParse, "Invalid JSON payload"),
            ),
            (v, "[1]", invalid("null")),
            (
                v,
                r#"{"jsonrpc":"2.0","id":{},"method":"GetTask"}"#,
                invalid("null"),
            ),
            (
                v,
                r#"{"jsonrpc":"1.0","id":7,"method":"GetTask"}"#,
                invalid("7"),
            ),
        ]
    }

    fn refused() -> Vec<Case> {
        let v = Some("1.0");
        let unsupported = |id| {
            error(
                id,
                ErrorCode::VersionNotSupported,
                "VersionNotSupportedError",
            )
        };
        let params = || error("7", ErrorCode::InvalidParams, "Invalid parameters");
        vec![
            (
                None,
                r#"{"jsonrpc":"2.0","id":7,"method":"Nope"}"#,
                unsupported("7"),
            ),
            (Some(""), CARD_CALL, unsupported("\"r-1\"")),
            (Some("0.3"), CARD_CALL, unsupported("\"r-1\"")),
            (
                v,
                r#"{"jsonrpc":"2.0","id":7,"method":"Nope"}"#,
                error("7", ErrorCode::MethodNotFound, "Method not found"),
            ),
            (
                v,
                r#"{"jsonrpc":"2.0","id":7,"method":"GetTask","params":{}}"#,
                params(),
            ),
            (
                v,
                r#"{"jsonrpc":"2.0","id":7,"method":"GetTask","params":[]}"#,
                params(),
            ),
        ]
    }

    #[tokio::test]
    async fn each_refusal_comes_in_order_and_the_handler_is_never_asked() {
        for (version, body, want) in malformed().into_iter().chain(refused()) {
            let (got, asked) = answer(version, body, Ok(CARD)).await;
            assert_eq!(got, want, "dispatch_order: {body} at {version:?}");
            assert_eq!(asked, 0, "handler_before_checks: {body}");
        }
    }

    #[tokio::test]
    async fn absent_params_are_an_empty_request_and_the_id_is_echoed() {
        let (got, asked) = answer(Some("1.0.2"), CARD_CALL, Ok(CARD)).await;
        assert_eq!(
            got,
            format!(r#"{{"jsonrpc":"2.0","id":"r-1","result":{CARD}}}"#)
        );
        assert_eq!(asked, 1);
    }

    #[tokio::test]
    async fn a_handler_error_is_sent_with_its_code() {
        let (got, _) = answer(
            Some("1.0"),
            CARD_CALL,
            Err(ErrorCode::ExtendedAgentCardNotConfigured),
        )
        .await;
        assert_eq!(
            got,
            error(
                "\"r-1\"",
                ErrorCode::ExtendedAgentCardNotConfigured,
                "ExtendedAgentCardNotConfiguredError"
            )
        );
    }
}
