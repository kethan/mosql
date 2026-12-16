//! The outbound webhooks, in a Worker.
//!
//! A Worker has no thread to send a request on and no socket to send it
//! through: the host's `fetch` is the way out, and the request is a
//! promise. So the delivery here is the same delivery the server makes —
//! the same envelope, the same signature, the same guard — carried by
//! the host instead of by `curl`.
//!
//! The dispatcher is the platform's own: the same configuration, the
//! same events, the same filters, and the same bounded log of what was
//! delivered. Only the way out is the Worker's own, and so the two are
//! one thing written twice rather than two things.
//!
//! The endpoints are the deployment's own configuration, which is the
//! same shape an application's configuration uses: a URL, a secret, the
//! events it wants, and how the body is signed. A provider is a
//! configuration, and a receiver is one too.

use std::sync::Arc;

use mosql::Value;
use nanobase::httpclient::AsyncHttpClient;
use nanobase::webhooks::{
    AppWebhooks, AsyncDispatcher, ConfigResolver, Delivery, DeliveryLog, SecretResolver,
};

/// The webhooks the deployment named.
#[derive(Clone)]
pub struct Webhooks {
    /// The dispatcher that carries the news out.
    dispatcher: AsyncDispatcher,
    /// How many endpoints the deployment names.
    count: usize,
}

impl Webhooks {
    /// The webhooks of the deployment's configuration.
    ///
    /// A secret is the secret: the deployment's configuration is the
    /// host's own, and it is not a document that may point at one.
    pub fn new(config: &nanobase::config::WebhookConfig, client: Arc<dyn AsyncHttpClient>) -> Self {
        let held = config.clone();
        // The deployment has one configuration, and the application it
        // is about is named in the request: the name is the one the
        // receiver is given, and the configuration is the deployment's.
        let resolver: ConfigResolver = Arc::new(move |app: &str| {
            Some(AppWebhooks {
                name: app.to_string(),
                config: held.clone(),
            })
        });
        let secrets: SecretResolver = Arc::new(|secret: &str| Some(secret.to_string()));
        let count = config.endpoints.len();
        Webhooks {
            dispatcher: AsyncDispatcher::with_secrets(client, resolver, secrets),
            count,
        }
    }

    /// Whether the deployment names any endpoint.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// How many endpoints the deployment names.
    pub fn len(&self) -> usize {
        self.count
    }

    /// The log of what was delivered.
    pub fn log(&self) -> Arc<DeliveryLog> {
        self.dispatcher.log()
    }

    /// Carry one event out.
    ///
    /// The host's `fetch` is what makes the request, and the answer
    /// comes back as a promise: the deliveries are the same either way.
    pub async fn deliver(&self, event: &str, app: &str, data: &Value, now: i64) -> Vec<Delivery> {
        self.dispatcher.dispatch(event, app, data, now).await
    }

    /// Try the endpoints, whatever they asked to hear about.
    ///
    /// A test is not an event: the point of it is to find out whether
    /// an endpoint answers at all.
    pub async fn test(&self, app: &str, now: i64) -> Vec<Delivery> {
        self.dispatcher.test(app, now).await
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
        ) -> nanobase::platform::BoxFuture<'a, ApiResult<HttpResponse>> {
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

    /// The webhooks of a configuration, and the client they are carried
    /// out with.
    fn webhooks(config: &nanobase::config::WebhookConfig, client: &Arc<Recorder>) -> Webhooks {
        Webhooks::new(config, Arc::clone(client) as Arc<dyn AsyncHttpClient>)
    }

    #[test]
    fn the_endpoints_are_read_from_the_configuration() {
        let client = Arc::new(Recorder {
            requests: Mutex::new(Vec::new()),
            status: 200,
        });
        let webhooks = webhooks(&config(), &client);
        assert!(!webhooks.is_empty());
        assert_eq!(webhooks.len(), 1);
    }

    #[test]
    fn an_event_is_carried_out_through_the_host() {
        let client = Arc::new(Recorder {
            requests: Mutex::new(Vec::new()),
            status: 200,
        });
        let webhooks = webhooks(&config(), &client);
        let deliveries = block_on(webhooks.deliver(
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

    #[test]
    fn what_was_delivered_is_remembered() {
        let client = Arc::new(Recorder {
            requests: Mutex::new(Vec::new()),
            status: 200,
        });
        let webhooks = webhooks(&config(), &client);
        block_on(webhooks.deliver(
            "record.created",
            "todos",
            &Value::Object(mosql::Object::new()),
            1_700_000_000,
        ));
        let log = webhooks.log();
        assert_eq!(log.len(), 1, "the delivery is remembered");
        let first = log.list().first().expect("a delivery").clone();
        assert_eq!(first.event, "record.created");
        assert_eq!(first.app, "todos");
        assert!(first.ok);
    }

    #[test]
    fn a_webhook_that_is_turned_off_carries_nothing() {
        let client = Arc::new(Recorder {
            requests: Mutex::new(Vec::new()),
            status: 200,
        });
        let mut config = config();
        config.enabled = false;
        let webhooks = webhooks(&config, &client);
        let deliveries = block_on(webhooks.deliver(
            "record.created",
            "todos",
            &Value::Object(mosql::Object::new()),
            1_700_000_000,
        ));
        assert!(deliveries.is_empty(), "nothing was carried out");
        assert!(
            client.requests.lock().expect("not poisoned").is_empty(),
            "the host was asked for nothing"
        );
    }

    #[test]
    fn an_event_the_deployment_does_not_want_is_not_carried_out() {
        let client = Arc::new(Recorder {
            requests: Mutex::new(Vec::new()),
            status: 200,
        });
        let mut config = config();
        config.events = vec!["record.deleted".to_string()];
        let webhooks = webhooks(&config, &client);
        let deliveries = block_on(webhooks.deliver(
            "record.created",
            "todos",
            &Value::Object(mosql::Object::new()),
            1_700_000_000,
        ));
        assert!(deliveries.is_empty(), "nothing was carried out");
    }
}
