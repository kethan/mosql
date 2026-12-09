//! The clients being measured.
//!
//! Four of them, and they differ in two independent ways: how the bytes
//! travel (a child process, a shared library, a socket this process
//! opened) and whether the connection survives the request (one per
//! request, or one that is reused).

pub mod libcurl;
pub mod raw;

use nanobase::httpclient::{HttpClient, HttpRequest};

/// What a client answers.
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// A client that can be asked for one URL.
pub trait Backend {
    /// The name, as it is printed.
    fn name(&self) -> &str;
    /// Whether this client can speak the scheme of the URL. A client
    /// that cannot is reported as "no TLS" rather than as a failure.
    fn supports(&self, url: &str) -> bool {
        !url.starts_with("https://") || self.has_tls()
    }
    /// Whether this client can carry TLS at all.
    fn has_tls(&self) -> bool {
        false
    }
    /// One request.
    fn get(&mut self, url: &str) -> Result<Reply, String>;
}

/// A client that can be built.
pub type Factory = fn() -> Result<Box<dyn Backend>, String>;

/// Every client in the comparison, in the order they are printed.
pub fn all() -> Vec<(&'static str, Factory)> {
    let mut clients: Vec<(&'static str, Factory)> = Vec::new();

    clients.push((
        "nanobase CurlHttpClient (child process)",
        || Ok(Box::new(Nanobase {
            inner: nanobase::httpclient::CurlHttpClient,
            label: "nanobase CurlHttpClient (child process)",
            tls: true,
        })),
    ));

    clients.push((
        "nanobase PlainHttpClient (socket, pooled)",
        || Ok(Box::new(Nanobase {
            inner: nanobase::httpclient::PlainHttpClient::new(),
            label: "nanobase PlainHttpClient (socket, pooled)",
            tls: false,
        })),
    ));

    clients.push((
        "nanobase CurlFfiHttpClient (in-process libcurl)",
        || Ok(Box::new(Nanobase {
            inner: nanobase::httpclient::CurlFfiHttpClient::new(),
            label: "nanobase CurlFfiHttpClient (in-process libcurl)",
            tls: true,
        })),
    ));

    clients.push((
        "hand-written client (socket, pooled)",
        || Ok(Box::new(raw::Pooled::new())),
    ));

    #[cfg(feature = "libcurl")]
    clients.push((
        "libcurl in-process (nyquest-backend-curl shape)",
        || {
            Ok(Box::new(libcurl::Client::new()?))
        },
    ));

    clients
}

/// One of nanobase's own clients, driven through its own trait.
pub struct Nanobase<C: HttpClient> {
    pub inner: C,
    pub label: &'static str,
    pub tls: bool,
}

impl<C: HttpClient> Backend for Nanobase<C> {
    fn name(&self) -> &str {
        self.label
    }

    fn has_tls(&self) -> bool {
        self.tls
    }

    fn get(&mut self, url: &str) -> Result<Reply, String> {
        let request = HttpRequest {
            method: "GET".to_string(),
            url: url.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let response = self.inner.request(&request).map_err(|e| format!("{e:?}"))?;
        Ok(Reply {
            status: response.status,
            body: response.body,
        })
    }
}
