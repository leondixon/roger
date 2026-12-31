#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_state::{BackendClient, LinkEvent};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::unbounded_channel;

async fn request_head(connection: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(connection.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap().to_lowercase()
}

#[tokio::test]
async fn given_headers_go_with_requests_and_the_socket_handshake() {
    let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", backend.local_addr().unwrap());
    let client = BackendClient::with_headers(
        base_url,
        vec![
            ("Cookie".to_owned(), "roger=phone-1".to_owned()),
            ("Origin".to_owned(), "https://phone.test".to_owned()),
        ],
    );
    assert!(!format!("{client:?}").contains("phone-1"));

    let heard = tokio::spawn(async move {
        let mut heads = Vec::new();
        for _ in 0..2 {
            let (mut connection, _) = backend.accept().await.unwrap();
            heads.push(request_head(&mut connection).await);
            let answer = b"HTTP/1.1 503 Busy\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            connection.write_all(answer).await.unwrap();
        }
        heads
    });
    client.health().await.unwrap_err();
    let (events, _events) = unbounded_channel::<LinkEvent>();
    let (_outbound, commands) = unbounded_channel();
    let link = client.spawn_link(events, commands, None);
    let heads = tokio::time::timeout(Duration::from_secs(20), heard)
        .await
        .unwrap()
        .unwrap();
    link.abort();

    assert!(heads[0].starts_with("get /api/health "));
    assert!(heads[1].starts_with("get /api/ws ") && heads[1].contains("upgrade: websocket"));
    for head in heads {
        assert!(head.contains("cookie: roger=phone-1\r\n"), "{head}");
        assert!(head.contains("origin: https://phone.test\r\n"), "{head}");
    }
}
