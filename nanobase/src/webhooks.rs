//! The outbound webhooks: when an application's rows change, somebody
//! else hears about it.
//!
//! An application says where the news goes — a URL, a secret, and which
//! events it cares about — and the platform signs the payload, sends it,
//! and says what happened.
//!
//! The sending is one HTTP request, and it goes out through the
//! platform's own seam ([`crate::httpclient`]): `curl` on a server,
//! whatever the host offers in a Worker. The signing is one HMAC, and it
//! is in the tree already. So a new receiver is not a new client: it is
//! a configuration — see [`crate::adapter`], which is where the request
//! is actually made.
//!
//! # What goes out
//!
//! One envelope, whatever the receiver is:
//!
//! ```json
//! { "id": "evt_…", "type": "record.created",
//!   "createdAt": "2026-12-04T15:04:05Z",
//!   "app": "todos", "data": { … } }
//! ```
//!
//! # The guard
//!
//! An outbound URL is untrusted input: whoever can write the app's
//! configuration could otherwise make the platform fetch anything it can
//! reach, including the address the platform itself is at. So the URL is
//! checked before the request is made — the scheme, the host, and the
//! address the host resolves to — and a refused URL never leaves the
//! process. The lookup is the server edition's: a Worker has no
//! resolver of its own, and the host's `fetch` is the sandbox the
//! request is made in, so there the name and the address written down
//! are what is checked.
//!
//! # What is not here yet
//!
//! The retries. A delivery that fails is recorded as failed, and the
//! queue — the one thing that can retry without anybody waiting — is
//! the next piece. Until then the delivery is made in the request that
//! caused it, with a bounded timeout.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use mosql::{Object, Value};

use crate::adapter::{Adapter, Signature, DEFAULT_SIGNATURE_HEADER};
use crate::config::WebhookConfig;
use crate::crypto::random_id;
use crate::httpclient::{AsyncHttpClient, HttpClient, HttpRequest};
use crate::platform::BoxFuture;

/// The events a webhook can carry.
pub const EVENTS: [&str; 4] = [
    "record.created",
    "record.updated",
    "record.patched",
    "record.deleted",
];

/// The event a test carries.
///
/// A test is not a record and does not claim to be one: it says that
/// the endpoint is being tried, and nothing else.
pub const TEST_EVENT: &str = "webhook.test";

/// How many deliveries are remembered.
///
/// A log that grows without end is a leak, and a log nobody can read is
/// no use at all: this many is enough to see what happened and small
/// enough to forget.
pub const DELIVERY_LOG_LIMIT: usize = 200;

/// The event name of a change, as the outside world spells it.
///
/// The service's own method names: `db.insert:orders`,
/// `db.update:orders`, `db.patch:orders`, `db.remove:orders`. A
/// change that is not to a row — to an application's document, say —
/// carries no event, and an application's document is not a row: it
/// is the application itself, and it does not go out to the
/// application's receivers.
pub fn event_name(method: &str) -> Option<&'static str> {
    let verb = method.split(':').next().unwrap_or("");
    match verb {
        "db.insert" => Some("record.created"),
        "db.update" => Some("record.updated"),
        "db.patch" => Some("record.patched"),
        "db.remove" => Some("record.deleted"),
        _ => None,
    }
}

/// One place a webhook goes.
///
/// An endpoint is a URL, a secret, the events it wants, and the adapter
/// that says how to sign and how to authenticate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// The endpoint's name, so a delivery can be traced back to it.
    pub id: String,
    /// Where the request goes.
    pub url: String,
    /// The shared secret the body is signed with.
    pub secret: String,
    /// The events this endpoint wants. Empty means all of them.
    pub events: Vec<String>,
    /// How the request is made.
    pub adapter: Adapter,
}

impl Endpoint {
    /// Whether this endpoint wants this event.
    pub fn wants(&self, event: &str) -> bool {
        self.events.is_empty() || self.events.iter().any(|e| e == event)
    }
}

/// What one delivery did.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    /// The endpoint it went to.
    pub id: String,
    /// The application whose rows changed.
    pub app: String,
    /// The event that was carried.
    pub event: String,
    /// The id of the delivery itself, which the receiver is given so it
    /// can refuse a repeat.
    pub delivery_id: String,
    /// The status the receiver answered, when there was one.
    pub status: Option<u16>,
    /// What went wrong, when something did.
    pub error: Option<String>,
    /// Whether the delivery worked.
    pub ok: bool,
    /// When the delivery was made, in seconds since the epoch.
    pub at: i64,
}

impl Delivery {
    /// The delivery as the API answers it.
    pub fn to_value(&self) -> Value {
        let mut o = Object::new();
        o.set("id", Value::str(self.id.clone()));
        o.set("app", Value::str(self.app.clone()));
        o.set("event", Value::str(self.event.clone()));
        o.set("deliveryId", Value::str(self.delivery_id.clone()));
        o.set(
            "status",
            self.status
                .map(|status| Value::Int(status as i64))
                .unwrap_or(Value::Null),
        );
        o.set(
            "error",
            self.error.clone().map(Value::Str).unwrap_or(Value::Null),
        );
        o.set("ok", Value::Bool(self.ok));
        o.set("at", Value::Int(self.at));
        Value::Object(o)
    }
}

