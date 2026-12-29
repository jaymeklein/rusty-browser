//! The proxy every revisit connection goes through (NOISE-20, ad-noise Q28). It resolves each
//! host once, refuses local names and addresses, and connects to the address it checked, so a
//! name that answers public first and local later cannot slip through (DNS rebinding). Chromium
//! sends HTTPS and WebSockets as `CONNECT`, plain HTTP in absolute form; loopback included,
//! because the revisit environment runs with `--proxy-bypass-list=<-loopback>`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use browser_core::noise;

/// At most this many connections at once; more are closed (design: Shell proxy.rs).
const MAX_CONNECTIONS: usize = 32;
/// The request line and headers are read up to this size.
const MAX_HEAD: usize = 16 * 1024;
/// A tunnel with nothing to read for this long is closed.
const IDLE: Duration = Duration::from_secs(60);

/// Which hosts and addresses the proxy lets through.
#[derive(Debug, Default)]
pub struct Policy {
    /// Names answered without the system resolver (tests point names at their own server).
    names: HashMap<String, IpAddr>,
    /// Addresses allowed although local (tests' own servers).
    allow: HashSet<SocketAddr>,
}

/// Why a connection was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The name or an address it resolves to is local (NOISE-08).
    Local,
    /// The name did not resolve.
    Unresolved,
}

impl Policy {
    /// The browser's policy: the system resolver, and no local address.
    pub fn public_only() -> Self {
        Self::default()
    }

    /// Also let `addr` through although local: the ad noise channel, which answers nothing
    /// without its secret token (NOISE-04).
    pub fn allowing(mut self, addr: SocketAddr) -> Self {
        self.allow.insert(addr);
        self
    }

    /// A policy for tests: `names` resolve to the given addresses, and the `allow` addresses
    /// pass although local. Everything else is checked as in the browser.
    pub fn for_tests(names: HashMap<String, IpAddr>, allow: HashSet<SocketAddr>) -> Self {
        Self { names, allow }
    }

    /// The address to connect to for `host:port`, checked (NOISE-20).
    pub fn resolve(&self, host: &str, port: u16) -> Result<SocketAddr, Refusal> {
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        let addrs: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
            vec![SocketAddr::new(ip, port)]
        } else if let Some(ip) = self.names.get(&host) {
            vec![SocketAddr::new(*ip, port)]
        } else {
            if noise::local_host(&host) {
                return Err(Refusal::Local);
            }
            (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|_| Refusal::Unresolved)?
                .collect()
        };
        let first = *addrs.first().ok_or(Refusal::Unresolved)?;
        if addrs.iter().all(|a| self.allow.contains(a)) {
            return Ok(first);
        }
        if noise::local_host(&host) || addrs.iter().any(|a| noise::local_ip(a.ip())) {
            return Err(Refusal::Local);
        }
        Ok(first)
    }
}

