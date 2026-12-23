//! Local HTTP proxy that keeps headless Chrome on public addresses.
//!
//! Chrome resolves names itself. Without this proxy a crawled page could use DNS, a redirect, an
//! iframe or `fetch` to open a private address. In a public crawl Chrome sends every request here.
//! The proxy resolves the host, rejects it when one address is not public, and connects to exactly
//! the address it checked. A second DNS answer cannot change the target.
//!
//! One proxy serves one page render. The render timeout is the upper limit for every connection.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use url::{Position, Url};

use crate::net_guard::NetworkGuard;

const MAX_HEAD_BYTES: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 128;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Limit for one address. A host with several addresses gets one try for each.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(50);

const BAD_REQUEST: &str = "400 Bad Request";
const FORBIDDEN: &str = "403 Forbidden";
const HEAD_TOO_LARGE: &str = "431 Request Header Fields Too Large";
const BAD_GATEWAY: &str = "502 Bad Gateway";

/// Headers that are only for one connection. The proxy never passes them on.
const CONNECTION_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authorization",
    "proxy-connection",
    "upgrade",
];

/// Part of every error page of this proxy. Chrome shows such a page like a normal page, so the
/// renderer looks for this text to know that the real page did not load.
pub(crate) const ERROR_PAGE_MARKER: &str = "id=\"ag-crawl-proxy-error\"";

/// A running proxy. A drop closes the port and every open connection.
pub(crate) struct ChromeProxy {
    addr: SocketAddr,
    accept_task: JoinHandle<()>,
}

impl ChromeProxy {
    /// Listen on a free loopback port. Only public addresses pass, for any start URL of `guard`.
    pub(crate) async fn start(guard: NetworkGuard) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        Ok(Self {
            addr,
            accept_task: tokio::spawn(accept_connections(listener, guard)),
        })
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for ChromeProxy {
    fn drop(&mut self) {
        // The task owns the listener and the `JoinSet`, so this also aborts all connections.
        self.accept_task.abort();
    }
}

async fn accept_connections(listener: TcpListener, guard: NetworkGuard) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = connections.join_next() => {}
            accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => match accepted {
                Ok((client, _)) => {
                    connections.spawn(serve(client, guard.clone()));
                }
                // For example too many open files. Do not spin until some of them are closed.
                Err(_) => tokio::time::sleep(ACCEPT_RETRY_DELAY).await,
            }
        }
    }
}

/// Serve the one request of a connection.
async fn serve(mut client: TcpStream, guard: NetworkGuard) {
    let _ = client.set_nodelay(true);
    let mut buffer = Vec::new();
    let opened = match timeout(HEAD_TIMEOUT, read_head(&mut client, &mut buffer)).await {
        Ok(Ok(head)) => open(&head, &guard).await,
        Ok(Err(err)) if err.kind() == io::ErrorKind::InvalidData => Err(HEAD_TOO_LARGE),
        // Chrome opens spare connections and closes them without a request.
        Ok(Err(_)) | Err(_) => return,
    };
    // An error below means that one side closed the connection. Nobody is left to tell.
    let _ = match opened {
        Ok((Request::Tunnel, upstream)) => tunnel(client, upstream, &buffer).await,
        Ok((Request::Http { head }, upstream)) => {
            forward(client, upstream, &[head, buffer].concat()).await
        }
        Err(status) => client.write_all(&error_response(status)).await,
    };
}

