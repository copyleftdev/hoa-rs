//! Connection reuse over real sockets. The server counts the
//! connections it accepts and the requests it reads on each. Server and client run joined in
//! one task; nothing is spawned.

#[cfg(test)]
mod reuse {
    use core::cell::RefCell;
    use core::future::{Future, poll_fn};
    use core::num::{NonZeroU64, NonZeroUsize};
    use core::pin::{Pin, pin};
    use core::sync::atomic::{AtomicBool, Ordering};
    use core::task::{Context, Poll, Waker};
    use core::time::Duration;
    use std::sync::Arc;
    use std::task::Wake;

    use hoa_core::ExecutionCertainty;
    use hoa_transport::http1::{
        Connector, Failure, HttpError, Limits, Method, Outgoing, PoolLimits, Received, Target,
    };
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::{TimeoutClass, Timeouts};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::time::sleep;

    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
    const LAST: &[u8] = b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok";

    /// What the server does with one request.
    #[derive(Clone, Copy)]
    enum Act {
        /// Replies and reads on.
        Reply(&'static [u8]),
        /// Waits, then replies and reads on.
        Slow(Duration, &'static [u8]),
        /// Replies, then closes the connection.
        ReplyThenClose(&'static [u8]),
        /// Replies, waits until the client has read it, then resets the connection.
        ReplyThenReset(&'static [u8]),
        /// Reads the request and closes without a reply.
        Close,
    }

    /// The paths read on each accepted connection, in accept order.
    type Seen = RefCell<Vec<Vec<String>>>;

    /// Reads one request with its body; `None` once the client has closed.
    async fn request(socket: &mut TcpStream) -> Option<String> {
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if socket.read(&mut byte).await.ok()? == 0 {
                return None;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .map_or(0, |v| v.parse().unwrap());
        let mut body = vec![0_u8; length];
        let _read = socket.read_exact(&mut body).await.ok()?;
        Some(head.split(' ').nth(1).unwrap().to_owned())
    }

    async fn connection(mut socket: TcpStream, slot: usize, act: Act, seen: &Seen) {
        while let Some(path) = request(&mut socket).await {
            seen.borrow_mut()[slot].push(path);
            match act {
                Act::Reply(reply) => socket.write_all(reply).await.unwrap(),
                Act::Slow(pause, reply) => {
                    sleep(pause).await;
                    if socket.write_all(reply).await.is_err() {
                        return;
                    }
                }
                Act::ReplyThenClose(reply) => {
                    socket.write_all(reply).await.unwrap();
                    return;
                }
                Act::ReplyThenReset(reply) => {
                    socket.write_all(reply).await.unwrap();
                    sleep(Duration::from_millis(20)).await;
                    socket.set_zero_linger().unwrap();
                    return;
                }
                Act::Close => return,
            }
        }
    }

    /// Serves connection `i` with `acts[i]`, the last one for any further connection, until
    /// `client` ends. Returns what the client returned and what each connection carried.
    async fn against<F: Future>(
        acts: &[Act],
        client: impl FnOnce(u16) -> F,
    ) -> (F::Output, Vec<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Seen::default();
        let mut open: Vec<Pin<Box<dyn Future<Output = ()> + '_>>> = Vec::new();
        let mut client = pin!(client(port));
        let out = poll_fn(|cx| {
            while let Poll::Ready(Ok((socket, _))) = listener.poll_accept(cx) {
                let slot = seen.borrow().len();
                seen.borrow_mut().push(Vec::new());
                let act = acts[slot.min(acts.len() - 1)];
                open.push(Box::pin(connection(socket, slot, act, &seen)));
            }
            open.retain_mut(|c| c.as_mut().poll(cx).is_pending());
            client.as_mut().poll(cx)
        })
        .await;
        drop(open);
        (out, seen.into_inner())
    }

    fn pool(per_key: usize, all: usize, idle_ms: u64) -> PoolLimits {
        PoolLimits {
            max_per_key: NonZeroUsize::new(per_key).unwrap(),
            max_connections: NonZeroUsize::new(all).unwrap(),
            idle_expiry: NonZeroU64::new(idle_ms).unwrap(),
        }
    }

    fn key(port: u16) -> PoolKey {
        PoolKey {
            scheme: Scheme::Http,
            host: "127.0.0.1".into(),
            port,
            tls: TlsProfile(0),
            credential: CredentialScope(0),
        }
    }

    async fn call(connector: &Connector, key: PoolKey, path: &str) -> Result<Received, HttpError> {
        let ms = |v| NonZeroU64::new(v).unwrap();
        let limits = Limits {
            timeouts: Timeouts {
                connect: ms(200),
                tls: ms(200),
                response_header: ms(500),
                total: ms(5_000),
                stream_idle: ms(500),
            },
            max_response_bytes: NonZeroUsize::new(64).unwrap(),
        };
        let target = Target {
            key,
            path: path.into(),
        };
        let out = Outgoing {
            method: Method::Post,
            target: &target,
            body: b"{}",
            content_type: Some("application/json"),
            credentials: None,
            headers: &[],
        };
        connector.exchange(out, limits).await
    }

    fn status(got: &Result<Received, HttpError>) -> Option<u16> {
        got.as_ref().ok().map(|r| r.status)
    }

    #[tokio::test]
    async fn sequential_exchanges_use_one_connection() {
        let ((), seen) = against(&[Act::Reply(OK)], |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            for _ in 0..20 {
                // A clone shares the pool.
                let got = call(&connector.clone(), key(port), "/a").await;
                assert_eq!(status(&got), Some(200), "{got:?}");
            }
        })
        .await;
        assert_eq!(seen.len(), 1, "connection_not_reused");
        assert_eq!(seen[0].len(), 20);
    }

    #[tokio::test]
    async fn without_a_pool_each_exchange_opens_its_own() {
        let ((), seen) = against(&[Act::Reply(OK)], |port| async move {
            let connector = Connector::plain();
            for _ in 0..3 {
                assert_eq!(status(&call(&connector, key(port), "/a").await), Some(200));
            }
        })
        .await;
        assert_eq!(seen.len(), 3);
    }

    #[tokio::test]
    async fn security_contexts_never_share_a_connection() {
        let ((), seen) = against(&[Act::Reply(OK)], |port| async move {
            let connector = Connector::plain().pooled(pool(4, 4, 60_000));
            let mut scope = key(port);
            scope.credential = CredentialScope(1);
            let mut tls = key(port);
            tls.tls = TlsProfile(1);
            for _ in 0..3 {
                for (k, path) in [
                    (key(port), "/base"),
                    (scope.clone(), "/scope"),
                    (tls.clone(), "/tls"),
                ] {
                    assert_eq!(status(&call(&connector, k, path).await), Some(200));
                }
            }
        })
        .await;
        for paths in &seen {
            assert!(
                paths.iter().all(|p| *p == paths[0]),
                "connection_crossed_security_context: {paths:?}"
            );
        }
        assert_eq!(seen.len(), 3, "one connection for each key");
    }

    #[tokio::test]
    async fn an_idle_connection_the_server_closed_is_replaced_without_a_resend() {
        let acts = [Act::ReplyThenClose(OK), Act::Reply(OK)];
        let (got, seen) = against(&acts, |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            let first = call(&connector, key(port), "/first").await;
            // The server's close arrives while nothing watches the connection.
            sleep(Duration::from_millis(50)).await;
            (first, call(&connector, key(port), "/second").await)
        })
        .await;
        assert_eq!(status(&got.0), Some(200));
        assert_eq!(
            status(&got.1),
            Some(200),
            "stale_connection_failed_the_call: {:?}",
            got.1
        );
        assert_eq!(seen, [["/first"], ["/second"]]);
    }

    #[tokio::test]
    async fn an_idle_connection_the_server_reset_is_replaced_without_a_resend() {
        let acts = [Act::ReplyThenReset(OK), Act::Reply(OK)];
        let (got, seen) = against(&acts, |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            let first = call(&connector, key(port), "/first").await;
            // The server's reset arrives while nothing watches the connection.
            sleep(Duration::from_millis(50)).await;
            (first, call(&connector, key(port), "/second").await)
        })
        .await;
        assert_eq!(status(&got.0), Some(200));
        assert_eq!(
            status(&got.1),
            Some(200),
            "reset_connection_failed_the_call: {:?}",
            got.1
        );
        assert_eq!(seen, [["/first"], ["/second"]]);
    }

    #[tokio::test]
    async fn a_close_is_seen_even_if_the_runtime_had_no_chance_to_collect_it() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connector = Connector::plain().pooled(pool(1, 1, 60_000));
        let serve = || async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let path = request(&mut socket).await;
            socket.write_all(OK).await.unwrap();
            (path, socket)
        };
        let ((_, socket), first) = tokio::join!(serve(), call(&connector, key(port), "/first"));
        assert_eq!(status(&first), Some(200));
        // Close, then call with no await between: the client's thread was busy meanwhile.
        drop(socket);
        let second = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(call(&connector, key(port), "/second"), serve())
        });
        let (second, (path, _socket)) = second.await.expect("stale_connection_failed_the_call");
        assert_eq!(status(&second), Some(200));
        assert_eq!(path.as_deref(), Some("/second"));
    }

    #[tokio::test]
    async fn a_close_after_the_request_is_unknown_and_never_resent() {
        // The server reads the second request on the kept connection, then closes.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut read = vec![request(&mut socket).await];
            socket.write_all(OK).await.unwrap();
            read.push(request(&mut socket).await);
            drop(socket);
            // A resend would arrive on a second connection.
            let again = tokio::time::timeout(Duration::from_millis(100), async {
                let (mut socket, _) = listener.accept().await.unwrap();
                let path = request(&mut socket).await;
                socket.write_all(OK).await.unwrap();
                path
            });
            (read, again.await.is_ok())
        };
        let client = async {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            let first = call(&connector, key(port), "/first").await;
            (first, call(&connector, key(port), "/second").await)
        };
        let ((read, resent), (first, second)) = tokio::join!(server, client);
        assert_eq!(status(&first), Some(200));
        assert_eq!(
            read,
            [Some("/first".to_owned()), Some("/second".to_owned())]
        );
        assert!(!resent, "request_sent_twice");
        let err = second.expect_err("request_sent_twice");
        assert_eq!(
            (err.failure, err.certainty),
            (Failure::Protocol, ExecutionCertainty::Unknown)
        );
    }

    #[tokio::test]
    async fn an_exchange_that_ends_unfit_gives_up_its_connection() {
        const BIG: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 65\r\n\r\n";
        const SHORT: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nok";
        const EXTRA: &[u8] =
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 500 No\r\n\r\n";
        // Refused body, stalled body, a reset, a declared close, and bytes past the response.
        for act in [
            Act::Reply(BIG),
            Act::Reply(SHORT),
            Act::Close,
            Act::Reply(LAST),
            Act::Reply(EXTRA),
        ] {
            let (got, seen) = against(&[act, Act::Reply(OK)], |port| async move {
                let connector = Connector::plain().pooled(pool(1, 1, 60_000));
                let _first = call(&connector, key(port), "/first").await;
                call(&connector, key(port), "/second").await
            })
            .await;
            assert_eq!(status(&got), Some(200), "{got:?}");
            assert_eq!(seen, [["/first"], ["/second"]], "unfit_connection_reused");
        }
    }

    #[tokio::test]
    async fn a_dropped_exchange_frees_its_place_and_its_connection() {
        let acts = [Act::Slow(Duration::from_millis(60), OK), Act::Reply(OK)];
        let (got, seen) = against(&acts, |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            let dropped = call(&connector, key(port), "/dropped");
            assert!(
                tokio::time::timeout(Duration::from_millis(20), dropped)
                    .await
                    .is_err()
            );
            call(&connector, key(port), "/next").await
        })
        .await;
        assert_eq!(
            status(&got),
            Some(200),
            "connection_leaked_on_drop: {got:?}"
        );
        assert_eq!(seen, [["/dropped"], ["/next"]]);
    }

    #[tokio::test]
    async fn a_drop_at_any_poll_leaves_the_pool_usable() {
        // Each turn drops one poll later, on a kept connection, until the exchange completes.
        let mut completed = false;
        for drop_at in 1..64_u32 {
            let acts = [Act::Slow(Duration::from_millis(1), OK)];
            let (done, seen) = against(&acts, |port| async move {
                let connector = Connector::plain().pooled(pool(1, 1, 60_000));
                let warm = call(&connector, key(port), "/warm").await;
                assert_eq!(status(&warm), Some(200));
                let mut polls = 0;
                let done = {
                    let mut dropped = pin!(call(&connector, key(port), "/dropped"));
                    poll_fn(|cx| {
                        if polls == drop_at {
                            return Poll::Ready(false);
                        }
                        polls += 1;
                        dropped.as_mut().poll(cx).map(|_| true)
                    })
                    .await
                };
                let next = call(&connector, key(port), "/next").await;
                assert_eq!(status(&next), Some(200), "connector_poisoned: {next:?}");
                done
            })
            .await;
            assert_eq!(
                seen.len(),
                if done { 1 } else { 2 },
                "unfit_connection_reused"
            );
            if done {
                completed = true;
                break;
            }
            assert!(drop_at < 63);
        }
        assert!(completed, "the exchange never ran to its end");
    }

    #[tokio::test]
    async fn at_the_limit_an_exchange_waits_for_the_connection() {
        let act = Act::Slow(Duration::from_millis(20), OK);
        let (got, seen) = against(&[act], |port| async move {
            let connector = Connector::plain().pooled(pool(1, 4, 60_000));
            tokio::join!(
                call(&connector, key(port), "/a"),
                call(&connector, key(port), "/b"),
                call(&connector, key(port), "/c")
            )
        })
        .await;
        assert_eq!(
            [status(&got.0), status(&got.1), status(&got.2)],
            [Some(200); 3]
        );
        assert_eq!(seen.len(), 1, "pool_limit_exceeded");
        assert_eq!(seen[0].len(), 3);
    }

    #[tokio::test]
    async fn a_wait_past_the_connect_timeout_proves_nothing_was_sent() {
        let act = Act::Slow(Duration::from_millis(400), OK);
        let (got, seen) = against(&[act], |port| async move {
            let connector = Connector::plain().pooled(pool(1, 4, 60_000));
            tokio::join!(
                call(&connector, key(port), "/a"),
                call(&connector, key(port), "/b")
            )
        })
        .await;
        assert_eq!(status(&got.0), Some(200));
        let err = got.1.unwrap_err();
        assert_eq!(
            (err.failure, err.certainty),
            (
                Failure::Timeout(TimeoutClass::Connect),
                ExecutionCertainty::NotTransmitted
            )
        );
        assert_eq!(seen, [["/a"]]);
    }

    #[tokio::test]
    async fn an_expired_connection_is_not_used() {
        let ((), seen) = against(&[Act::Reply(OK)], |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 20));
            assert_eq!(status(&call(&connector, key(port), "/a").await), Some(200));
            sleep(Duration::from_millis(60)).await;
            assert_eq!(status(&call(&connector, key(port), "/b").await), Some(200));
        })
        .await;
        assert_eq!(seen, [["/a"], ["/b"]], "expired_connection_reused");
    }

    #[tokio::test]
    async fn an_idle_connection_makes_room_for_another_key() {
        let ((), seen) = against(&[Act::Reply(OK)], |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            let mut other = key(port);
            other.credential = CredentialScope(1);
            assert_eq!(status(&call(&connector, key(port), "/a").await), Some(200));
            assert_eq!(status(&call(&connector, other, "/b").await), Some(200));
        })
        .await;
        assert_eq!(seen, [["/a"], ["/b"]]);
    }

    /// Records that it was woken.
    #[derive(Default)]
    struct Woken(AtomicBool);

    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn a_freed_connection_wakes_the_exchange_that_waits_for_it() {
        let ((), seen) = against(&[Act::Reply(OK)], |port| async move {
            let connector = Connector::plain().pooled(pool(1, 1, 60_000));
            let mut first = pin!(call(&connector, key(port), "/first"));
            let mut second = pin!(call(&connector, key(port), "/second"));
            poll_fn(|cx| {
                assert!(first.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            // A waker of its own, as a separate task would have.
            let woken = Arc::new(Woken::default());
            let waker = Waker::from(Arc::clone(&woken));
            let waits = second.as_mut().poll(&mut Context::from_waker(&waker));
            assert!(waits.is_pending());
            assert_eq!(status(&first.await), Some(200));
            assert!(woken.0.load(Ordering::SeqCst), "waiter_never_woken");
            assert_eq!(status(&second.await), Some(200));
        })
        .await;
        assert_eq!(seen, [["/first", "/second"]]);
    }

    #[tokio::test]
    async fn a_key_at_its_own_limit_closes_no_other_connection() {
        let acts = [Act::Reply(OK), Act::Slow(Duration::from_millis(20), OK)];
        let ((), seen) = against(&acts, |port| async move {
            let connector = Connector::plain().pooled(pool(1, 2, 60_000));
            let mut other = key(port);
            other.credential = CredentialScope(1);
            assert_eq!(
                status(&call(&connector, other.clone(), "/idle").await),
                Some(200)
            );
            let (a, b) = tokio::join!(
                call(&connector, key(port), "/busy"),
                call(&connector, key(port), "/busy")
            );
            assert_eq!([status(&a), status(&b)], [Some(200); 2]);
            assert_eq!(status(&call(&connector, other, "/idle").await), Some(200));
        })
        .await;
        assert_eq!(
            seen,
            [["/idle"; 2], ["/busy"; 2]],
            "idle_connection_closed_in_vain"
        );
    }
}
