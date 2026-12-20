//! A small TURN server for testing, with the same credentials as coturn's `use-auth-secret`.
//!   cargo run --example turn -- <port> <secret> <address of this computer>

use std::sync::Arc;
use std::time::Duration;
use turn::auth::LongTermAuthHandler;
use turn::relay::relay_static::RelayAddressGeneratorStatic;
use turn::server::config::{ConnConfig, ServerConfig};
use turn::server::Server;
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
    println!("TURN server on port {port}");
    std::future::pending().await
}
