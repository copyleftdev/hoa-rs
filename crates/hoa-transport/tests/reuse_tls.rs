//! Exchanges and connection reuse over TLS on real sockets. The server makes a key
//! at run time and presents it as a raw public key (RFC 7250), which the client pins, so the
//! repository holds no key or certificate. Server and client run joined in one task.

#[cfg(test)]
mod reuse_tls {
    use core::cell::RefCell;
    use core::future::{Future, poll_fn};
    use core::num::{NonZeroU64, NonZeroUsize};
    use core::pin::{Pin, pin};
    use core::task::Poll;
    use core::time::Duration;
    use std::sync::Arc;

    use aws_lc_rs::rand::SystemRandom;
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
    use hoa_core::ExecutionCertainty;
    use hoa_transport::http1::{
        Connector, Failure, HttpError, Limits, Method, Outgoing, PoolLimits, Received, Target,
    };
    use hoa_transport::pool::{CredentialScope, PoolKey, Scheme, TlsProfile};
    use hoa_transport::timeout::Timeouts;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{
        CryptoProvider, aws_lc_rs as provider, verify_tls13_signature_with_raw_key,
    };
    use rustls::pki_types::{
        CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer,
        UnixTime,
    };
    use rustls::server::AlwaysResolvesServerRawPublicKeys;
    use rustls::sign::CertifiedKey;
    use rustls::version::TLS13;
    use rustls::{
        CertificateError, ClientConfig, DigitallySignedStruct, Error, PeerIncompatible,
        ServerConfig, SignatureScheme,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::time::sleep;
    use tokio_rustls::TlsAcceptor;

    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

    /// Accepts the one key it holds, and checks the handshake signature against it.
    #[derive(Debug)]
    struct Pinned {
        key: Vec<u8>,
        provider: Arc<CryptoProvider>,
    }

    impl ServerCertVerifier for Pinned {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _name: &ServerName<'_>,
            _ocsp: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, Error> {
            if end_entity.as_ref() == self.key {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(CertificateError::ApplicationVerificationFailure.into())
            }
        }

        fn verify_tls12_signature(
            &self,
            _message: &[u8],
            _cert: &CertificateDer<'_>,
            _dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            Err(PeerIncompatible::Tls12NotOffered.into())
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, Error> {
            verify_tls13_signature_with_raw_key(
                message,
                &SubjectPublicKeyInfoDer::from(cert.as_ref()),
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.provider
                .signature_verification_algorithms
                .supported_schemes()
        }

        fn requires_raw_public_keys(&self) -> bool {
            true
        }
    }

    /// A server with a new key, and a client that trusts that key alone.
    fn identity() -> (Arc<ServerConfig>, Arc<ClientConfig>) {
        let provider = Arc::new(provider::default_provider());
        let pkcs8 =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new())
                .unwrap();
        let der = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(pkcs8.as_ref().to_vec()));
        let signer = provider.key_provider.load_private_key(der).unwrap();
        let key = signer.public_key().unwrap().as_ref().to_vec();
        let certified = CertifiedKey::new(vec![CertificateDer::from(key.clone())], signer);
        let server = ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(AlwaysResolvesServerRawPublicKeys::new(Arc::new(
                certified,
            ))));
        let client = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned { key, provider }))
            .with_no_client_auth();
        (Arc::new(server), Arc::new(client))
    }

    /// What the server does after its first reply on a connection.
    #[derive(Clone, Copy)]
    enum Then {
        ReadOn,
        /// Sends `close_notify`, then closes.
        Close,
        /// Closes the socket at once with no `close_notify`.
        Cut,
        /// As `Cut`, once the client has had time to read the reply.
        CutLater,
    }

    /// The paths read on each connection that finished its handshake, in order.
    type Seen = RefCell<Vec<Vec<String>>>;

    async fn connection(
        socket: TcpStream,
        tls: TlsAcceptor,
        (reply, then): (&[u8], Then),
        seen: &Seen,
    ) {
        // Else the kernel may hold the reply until the close, and the two arrive together.
        socket.set_nodelay(true).unwrap();
        let Ok(mut stream) = tls.accept(socket).await else {
            return;
        };
        let slot = seen.borrow().len();
        seen.borrow_mut().push(Vec::new());
        loop {
            let mut text = Vec::new();
            // Every request here has the body `{}`.
            while !text.ends_with(b"\r\n\r\n{}") {
                match stream.read_u8().await {
                    Ok(byte) => text.push(byte),
                    Err(_) => return,
                }
            }
            let text = String::from_utf8(text).unwrap();
            let path = text.split(' ').nth(1).unwrap().to_owned();
            seen.borrow_mut()[slot].push(path);
            stream.write_all(reply).await.unwrap();
            stream.flush().await.unwrap();
            match then {
                Then::ReadOn => {}
                Then::Close => return stream.shutdown().await.unwrap(),
                Then::Cut => return,
                Then::CutLater => return sleep(Duration::from_millis(20)).await,
            }
        }
    }

    /// Serves connection `i` with `acts[i]`, the last one for any further connection, until
    /// `client` ends. Returns what the client returned and what each connection carried.
    async fn against<F: Future>(
        config: Arc<ServerConfig>,
        acts: &[(&[u8], Then)],
        client: impl FnOnce(u16) -> F,
    ) -> (F::Output, Vec<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let tls = TlsAcceptor::from(config);
        let seen = Seen::default();
        let mut accepted = 0;
        let mut open: Vec<Pin<Box<dyn Future<Output = ()> + '_>>> = Vec::new();
        let mut client = pin!(client(port));
        let out = poll_fn(|cx| {
            while let Poll::Ready(Ok((socket, _))) = listener.poll_accept(cx) {
                let then = acts[accepted.min(acts.len() - 1)];
                accepted += 1;
                open.push(Box::pin(connection(socket, tls.clone(), then, &seen)));
            }
            open.retain_mut(|c| c.as_mut().poll(cx).is_pending());
            client.as_mut().poll(cx)
        })
        .await;
        drop(open);
        (out, seen.into_inner())
    }

    fn pooled(config: Arc<ClientConfig>) -> Connector {
        Connector::tls(config).pooled(PoolLimits {
            max_per_key: NonZeroUsize::MIN,
            max_connections: NonZeroUsize::MIN,
            idle_expiry: NonZeroU64::new(60_000).unwrap(),
        })
    }

    async fn call(connector: &Connector, port: u16, path: &str) -> Result<Received, HttpError> {
        let total = NonZeroU64::new(5_000).unwrap();
        let limits = Limits {
            timeouts: Timeouts {
                connect: total,
                tls: total,
                response_header: total,
                total,
                stream_idle: total,
            },
            max_response_bytes: NonZeroUsize::new(64).unwrap(),
        };
        let target = Target {
            key: PoolKey {
                scheme: Scheme::Https,
                host: "127.0.0.1".into(),
                port,
                tls: TlsProfile(0),
                credential: CredentialScope(0),
            },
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

    #[tokio::test]
    async fn sequential_exchanges_use_one_tls_connection() {
        let (server, client) = identity();
        let ((), seen) = against(server, &[(OK, Then::ReadOn)], |port| async move {
            let connector = pooled(client);
            for _ in 0..20 {
                let got = call(&connector, port, "/a").await;
                assert_eq!(got.map(|r| r.status), Ok(200));
            }
        })
        .await;
        assert_eq!(seen.len(), 1, "tls_connection_not_reused");
        assert_eq!(seen[0].len(), 20);
    }

    #[tokio::test]
    async fn an_idle_tls_connection_the_server_closed_is_replaced_without_a_resend() {
        for close in [Then::Close, Then::CutLater] {
            let (server, client) = identity();
            let (got, seen) = against(
                server,
                &[(OK, close), (OK, Then::ReadOn)],
                |port| async move {
                    let connector = pooled(client);
                    let first = call(&connector, port, "/first").await;
                    // The server's close arrives while nothing watches the connection.
                    sleep(Duration::from_millis(50)).await;
                    (first, call(&connector, port, "/second").await)
                },
            )
            .await;
            assert_eq!(got.0.map(|r| r.status), Ok(200));
            assert_eq!(
                got.1.map(|r| r.status),
                Ok(200),
                "stale_tls_connection_failed_the_call"
            );
            assert_eq!(seen, [["/first"], ["/second"]]);
        }
    }

    /// One call on a new connection, with and without a pool, to a server that sends `reply`
    /// and cuts the connection.
    async fn cut_after(reply: &[u8]) -> Vec<Result<Received, HttpError>> {
        let mut out = Vec::new();
        for pool in [false, true] {
            let (server, client) = identity();
            let (got, seen) = against(server, &[(reply, Then::Cut)], |port| async move {
                let connector = if pool {
                    pooled(client)
                } else {
                    Connector::tls(client)
                };
                call(&connector, port, "/a").await
            })
            .await;
            assert_eq!(seen, [["/a"]]);
            out.push(got);
        }
        out
    }

    #[tokio::test]
    async fn a_whole_reply_survives_a_cut_without_close_notify() {
        for got in cut_after(OK).await {
            assert_eq!(
                got.map(|r| (r.status, r.body)),
                Ok((200, b"ok".to_vec())),
                "whole_reply_discarded"
            );
        }
    }

    /// Without `close_notify` a cut may be an attacker's, so a body it ends is not whole.
    #[tokio::test]
    async fn a_reply_the_cut_leaves_unfinished_is_an_error() {
        let unfinished: [&[u8]; 3] = [
            b"HTTP/1.1 200 OK\r\n\r\nok",
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nok",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n",
        ];
        for reply in unfinished {
            for got in cut_after(reply).await {
                let error = got.expect_err("truncated_reply_accepted");
                assert_eq!(error.failure, Failure::Protocol);
                assert_eq!(error.certainty, ExecutionCertainty::Unknown);
            }
        }
    }

    #[tokio::test]
    async fn a_server_with_another_key_gets_no_request() {
        let (server, _) = identity();
        let (_, client) = identity();
        let (got, seen) = against(server, &[(OK, Then::ReadOn)], |port| async move {
            call(&pooled(client), port, "/a").await
        })
        .await;
        let error = got.unwrap_err();
        assert_eq!(error.failure, Failure::Tls);
        assert_eq!(error.certainty, ExecutionCertainty::NotTransmitted);
        assert!(seen.iter().all(Vec::is_empty), "{seen:?}");
    }
}