/// The deliveries that were made, and what happened to them.
///
/// A bounded ring: the last few hundred. The log is what an operator
/// reads when a receiver says it never got the news.
#[derive(Debug, Default)]
pub struct DeliveryLog {
    entries: Mutex<VecDeque<Delivery>>,
}

impl DeliveryLog {
    /// An empty log.
    pub fn new() -> Self {
        DeliveryLog::default()
    }

    /// Remember a delivery.
    pub fn push(&self, delivery: Delivery) {
        let mut entries = self.entries.lock().expect("not poisoned");
        entries.push_back(delivery);
        while entries.len() > DELIVERY_LOG_LIMIT {
            entries.pop_front();
        }
    }

    /// The deliveries, newest first.
    pub fn list(&self) -> Vec<Delivery> {
        let entries = self.entries.lock().expect("not poisoned");
        entries.iter().rev().cloned().collect()
    }

    /// The deliveries of one application, newest first.
    pub fn list_for(&self, app: &str) -> Vec<Delivery> {
        self.list()
            .into_iter()
            .filter(|delivery| delivery.app == app)
            .collect()
    }

    /// How many deliveries are remembered.
    pub fn len(&self) -> usize {
        self.entries.lock().expect("not poisoned").len()
    }

    /// Whether the log holds nothing.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Forget every delivery.
    pub fn clear(&self) {
        self.entries.lock().expect("not poisoned").clear();
    }
}

/// The webhooks of an application, and the name it is known by.
///
/// The name is in it because the receiver should see the name and not
/// the platform's own id: an id says which row it is, and a name says
/// whose news it is.
#[derive(Debug, Clone)]
pub struct AppWebhooks {
    /// The application's name.
    pub name: String,
    /// The configuration.
    pub config: WebhookConfig,
}

/// A way to get an application's webhook configuration.
///
/// The configuration is the one the platform holds, with its secrets in
/// it — the delivery needs the secret, and the secret is never in the
/// configuration the world may see.
pub type ConfigResolver = Arc<dyn Fn(&str) -> Option<AppWebhooks> + Send + Sync>;

/// A way to get the secret an endpoint's secret stands for.
///
/// The argument is the secret as it is written down. A secret that is
/// a reference — `${SECRET_HOOK}` — is a name, and the name is what is
/// resolved; anything else is the secret itself.
pub type SecretResolver = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The secrets the environment holds.
///
/// The environment is read when the news is carried, not when the
/// dispatcher is made: a secret that is put in the environment after
/// the platform started is still a secret the platform can use.
fn secrets_from_the_environment() -> SecretResolver {
    Arc::new(|secret: &str| {
        let name = crate::config::secret_reference(secret)?;
        crate::config::Secrets::from_env()
            .get(name)
            .map(str::to_string)
    })
}

/// The webhooks of one application.
///
/// It holds the endpoints the application's configuration names, and it
/// knows how to carry an event to them.
#[derive(Debug, Clone, Default)]
pub struct Webhooks {
    endpoints: Vec<Endpoint>,
}

impl Webhooks {
    /// A service for a list of endpoints.
    pub fn new(endpoints: Vec<Endpoint>) -> Self {
        Webhooks { endpoints }
    }

    /// The service for an application's configuration.
    ///
    /// `resolve` turns a secret reference into the secret itself. It is
    /// the caller's, because the caller is the one that knows where the
    /// secrets are. A reference that cannot be resolved is an endpoint
    /// that cannot work, and it is left out rather than half-built.
    pub fn from_config(config: &WebhookConfig, resolve: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut endpoints = Vec::new();
        for endpoint in &config.endpoints {
            let Some(secret) = resolve_secret(&endpoint.secret, resolve) else {
                continue;
            };
            let adapter = Adapter {
                url: endpoint.url.clone(),
                auth: endpoint.auth.clone(),
                signature: endpoint.signature,
                signature_header: if endpoint.signature_header.is_empty() {
                    DEFAULT_SIGNATURE_HEADER.to_string()
                } else {
                    endpoint.signature_header.clone()
                },
                headers: endpoint.headers.clone(),
            };
            endpoints.push(Endpoint {
                id: endpoint.id.clone(),
                url: endpoint.url.clone(),
                secret,
                events: endpoint.events.clone(),
                adapter,
            });
        }
        Webhooks { endpoints }
    }

    /// The endpoints this service has.
    pub fn endpoints(&self) -> &[Endpoint] {
        &self.endpoints
    }

    /// Whether any endpoint wants this event.
    pub fn wants(&self, event: &str) -> bool {
        self.endpoints.iter().any(|endpoint| endpoint.wants(event))
    }

