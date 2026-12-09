//! `Request::question` finds every question by name whatever the wire order, and a response
//! whose answers come in another order still matches (#55: the lookup is a binary search over
//! names sorted once at decode, not a scan per answer).

#[cfg(test)]
mod lookup {
    use hoa_jev_types::{Answer, Question, RequestOptions, validate_request, validate_response};

    /// Names out of sorted order on the wire, with shared prefixes and mixed kinds.
    const REQUEST: &[u8] = br#"{"model":"jev-latest","state":{},"questions":{
        "zeta":{"type":"noul","instructions":"z"},
        "alpha":{"type":"choice","instructions":"a","criteria":{"x":"X","y":"Y"}},
        "mid":{"type":"noul","instructions":"m"},
        "al":{"type":"noul","instructions":"al"},
        "b10":{"type":"noul","instructions":"b10"},
        "b9":{"type":"noul","instructions":"b9"}}}"#;

    #[test]
    fn every_question_is_found_by_name_whatever_its_wire_position() {
        let request = validate_request(REQUEST, RequestOptions::default()).unwrap();
        for (id, question) in request.questions() {
            assert_eq!(
                request.question(id.as_str()),
                Some(question),
                "{}",
                id.as_str()
            );
        }
        assert!(matches!(
            request.question("alpha"),
            Some(Question::Choice { .. })
        ));
        for missing in ["", "a", "alph", "alphaa", "b1", "zz", "ZETA"] {
            assert_eq!(request.question(missing), None, "{missing}");
        }
    }

    #[test]
    fn answers_in_another_order_match_their_questions() {
        let request = validate_request(REQUEST, RequestOptions::default()).unwrap();
        let raw =
            br#"{"model":"jev-1.14.0","usage":{"input_tokens":1,"output_tokens":1},"answers":{
            "b9":{"type":"noul","noul":0.9},
            "al":{"type":"noul","noul":0.1},
            "alpha":{"type":"choice","choice":"y","confidence":0.5,
                     "probabilities":{"x":0.25,"y":0.75}},
            "zeta":{"type":"noul","noul":0.26},
            "b10":{"type":"noul","noul":0.1},
            "mid":{"type":"noul","noul":0.5}}}"#;
        let response = validate_response(&request, raw.to_vec(), 1 << 16).unwrap();
        let answers: Vec<(&str, &Answer)> =
            response.answers().map(|(id, a)| (id.as_str(), a)).collect();
        assert_eq!(answers.len(), 6);
        assert!(matches!(answers[0], ("b9", Answer::Noul { .. })));
        assert!(matches!(answers[2], ("alpha", Answer::Choice { .. })));
    }

    #[test]
    fn many_questions_still_match_one_for_one() {
        let n = 1500;
        let mut questions = Vec::new();
        let mut answers = Vec::new();
        for i in (0..n).rev() {
            questions.push(format!(r#""q{i}":{{"type":"noul","instructions":"{i}"}}"#));
            answers.push(format!(r#""q{i}":{{"type":"noul","noul":0.5}}"#));
        }
        answers.reverse();
        let raw = format!(
            r#"{{"model":"jev-latest","state":{{}},"questions":{{{}}}}}"#,
            questions.join(",")
        );
        let request = validate_request(raw.as_bytes(), RequestOptions::default()).unwrap();
        let body = format!(
            r#"{{"model":"jev-1.14.0","usage":{{"input_tokens":1,"output_tokens":1}},"answers":{{{}}}}}"#,
            answers.join(",")
        );
        let response = validate_response(&request, body.into_bytes(), 1 << 20).unwrap();
        assert_eq!(response.answers().count(), n);
    }
}
