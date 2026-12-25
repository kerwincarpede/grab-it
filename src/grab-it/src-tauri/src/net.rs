use ureq::tls::{RootCerts, TlsConfig};

pub fn tls_config() -> TlsConfig {
    TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ureq::tls::RootCerts;

    #[test]
    fn agents_verify_with_the_platform_trust_store() {
        let stall = Duration::from_secs(1);
        for agent in [
            crate::ffmpeg::download_agent(stall),
            crate::ai::agent(stall),
        ] {
            assert!(matches!(
                agent.config().tls_config().root_certs(),
                RootCerts::PlatformVerifier
            ));
        }
    }
}