    /// The request that carries this event to this endpoint.
    ///
    /// The body is signed with the endpoint's secret, and the signature
    /// goes in the header the endpoint named. The delivery's own id is
    /// in the envelope, so the receiver is given the same id the
    /// operator sees in the delivery log.
    pub fn request(
        &self,
        endpoint: &Endpoint,
        delivery_id: &str,
        event: &str,
        app: &str,
        data: &Value,
        now: i64,
    ) -> HttpRequest {
        let body = envelope(delivery_id, event, app, data, now);
        let bytes = mosql::to_json(&body).into_bytes();
        endpoint
            .adapter
            .request("POST", &bytes, endpoint.secret.as_bytes(), now)
    }

    /// Deliver one event to every endpoint that wants it.
    ///
    /// Every endpoint is tried, whatever the others did: one receiver
    /// that is down is not a reason to skip the next one.
    pub fn deliver(
        &self,
        client: &dyn HttpClient,
        event: &str,
        app: &str,
        data: &Value,
        now: i64,
    ) -> Vec<Delivery> {
        self.deliver_some(client, event, app, data, now, true)
    }

    /// Deliver one event to every endpoint, whatever each one asked for.
    ///
    /// A test is not an event: the point of it is to find out whether
    /// the endpoint answers at all, and an endpoint that only wants
    /// deletions is still an endpoint that should answer.
    pub fn deliver_all(
        &self,
        client: &dyn HttpClient,
        event: &str,
        app: &str,
        data: &Value,
        now: i64,
    ) -> Vec<Delivery> {
        self.deliver_some(client, event, app, data, now, false)
    }

    /// The delivery itself, with or without the event filter.
    fn deliver_some(
        &self,
        client: &dyn HttpClient,
        event: &str,
        app: &str,
        data: &Value,
        now: i64,
        respect_the_filter: bool,
    ) -> Vec<Delivery> {
        let mut deliveries = Vec::new();
        for endpoint in &self.endpoints {
            if respect_the_filter && !endpoint.wants(event) {
                continue;
            }
            deliveries.push(self.deliver_one(client, endpoint, event, app, data, now));
        }
        deliveries
    }

    /// Deliver one event, through an asynchronous client.
    ///
    /// The same deliveries, the same order, the same answers — for a
    /// host where the request is a promise rather than a call.
    pub fn deliver_async<'a>(
        &'a self,
        client: &'a dyn AsyncHttpClient,
        event: &'a str,
        app: &'a str,
        data: &'a Value,
        now: i64,
    ) -> BoxFuture<'a, Vec<Delivery>> {
        self.deliver_some_async(client, event, app, data, now, true)
    }

    /// Deliver one event to every endpoint, whatever each one asked for,
    /// through an asynchronous client.
    ///
    /// A test is not an event: the point of it is to find out whether
    /// the endpoint answers at all.
    pub fn deliver_all_async<'a>(
        &'a self,
        client: &'a dyn AsyncHttpClient,
        event: &'a str,
        app: &'a str,
        data: &'a Value,
        now: i64,
    ) -> BoxFuture<'a, Vec<Delivery>> {
        self.deliver_some_async(client, event, app, data, now, false)
    }

    /// The delivery itself, through an asynchronous client, with or
    /// without the event filter.
    fn deliver_some_async<'a>(
        &'a self,
        client: &'a dyn AsyncHttpClient,
        event: &'a str,
        app: &'a str,
        data: &'a Value,
        now: i64,
        respect_the_filter: bool,
    ) -> BoxFuture<'a, Vec<Delivery>> {
        Box::pin(async move {
            let mut deliveries = Vec::new();
            for endpoint in &self.endpoints {
                if respect_the_filter && !endpoint.wants(event) {
                    continue;
                }
                deliveries.push(
                    self.deliver_one_async(client, endpoint, event, app, data, now)
                        .await,
                );
            }
            deliveries
        })
    }

    /// Deliver one event to one endpoint.
    fn deliver_one(
        &self,
        client: &dyn HttpClient,
        endpoint: &Endpoint,
        event: &str,
        app: &str,
        data: &Value,
        now: i64,
    ) -> Delivery {
        let mut delivery = self.begin(endpoint, event, app, now);
        // The host is looked up before the request is made: a name that
        // resolves to an address the platform may not reach is refused,
        // and the request never leaves the process.
        if let Err(reason) = guard_url_resolved(&endpoint.url) {
            delivery.error = Some(reason);
            return delivery;
        }
        let request = self.request(endpoint, &delivery.delivery_id, event, app, data, now);
        match client.request(&request) {
            Ok(response) => {
                delivery.status = Some(response.status);
                delivery.ok = (200..300).contains(&response.status);
                if !delivery.ok {
                    delivery.error = Some(format!("the receiver answered {}", response.status));
                }
            }
            Err(e) => delivery.error = Some(e.message.clone()),
        }
        delivery
    }

    /// Deliver one event to one endpoint, through an asynchronous client.
    async fn deliver_one_async<'a>(
        &'a self,
        client: &'a dyn AsyncHttpClient,
        endpoint: &'a Endpoint,
        event: &'a str,
        app: &'a str,
        data: &'a Value,
        now: i64,
    ) -> Delivery {
        let mut delivery = self.begin(endpoint, event, app, now);
        // The host is not looked up here: a Worker has no resolver of
        // its own, and the host's `fetch` is the sandbox the request is
        // made in. The name and the address written down in the URL are
        // still checked.
        if let Err(reason) = guard_url(&endpoint.url) {
            delivery.error = Some(reason);
            return delivery;
        }
        let request = self.request(endpoint, &delivery.delivery_id, event, app, data, now);
        match client.request(&request).await {
            Ok(response) => {
                delivery.status = Some(response.status);
                delivery.ok = (200..300).contains(&response.status);
                if !delivery.ok {
                    delivery.error = Some(format!("the receiver answered {}", response.status));
                }
            }
            Err(e) => delivery.error = Some(e.message.clone()),
        }
        delivery
    }

    /// The delivery that is about to be made.
    fn begin(&self, endpoint: &Endpoint, event: &str, app: &str, now: i64) -> Delivery {
        Delivery {
            id: endpoint.id.clone(),
            app: app.to_string(),
            event: event.to_string(),
            delivery_id: format!("evt_{}", random_id()),
            status: None,
            error: None,
            ok: false,
            at: now,
        }
    }
}

