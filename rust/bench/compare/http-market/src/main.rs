//! The HTTP clients from the market, measured on the same server as the
//! ones this repository ships.
//!
//! Every client here is asked the same question in the same two modes —
//! a new client for every request, and one client reused — so the
//! numbers can be read against the ones the `http-compare` harness
//! prints for the repository's own clients.

use http_compare::{backends, backends::Backend, Options};

/// The authority the clients are told about, when there is one.
///
/// The clients that carry their own root certificates are given the
/// benchmark's authority here, so that a TLS measurement verifies the
/// server rather than accepting it.
///
/// The file is read once. Reading it is the harness's doing, not the
/// client's, and it should not be counted against a client that is
/// built once and reused.
fn authority() -> Option<&'static [u8]> {
    static AUTHORITY: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    AUTHORITY
        .get_or_init(|| {
            let path = std::env::var("BENCH_CA_FILE").ok()?;
            std::fs::read(path).ok()
        })
        .as_deref()
}

/// What a client answers: the status and the body.
type Answer = Result<(u16, Vec<u8>), String>;

/// A client from the market.
struct Market {
    label: &'static str,
    kind: Kind,
}

enum Kind {
    #[cfg(feature = "ureq")]
    Ureq(ureq::Agent),
    #[cfg(feature = "reqwest")]
    Reqwest(reqwest::blocking::Client),
    /// nyquest does not publish the type of its blocking client, so the
    /// client is held in a closure and the type is left to inference.
    ///
    /// The answer is named, because a comma inside `Result<A, B>` ends
    /// the argument list of the `Box` it is written in.
    #[cfg(feature = "nyquest")]
    Nyquest(Box<dyn Fn(&str) -> Answer>),
    #[cfg(feature = "attohttpc")]
    Atto(attohttpc::Session),
    #[cfg(feature = "minreq")]
    Minreq,
}

impl Backend for Market {
    fn name(&self) -> &str {
        self.label
    }

    fn has_tls(&self) -> bool {
        true
    }

    fn get(&mut self, url: &str) -> Result<http_compare::backends::Reply, String> {
        #[allow(unused_variables)]
        let (status, body) = match &mut self.kind {
            #[cfg(feature = "ureq")]
            Kind::Ureq(agent) => {
                let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
                let status = response.status().as_u16();
                let body = response
                    .body_mut()
                    .read_to_vec()
                    .map_err(|e| e.to_string())?;
                (status, body)
            }
            #[cfg(feature = "reqwest")]
            Kind::Reqwest(client) => {
                let mut response = client.get(url).send().map_err(|e| e.to_string())?;
                let status = response.status().as_u16();
                let body = response.bytes().map_err(|e| e.to_string())?.to_vec();
                (status, body)
            }
            #[cfg(feature = "nyquest")]
            Kind::Nyquest(call) => call(url)?,
            #[cfg(feature = "attohttpc")]
            Kind::Atto(session) => {
                let response = session.get(url).send().map_err(|e| e.to_string())?;
                let status = response.status().as_u16();
                let body = response.bytes().map_err(|e| e.to_string())?;
                (status, body)
            }
            #[cfg(feature = "minreq")]
            Kind::Minreq => {
                let response = minreq::get(url).send().map_err(|e| e.to_string())?;
                let status = response.status_code;
                let body = response.as_bytes().to_vec();
                (status, body)
            }
        };
        Ok(http_compare::backends::Reply { status, body })
    }
}

/// Every market client that is compiled in.
fn all() -> Vec<(&'static str, backends::Factory)> {
    let mut clients: Vec<(&'static str, backends::Factory)> = Vec::new();

    #[cfg(feature = "ureq")]
    clients.push(("ureq 3 (rustls)", || {
        let mut builder = ureq::Agent::config_builder();
        if let Some(pem) = authority() {
            let certificate =
                ureq::tls::Certificate::from_pem(pem).map_err(|e| e.to_string())?;
            let tls = ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::new_with_certs(&[certificate]))
                .build();
            builder = builder.tls_config(tls);
        }
        let agent = ureq::Agent::new_with_config(builder.build());
        Ok(Box::new(Market {
            label: "ureq 3 (rustls)",
            kind: Kind::Ureq(agent),
        }))
    }));

    #[cfg(feature = "reqwest")]
    clients.push(("reqwest 0.12 blocking (rustls)", || {
        let mut builder = reqwest::blocking::Client::builder();
        if let Some(pem) = authority() {
            let certificate = reqwest::Certificate::from_pem(pem).map_err(|e| e.to_string())?;
            builder = builder.add_root_certificate(certificate);
        }
        Ok(Box::new(Market {
            label: "reqwest 0.12 blocking (rustls)",
            kind: Kind::Reqwest(builder.build().map_err(|e| e.to_string())?),
        }))
    }));

    #[cfg(feature = "nyquest")]
    clients.push(("nyquest 0.4 blocking (reqwest backend)", || {
        // The facade keeps one backend for the whole process, and it
        // panics if a second one is registered. Registering it once is
        // the whole of the ceremony the facade asks for.
        static REGISTER: std::sync::Once = std::sync::Once::new();
        REGISTER.call_once(nyquest_backend_reqwest::register);
        let client = nyquest::ClientBuilder::default()
            .build_blocking()
            .map_err(|e| e.to_string())?;
        let call = move |url: &str| -> Answer {
            let response = client
                .request(nyquest::blocking::Request::get(url.to_string()))
                .map_err(|e| e.to_string())?;
            let status = response.status().code();
            let body = response.text().map_err(|e| e.to_string())?.into_bytes();
            Ok((status, body))
        };
        Ok(Box::new(Market {
            label: "nyquest 0.4 blocking (reqwest backend)",
            kind: Kind::Nyquest(Box::new(call)),
        }))
    }));

    #[cfg(feature = "attohttpc")]
    clients.push(("attohttpc 0.30 (rustls)", || {
        let mut session = attohttpc::Session::new();
        if let Some(pem) = authority() {
            // attohttpc keeps the type of its certificate behind a
            // private module, so it is named here and handed over.
            use rustls_pki_types::pem::PemObject;
            let certificate = rustls_pki_types::CertificateDer::from_pem_slice(pem)
                .map_err(|e| e.to_string())?;
            session.add_root_certificate(certificate);
        }
        Ok(Box::new(Market {
            label: "attohttpc 0.30 (rustls)",
            kind: Kind::Atto(session),
        }))
    }));

    #[cfg(feature = "minreq")]
    clients.push(("minreq 3 (rustls)", || {
        Ok(Box::new(Market {
            label: "minreq 3 (rustls)",
            kind: Kind::Minreq,
        }))
    }));

    clients
}

fn main() {
    // `ureq` asks for rustls with aws-lc-rs and `reqwest` asks for it
    // with ring. Rustls will not choose between two providers on its
    // own, and refuses to do a handshake until one is chosen, so it is
    // chosen here — before anything asks for a handshake.
    #[cfg(feature = "tls")]
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let mut options = Options {
        url: String::new(),
        requests: 300,
        connection_log: None,
    };

    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--url" => options.url = arguments.next().unwrap_or_default(),
            "-n" | "--requests" => {
                options.requests = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(options.requests)
            }
            "--connection-log" => options.connection_log = arguments.next(),
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let mut clients = backends::all();
    clients.extend(all());
    http_compare::run(clients, options);
}
