//! The facade's `recorded` feature reaches `Connector::recorded` through `hoa::transport` (#99).
#![cfg(feature = "recorded")]

use std::sync::Arc;

#[test]
fn recorded_connector_is_reachable_through_the_facade() {
    let response: Arc<[u8]> = Arc::from(&b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n"[..]);
    let connector = hoa::transport::http1::Connector::recorded(response);
    assert!(format!("{connector:?}").contains("Connector"));
}
