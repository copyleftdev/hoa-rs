//! A refused response hands back the model and usage it carried, exactly as received (HOA-016),
//! from the document the validator already decoded, so the client never decodes it again (#64).

#[cfg(test)]
mod identity {
    use hoa_jev_types::{RequestOptions, validate_request, validate_response};

    const REQUEST: &[u8] =
        br#"{"model":"jev-latest","state":{},"questions":{"q":{"type":"noul","instructions":"?"}}}"#;

    fn refused(body: &[u8]) -> hoa_jev_types::ResponseRefusal {
        let request = validate_request(REQUEST, RequestOptions::default()).unwrap();
        validate_response(&request, body.to_vec(), 1 << 20).unwrap_err()
    }

    #[test]
    fn a_refused_object_keeps_its_model_and_usage() {
        // The answer is missing, so the response is refused after it decoded.
        let body = br#"{"model":"jev-1.14.0","answers":{},"usage":{"input_tokens":3,"note":"x"}}"#;
        let refusal = refused(body);
        assert_eq!(
            refusal.model.as_ref().map(|m| m.as_str()),
            Some("jev-1.14.0")
        );
        let usage = refusal.usage.expect("usage kept, whatever its members");
        assert_eq!(usage.len(), 2);
        assert_eq!(&*refusal.raw, &body[..]);
    }

    #[test]
    fn nothing_is_kept_that_was_not_received() {
        for body in [
            &br#"[1]"#[..],
            br#"{"model":"jev-1.14.0","answers":"#,
            br#"{"model":"","usage":[],"answers":{}}"#,
            br#"{"model":7,"answers":{}}"#,
        ] {
            let refusal = refused(body);
            assert_eq!((refusal.model, refusal.usage), (None, None), "{body:?}");
        }
    }
}
