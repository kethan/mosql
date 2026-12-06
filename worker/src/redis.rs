//! Redis, over a socket the host opens.
//!
//! The cache is optional, and when it is Redis the engine speaks RESP
//! itself: the protocol is small, it is a handful of commands, and
//! keeping it here means it can be tested without a Redis server — the
//! same argument the repository makes everywhere else about testing a
//! wire protocol against a mock rather than against the real thing.
//!
//! What the host provides is a socket and nothing else: connect, write
//! some bytes, read some bytes. The engine decides what those bytes
//! mean.
//!
//! # The commands
//!
//! | command | what it is for |
//! | --- | --- |
//! | `GET key` | read a cached session |
//! | `SET key value EX ttl` | remember one |
//! | `DEL key` | forget one |
//! | `SCAN cursor MATCH prefix*` | find every one under a prefix |
//!
//! `SCAN` rather than `KEYS`, because `KEYS` blocks the server for as
//! long as it takes to walk every key, and a cache that can stall the
//! database it sits in front of is not a cache.

use std::sync::Mutex;

use mosql::Value;
use mosql_core::driver::encoding::percent_decode;

use crate::bus::Bus;

/// A reply, as Redis sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// A simple string: `+OK`.
    Simple(String),
    /// An error: `-ERR something`.
    Error(String),
    /// A whole number: `:42`.
    Int(i64),
    /// A bulk string: `$5\r\nhello`. `None` is the null bulk string.
    Bulk(Option<Vec<u8>>),
    /// A list of replies.
    Array(Vec<Reply>),
}