/// Parse the request and connect to its target. The error is the HTTP status for Chrome.
async fn open(head: &[u8], guard: &NetworkGuard) -> Result<(Request, TcpStream), &'static str> {
    let (target, request) = parse_request(head).ok_or(BAD_REQUEST)?;
    let addrs = match timeout(LOOKUP_TIMEOUT, guard.resolve_public(&target)).await {
        Ok(Ok(addrs)) => addrs,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!(
                host = target.host_str(),
                "Chrome may not open this host: it is private or has no address"
            );
            return Err(FORBIDDEN);
        }
    };
    for addr in addrs {
        if let Ok(Ok(upstream)) = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            let _ = upstream.set_nodelay(true);
            return Ok((request, upstream));
        }
    }
    Err(BAD_GATEWAY)
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    /// `CONNECT host:port`, used for HTTPS and WebSockets.
    Tunnel,
    /// `GET http://host/path`, with the head rewritten for the target server.
    Http { head: Vec<u8> },
}

/// Read the target and the request. The proxy checks and opens the same parsed URL, so both steps
/// always agree about the host.
fn parse_request(head: &[u8]) -> Option<(Url, Request)> {
    let (line, headers) = split_first_line(head);
    let mut parts = std::str::from_utf8(line).ok()?.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !version.starts_with("HTTP/1.") {
        return None;
    }
    if method == "CONNECT" {
        let url = Url::parse(&format!("https://{target}")).ok()?;
        let has_only_host_and_port =
            url[..Position::BeforeHost] == *"https://" && url[Position::BeforePath..] == *"/";
        return has_only_host_and_port.then_some((url, Request::Tunnel));
    }
    let url = Url::parse(target).ok().filter(|u| u.scheme() == "http")?;
    let path = &url[Position::BeforePath..Position::AfterQuery];
    let head = close_after_message(format!("{method} {path} {version}").as_bytes(), headers);
    Some((url, Request::Http { head }))
}

/// Split a head into its first line, without the line end, and the other lines.
fn split_first_line(head: &[u8]) -> (&[u8], &[u8]) {
    let end = head
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(head.len().saturating_sub(1));
    let (line, rest) = head.split_at((end + 1).min(head.len()));
    (line.trim_ascii_end(), rest)
}

/// Build a message head that says `Connection: close`.
///
/// Every request needs its own check, so no side may send a second one on the same connection.
fn close_after_message(first_line: &[u8], headers: &[u8]) -> Vec<u8> {
    let mut head = [first_line, b"\r\n"].concat();
    for line in headers.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let name = line.split(|b| *b == b':').next().unwrap_or(line);
        let is_connection_header = CONNECTION_HEADERS
            .iter()
            .any(|h| name.trim_ascii().eq_ignore_ascii_case(h.as_bytes()));
        if !line.is_empty() && !is_connection_header {
            head.extend_from_slice(line);
            head.extend_from_slice(b"\r\n");
        }
    }
    head.extend_from_slice(b"Connection: close\r\n\r\n");
    head
}

/// Read one message head. Bytes after the head stay in `buffer`.
///
/// Fails with `InvalidData` when the head is larger than [`MAX_HEAD_BYTES`].
async fn read_head(
    stream: &mut (impl AsyncRead + Unpin),
    buffer: &mut Vec<u8>,
) -> io::Result<Vec<u8>> {
    let mut searched = 0;
    loop {
        if let Some(len) = head_len(&buffer[searched..]) {
            let rest = buffer.split_off(searched + len);
            return Ok(std::mem::replace(buffer, rest));
        }
        // The end mark has up to three bytes, so it can start in the last two.
        searched = buffer.len().saturating_sub(2);
        let space = MAX_HEAD_BYTES.saturating_sub(buffer.len());
        if space == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut chunk = [0u8; 4096];
        let limit = chunk.len().min(space);
        match stream.read(&mut chunk[..limit]).await? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => buffer.extend_from_slice(&chunk[..n]),
        }
    }
}

/// Length up to and including the empty line. Some servers end lines with `\n` only.
fn head_len(bytes: &[u8]) -> Option<usize> {
    (0..bytes.len()).find_map(|i| match &bytes[i..] {
        [b'\n', b'\n', ..] => Some(i + 2),
        [b'\n', b'\r', b'\n', ..] => Some(i + 3),
        _ => None,
    })
}

