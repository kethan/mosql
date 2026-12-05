//! Mail that leaves the building: the Resend provider.
//!
//! The engine has one seam for mail — the [`Mailer`] trait — and the
//! crate ships two implementations of it: one that writes to the log and
//! one that records it in memory, so a test can read the link back. This
//! is the third: it hands the mail to Resend.
//!
//! Resend's API is one JSON document over HTTPS:
//!
//! ```text
//! POST https://api.resend.com/emails
//! Authorization: Bearer <key>
//! Content-Type: application/json
//!
//! {"from": "auth@example.com", "to": ["ada@example.com"],
//!  "subject": "Verify your email", "text": "…"}
//! ```
//!
//! So a mailer is a URL, a key and a body — no SDK to pull in, no state
//! to keep, and nothing to configure beyond the key and the address the
//! mail comes from.
//!
//! # The tests
//!
//! Two of them, and only one of them sends mail. The contract test stands
//! up a server of its own, checks the exact request that goes out — the
//! method, the path, the header, the body — and checks the answer that
//! comes back is treated as a failure when it should be. The live test
//! runs only when `RESEND_API_KEY` names a real key, because a test that
//! sends real mail is not a test.

#[cfg(feature = "mail")]
use std::sync::Arc;

#[cfg(feature = "mail")]
use mosql::Value;

#[cfg(feature = "mail")]
use crate::auth::{HttpClient, Mailer};
#[cfg(feature = "mail")]
use crate::error::{AuthError, AuthResult};

/// Where Resend lives.
pub const DEFAULT_API: &str = "https://api.resend.com";

/// The path the mail is posted to.
pub const EMAILS_PATH: &str = "/emails";

/// A mailer that hands the mail to Resend.
///
/// The client is the platform's own, so the same transport that carries
/// the OAuth requests carries the mail: `curl` in a server, a promise in
/// a Worker.
#[cfg(feature = "mail")]
pub struct ResendMailer {
    /// The transport the request goes over.
    client: Arc<dyn HttpClient>,
    /// The API key.
    key: String,
    /// The address the mail comes from.
    from: String,
    /// Where the API is.
    api: String,
    /// The address a reply goes to, if there is one.
    reply_to: Option<String>,
}

#[cfg(feature = "mail")]
impl ResendMailer {
    /// A mailer that talks to Resend itself.
    ///
    /// The key is the one Resend gave the deployment; the address is the
    /// one the domain is verified against.
    pub fn new(key: impl Into<String>, from: impl Into<String>) -> ResendMailer {
        ResendMailer {
            client: Arc::new(crate::auth::CurlHttpClient),
            key: key.into(),
            from: from.into(),
            api: DEFAULT_API.to_string(),
            reply_to: None,
        }
    }

    /// A mailer that talks to a server of its own.
    ///
    /// This is what the contract test uses: the same code, pointed at a
    /// mock, so the request that goes out can be read.
    pub fn with_client(
        client: Arc<dyn HttpClient>,
        key: impl Into<String>,
        from: impl Into<String>,
        api: impl Into<String>,
    ) -> ResendMailer {
        ResendMailer {
            client,
            key: key.into(),
            from: from.into(),
            api: api.into().trim_end_matches('/').to_string(),
            reply_to: None,
        }
    }

    /// The address a reply goes to.
    pub fn with_reply_to(mut self, address: impl Into<String>) -> ResendMailer {
        self.reply_to = Some(address.into());
        self
    }

    /// The body Resend is sent.
    ///
    /// It is a plain JSON document: the address the mail comes from, the
    /// address it goes to, the subject, and the text. The HTML part is
    /// only there when there is one.
    pub fn body(&self, to: &str, subject: &str, text: &str, html: Option<&str>) -> String {
        let mut body = mosql::Object::new();
        body.set("from", Value::str(&self.from));
        body.set("to", Value::Array(vec![Value::str(to)]));
        body.set("subject", Value::str(subject));
        body.set("text", Value::str(text));
        if let Some(html) = html {
            body.set("html", Value::str(html));
        }
        if let Some(reply_to) = &self.reply_to {
            body.set("reply_to", Value::str(reply_to));
        }
        mosql::to_json(&Value::Object(body))
    }

    /// The request the mail is sent as.
    pub fn request(
        &self,
        to: &str,
        subject: &str,
        text: &str,
        html: Option<&str>,
    ) -> crate::auth::HttpRequest {
        crate::auth::HttpRequest {
            method: "POST".to_string(),
            url: format!("{}{EMAILS_PATH}", self.api),
            headers: vec![
                ("Authorization".to_string(), format!("Bearer {}", self.key)),
                ("Content-Type".to_string(), "application/json".to_string()),
            ],
            body: self.body(to, subject, text, html).into_bytes(),
        }
    }
}