impl Reply {
    /// The reply as text, if it is text.
    pub fn text(&self) -> Option<String> {
        match self {
            Reply::Simple(text) => Some(text.clone()),
            Reply::Bulk(Some(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    }

    /// The reply as a whole number, if it is one.
    pub fn int(&self) -> Option<i64> {
        match self {
            Reply::Int(number) => Some(*number),
            _ => None,
        }
    }
}

/// The state a connection keeps between commands.
#[derive(Debug, Default)]
struct State {
    /// Whether the socket is open.
    connected: bool,
    /// The bytes that have been read but not yet used.
    buffer: Vec<u8>,
}

/// A Redis client.
pub struct Redis {
    bus: Bus,
    host: String,
    port: u16,
    password: Option<String>,
    state: Mutex<State>,
}

impl Redis {
    /// A client for the Redis at `url`.
    ///
    /// The URL is `redis://[:password@]host[:port]`. The port defaults to
    /// 6379, which is the one Redis listens on.
    pub fn new(bus: Bus, url: &str) -> Result<Redis, String> {
        let (host, port, password) = parse_url(url)?;
        Ok(Redis {
            bus,
            host,
            port,
            password,
            state: Mutex::new(State::default()),
        })
    }

    /// The host this client talks to.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The port this client talks to.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Read a key.
    pub async fn get(&self, key: &str) -> Result<Option<String>, String> {
        let reply = self.command(&["GET", key]).await?;
        match reply {
            Reply::Bulk(None) => Ok(None),
            Reply::Bulk(Some(bytes)) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            other => Err(format!("redis answered a GET with {other:?}")),
        }
    }

    /// Write a key, with a lifetime in seconds.
    pub async fn set(&self, key: &str, value: &str, ttl_secs: u64) -> Result<(), String> {
        let ttl = ttl_secs.to_string();
        self.command(&["SET", key, value, "EX", &ttl]).await?;
        Ok(())
    }

    /// Remove a key.
    pub async fn del(&self, key: &str) -> Result<(), String> {
        self.command(&["DEL", key]).await?;
        Ok(())
    }

    /// Every key under a prefix.
    ///
    /// `SCAN` walks the keyspace in pieces, so the cursor goes round
    /// until it comes back to zero.
    pub async fn keys(&self, prefix: &str) -> Result<Vec<String>, String> {
        let pattern = format!("{prefix}*");
        let mut found = Vec::new();
        let mut cursor = "0".to_string();
        loop {
            let reply = self
                .command(&["SCAN", &cursor, "MATCH", &pattern, "COUNT", "256"])
                .await?;
            let Reply::Array(items) = reply else {
                return Err(format!("redis answered a SCAN with {reply:?}"));
            };
            let Some(next) = items.first().and_then(Reply::text) else {
                return Err("redis answered a SCAN with no cursor".to_string());
            };
            for item in items.iter().skip(1) {
                // The keys are in a list of their own, after the cursor.
                match item {
                    Reply::Array(keys) => {
                        for key in keys {
                            if let Some(key) = key.text() {
                                found.push(key);
                            }
                        }
                    }
                    other => {
                        if let Some(key) = other.text() {
                            found.push(key);
                        }
                    }
                }
            }
            // A cursor of zero means the walk is over.
            if next == "0" {
                return Ok(found);
            }
            cursor = next;
        }
    }

    /// Send a command, and read its reply.
    async fn command(&self, args: &[&str]) -> Result<Reply, String> {
        self.connect().await?;
        self.send(args).await
    }

    /// Open the socket, and say who we are.
    async fn connect(&self) -> Result<(), String> {
        {
            let state = self.state.lock().expect("redis");
            if state.connected {
                return Ok(());
            }
        }
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("socketConnect"));
        op.set("host", Value::str(&self.host));
        op.set("port", Value::Int(self.port as i64));
        let answer = self.bus.call(Value::Object(op)).await?;
        check(&answer)?;
        self.state.lock().expect("redis").connected = true;
        // A Redis that wants a password wants it before anything else.
        if let Some(password) = &self.password {
            let reply = self.send(&["AUTH", password]).await?;
            if let Reply::Error(message) = reply {
                self.state.lock().expect("redis").connected = false;
                return Err(format!("redis refused the password: {message}"));
            }
        }
        Ok(())
    }

    /// Write a command, and read the reply.
    async fn send(&self, args: &[&str]) -> Result<Reply, String> {
        let mut body = format!("*{}\r\n", args.len());
        for arg in args {
            body.push_str(&format!("${}\r\n{}\r\n", arg.len(), arg));
        }
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("socketWrite"));
        op.set("data", Value::str(body));
        let answer = self.bus.call(Value::Object(op)).await?;
        check(&answer)?;
        self.read_reply().await
    }

    /// Read one reply, asking for more bytes when the reply is not whole
    /// yet.
    async fn read_reply(&self) -> Result<Reply, String> {
        loop {
            let parsed = {
                let mut state = self.state.lock().expect("redis");
                let mut at = 0usize;
                take_reply(&state.buffer, &mut at).inspect(|_| {
                    state.buffer.drain(..at);
                })
            };
            match parsed {
                Some(Ok(reply)) => return Ok(reply),
                Some(Err(message)) => return Err(message),
                None => self.fill().await?,
            }
        }
    }

    /// Ask the host for more bytes.
    async fn fill(&self) -> Result<(), String> {
        let mut op = mosql::Object::new();
        op.set("kind", Value::str("socketRead"));
        let answer = self.bus.call(Value::Object(op)).await?;
        check(&answer)?;
        let data = answer.get("data").and_then(|v| v.as_str()).unwrap_or("");
        let eof = answer.get("eof").and_then(|v| v.as_bool()).unwrap_or(false);
        self.state
            .lock()
            .expect("redis")
            .buffer
            .extend_from_slice(data.as_bytes());
        if eof && data.is_empty() {
            return Err("redis closed the connection".to_string());
        }
        Ok(())
    }
}

/// Read the error out of an answer.
fn check(answer: &Value) -> Result<(), String> {
    if let Some(message) = answer.get("error").and_then(|v| v.as_str()) {
        return Err(message.to_string());
    }
    Ok(())
}

/// Take one reply from the front of the buffer.
///
/// `None` means the buffer does not hold the whole reply yet.
fn take_reply(buffer: &[u8], at: &mut usize) -> Option<Result<Reply, String>> {
    if *at >= buffer.len() {
        return None;
    }
    let tag = buffer[*at];
    *at += 1;
    match tag {
        b'+' | b'-' | b':' => {
            let line = take_line(buffer, at)?;
            let text = String::from_utf8_lossy(line).into_owned();
            Some(Ok(match tag {
                b'+' => Reply::Simple(text),
                b'-' => Reply::Error(text),
                _ => Reply::Int(text.trim().parse().unwrap_or(0)),
            }))
        }
        b'$' => {
            let line = take_line(buffer, at)?;
            let length: i64 = String::from_utf8_lossy(line).trim().parse().unwrap_or(-1);
            if length < 0 {
                // The null bulk string.
                return Some(Ok(Reply::Bulk(None)));
            }
            let length = length as usize;
            if buffer.len() < *at + length + 2 {
                // The bytes are not all here yet.
                *at -= 1;
                return None;
            }
            let bytes = buffer[*at..*at + length].to_vec();
            *at += length + 2;
            Some(Ok(Reply::Bulk(Some(bytes))))
        }
        b'*' => {
            let line = take_line(buffer, at)?;
            let count: i64 = String::from_utf8_lossy(line).trim().parse().unwrap_or(-1);
            if count < 0 {
                return Some(Ok(Reply::Array(Vec::new())));
            }
            let mut items = Vec::new();
            for _ in 0..count {
                match take_reply(buffer, at)? {
                    Ok(reply) => items.push(reply),
                    Err(message) => return Some(Err(message)),
                }
            }
            Some(Ok(Reply::Array(items)))
        }
        other => Some(Err(format!(
            "redis sent something this does not understand: {}",
            other as char
        ))),
    }
}

/// Take one line, without its line ending.
///
/// `None` means the line is not all here yet.
fn take_line<'a>(buffer: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let start = *at;
    let mut index = start;
    while index + 1 < buffer.len() {
        if buffer[index] == b'\r' && buffer[index + 1] == b'\n' {
            *at = index + 2;
            return Some(&buffer[start..index]);
        }
        index += 1;
    }
    None
}