/// The part of the dispatcher that is the same whoever carries it.
///
/// The way out is the one thing that differs: `curl` on a server, the
/// host's `fetch` in a Worker. Everything else is the same — the
/// configuration an application has, the events it wants, the secrets
/// the platform holds for it, and the log of what was delivered — so it
/// is written once here and used twice.
#[derive(Clone)]
struct Carrier {
    /// The way to reach an application's configuration.
    config: ConfigResolver,
    /// The way to reach a secret.
    secrets: SecretResolver,
    /// What was delivered.
    log: Arc<DeliveryLog>,
}

impl Carrier {
    /// The carrier of an application's configuration, with the secrets
    /// the environment holds.
    fn new(config: ConfigResolver) -> Self {
        Carrier {
            config,
            secrets: secrets_from_the_environment(),
            log: Arc::new(DeliveryLog::new()),
        }
    }

    /// The carrier of an application's configuration, with the secrets
    /// the host holds.
    ///
    /// A Worker has no environment of its own: the deployment's
    /// configuration is the host's own, and what it writes down is the
    /// secret.
    fn with_secrets(config: ConfigResolver, secrets: SecretResolver) -> Self {
        Carrier {
            config,
            secrets,
            log: Arc::new(DeliveryLog::new()),
        }
    }

    /// The log of what was delivered.
    fn log(&self) -> Arc<DeliveryLog> {
        Arc::clone(&self.log)
    }

    /// The webhooks of an application's configuration.
    ///
    /// A secret that is written down is the secret. A secret that is a
    /// reference — `${SECRET_HOOK}` — is followed, and a reference that
    /// cannot be resolved leaves the endpoint out: an endpoint that
    /// cannot sign is not an endpoint.
    fn webhooks_of(&self, config: &WebhookConfig) -> Webhooks {
        Webhooks::from_config(config, &|secret| (self.secrets)(secret))
    }

    /// The endpoints of an application, and the name it is known by,
    /// when the application wants this event carried.
    ///
    /// An application with no webhooks, or with webhooks that are turned
    /// off, is not an error: there is simply nowhere for the news to go.
    fn endpoints_for(&self, app: &str, event: &str) -> Option<(String, Webhooks)> {
        let app = (self.config)(app)?;
        if !app.config.enabled {
            return None;
        }
        if !app.config.events.is_empty() && !app.config.events.iter().any(|e| e == event) {
            return None;
        }
        Some((app.name, self.webhooks_of(&app.config)))
    }

    /// The endpoints of an application, whatever the event is.
    ///
    /// A test is not filtered by what an endpoint asked to hear about:
    /// the point of it is to find out whether the endpoint answers.
    fn endpoints_of(&self, app: &str) -> Option<(String, Webhooks)> {
        let app = (self.config)(app)?;
        Some((app.name, self.webhooks_of(&app.config)))
    }

    /// Remember what was delivered.
    fn remember(&self, deliveries: &[Delivery]) {
        for delivery in deliveries {
            self.log.push(delivery.clone());
        }
    }
}

/// The engine that carries an application's news out.
///
/// It holds the way to reach the application's configuration and the way
/// to make a request, and it remembers what it did.
pub struct Dispatcher {
    client: Arc<dyn HttpClient>,
    carrier: Carrier,
}

impl Dispatcher {
    /// A dispatcher that makes its requests through this client.
    pub fn new(client: Arc<dyn HttpClient>, config: ConfigResolver) -> Self {
        Dispatcher {
            client,
            carrier: Carrier::new(config),
        }
    }

