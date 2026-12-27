//! A small TURN server for testing, with the same credentials as coturn's `use-auth-secret`.
//!   cargo run --example turn -- <port> <secret> <address of this computer>
//! It also takes TCP connections on the same port, but no TLS.

use std::sync::Arc;
use std::time::Duration;
use turn::auth::LongTermAuthHandler;
use turn::relay::relay_static::RelayAddressGeneratorStatic;
use turn::server::config::{ConnConfig, ServerConfig};
use turn::server::Server;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use webrtc_util::vnet::net::Net;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let [port, secret, address] = std::env::args().skip(1).collect::<Vec<_>>().try_into().map_err(|_| "expected: port secret address")?;
    let conn = Arc::new(tokio::net::UdpSocket::bind(format!("0.0.0.0:{port}")).await?);
    let relay = RelayAddressGeneratorStatic { relay_address: address.parse()?, address: "0.0.0.0".into(), net: Arc::new(Net::new(None)) };
    let _server = Server::new(ServerConfig {
        conn_configs: vec![ConnConfig { conn, relay_addr_generator: Box::new(relay) }],
        realm: "uniview".into(),
        auth_handler: Arc::new(LongTermAuthHandler::new(secret)),
        channel_bind_timeout: Duration::ZERO,
        alloc_close_notify: None,
    })
    .await?;
    let tcp = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    println!("TURN server on port {port}");
    loop {
        let (client, from) = tcp.accept().await?;
        let port = port.clone();
        tokio::spawn(async move {
            println!("TCP from {from}");
            let end = over_tcp(client, &port).await;
            println!("TCP from {from} ended: {end:?}");
        });
    }
}

/// The library only knows UDP, so every TCP client gets a UDP socket of its own.
async fn over_tcp(client: tokio::net::TcpStream, port: &str) -> std::io::Result<()> {
    let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    udp.connect(format!("127.0.0.1:{port}")).await?;
    client.set_nodelay(true)?;
    let (mut from, mut to) = client.into_split();
    let up = async {
        loop {
            let mut m = vec![0; 4];
            from.read_exact(&mut m).await?;
            let data = m[0] >> 6 == 1;
            let len = u16::from_be_bytes([m[2], m[3]]) as usize + if data { 4 } else { 20 };
            m.resize(if data { len.next_multiple_of(4) } else { len }, 0);
            from.read_exact(&mut m[4..]).await?;
            udp.send(&m[..len]).await?;
        }
    };
    let down = async {
        let mut b = vec![0; 65536];
        loop {
            let n = udp.recv(&mut b).await?;
            let padded = if b[0] >> 6 == 1 { n.next_multiple_of(4) } else { n };
            b[n..padded].fill(0);
            to.write_all(&b[..padded]).await?;
        }
    };
    tokio::select! { r = up => r, r = down => r }
}