/// A running proxy on `127.0.0.1`. Dropping it stops accepting connections.
#[derive(Debug)]
pub struct Proxy {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Proxy {
    pub fn start(policy: Arc<Policy>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let open = Arc::new(AtomicUsize::new(0));
        std::thread::Builder::new()
            .name("revisit-proxy".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                        open.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let (policy, open) = (Arc::clone(&policy), Arc::clone(&open));
                    let spawned = std::thread::Builder::new()
                        .name("revisit-proxy-conn".into())
                        .spawn(move || {
                            serve(stream, &policy);
                            open.fetch_sub(1, Ordering::SeqCst);
                        });
                    if spawned.is_err() {
                        tracing::warn!("the revisit proxy could not start a connection");
                    }
                }
            })?;
        Ok(Self { port, stop })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Answer a client that is not let through, then close.
fn refuse(mut client: &TcpStream, status: &str) {
    let _ = write!(
        client,
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

/// One client connection: one request, or one tunnel.
fn serve(client: TcpStream, policy: &Policy) {
    let _ = client.set_read_timeout(Some(IDLE));
    let Ok(reader) = client.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut headers = Vec::new();
    let mut size = line.len();
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h).unwrap_or(0);
        size += n;
        if n == 0 || size > MAX_HEAD {
            return refuse(&client, "431 Request Header Fields Too Large");
        }
        if h.trim().is_empty() {
            break;
        }
        headers.push(h);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return refuse(&client, "400 Bad Request");
    };
    let connect = method.eq_ignore_ascii_case("CONNECT");
    let (host, port, path) = if connect {
        match split_host_port(target, 443) {
            Some((h, p)) => (h, p, String::new()),
            None => return refuse(&client, "400 Bad Request"),
        }
    } else {
        let Ok(url) = url::Url::parse(target) else {
            return refuse(&client, "400 Bad Request");
        };
        if !matches!(url.scheme(), "http" | "ws") {
            return refuse(&client, "400 Bad Request");
        }
        let Some(host) = url.host_str() else {
            return refuse(&client, "400 Bad Request");
        };
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        (host.to_owned(), url.port().unwrap_or(80), path)
    };
    // Page addresses are logged at debug level only (OBS-01).
    tracing::debug!("revisit proxy: {method} {host}:{port}");
    let addr = match policy.resolve(&host, port) {
        Ok(a) => a,
        Err(Refusal::Local) => {
            tracing::info!("revisit: refused a local address ({host})");
            return refuse(&client, "403 Forbidden");
        }
        Err(Refusal::Unresolved) => return refuse(&client, "502 Bad Gateway"),
    };
    let Ok(mut upstream) = TcpStream::connect_timeout(&addr, Duration::from_secs(20)) else {
        return refuse(&client, "502 Bad Gateway");
    };
    let _ = upstream.set_read_timeout(Some(IDLE));
    if connect {
        if (&client)
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .is_err()
        {
            return;
        }
    } else {
        // One request per connection: a later request on a kept-alive client connection could
        // name another host, so the server is asked to close after this one.
        let mut head = format!("{method} {path} HTTP/1.1\r\n");
        for h in &headers {
            let name = h
                .split(':')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if matches!(name.as_str(), "proxy-connection" | "proxy-authorization")
                || (name == "connection" && !h.to_ascii_lowercase().contains("upgrade"))
            {
                continue;
            }
            head.push_str(h);
        }
        if !headers
            .iter()
            .any(|h| h.to_ascii_lowercase().starts_with("connection:"))
        {
            head.push_str("Connection: close\r\n");
        }
        head.push_str("\r\n");
        if upstream.write_all(head.as_bytes()).is_err() {
            return;
        }
    }
    // Bytes the client sent after its head go first, then both ways until either side ends.
    let buffered = reader.buffer().to_vec();
    if !buffered.is_empty() && upstream.write_all(&buffered).is_err() {
        return;
    }
    let (Ok(mut down), Ok(mut back)) = (upstream.try_clone(), client.try_clone()) else {
        return;
    };
    let pipe = std::thread::spawn(move || {
        let _ = std::io::copy(&mut down, &mut back);
        let _ = back.shutdown(std::net::Shutdown::Write);
    });
    let mut from_client = reader.into_inner();
    let mut buf = [0u8; 16 * 1024];
    loop {
        match from_client.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if upstream.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = upstream.shutdown(std::net::Shutdown::Write);
    let _ = pipe.join();
}

/// `host:port` or `[v6]:port`, with `default` when no port is given.
fn split_host_port(target: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = target.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => default,
        };
        return Some((host.to_owned(), port));
    }
    match target.rsplit_once(':') {
        Some((h, p)) => Some((h.to_owned(), p.parse().ok()?)),
        None => Some((target.to_owned(), default)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_20_local_names_and_addresses_are_refused_and_public_ones_pass() {
        let p = Policy::public_only();
        for (host, port) in [
            ("127.0.0.1", 80),
            ("[::1]", 443),
            ("192.168.1.1", 80),
            ("10.0.0.8", 8080),
            ("localhost", 80),
            ("router.local", 80),
            ("[::ffff:192.168.0.1]", 80),
        ] {
            assert_eq!(p.resolve(host, port), Err(Refusal::Local), "{host}");
        }
        assert_eq!(
            p.resolve("8.8.8.8", 443),
            Ok("8.8.8.8:443".parse().expect("addr"))
        );
    }

    #[test]
    fn noise_20_a_test_name_resolves_to_its_address_and_only_allowed_ones_pass() {
        let server: SocketAddr = "127.0.0.1:4000".parse().expect("addr");
        let names = HashMap::from([
            ("page.test".to_owned(), server.ip()),
            ("rebind.test".to_owned(), server.ip()),
        ]);
        let p = Policy::for_tests(names, HashSet::from([server]));
        assert_eq!(p.resolve("page.test", 4000), Ok(server));
        assert_eq!(
            p.resolve("rebind.test", 4001),
            Err(Refusal::Local),
            "the same local host on another port is not allowed"
        );
        assert_eq!(p.resolve("127.0.0.1", 4001), Err(Refusal::Local));
    }

    #[test]
    fn noise_20_connect_targets_parse_with_and_without_a_port() {
        assert_eq!(
            split_host_port("a.example:8443", 443),
            Some(("a.example".into(), 8443))
        );
        assert_eq!(split_host_port("[::1]:5", 443), Some(("::1".into(), 5)));
        assert_eq!(
            split_host_port("a.example", 443),
            Some(("a.example".into(), 443))
        );
        assert_eq!(split_host_port("a.example:x", 443), None);
    }
}