    /// The log of what was delivered.
    pub fn log(&self) -> Arc<DeliveryLog> {
        self.carrier.log()
    }

    /// The endpoints an application has, as the configuration names them.
    pub fn endpoints_of(&self, app: &str) -> Vec<Endpoint> {
        match self.carrier.endpoints_of(app) {
            Some((_, webhooks)) => webhooks.endpoints().to_vec(),
            None => Vec::new(),
        }
    }

    /// Try an application's endpoints.
    ///
    /// A test is not filtered by what an endpoint asked to hear about:
    /// the point of it is to find out whether the endpoint answers.
    pub fn test(&self, app: &str, now: i64) -> Vec<Delivery> {
        let Some((name, webhooks)) = self.carrier.endpoints_of(app) else {
            return Vec::new();
        };
        let mut body = Object::new();
        body.set("message", Value::str("this is a test from nanobase"));
        let deliveries = webhooks.deliver_all(
            self.client.as_ref(),
            TEST_EVENT,
            &name,
            &Value::Object(body),
            now,
        );
        self.carrier.remember(&deliveries);
        deliveries
    }

    /// Carry one event out.
    ///
    /// An application with no webhooks, or with webhooks that are turned
    /// off, is not an error: there is simply nowhere for the news to go.
    pub fn dispatch(&self, event: &str, app: &str, data: &Value, now: i64) -> Vec<Delivery> {
        let Some((name, webhooks)) = self.carrier.endpoints_for(app, event) else {
            return Vec::new();
        };
        let deliveries = webhooks.deliver(self.client.as_ref(), event, &name, data, now);
        self.carrier.remember(&deliveries);
        deliveries
    }
}

/// The engine that carries an application's news out, through a
/// transport that is a promise rather than a call.
///
/// A Worker has no thread to send a request on and no socket to send
/// it through: the host's `fetch` is the way out. Everything else is
/// the server's — the same configuration, the same events, the same
/// envelope, the same signature, and the same bounded log — so the
/// two are one thing written twice, and not two things.
#[derive(Clone)]
pub struct AsyncDispatcher {
    client: Arc<dyn AsyncHttpClient>,
    carrier: Carrier,
}

impl AsyncDispatcher {
    /// A dispatcher that makes its requests through this client.
    pub fn new(client: Arc<dyn AsyncHttpClient>, config: ConfigResolver) -> Self {
        AsyncDispatcher {
            client,
            carrier: Carrier::new(config),
        }
    }

    /// A dispatcher whose secrets the host holds.
    ///
    /// A Worker has no environment: the deployment's configuration is
    /// the host's own, and what it writes down is the secret.
    pub fn with_secrets(
        client: Arc<dyn AsyncHttpClient>,
        config: ConfigResolver,
        secrets: SecretResolver,
    ) -> Self {
        AsyncDispatcher {
            client,
            carrier: Carrier::with_secrets(config, secrets),
        }
    }

    /// The log of what was delivered.
    pub fn log(&self) -> Arc<DeliveryLog> {
        self.carrier.log()
    }

    /// The endpoints an application has, as the configuration names them.
    pub fn endpoints_of(&self, app: &str) -> Vec<Endpoint> {
        match self.carrier.endpoints_of(app) {
            Some((_, webhooks)) => webhooks.endpoints().to_vec(),
            None => Vec::new(),
        }
    }

    /// Try an application's endpoints.
    ///
    /// A test is not filtered by what an endpoint asked to hear about:
    /// the point of it is to find out whether the endpoint answers.
    pub async fn test(&self, app: &str, now: i64) -> Vec<Delivery> {
        let Some((name, webhooks)) = self.carrier.endpoints_of(app) else {
            return Vec::new();
        };
        let mut body = Object::new();
        body.set("message", Value::str("this is a test from nanobase"));
        let deliveries = webhooks
            .deliver_all_async(
                self.client.as_ref(),
                TEST_EVENT,
                &name,
                &Value::Object(body),
                now,
            )
            .await;
        self.carrier.remember(&deliveries);
        deliveries
    }

    /// Carry one event out.
    ///
    /// An application with no webhooks, or with webhooks that are turned
    /// off, is not an error: there is simply nowhere for the news to go.
    pub async fn dispatch(&self, event: &str, app: &str, data: &Value, now: i64) -> Vec<Delivery> {
        let Some((name, webhooks)) = self.carrier.endpoints_for(app, event) else {
            return Vec::new();
        };
        let deliveries = webhooks
            .deliver_async(self.client.as_ref(), event, &name, data, now)
            .await;
        self.carrier.remember(&deliveries);
        deliveries
    }
}

/// The secret as the platform holds it.
///
/// A reference — `${SECRET_NAME}` — is resolved; anything else is the
/// secret itself. An empty secret is a secret of no length, which is
/// what an endpoint that signs nothing has.
fn resolve_secret(secret: &str, resolve: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if secret.is_empty() {
        return Some(String::new());
    }
    if crate::config::secret_reference(secret).is_some() {
        return resolve(secret);
    }
    Some(secret.to_string())
}

