#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lightfield_client::{ClientConfig, LightfieldClient, SecretString};
use serde_json::{json, Value};

pub const TEST_SECRET: &str = "synthetic-secret-must-not-appear";

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("valid request JSON")
    }
}

pub enum Action {
    Reply {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
        declared_length: Option<usize>,
    },
    /// Exact HTTP bytes, including framing, for transport-level test cases.
    Wire(Vec<u8>),
    Disconnect,
    Delay(Duration, Box<Action>),
}

impl Action {
    pub fn json(value: Value) -> Self {
        Self::raw(200, value.to_string())
    }

    pub fn raw(status: u16, body: impl Into<String>) -> Self {
        Self::Reply {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.into(),
            declared_length: None,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        if let Self::Reply { headers, .. } = &mut self {
            headers.push((name.into(), value.into()));
        }
        self
    }

    /// Announce a longer body than the server actually sends, then close. This
    /// tests a transport failure after valid status/headers have arrived.
    pub fn truncated(mut self) -> Self {
        if let Self::Reply {
            body,
            declared_length,
            ..
        } = &mut self
        {
            *declared_length = Some(body.len() + 128);
        }
        self
    }
}

/// A real HTTP/1 server, deliberately outside the Tokio executor. Every accepted
/// request is retained before the configured reply, delay, or lost response.
pub struct Server {
    pub url: String,
    requests: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn new(actions: impl IntoIterator<Item = Action>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_requests = Arc::clone(&requests);
        let worker_stop = Arc::clone(&stop);
        let mut actions = actions.into_iter().collect::<VecDeque<_>>();
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_read_timeout(Some(Duration::from_millis(100)))
                            .unwrap();
                        stream
                            .set_write_timeout(Some(Duration::from_millis(100)))
                            .unwrap();
                        if let Some(request) = read_request(&mut stream, &worker_stop) {
                            worker_requests.lock().unwrap().push(request);
                            let action = actions.pop_front().unwrap_or_else(|| {
                                Action::raw(500, r#"{"error":{"type":"fixture_exhausted","message":"unexpected additional request"}}"#)
                            });
                            respond(&mut stream, action, &worker_stop);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("test server accept failed: {error}"),
                }
            }
        });
        Self {
            url,
            requests,
            stop,
            worker: Some(worker),
        }
    }

    pub fn client(&self) -> LightfieldClient {
        LightfieldClient::new(self.config(), SecretString::from(TEST_SECRET)).unwrap()
    }

    pub fn config(&self) -> ClientConfig {
        ClientConfig::for_test_server(&self.url).unwrap()
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    pub fn only_request(&self) -> Request {
        let requests = self.requests();
        assert_eq!(
            requests.len(),
            1,
            "expected exactly one actual HTTP request"
        );
        requests.into_iter().next().unwrap()
    }

    pub async fn wait_for_requests(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while self.requests().len() < count {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("client must reach local test server");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            worker.join().expect("local HTTP fixture thread failed");
        }
    }
}

pub(crate) fn read_request(stream: &mut TcpStream, stop: &AtomicBool) -> Option<Request> {
    let mut data = Vec::new();
    let started = Instant::now();
    let mut buffer = [0; 4096];
    loop {
        if stop.load(Ordering::SeqCst) || started.elapsed() > Duration::from_secs(5) {
            return None;
        }
        match stream.read(&mut buffer) {
            Ok(0) => return None,
            Ok(size) => data.extend_from_slice(&buffer[..size]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(_) => return None,
        }
        assert!(data.len() < 1_000_000, "fixture request exceeded limit");
        let Some(header_end) = data.windows(4).position(|bytes| bytes == b"\r\n\r\n") else {
            continue;
        };
        let header = std::str::from_utf8(&data[..header_end]).expect("HTTP headers");
        let mut lines = header.split("\r\n");
        let mut start = lines.next().unwrap().split_whitespace();
        let method = start.next().unwrap().to_owned();
        let path = start.next().unwrap().to_owned();
        let headers = lines
            .map(|line| {
                let (key, value) = line.split_once(':').expect("HTTP header separator");
                (key.to_ascii_lowercase(), value.trim().to_owned())
            })
            .collect::<BTreeMap<_, _>>();
        let length = headers
            .get("content-length")
            .map_or(0, |value| value.parse::<usize>().unwrap());
        if data.len() < header_end + 4 + length {
            continue;
        }
        return Some(Request {
            method,
            path,
            headers,
            body: data[header_end + 4..header_end + 4 + length].to_vec(),
        });
    }
}

pub(crate) fn respond(stream: &mut TcpStream, action: Action, stop: &AtomicBool) {
    match action {
        Action::Wire(bytes) => {
            let _ = stream.write_all(&bytes);
        }
        Action::Disconnect => {}
        Action::Delay(duration, next) => {
            let started = Instant::now();
            while started.elapsed() < duration {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            }
            respond(stream, *next, stop);
        }
        Action::Reply {
            status,
            headers,
            body,
            declared_length,
        } => {
            let mut response = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n",
                declared_length.unwrap_or(body.len())
            );
            for (name, value) in headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            response.push_str("\r\n");
            response.push_str(&body);
            // Clients are expected to disconnect in cancellation/timeout cases.
            let _ = stream.write_all(response.as_bytes());
        }
    }
}

pub fn record(id: &str) -> Value {
    json!({"id": id, "createdAt":"2026-01-01T00:00:00Z", "updatedAt":null, "httpLink":null,
        "fields": {"$name": {"valueType": "TEXT", "value": "Fixture"}}, "relationships": {}})
}

pub fn auth(active: bool) -> Value {
    json!({"active": active, "scopes": [], "subjectType": "user", "tokenType": "api_key"})
}

pub fn assert_headers(request: &Request) {
    assert_eq!(
        request.headers.get("authorization").unwrap(),
        &format!("Bearer {TEST_SECRET}")
    );
    assert_eq!(
        request.headers.get("lightfield-version").unwrap(),
        "2026-03-01"
    );
}
