//! A proxy between a test's connections and the server that records what
//! each client sends, so a test holds what a transaction sends, and in how
//! many round trips, to what the wire carried.
//!
//! It reads the protocol's framing alone: the startup packet, then each
//! message's type byte and length. A *flight* is a run of messages a client
//! sent while it had no request outstanding: one begins with the first
//! message after the server's `ReadyForQuery` has answered every `Query` and
//! `Sync` before it, so the flights are the round trips the client waited
//! on. The proxy speaks plaintext only: a client it relays must not ask for
//! TLS.

use std::sync::{Arc, Mutex, PoisonError};

use bytes::BytesMut;
use pgorm::{Config, SslMode};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

/// A message a client sent, as a test reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// A simple `Query`, by its text.
    Query(String),
    /// A `Parse`, by its statement's text.
    Parse(String),
    Bind,
    Execute,
    Sync,
    /// Any other message, by its type byte.
    Other(u8),
}

#[derive(Debug, Default)]
struct Log {
    sent: Vec<Sent>,
    flights: usize,
    outstanding: usize,
    in_flight: bool,
}

/// What a client sent between two [`WireTap::take`]s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    /// Every message, in order.
    pub sent: Vec<Sent>,
    /// The round trips they took.
    pub flights: usize,
}

impl Recorded {
    /// The statements' texts alone, a simple query's and a `Parse`'s.
    pub fn statements(&self) -> Vec<&str> {
        self.sent
            .iter()
            .filter_map(|sent| match sent {
                Sent::Query(text) | Sent::Parse(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// The proxy, listening on `127.0.0.1` until it is dropped.
#[derive(Debug)]
pub struct WireTap {
    port: u16,
    log: Arc<Mutex<Log>>,
    task: JoinHandle<()>,
}

impl Drop for WireTap {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl WireTap {
    /// A proxy to the server `config` names, its first host and port.
    pub async fn start(config: &Config) -> Self {
        let host = match config.get_hosts().first() {
            Some(pgorm::Host::Tcp(host)) => host.clone(),
            other => panic!("the wire tap relays to a TCP host, not {other:?}"),
        };
        let port = config.get_ports().first().copied().unwrap_or(5432);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the wire tap binds a local port");
        let local = listener.local_addr().expect("the tap's address").port();
        let log = Arc::new(Mutex::new(Log::default()));
        let shared = log.clone();
        let task = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                if let Ok(server) = TcpStream::connect((host.as_str(), port)).await {
                    tokio::spawn(relay(client, server, shared.clone()));
                }
            }
        });
        Self {
            port: local,
            log,
            task,
        }
    }

    /// `config` reaching its server through this proxy, in plaintext.
    pub fn config(&self, config: &Config) -> Config {
        let mut tapped = Config::new();
        tapped
            .host("127.0.0.1")
            .port(self.port)
            .ssl_mode(SslMode::Disable);
        if let Some(user) = config.get_user() {
            tapped.user(user);
        }
        if let Some(password) = config.get_password() {
            tapped.password(password);
        }
        if let Some(dbname) = config.get_dbname() {
            tapped.dbname(dbname);
        }
        tapped
    }

    /// What was sent since the last take, the log then emptied.
    pub fn take(&self) -> Recorded {
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        Recorded {
            sent: std::mem::take(&mut log.sent),
            flights: std::mem::take(&mut log.flights),
        }
    }
}

fn length(header: &[u8]) -> usize {
    u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize
}

fn text(body: &[u8]) -> String {
    let end = body
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(body.len());
    String::from_utf8_lossy(&body[..end]).into_owned()
}

/// Record a client's message, the first since the server answered every
/// request before it opening a flight.
fn record(log: &Mutex<Log>, message: &[u8]) {
    let body = &message[5..];
    let sent = match message[0] {
        b'Q' => Sent::Query(text(body)),
        b'P' => {
            let name = body.iter().position(|&byte| byte == 0).unwrap_or(0);
            Sent::Parse(text(&body[name + 1..]))
        }
        b'B' => Sent::Bind,
        b'E' => Sent::Execute,
        b'S' => Sent::Sync,
        other => Sent::Other(other),
    };
    let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
    if !log.in_flight {
        log.flights += 1;
        log.in_flight = true;
    }
    if matches!(sent, Sent::Query(_) | Sent::Sync) {
        log.outstanding += 1;
    }
    log.sent.push(sent);
}

async fn relay(client: TcpStream, server: TcpStream, log: Arc<Mutex<Log>>) {
    let (mut client_read, mut client_write) = client.into_split();
    let (mut server_read, mut server_write) = server.into_split();
    let ready = Arc::new(Mutex::new(false));
    let started = ready.clone();
    let recording = log.clone();
    let upstream = async move {
        let mut buf = BytesMut::new();
        let mut startup = true;
        loop {
            if client_read.read_buf(&mut buf).await.unwrap_or(0) == 0 {
                return;
            }
            let mut out = BytesMut::new();
            loop {
                if startup {
                    if buf.len() < 4 || buf.len() < length(&buf[..4]) {
                        break;
                    }
                    let packet = buf.split_to(length(&buf[..4]));
                    out.extend_from_slice(&packet);
                    startup = false;
                    continue;
                }
                if buf.len() < 5 || buf.len() <= length(&buf[1..5]) {
                    break;
                }
                let message = buf.split_to(length(&buf[1..5]) + 1);
                if *started.lock().unwrap_or_else(PoisonError::into_inner) {
                    record(&recording, &message);
                }
                out.extend_from_slice(&message);
            }
            if !out.is_empty() && server_write.write_all(&out).await.is_err() {
                return;
            }
        }
    };
    let downstream = async move {
        let mut buf = BytesMut::new();
        loop {
            if server_read.read_buf(&mut buf).await.unwrap_or(0) == 0 {
                return;
            }
            let mut out = BytesMut::new();
            while buf.len() >= 5 && buf.len() > length(&buf[1..5]) {
                let message = buf.split_to(length(&buf[1..5]) + 1);
                // A client is given a failed statement's error as its
                // ErrorResponse arrives, ahead of the ReadyForQuery that
                // follows it, so a request it sends in answer starts a
                // flight of its own though that ReadyForQuery is still to
                // come; the request it answers stays outstanding until then.
                if message[0] == b'E' && *ready.lock().unwrap_or_else(PoisonError::into_inner) {
                    log.lock().unwrap_or_else(PoisonError::into_inner).in_flight = false;
                }
                if message[0] == b'Z' {
                    let mut started = ready.lock().unwrap_or_else(PoisonError::into_inner);
                    if *started {
                        let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
                        log.outstanding = log.outstanding.saturating_sub(1);
                        if log.outstanding == 0 {
                            log.in_flight = false;
                        }
                    }
                    *started = true;
                }
                out.extend_from_slice(&message);
            }
            if client_write.write_all(&out).await.is_err() {
                return;
            }
        }
    };
    tokio::join!(upstream, downstream);
}