/// The envelope a webhook carries.
fn envelope(delivery_id: &str, event: &str, app: &str, data: &Value, now: i64) -> Value {
    let mut o = Object::new();
    o.set("id", Value::str(delivery_id));
    o.set("type", Value::str(event));
    o.set("createdAt", Value::str(crate::platform::iso8601(now)));
    o.set("app", Value::str(app));
    o.set("data", data.clone());
    Value::Object(o)
}

/// Whether an outbound URL may be fetched.
///
/// The rules, in the order they are applied:
///
/// - the scheme must be `https`;
/// - the host must not be a name that means "this machine" or "the
///   cloud's own metadata";
/// - the address must not be a loopback, a private, a link-local or a
///   unique-local one — either written down as an address, or resolved
///   to one.
pub fn guard_url(url: &str) -> Result<(), String> {
    let rest = if let Some(rest) = url.strip_prefix("https://") {
        rest
    } else if url.starts_with("http://") {
        return Err(
            "the scheme is http; a webhook goes over https unless the endpoint says otherwise"
                .to_string(),
        );
    } else {
        return Err("the scheme must be https".to_string());
    };

    let host = host_from_authority(rest);
    if host.is_empty() {
        return Err("the URL has no host".to_string());
    }
    if forbidden_name(host) {
        return Err(format!("the host {host} is not one a webhook may reach"));
    }
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        if forbidden_address(address) {
            return Err(format!("the address {host} is not one a webhook may reach"));
        }
    }
    Ok(())
}

/// The guard, with the host looked up.
///
/// A name that resolves to an address the platform may not reach is as
/// forbidden as that address written down: `https://localhost.example`
/// is only a name until somebody resolves it. A name that does not
/// resolve at all is not this function's business — there is no address
/// to forbid, and the request will say that the receiver cannot be
/// reached.
pub fn guard_url_resolved(url: &str) -> Result<(), String> {
    guard_url(url)?;
    let host = host_of(url);
    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        // A name that is not there, or an address that was already
        // checked.
        return Ok(());
    }
    let port = port_of(url);
    let addresses: Vec<std::net::SocketAddr> =
        std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
            .map(|it| it.collect())
            .unwrap_or_default();
    // A name that does not resolve has no address to be forbidden: the
    // request itself will say that the receiver cannot be reached, and
    // saying so here would be a second, worse answer.
    let addresses: Vec<std::net::IpAddr> = addresses.iter().map(|a| a.ip()).collect();
    guard_addresses(host, &addresses)
}

/// Whether a host's addresses are ones a webhook may reach.
///
/// A name that resolves to a forbidden address is as forbidden as that
/// address written down: `https://internal.example` is only a name
/// until somebody resolves it.
pub fn guard_addresses(host: &str, addresses: &[std::net::IpAddr]) -> Result<(), String> {
    for address in addresses {
        if forbidden_address(*address) {
            return Err(format!(
                "the host {host} resolves to {address}, which is not one a webhook may reach"
            ));
        }
    }
    Ok(())
}

/// The host of a URL, without the port.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    host_from_authority(rest)
}

/// The host of an authority, without the port.
///
/// An address in brackets is one address, however many colons it has:
/// `[::1]` is a loopback and not a host called empty.
fn host_from_authority(authority: &str) -> &str {
    let authority = authority.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.split('@').next_back().unwrap_or("");
    if let Some(rest) = authority.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => host,
        _ => authority,
    }
}

/// The port of a URL, or zero when it names none.
fn port_of(url: &str) -> u16 {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.split('@').next_back().unwrap_or("");
    match authority.rsplit_once(':') {
        Some((_, port)) if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => {
            port.parse().unwrap_or(0)
        }
        _ => 0,
    }
}

/// The host names that mean "here" or "the cloud's own metadata".
fn forbidden_name(host: &str) -> bool {
    let name = host.to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name == "metadata.google.internal"
        || name == "metadata.goog"
        || name == "instance-data"
        || name.ends_with(".internal")
}

