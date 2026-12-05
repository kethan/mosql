//! The outbound webhooks, in a Worker.
//!
//! A Worker has no thread to send a request on and no socket to send it
//! through: the host's `fetch` is the way out, and the request is a
//! promise. So the delivery here is the same delivery the server makes —
//! the same envelope, the same signature, the same guard — carried by
//! the host instead of by `curl`.
//!
//! The endpoints are the deployment's own configuration, which is the
//! same shape an application's configuration uses: a URL, a secret, the
//! events it wants, and how the body is signed. A provider is a
//! configuration, and a receiver is one too.

use mosql::Value;
use nanobase::httpclient::AsyncHttpClient;
use nanobase::webhooks::{Delivery, Webhooks as Endpoints};

use crate::bus::BoxFuture;

/// The webhooks the deployment named.
#[derive(Clone, Default)]
pub struct Webhooks {
    endpoints: Endpoints,
}

impl Webhooks {
    /// The webhooks of the deployment's configuration.
    ///
    /// A secret is the secret: the deployment's configuration is the
    /// host's own, and it is not a document that may point at one.
    pub fn new(config: &nanobase::config::WebhookConfig) -> Self {
        Webhooks {
            endpoints: Endpoints::from_config(config, &|secret| Some(secret.to_string())),
        }
    }

    /// Whether the deployment names any endpoint.
    pub fn is_empty(&self) -> bool {
        self.endpoints.endpoints().is_empty()
    }

    /// How many endpoints the deployment names.
    pub fn len(&self) -> usize {
        self.endpoints.endpoints().len()
    }

    /// Carry one event out.
    ///
    /// The host's `fetch` is what makes the request, and the answer
    /// comes back as a promise: the deliveries are the same either way.
    pub fn deliver<'a>(
        &'a self,
        client: &'a dyn AsyncHttpClient,
        event: &'a str,
        app: &'a str,
        data: &'a Value,
        now: i64,
    ) -> BoxFuture<'a, Vec<Delivery>> {
        self.endpoints.deliver_async(client, event, app, data, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nanobase::httpclient::{ApiResult, HttpRequest, HttpResponse};
    use std::sync::Mutex;

    /// A client that remembers what it was asked.
    struct Recorder {
        requests: Mutex<Vec<HttpRequest>>,
        status: u16,
    }

    impl AsyncHttpClient for Recorder {
        fn request<'a>(
            &'a self,
            request: &'a HttpRequest,
        ) -> BoxFuture<'a, ApiResult<HttpResponse>> {
            Box::pin(async move {
                self.requests
                    .lock()
                    .expect("not poisoned")
                    .push(request.clone());
                Ok(HttpResponse::new(self.status, Vec::new()))
            })
        }
    }

    /// Run a future to its end.
    ///
    /// The test's own future is ready at once, and this is the smallest
    /// thing that can wait for one.
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        let mut future = Box::pin(future);
        loop {
            match future.as_mut().poll(&mut context) {
                std::task::Poll::Ready(value) => return value,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn config() -> nanobase::config::WebhookConfig {
        let value = mosql::parse_json(
            r#"{
              "enabled": true,
              "endpoints": [{
                "id": "primary",
                "url": "https://example.com/hook",
                "secret": "hook-secret",
                "signature": "standard"
              }]
            }"#,
        )
        .expect("json");
        nanobase::config::webhooks_from_value(&value).expect("the webhooks")
    }

    #[test]
    fn a_deployment_without_webhooks_has_none() {
        let webhooks = Webhooks::default();
        assert!(webhooks.is_empty());
        assert_eq!(webhooks.len(), 0);
    }

    #[test]
    fn the_endpoints_are_read_from_the_configuration() {
        let webhooks = Webhooks::new(&config());
        assert!(!webhooks.is_empty());
        assert_eq!(webhooks.len(), 1);
        assert_eq!(webhooks.endpoints.endpoints()[0].id, "primary");
    }

    #[test]
    fn an_event_is_carried_out_through_the_host() {
        let webhooks = Webhooks::new(&config());
        let client = Recorder {
            requests: Mutex::new(Vec::new()),
            status: 200,
        };
        let deliveries = block_on(webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(mosql::Object::new()),
            1_700_000_000,
        ));
        assert_eq!(deliveries.len(), 1);
        assert!(deliveries[0].ok);
        let requests = client.requests.lock().expect("not poisoned");
        assert_eq!(requests.len(), 1);
        let body = String::from_utf8(requests[0].body.clone()).expect("utf-8");
        assert!(body.contains("\"type\":\"record.created\""), "{body}");
    }
}
