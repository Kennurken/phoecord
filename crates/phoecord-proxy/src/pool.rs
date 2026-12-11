//! Kept-alive HTTPS connections to the real hosts, shared by every client connection.
//!
//! The client (Phoenix speaks HTTP/1.1 to the proxy) opens and drops connections to the proxy as
//! it likes; before this pool every one of them got its own connection to Discord, so the first
//! request on a new client connection (often a message send after a quiet minute) waited for a
//! TCP and a TLS handshake to Discord. Now:
//!
//! * connections to one host (and one `upstream` route) are kept here and reused by any client
//!   connection, a busy one (its answer still streaming) is skipped;
//! * a new client connection warms one up in the background ([`HostPool::warm`]) while the client
//!   is still in its TLS handshake with the proxy, so the request usually finds it ready;
//! * when Discord closes an idle connection and the host was used in the last
//!   [`KEEP_WARM_FOR`], a new one is opened at once, so the next send does not pay for it;
//! * a request that never left (the connection closed under it) is sent again on a fresh
//!   connection instead of failing with 502.

use crate::egress;
use crate::rest::Body;
use anyhow::{Context, Result};
use hyper::body::Incoming;
use hyper::client::conn::http1::SendRequest;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Connections kept per host; more are closed after their request.
const MAX_IDLE: usize = 8;
/// After a request, keep one connection open (re-opening it when Discord closes it) this long.
pub const KEEP_WARM_FOR: Duration = Duration::from_secs(10 * 60);
/// A connection that lived less than this is not replaced when it closes (no reconnect loop when
/// the far side closes every connection at once).
const MIN_LIFE_FOR_REWARM: Duration = Duration::from_secs(5);

/// How the connection of one request was found, for the timing log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conn {
    /// An open, idle connection.
    Reused,
    /// One opened in the background for this client connection (or kept warm).
    Warmed,
    /// Opened for this request: a TCP and a TLS handshake to the host.
    New,
}

impl Conn {
    pub fn as_str(self) -> &'static str {
        match self {
            Conn::Reused => "reused",
            Conn::Warmed => "warmed",
            Conn::New => "new",
        }
    }
}

/// What [`HostPool::send`] says about its request besides the answer.
#[derive(Clone, Copy, Debug)]
pub struct Sent {
    pub conn: Conn,
    /// Time spent getting the connection (waiting for a warm-up or a fresh handshake).
    pub connect: Duration,
    /// From handing the request over to the answer's head: the network and the host.
    pub wait: Duration,
    /// The request was sent again on a fresh connection.
    pub retried: bool,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    host: String,
    route: Option<egress::Upstream>,
}

/// Every [`HostPool`] of the proxy.
#[derive(Default)]
pub struct Pool {
    hosts: Mutex<HashMap<Key, Arc<HostPool>>>,
    /// Tests only: plain TCP to this address instead of TLS to the host.
    test: Mutex<Option<SocketAddr>>,
}

impl Pool {
    /// The pool of `host` through `route` (`None`: direct), made on first use.
    pub fn host(
        &self,
        host: &str,
        tls: &Arc<rustls::ClientConfig>,
        route: Option<egress::Upstream>,
    ) -> Arc<HostPool> {
        let key = Key {
            host: host.to_string(),
            route,
        };
        let test = *self.test.lock().unwrap();
        self.hosts
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_insert_with(|| {
                Arc::new(HostPool {
                    host: key.host,
                    route: key.route,
                    tls: tls.clone(),
                    test,
                    idle: Mutex::new(Vec::new()),
                    warming: AtomicBool::new(false),
                    warmed: Notify::new(),
                    last_used: Mutex::new(None),
                })
            })
            .clone()
    }

    /// Connect to a plain HTTP server on loopback instead of the real hosts. **Tests only.**
    pub fn set_test_target(&self, addr: Option<SocketAddr>) {
        *self.test.lock().unwrap() = addr;
        self.hosts.lock().unwrap().clear();
    }
}

/// The kept connections to one host.
pub struct HostPool {
    host: String,
    route: Option<egress::Upstream>,
    tls: Arc<rustls::ClientConfig>,
    test: Option<SocketAddr>,
    /// Open connections, the most recently used last. Some may be busy (an answer streaming).
    idle: Mutex<Vec<SendRequest<Body>>>,
    /// A connection is being opened in the background ([`HostPool::warm`]); it goes to `idle`.
    warming: AtomicBool,
    /// Woken when a background connect ends (well or not).
    warmed: Notify,
    last_used: Mutex<Option<Instant>>,
}