async fn tunnel(mut client: TcpStream, mut upstream: TcpStream, early: &[u8]) -> io::Result<()> {
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    upstream.write_all(early).await?;
    copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

/// Send one plain HTTP request and relay the answer. `request` is the head and the first part of
/// the body.
async fn forward(mut client: TcpStream, mut upstream: TcpStream, request: &[u8]) -> io::Result<()> {
    let (mut from_client, mut to_client) = client.split();
    let (mut from_upstream, mut to_upstream) = upstream.split();
    let upload = async {
        to_upstream.write_all(request).await?;
        copy(&mut from_client, &mut to_upstream).await
    };
    let mut download = std::pin::pin!(relay_response(&mut from_upstream, &mut to_client));
    tokio::select! {
        result = &mut download => result,
        sent = upload => match sent {
            // Chrome closes both directions at once, so it no longer waits for the answer.
            Ok(_) => Ok(()),
            // The server can answer before it has read the whole body.
            Err(_) => download.await,
        }
    }
}

async fn relay_response(
    upstream: &mut (impl AsyncRead + Unpin),
    client: &mut (impl AsyncWrite + Unpin),
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let head = loop {
        let Ok(head) = read_head(upstream, &mut buffer).await else {
            return client.write_all(&error_response(BAD_GATEWAY)).await;
        };
        // Skip interim answers such as `103 Early Hints`. The real answer follows.
        if !split_first_line(&head).0.starts_with(b"HTTP/1.1 1") {
            break head;
        }
    };
    let (line, headers) = split_first_line(&head);
    client
        .write_all(&close_after_message(line, headers))
        .await?;
    client.write_all(&buffer).await?;
    copy(upstream, client).await?;
    client.shutdown().await
}

fn error_response(status: &str) -> Vec<u8> {
    let body = format!("<!doctype html><title>{status}</title><p {ERROR_PAGE_MARKER}>{status}</p>");
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use super::*;
    use crate::net_guard::is_public_ip;

    const DNS: &[(&str, &str)] = &[
        ("public.test", "127.0.0.1"),
        ("rebind.test", "127.0.0.2"),
        ("mixed.test", "127.0.0.1"),
        ("mixed.test", "10.0.0.5"),
        ("metadata.test", "169.254.169.254"),
    ];

    /// Treat the loopback test server as a public site. All other ranges keep their real class.
    fn loopback_is_public(ip: IpAddr) -> bool {
        ip == IpAddr::from([127, 0, 0, 1]) || is_public_ip(ip)
    }

    async fn proxy(is_public: fn(IpAddr) -> bool) -> ChromeProxy {
        let guard = NetworkGuard::for_test("https://site.test/", DNS, is_public);
        ChromeProxy::start(guard).await.expect("proxy")
    }

    async fn local_server() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        (listener, port)
    }

    /// Send raw bytes to the proxy and read until it closes the connection.
    async fn send(proxy: &ChromeProxy, request: &str) -> String {
        let mut client = TcpStream::connect(proxy.addr()).await.expect("connect");
        client.write_all(request.as_bytes()).await.expect("send");
        let mut answer = Vec::new();
        let _ = client.read_to_end(&mut answer).await;
        String::from_utf8_lossy(&answer).into_owned()
    }

    async fn assert_no_connection(server: &TcpListener) {
        let accepted = timeout(Duration::from_millis(50), server.accept()).await;
        assert!(accepted.is_err(), "the server must not see a connection");
    }

    #[tokio::test]
    async fn rejects_private_addresses_and_local_names() {
        let (server, port) = local_server().await;
        let proxy = proxy(is_public_ip).await;
        let own_port = proxy.addr().port();
        for host in [
            format!("127.0.0.1:{port}"),
            format!("127.0.0.1:{own_port}"),
            format!("127.1:{port}"),
            format!("2130706433:{port}"),
            format!("[::1]:{port}"),
            format!("[::ffff:127.0.0.1]:{port}"),
            format!("localhost:{port}"),
            format!("LOCALHOST.:{port}"),
            format!("app.localhost:{port}"),
            // DNS sends these names to a private address, or to none at all.
            format!("public.test:{port}"),
            format!("rebind.test:{port}"),
            format!("unknown.test:{port}"),
            "metadata.test:80".to_owned(),
            "169.254.169.254:80".to_owned(),
            "10.0.0.1:443".to_owned(),
        ] {
            for request in [
                format!("CONNECT {host} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
                format!("GET http://{host}/ HTTP/1.1\r\nHost: {host}\r\n\r\n"),
                // The `Host` header never decides about the target.
                format!("GET http://{host}/ HTTP/1.1\r\nHost: example.com\r\n\r\n"),
            ] {
                let answer = send(&proxy, &request).await;
                assert!(answer.starts_with("HTTP/1.1 403 "), "{request}{answer}");
                assert!(answer.contains(ERROR_PAGE_MARKER));
            }
        }
        assert_no_connection(&server).await;
    }

    #[tokio::test]
    async fn one_private_address_rejects_the_whole_dns_answer() {
        let (server, port) = local_server().await;
        let proxy = proxy(loopback_is_public).await;
        let answer = send(
            &proxy,
            &format!("CONNECT mixed.test:{port} HTTP/1.1\r\n\r\n"),
        )
        .await;
        assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
        assert_no_connection(&server).await;
    }

    #[tokio::test]
    async fn connect_opens_a_tunnel_in_both_directions() {
        let (server, port) = local_server().await;
        let proxy = proxy(loopback_is_public).await;
        let echo = tokio::spawn(async move {
            let (mut sock, _) = server.accept().await.expect("accept");
            let (mut read, mut write) = sock.split();
            copy(&mut read, &mut write).await.expect("echo")
        });

        let mut client = TcpStream::connect(proxy.addr()).await.expect("connect");
        // The first tunnel bytes arrive together with the request.
        client
            .write_all(
                format!("CONNECT public.test:{port} HTTP/1.1\r\nHost: x\r\n\r\nfirst ").as_bytes(),
            )
            .await
            .expect("send");
        let mut buffer = Vec::new();
        let head = read_head(&mut client, &mut buffer).await.expect("head");
        assert!(head.starts_with(b"HTTP/1.1 200 "));
        client.write_all(b"\x16\x03\x00second").await.expect("send");
        client.shutdown().await.expect("shutdown");
        client.read_to_end(&mut buffer).await.expect("echoed");
        assert_eq!(buffer, b"first \x16\x03\x00second");
        assert_eq!(echo.await.expect("join"), 15);
    }

    #[tokio::test]
    async fn plain_http_request_reaches_the_server_in_origin_form() {
        let (server, port) = local_server().await;
        let proxy = proxy(loopback_is_public).await;
        let upstream = tokio::spawn(async move {
            let (mut sock, _) = server.accept().await.expect("accept");
            let mut body = Vec::new();
            let head = read_head(&mut sock, &mut body).await.expect("head");
            while body.len() < 10 {
                sock.read_buf(&mut body).await.expect("body");
            }
            sock.write_all(
                b"HTTP/1.1 103 Early Hints\r\nLink: </a.css>\r\n\r\n\
                  HTTP/1.1 201 Created\nX-Answer: G\xE4te\nConnection: keep-alive\n\
                  Keep-Alive: timeout=5\nContent-Length: 4\n\ndone",
            )
            .await
            .expect("answer");
            (String::from_utf8(head).expect("utf8"), body)
        });

        let mut client = TcpStream::connect(proxy.addr()).await.expect("connect");
        client
            .write_all(
                format!(
                    "POST http://public.test:{port}/a%20b?q=1&r=/x HTTP/1.1\r\n\
                     Host: public.test:{port}\r\nProxy-Connection: keep-alive\r\n\
                     Proxy-Authorization: Basic eA==\r\nAccept: */*\r\nContent-Length: 10\r\n\r\n01234"
                )
                .as_bytes(),
            )
            .await
            .expect("send");
        tokio::time::sleep(Duration::from_millis(20)).await;
        client.write_all(b"56789").await.expect("send");
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).await.expect("answer");

        let (head, body) = upstream.await.expect("join");
        assert_eq!(
            head,
            format!(
                "POST /a%20b?q=1&r=/x HTTP/1.1\r\nHost: public.test:{port}\r\nAccept: */*\r\n\
                 Content-Length: 10\r\nConnection: close\r\n\r\n"
            )
        );
        assert_eq!(body, b"0123456789");
        assert_eq!(
            answer,
            b"HTTP/1.1 201 Created\r\nX-Answer: G\xE4te\r\nContent-Length: 4\r\n\
              Connection: close\r\n\r\ndone"
        );
    }

    #[tokio::test]
    async fn broken_requests_and_servers_get_an_error_answer() {
        let proxy = proxy(loopback_is_public).await;
        for request in [
            "GET / HTTP/1.1\r\nHost: public.test\r\n\r\n",
            "GET https://public.test/ HTTP/1.1\r\n\r\n",
            "GET file:///etc/passwd HTTP/1.1\r\n\r\n",
            "GET http://public.test/ HTTP/2\r\n\r\n",
            "GET http://public.test/ x HTTP/1.1\r\n\r\n",
            "CONNECT user@public.test:443 HTTP/1.1\r\n\r\n",
            "CONNECT public.test:443/path HTTP/1.1\r\n\r\n",
            "CONNECT public.test:99999 HTTP/1.1\r\n\r\n",
            "hello\r\n\r\n",
            "\n\n",
        ] {
            let answer = send(&proxy, request).await;
            assert!(answer.starts_with("HTTP/1.1 400 "), "{request}{answer}");
        }

        let (server, port) = local_server().await;
        let get = format!("GET http://public.test:{port}/ HTTP/1.1\r\n\r\n");
        let silent = tokio::spawn(async move {
            let (sock, _) = server.accept().await.expect("accept");
            drop(sock);
        });
        assert!(send(&proxy, &get).await.starts_with("HTTP/1.1 502 "));
        silent.await.expect("join");
        // The server is gone now, so nothing listens on the port.
        assert!(send(&proxy, &get).await.starts_with("HTTP/1.1 502 "));
    }

    #[tokio::test]
    async fn heads_have_a_size_limit() {
        let mut endless = tokio::io::repeat(b'a');
        let mut buffer = Vec::new();
        let err = read_head(&mut endless, &mut buffer)
            .await
            .expect_err("no end");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(buffer.len(), MAX_HEAD_BYTES);

        let proxy = proxy(is_public_ip).await;
        let answer = send(&proxy, &"a".repeat(MAX_HEAD_BYTES)).await;
        assert!(answer.starts_with("HTTP/1.1 431 "), "{answer}");
    }

    #[tokio::test]
    async fn drop_closes_the_port_and_open_tunnels() {
        let (server, port) = local_server().await;
        let proxy = proxy(loopback_is_public).await;
        let addr = proxy.addr();
        let mut client = TcpStream::connect(addr).await.expect("connect");
        client
            .write_all(format!("CONNECT public.test:{port} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .expect("send");
        let (mut upstream, _) = server.accept().await.expect("accept");
        read_head(&mut client, &mut Vec::new()).await.expect("head");

        drop(proxy);
        let mut rest = Vec::new();
        for side in [&mut client, &mut upstream] {
            timeout(Duration::from_secs(5), side.read_to_end(&mut rest))
                .await
                .expect("the tunnel must end")
                .expect("clean end");
        }
        assert!(rest.is_empty());
        assert!(TcpStream::connect(addr).await.is_err());
    }
}
