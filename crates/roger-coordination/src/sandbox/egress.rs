//! The only way out of a sandbox: an HTTP CONNECT proxy, run by the live backend, that reaches the
//! model API and nothing else.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

/// Not `platform.claude.com` or `console.anthropic.com`: a token refresh from a sandbox could
/// rotate the user's real login. Not `mcp-proxy.anthropic.com`: it serves their connectors.
const ALLOWED_HOST: &str = "api.anthropic.com";
const ALLOWED_PORT: u16 = 443;
const MAX_HEADER_BYTES: usize = 8 * 1024;
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Dropping it closes the listener and every tunnel.
pub struct EgressProxy {
    pub port: u16,
    accept_loop: JoinHandle<()>,
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.accept_loop.abort();
    }
}

impl EgressProxy {
    /// `upstream` replaces the real address of the allowed host, for tests.
    pub async fn start(upstream: Option<SocketAddr>) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let accept_loop = tokio::spawn(async move {
            let mut tunnels = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((client, _)) => {
                            tunnels.spawn(serve(client, upstream));
                        }
                        Err(e) => {
                            eprintln!("[sandbox] egress proxy could not accept: {e}");
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                    },
                    Some(_) = tunnels.join_next() => {}
                }
            }
        });
        Ok(Self { port, accept_loop })
    }
}

async fn serve(mut client: TcpStream, upstream: Option<SocketAddr>) {
    let head = tokio::time::timeout(HEADER_TIMEOUT, read_head(&mut client)).await;
    let Ok(Some((head, early_bytes))) = head else {
        return refuse(client, "403 Forbidden").await;
    };
    if !is_allowed(&head) {
        return refuse(client, "403 Forbidden").await;
    }
    let connect = async {
        match upstream {
            Some(address) => TcpStream::connect(address).await,
            None => TcpStream::connect((ALLOWED_HOST, ALLOWED_PORT)).await,
        }
    };
    let Ok(Ok(mut server)) = tokio::time::timeout(CONNECT_TIMEOUT, connect).await else {
        return refuse(client, "502 Bad Gateway").await;
    };
    let established = b"HTTP/1.1 200 Connection Established\r\n\r\n";
    if client.write_all(established).await.is_err() || server.write_all(&early_bytes).await.is_err()
    {
        return;
    }
    // Either side hanging up ends the tunnel; there is nothing to report.
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
}

async fn refuse(mut client: TcpStream, status: &str) {
    let response = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    // The client may already be gone.
    let _ = client.write_all(response.as_bytes()).await;
    let _ = client.shutdown().await;
}

/// The request head and whatever the client sent after it. `None` when it is cut off or too big.
async fn read_head(client: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let read = client.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            let early_bytes = buffer.split_off(end + 4);
            return (buffer.len() <= MAX_HEADER_BYTES)
                .then(|| (String::from_utf8_lossy(&buffer).into_owned(), early_bytes));
        }
        if buffer.len() > MAX_HEADER_BYTES {
            return None;
        }
    }
}

fn is_allowed(head: &str) -> bool {
    let mut request_line = head.lines().next().unwrap_or_default().split_whitespace();
    request_line.next() == Some("CONNECT")
        && request_line.next().is_some_and(|target| {
            target.eq_ignore_ascii_case(&format!("{ALLOWED_HOST}:{ALLOWED_PORT}"))
        })
}