#[cfg(feature = "mail")]
impl Mailer for ResendMailer {
    fn send(&self, to: &str, subject: &str, text: &str, html: Option<&str>) -> AuthResult<()> {
        let request = self.request(to, subject, text, html);
        let answer = self.client.request(&request).map_err(|error| {
            AuthError::internal(format!("resend could not be reached: {error}"))
        })?;
        if answer.status < 200 || answer.status >= 300 {
            let body = String::from_utf8_lossy(&answer.body).into_owned();
            return Err(AuthError::internal(format!(
                "resend answered with {}: {}",
                answer.status,
                body.trim()
            )));
        }
        Ok(())
    }
}

/// Reads the Resend configuration out of the environment.
///
/// The key is required; the address the mail comes from is required too,
/// because Resend will not send mail from an address the domain does not
/// own. The API's own address is the default, and is overridable so that
/// a deployment behind a proxy — or a test — can point somewhere else.
#[cfg(feature = "mail")]
pub fn from_env() -> Result<ResendMailer, String> {
    let key = std::env::var("RESEND_API_KEY")
        .map_err(|_| "RESEND_API_KEY is not set: mail cannot be sent".to_string())?;
    let from = std::env::var("RESEND_FROM")
        .map_err(|_| "RESEND_FROM is not set: the sender's address is required".to_string())?;
    let mut mailer = ResendMailer::new(key, from);
    if let Ok(api) = std::env::var("RESEND_API") {
        mailer = ResendMailer::with_client(
            Arc::new(crate::auth::CurlHttpClient),
            mailer.key.clone(),
            mailer.from.clone(),
            api,
        );
    }
    if let Ok(reply_to) = std::env::var("RESEND_REPLY_TO") {
        mailer = mailer.with_reply_to(reply_to);
    }
    Ok(mailer)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client that remembers what it was asked, and answers with a
    /// canned reply.
    #[cfg(feature = "mail")]
    struct Recording {
        request: std::sync::Mutex<Option<crate::auth::HttpRequest>>,
        status: u16,
        body: String,
    }

    #[cfg(feature = "mail")]
    impl Recording {
        fn new(status: u16, body: &str) -> Recording {
            Recording {
                request: std::sync::Mutex::new(None),
                status,
                body: body.to_string(),
            }
        }
    }

    #[cfg(feature = "mail")]
    impl HttpClient for Recording {
        fn request(
            &self,
            request: &crate::auth::HttpRequest,
        ) -> nanobase::httpclient::ApiResult<crate::auth::HttpResponse> {
            *self.request.lock().expect("recording") = Some(request.clone());
            Ok(crate::auth::HttpResponse::new(
                self.status,
                self.body.as_bytes().to_vec(),
            ))
        }
    }

    #[cfg(feature = "mail")]
    fn mailer(recording: &Arc<Recording>) -> ResendMailer {
        ResendMailer::with_client(
            recording.clone(),
            "re_123",
            "auth@example.com",
            "https://api.test",
        )
    }

    #[cfg(feature = "mail")]
    #[test]
    fn the_request_is_the_one_resend_expects() {
        let recording = Arc::new(Recording::new(200, r#"{"id":"abc"}"#));
        let mailer = mailer(&recording);
        mailer
            .send("ada@example.com", "Verify your email", "the link", None)
            .expect("the mail goes out");
        let request = recording
            .request
            .lock()
            .expect("recording")
            .clone()
            .expect("a request");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://api.test/emails");
        assert!(
            request
                .headers
                .iter()
                .any(|(name, value)| name == "Authorization" && value == "Bearer re_123"),
            "the key is in the header: {:?}",
            request.headers
        );
        let body = String::from_utf8_lossy(&request.body).into_owned();
        assert!(body.contains("\"to\":[\"ada@example.com\"]"), "{body}");
        assert!(body.contains("\"from\":\"auth@example.com\""), "{body}");
        assert!(body.contains("\"subject\":\"Verify your email\""), "{body}");
        assert!(body.contains("\"text\":\"the link\""), "{body}");
        assert!(!body.contains("\"html\""), "{body}");
    }

    #[cfg(feature = "mail")]
    #[test]
    fn the_html_part_is_only_sent_when_there_is_one() {
        let recording = Arc::new(Recording::new(200, r#"{"id":"abc"}"#));
        let mailer = mailer(&recording);
        mailer
            .send(
                "ada@example.com",
                "Verify",
                "the link",
                Some("<p>the link</p>"),
            )
            .expect("the mail goes out");
        let request = recording
            .request
            .lock()
            .expect("recording")
            .clone()
            .expect("a request");
        let body = String::from_utf8_lossy(&request.body).into_owned();
        assert!(body.contains("\"html\":\"<p>the link</p>\""), "{body}");
    }

    #[cfg(feature = "mail")]
    #[test]
    fn a_refusal_is_a_failure() {
        let recording = Arc::new(Recording::new(422, r#"{"message":"invalid from"}"#));
        let mailer = mailer(&recording);
        let error = mailer
            .send("ada@example.com", "Verify", "the link", None)
            .expect_err("the mail does not go out");
        assert_eq!(error.status, 500);
        assert!(error.message.contains("422"), "{}", error.message);
    }
}