impl HostPool {
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Whether an open connection is ready for a request right now.
    fn has_ready(&self) -> bool {
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|s| !s.is_closed());
        idle.iter().any(SendRequest::is_ready)
    }

    /// The most recently used open connection that is ready for a request.
    fn take_ready(&self) -> Option<SendRequest<Body>> {
        let mut idle = self.idle.lock().unwrap();
        idle.retain(|s| !s.is_closed());
        let i = idle.iter().rposition(SendRequest::is_ready)?;
        Some(idle.remove(i))
    }

    /// Start opening a connection in the background unless one is ready or already opening.
    pub fn warm(self: &Arc<Self>) {
        if self.has_ready() || self.warming.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            match me.connect().await {
                Ok(mut s) => {
                    if s.ready().await.is_ok() {
                        me.checkin(s);
                    }
                }
                Err(e) => tracing::debug!("{}: warming a connection failed: {e:#}", me.host),
            }
            me.warming.store(false, Ordering::SeqCst);
            me.warmed.notify_waiters();
        });
    }

    /// Open a new connection. Its driver task re-warms the pool when the host closes it while
    /// the pool is in use.
    async fn connect(self: &Arc<Self>) -> Result<SendRequest<Body>> {
        let weak = Arc::downgrade(self);
        if let Some(addr) = self.test {
            let tcp = tokio::net::TcpStream::connect(addr).await?;
            tcp.set_nodelay(true).ok();
            return handshake(TokioIo::new(tcp), weak).await;
        }
        let tcp = egress::connect(self.route.as_ref(), &self.host, 443)
            .await
            .with_context(|| format!("connecting to {}", self.host))?;
        tcp.set_nodelay(true).ok();
        let name = ServerName::try_from(self.host.clone())?;
        let tls = tokio_rustls::TlsConnector::from(self.tls.clone())
            .connect(name, tcp)
            .await?;
        handshake(TokioIo::new(tls), weak).await
    }

    /// A connection for one request, and how it was found.
    async fn checkout(self: &Arc<Self>) -> Result<(SendRequest<Body>, Conn)> {
        // Registered before looking, so a warm-up that ends in between is not missed.
        let warmed = self.warmed.notified();
        tokio::pin!(warmed);
        warmed.as_mut().enable();
        if let Some(s) = self.take_ready() {
            return Ok((s, Conn::Reused));
        }
        if self.warming.load(Ordering::SeqCst) {
            warmed.await;
            if let Some(s) = self.take_ready() {
                return Ok((s, Conn::Warmed));
            }
        }
        let mut s = self.connect().await?;
        s.ready().await?;
        Ok((s, Conn::New))
    }

    /// Give a connection back after its request; it is reused once its answer has been read.
    fn checkin(&self, s: SendRequest<Body>) {
        if s.is_closed() {
            return;
        }
        let mut idle = self.idle.lock().unwrap();
        idle.push(s);
        if idle.len() > MAX_IDLE {
            // The oldest that is not busy goes; if all are busy, the oldest.
            let i = idle.iter().position(SendRequest::is_ready).unwrap_or(0);
            idle.remove(i);
        }
    }

    /// Send one request (origin-form URI, `Host` header set) and return the answer's head.
    pub async fn send(self: &Arc<Self>, req: Request<Body>) -> Result<(Response<Incoming>, Sent)> {
        *self.last_used.lock().unwrap() = Some(Instant::now());
        let started = Instant::now();
        let (mut s, conn) = self.checkout().await?;
        let connect = started.elapsed();
        let sent_at = Instant::now();
        match s.try_send_request(req).await {
            Ok(r) => {
                let wait = sent_at.elapsed();
                self.checkin(s);
                Ok((
                    r,
                    Sent {
                        conn,
                        connect,
                        wait,
                        retried: false,
                    },
                ))
            }
            Err(mut e) => {
                // Never written: the connection closed under it (an idle one the host had just
                // dropped). Safe to send again, even a POST.
                let Some(req) = e.take_message() else {
                    return Err(e.into_error().into());
                };
                tracing::debug!(
                    "{}: connection closed before the request went out; sending it again",
                    self.host
                );
                let again = Instant::now();
                let mut s = self.connect().await?;
                s.ready().await?;
                let connect = connect + again.elapsed();
                let sent_at = Instant::now();
                let r = s.send_request(req).await?;
                let wait = sent_at.elapsed();
                self.checkin(s);
                Ok((
                    r,
                    Sent {
                        conn: Conn::New,
                        connect,
                        wait,
                        retried: true,
                    },
                ))
            }
        }
    }

    /// Whether the pool was used recently enough to keep a connection warm.
    fn in_use(&self) -> bool {
        self.last_used
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() < KEEP_WARM_FOR)
    }

    /// One of this host's connections ended (closed by the host, mostly after idling).
    fn closed(self: &Arc<Self>, lived: Duration) {
        if lived >= MIN_LIFE_FOR_REWARM && self.in_use() {
            self.warm();
        }
    }
}

async fn handshake<T>(io: TokioIo<T>, pool: Weak<HostPool>) -> Result<SendRequest<Body>>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (sender, conn) = hyper::client::conn::http1::handshake(io).await?;
    let opened = Instant::now();
    tokio::spawn(async move {
        if let Err(e) = conn.await {
            tracing::debug!("upstream connection closed: {e}");
        }
        if let Some(p) = pool.upgrade() {
            p.closed(opened.elapsed());
        }
    });
    Ok(sender)
}
