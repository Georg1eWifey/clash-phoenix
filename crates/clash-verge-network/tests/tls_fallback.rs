use clash_verge_network::NetworkClient;
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::{io, sync::Arc};
use tokio::{io::AsyncWriteExt as _, net::TcpListener};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{self, ServerConfig},
};

async fn self_signed_tls_server() -> io::Result<(String, TcpListener, TlsAcceptor)> {
    let mut params =
        CertificateParams::new(vec!["localhost".to_owned()]).map_err(|error| io::Error::other(error.to_string()))?;
    let mut distinguished_name = DistinguishedName::new();
    distinguished_name.push(DnType::CommonName, "clash-verge-network test");
    params.distinguished_name = distinguished_name;
    let key_pair = KeyPair::generate().map_err(|error| io::Error::other(error.to_string()))?;
    let certificate = params
        .self_signed(&key_pair)
        .map_err(|error| io::Error::other(error.to_string()))?;

    let server_config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|error| io::Error::other(error.to_string()))?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate.der().to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der())),
        )
        .map_err(|error| io::Error::other(error.to_string()))?;
    let acceptor = TlsAcceptor::from(Arc::new(server_config));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    Ok((format!("https://{address}/certificate/root"), listener, acceptor))
}

#[tokio::test]
async fn real_tls_handshake_preserves_certificate_failure_across_platform_verifiers() {
    let (url, listener, acceptor) = self_signed_tls_server().await.expect("start TLS server");
    let client = NetworkClient::builder()
        .timeout_secs(Some(5))
        .build()
        .expect("build network client");
    let mut attempts = 0;
    // Some native verifiers classify a self-signed certificate as UnknownIssuer.
    // Keep the listener alive for the corresponding static-root verification.
    let serve = async {
        loop {
            let (stream, _) = listener.accept().await.expect("accept local client");
            attempts += 1;
            if let Ok(mut stream) = acceptor.accept(stream).await {
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        }
    };
    let result = tokio::select! {
        result = client.get(&url) => result,
        () = serve => unreachable!(),
    };
    let error = result.expect_err("self-signed certificate should fail verification");
    let message = format!("{error:#}").to_ascii_lowercase();
    assert!(
        message.contains("invalid peer certificate"),
        "missing certificate details: {message}"
    );
    let fallback = message.contains("static webpki roots fallback failed");
    if message.contains("not trusted") {
        assert!(!fallback, "a generic trust failure must not trigger a fallback");
        assert_eq!(attempts, 1);
    } else {
        assert!(
            message.contains("unknownissuer") || message.contains("unknown issuer"),
            "{message}"
        );
        assert!(fallback, "missing static root verification: {message}");
        assert_eq!(attempts, 2);
        assert_eq!(message.matches("invalid peer certificate").count(), 2, "{message}");
    }
}