/// The addresses a webhook may not reach.
///
/// Loopback, private, link-local, unique-local, multicast and the
/// unspecified address — and the cloud metadata addresses, which are
/// link-local and are named here too so that the reason is clear.
pub fn forbidden_address(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                // The cloud metadata address.
                || v4 == std::net::IpAddr::V4(std::net::Ipv4Addr::new(169, 254, 169, 254))
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // `fc00::/7`, the unique-local addresses.
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                // `fe80::/10`, the link-local addresses.
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// The signature a configuration names, or the standard one.
pub fn signature_of(name: &str) -> Option<Signature> {
    match name.to_ascii_lowercase().as_str() {
        "none" => Some(Signature::None),
        "standard" => Some(Signature::Standard),
        "hmac-sha256" | "hex" | "github" => Some(Signature::HmacSha256Hex),
        "base64" | "shopify" => Some(Signature::HmacSha256Base64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::httpclient::HttpResponse;

    /// A client that remembers what it was asked.
    struct Recorder {
        requests: Mutex<Vec<HttpRequest>>,
        status: u16,
    }

    impl Recorder {
        fn new(status: u16) -> Self {
            Recorder {
                requests: Mutex::new(Vec::new()),
                status,
            }
        }
    }

    impl HttpClient for Recorder {
        fn request(&self, request: &HttpRequest) -> crate::httpclient::ApiResult<HttpResponse> {
            self.requests
                .lock()
                .expect("not poisoned")
                .push(request.clone());
            Ok(HttpResponse::new(self.status, Vec::new()))
        }
    }

    fn endpoint(id: &str, url: &str) -> Endpoint {
        Endpoint {
            id: id.to_string(),
            url: url.to_string(),
            secret: "secret".to_string(),
            events: Vec::new(),
            adapter: Adapter {
                url: url.to_string(),
                auth: crate::adapter::Auth::None,
                signature: Signature::Standard,
                signature_header: DEFAULT_SIGNATURE_HEADER.to_string(),
                headers: Vec::new(),
            },
        }
    }

    #[test]
    fn a_method_name_is_an_event_name() {
        assert_eq!(event_name("db.insert:orders"), Some("record.created"));
        assert_eq!(event_name("db.update:orders"), Some("record.updated"));
        assert_eq!(event_name("db.patch:orders"), Some("record.patched"));
        assert_eq!(event_name("db.remove:orders"), Some("record.deleted"));
        assert_eq!(event_name("app.create"), None);
        // An application's own document is not a row, and it does not
        // go out to the application's receivers.
        assert_eq!(event_name("patch"), None);
        assert_eq!(event_name("update"), None);
    }

    #[test]
    fn a_loopback_url_is_refused() {
        assert!(guard_url("http://127.0.0.1:8099/hook").is_err());
        assert!(guard_url("https://127.0.0.1/hook").is_err());
        assert!(guard_url("https://localhost/hook").is_err());
        assert!(guard_url("https://[::1]/hook").is_err());
    }

    #[test]
    fn a_private_address_is_refused() {
        assert!(guard_url("https://10.0.0.5/hook").is_err());
        assert!(guard_url("https://192.168.1.1/hook").is_err());
        assert!(guard_url("https://172.16.0.1/hook").is_err());
        assert!(guard_url("https://169.254.169.254/latest/meta-data").is_err());
        assert!(guard_url("https://[fd00::1]/hook").is_err());
        assert!(guard_url("https://[fe80::1]/hook").is_err());
    }

    #[test]
    fn the_metadata_host_is_refused() {
        assert!(guard_url("https://metadata.google.internal/computeMetadata/v1/").is_err());
        assert!(guard_url("https://instance-data/latest/meta-data").is_err());
    }

    #[test]
    fn plain_http_is_refused() {
        assert!(guard_url("http://example.com/hook").is_err());
        assert!(guard_url("ftp://example.com/hook").is_err());
        assert!(guard_url("example.com/hook").is_err());
    }

    #[test]
    fn an_ordinary_url_is_allowed() {
        assert!(guard_url("https://example.com/hook").is_ok());
        assert!(guard_url("https://hooks.example.com/a/b?c=d").is_ok());
        assert!(guard_url("https://8.8.8.8/hook").is_ok());
    }

    #[test]
    fn a_name_that_resolves_to_a_forbidden_address_is_refused() {
        use std::net::{IpAddr, Ipv4Addr};
        // `localhost` is refused by its name, so a name that only
        // *resolves* to a forbidden address is the interesting case.
        assert!(guard_addresses(
            "internal.example",
            &[IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))]
        )
        .is_err());
        assert!(guard_addresses(
            "internal.example",
            &[IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5))]
        )
        .is_err());
        // An address the platform may reach is allowed.
        assert!(guard_addresses(
            "example.com",
            &[IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))]
        )
        .is_ok());
    }

    #[test]
    fn a_name_that_resolves_nowhere_is_not_this_guards_business() {
        assert!(guard_url_resolved("https://this-name-does-not-exist.invalid/hook").is_ok());
    }

    #[test]
    fn a_signature_name_is_a_signature() {
        assert_eq!(signature_of("standard"), Some(Signature::Standard));
        assert_eq!(signature_of("hmac-sha256"), Some(Signature::HmacSha256Hex));
        assert_eq!(signature_of("base64"), Some(Signature::HmacSha256Base64));
        assert_eq!(signature_of("none"), Some(Signature::None));
        assert_eq!(signature_of("stripe"), None);
    }

    #[test]
    fn every_endpoint_is_tried() {
        let client = Recorder::new(200);
        let webhooks = Webhooks::new(vec![
            endpoint("one", "https://example.com/one"),
            endpoint("two", "https://example.com/two"),
        ]);
        let deliveries = webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(Object::new()),
            1_700_000_000,
        );
        assert_eq!(deliveries.len(), 2);
        assert!(deliveries.iter().all(|d| d.ok));
        assert_eq!(client.requests.lock().expect("not poisoned").len(), 2);
    }

    #[test]
    fn an_endpoint_that_wants_another_event_is_skipped() {
        let client = Recorder::new(200);
        let mut second = endpoint("two", "https://example.com/two");
        second.events = vec!["record.deleted".to_string()];
        let webhooks = Webhooks::new(vec![endpoint("one", "https://example.com/one"), second]);
        let deliveries = webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(Object::new()),
            1_700_000_000,
        );
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].id, "one");
    }

    #[test]
    fn a_refused_url_never_leaves_the_process() {
        let client = Recorder::new(200);
        let webhooks = Webhooks::new(vec![endpoint("one", "https://127.0.0.1/hook")]);
        let deliveries = webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(Object::new()),
            1_700_000_000,
        );
        assert_eq!(deliveries.len(), 1);
        assert!(!deliveries[0].ok);
        assert!(deliveries[0].error.is_some());
        assert!(client.requests.lock().expect("not poisoned").is_empty());
    }

    #[test]
    fn a_receiver_that_says_no_is_a_failed_delivery() {
        let client = Recorder::new(500);
        let webhooks = Webhooks::new(vec![endpoint("one", "https://example.com/one")]);
        let deliveries = webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(Object::new()),
            1_700_000_000,
        );
        assert_eq!(deliveries[0].status, Some(500));
        assert!(!deliveries[0].ok);
    }

    #[test]
    fn the_receiver_is_given_the_delivery_id() {
        let client = Recorder::new(200);
        let webhooks = Webhooks::new(vec![endpoint("one", "https://example.com/one")]);
        let deliveries = webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(Object::new()),
            1_700_000_000,
        );
        let requests = client.requests.lock().expect("not poisoned");
        let body = String::from_utf8(requests[0].body.clone()).expect("utf-8");
        assert!(
            body.contains(&deliveries[0].delivery_id),
            "the envelope does not carry the delivery id: {body}"
        );
    }

    #[test]
    fn the_body_is_signed_and_the_envelope_is_carried() {
        let client = Recorder::new(200);
        let webhooks = Webhooks::new(vec![endpoint("one", "https://example.com/one")]);
        webhooks.deliver(
            &client,
            "record.created",
            "todos",
            &Value::Object(Object::new()),
            1_700_000_000,
        );
        let requests = client.requests.lock().expect("not poisoned");
        let request = &requests[0];
        assert_eq!(request.method, "POST");
        let body = String::from_utf8(request.body.clone()).expect("utf-8");
        assert!(body.contains("\"type\":\"record.created\""), "{body}");
        assert!(body.contains("\"app\":\"todos\""), "{body}");
        let signature = request
            .headers
            .iter()
            .find(|(name, _)| name == "x-nanobase-signature")
            .expect("the signature");
        assert!(
            signature.1.starts_with("t=1700000000,v1="),
            "{}",
            signature.1
        );
    }

    #[test]
    fn the_log_remembers_what_was_delivered() {
        let log = DeliveryLog::new();
        log.push(Delivery {
            id: "one".to_string(),
            app: "todos".to_string(),
            event: "record.created".to_string(),
            delivery_id: "evt_1".to_string(),
            status: Some(200),
            error: None,
            ok: true,
            at: 1,
        });
        assert_eq!(log.len(), 1);
        assert_eq!(log.list_for("todos").len(), 1);
        assert_eq!(log.list_for("other").len(), 0);
        log.clear();
        assert!(log.is_empty());
    }

    #[test]
    fn the_log_keeps_only_the_last_few() {
        let log = DeliveryLog::new();
        for at in 0..(DELIVERY_LOG_LIMIT + 10) {
            log.push(Delivery {
                id: "one".to_string(),
                app: "todos".to_string(),
                event: "record.created".to_string(),
                delivery_id: format!("evt_{at}"),
                status: Some(200),
                error: None,
                ok: true,
                at: at as i64,
            });
        }
        assert_eq!(log.len(), DELIVERY_LOG_LIMIT);
        assert_eq!(
            log.list()[0].delivery_id,
            format!("evt_{}", DELIVERY_LOG_LIMIT + 9)
        );
    }

    #[test]
    fn a_secret_reference_is_resolved_and_a_literal_is_kept() {
        let resolved = resolve_secret("${SECRET_HOOK}", &|name| {
            if name == "${SECRET_HOOK}" {
                Some("the-secret".to_string())
            } else {
                None
            }
        });
        assert_eq!(resolved.as_deref(), Some("the-secret"));
        assert_eq!(resolve_secret("plain", &|_| None).as_deref(), Some("plain"));
        assert_eq!(resolve_secret("${SECRET_MISSING}", &|_| None), None);
        // An empty secret is a secret of no length: an endpoint that
        // signs nothing has one.
        assert_eq!(resolve_secret("", &|_| None).as_deref(), Some(""));
    }
}