/// Read a Redis URL: `redis://[:password@]host[:port]`.
fn parse_url(url: &str) -> Result<(String, u16, Option<String>), String> {
    let rest = url
        .strip_prefix("redis://")
        .or_else(|| url.strip_prefix("rediss://"))
        .ok_or("the redis URL does not start with redis://")?;
    let (credentials, host) = match rest.rsplit_once('@') {
        Some((credentials, host)) => (Some(credentials), host),
        None => (None, rest),
    };
    let password = match credentials {
        Some(credentials) => {
            let password = credentials
                .split_once(':')
                .map(|(_, password)| password)
                .unwrap_or("");
            if password.is_empty() {
                None
            } else {
                Some(
                    percent_decode(password)
                        .map_err(|e| format!("the redis password is not readable: {e}"))?,
                )
            }
        }
        None => None,
    };
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) => {
            let port: u16 = port
                .parse()
                .map_err(|_| "the redis URL has no port".to_string())?;
            (host.to_string(), port)
        }
        None => (host.to_string(), 6379),
    };
    if host.is_empty() {
        return Err("the redis URL has no host".to_string());
    }
    Ok((host, port, password))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Poll, Waker};

    /// The bytes of a reply, as Redis would send them.
    fn reply(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    #[test]
    fn a_simple_string_is_read() {
        let buffer = reply("+OK\r\n");
        let mut at = 0usize;
        let taken = take_reply(&buffer, &mut at).expect("whole");
        assert_eq!(taken.expect("no error"), Reply::Simple("OK".to_string()));
        assert_eq!(at, 5);
    }

    #[test]
    fn a_bulk_string_is_read() {
        let buffer = reply("$5\r\nhello\r\n");
        let mut at = 0usize;
        let taken = take_reply(&buffer, &mut at).expect("whole");
        assert_eq!(
            taken.expect("no error"),
            Reply::Bulk(Some(b"hello".to_vec()))
        );
    }

    #[test]
    fn the_null_bulk_string_is_read() {
        let buffer = reply("$-1\r\n");
        let mut at = 0usize;
        let taken = take_reply(&buffer, &mut at).expect("whole");
        assert_eq!(taken.expect("no error"), Reply::Bulk(None));
    }

    #[test]
    fn an_array_is_read() {
        let buffer = reply("*2\r\n$3\r\none\r\n$3\r\ntwo\r\n");
        let mut at = 0usize;
        let taken = take_reply(&buffer, &mut at).expect("whole");
        let Reply::Array(items) = taken.expect("no error") else {
            panic!("expected an array");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].text(), Some("one".to_string()));
        assert_eq!(items[1].text(), Some("two".to_string()));
    }

    #[test]
    fn a_reply_that_is_not_all_there_yet_is_not_taken() {
        let buffer = reply("$5\r\nhel");
        let mut at = 0usize;
        assert!(take_reply(&buffer, &mut at).is_none());
    }

    #[test]
    fn a_scan_answer_is_read() {
        let buffer = reply("*2\r\n$1\r\n0\r\n*2\r\n$4\r\nsess\r\n$6\r\nsess:a\r\n");
        let mut at = 0usize;
        let taken = take_reply(&buffer, &mut at).expect("whole");
        let Reply::Array(items) = taken.expect("no error") else {
            panic!("expected an array");
        };
        assert_eq!(items[0].text(), Some("0".to_string()));
        let Reply::Array(keys) = &items[1] else {
            panic!("expected an array of keys");
        };
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1].text(), Some("sess:a".to_string()));
    }

    #[test]
    fn a_url_is_read() {
        let (host, port, password) = parse_url("redis://:secret@cache.test:6380").expect("url");
        assert_eq!(host, "cache.test");
        assert_eq!(port, 6380);
        assert_eq!(password, Some("secret".to_string()));
    }

    #[test]
    fn a_url_without_a_port_uses_the_default_one() {
        let (host, port, password) = parse_url("redis://cache.test").expect("url");
        assert_eq!(host, "cache.test");
        assert_eq!(port, 6379);
        assert_eq!(password, None);
    }

    /// A Redis that answers from a table, the way the host would.
    struct FakeRedis {
        entries: Vec<(String, String)>,
        /// The commands it was asked, in order.
        asked: Vec<String>,
    }

    impl FakeRedis {
        fn new() -> FakeRedis {
            FakeRedis {
                entries: Vec::new(),
                asked: Vec::new(),
            }
        }

        /// The reply to a command.
        fn reply(&mut self, command: &str) -> String {
            let args = arguments(command);
            self.asked.push(args.join(" "));
            match args.first().map(String::as_str) {
                Some("AUTH") => "+OK\r\n".to_string(),
                Some("GET") => {
                    let key = args.get(1).cloned().unwrap_or_default();
                    match self.entries.iter().find(|(k, _)| *k == key) {
                        Some((_, value)) => format!("${}\r\n{}\r\n", value.len(), value),
                        None => "$-1\r\n".to_string(),
                    }
                }
                Some("SET") => {
                    let key = args.get(1).cloned().unwrap_or_default();
                    let value = args.get(2).cloned().unwrap_or_default();
                    self.entries.retain(|(k, _)| *k != key);
                    self.entries.push((key, value));
                    "+OK\r\n".to_string()
                }
                Some("DEL") => {
                    let key = args.get(1).cloned().unwrap_or_default();
                    let before = self.entries.len();
                    self.entries.retain(|(k, _)| *k != key);
                    format!(":{}\r\n", before - self.entries.len())
                }
                Some("SCAN") => {
                    // The cursor, then the keys.
                    let cursor = args.get(1).cloned().unwrap_or_default();
                    let pattern = args.get(3).cloned().unwrap_or_default();
                    let wanted = pattern.trim_end_matches('*');
                    let keys: Vec<String> = self
                        .entries
                        .iter()
                        .filter(|(key, _)| key.starts_with(wanted))
                        .map(|(key, _)| key.clone())
                        .collect();
                    let mut reply = format!("*2\r\n${}\r\n{}\r\n", cursor.len(), cursor);
                    reply.push_str(&format!("*{}\r\n", keys.len()));
                    for key in keys {
                        reply.push_str(&format!("${}\r\n{}\r\n", key.len(), key));
                    }
                    reply
                }
                other => format!("-ERR unknown command {}\r\n", other.unwrap_or("")),
            }
        }
    }

    /// The arguments of a command, as the client wrote them.
    ///
    /// The client writes a command the way Redis reads it: a count, then
    /// that many bulk strings.
    fn arguments(command: &str) -> Vec<String> {
        let mut parts = command.split("\r\n");
        let count = parts
            .next()
            .unwrap_or("")
            .trim_start_matches('*')
            .parse::<usize>()
            .unwrap_or(0);
        let mut args = Vec::new();
        for _ in 0..count {
            let header = parts.next().unwrap_or("");
            let length = header.trim_start_matches('$').parse::<usize>().unwrap_or(0);
            let body = parts.next().unwrap_or("");
            args.push(body[..length.min(body.len())].to_string());
        }
        args
    }

    /// Run a future to the end, answering the questions it asks.
    fn run<F: std::future::Future>(
        future: F,
        bus: &Bus,
        fake: &mut FakeRedis,
        pending: &mut String,
    ) -> F::Output {
        let mut future = Box::pin(future);
        let mut cx = Context::from_waker(Waker::noop());
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(value) => return value,
                Poll::Pending => {
                    let op = bus.take_asked().expect("a question");
                    let kind = op.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                    let mut answer = mosql::Object::new();
                    match kind {
                        "socketConnect" => {}
                        "socketWrite" => {
                            let data = op.get("data").and_then(|v| v.as_str()).unwrap_or("");
                            *pending = fake.reply(data);
                        }
                        "socketRead" => {
                            answer.set("data", Value::str(std::mem::take(pending)));
                            answer.set("eof", Value::Bool(false));
                        }
                        other => {
                            answer.set("error", Value::str(format!("unknown: {other}")));
                        }
                    }
                    bus.deliver(Value::Object(answer)).expect("deliver");
                }
            }
        }
    }

    #[test]
    fn a_value_is_written_and_read_back() {
        let bus = Bus::new();
        let redis = Redis::new(bus.clone(), "redis://:secret@cache.test:6379").expect("redis");
        let mut fake = FakeRedis::new();
        let mut pending = String::new();

        run(
            redis.set("sess:1", "hello", 60),
            &bus,
            &mut fake,
            &mut pending,
        )
        .expect("set");
        let read = run(redis.get("sess:1"), &bus, &mut fake, &mut pending).expect("get");
        assert_eq!(read, Some("hello".to_string()));
        // The password is sent before anything else.
        assert_eq!(fake.asked[0], "AUTH secret");
        assert_eq!(fake.asked[1], "SET sess:1 hello EX 60");
    }

    #[test]
    fn a_key_that_is_not_there_reads_back_as_nothing() {
        let bus = Bus::new();
        let redis = Redis::new(bus.clone(), "redis://cache.test:6379").expect("redis");
        let mut fake = FakeRedis::new();
        let mut pending = String::new();
        let read = run(redis.get("sess:1"), &bus, &mut fake, &mut pending).expect("get");
        assert_eq!(read, None);
    }

    #[test]
    fn a_key_is_forgotten() {
        let bus = Bus::new();
        let redis = Redis::new(bus.clone(), "redis://cache.test:6379").expect("redis");
        let mut fake = FakeRedis::new();
        let mut pending = String::new();
        run(
            redis.set("sess:1", "hello", 60),
            &bus,
            &mut fake,
            &mut pending,
        )
        .expect("set");
        run(redis.del("sess:1"), &bus, &mut fake, &mut pending).expect("del");
        let read = run(redis.get("sess:1"), &bus, &mut fake, &mut pending).expect("get");
        assert_eq!(read, None);
    }

    #[test]
    fn the_keys_under_a_prefix_are_found() {
        let bus = Bus::new();
        let redis = Redis::new(bus.clone(), "redis://cache.test:6379").expect("redis");
        let mut fake = FakeRedis::new();
        let mut pending = String::new();
        run(redis.set("sess:1", "a", 60), &bus, &mut fake, &mut pending).expect("set");
        run(redis.set("sess:2", "b", 60), &bus, &mut fake, &mut pending).expect("set");
        run(redis.set("other:1", "c", 60), &bus, &mut fake, &mut pending).expect("set");
        let keys = run(redis.keys("sess:"), &bus, &mut fake, &mut pending).expect("keys");
        assert_eq!(keys.len(), 2);
        assert!(keys.contains(&"sess:1".to_string()));
        assert!(keys.contains(&"sess:2".to_string()));
    }
}
