//! Debug builds only: UNIVIEW_NET=mbps,delay_ms,loss makes everything we send slow, late and incomplete.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use webrtc::ice::udp_mux::{UDPMuxDefault, UDPMuxParams};
use webrtc::ice::udp_network::UDPNetwork;
use webrtc::util::{Conn, Error};

struct BadNet {
    socket: Arc<tokio::net::UdpSocket>,
    mbps: f64,
    delay: Duration,
    loss: f64,
    free_at: Mutex<Instant>,
    queue: tokio::sync::mpsc::UnboundedSender<(Instant, Vec<u8>, SocketAddr)>,
}

pub async fn from_env() -> Option<UDPNetwork> {
    let spec = std::env::var("UNIVIEW_NET").ok()?;
    let v: Vec<f64> = spec.split(',').filter_map(|s| s.parse().ok()).collect();
    let [mbps, delay, loss] = v[..] else { return None };
    let socket = Arc::new(tokio::net::UdpSocket::bind("0.0.0.0:0").await.ok()?);
    let (queue, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Instant, Vec<u8>, SocketAddr)>();
    let (out, rt) = (socket.clone(), tokio::runtime::Handle::current());
    // A thread, because tokio's timers are too coarse on Windows
    std::thread::spawn(move || {
        while let Some((at, data, to)) = rx.blocking_recv() {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let _ = rt.block_on(out.send_to(&data, to));
        }
    });
    log::warn!("simulated network: {mbps} Mbps, {delay} ms, loss {loss}");
    let conn = BadNet { socket, mbps, delay: Duration::from_secs_f64(delay / 1e3), loss, free_at: Mutex::new(Instant::now()), queue };
    Some(UDPNetwork::Muxed(UDPMuxDefault::new(UDPMuxParams::new(conn))))
}

type Result<T> = std::result::Result<T, Error>;

#[async_trait::async_trait]
impl Conn for BadNet {
    async fn connect(&self, addr: SocketAddr) -> Result<()> {
        Ok(self.socket.connect(addr).await?)
    }
    async fn recv(&self, buf: &mut [u8]) -> Result<usize> {
        Ok(self.socket.recv(buf).await?)
    }
    async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr)> {
        loop {
            match self.socket.recv_from(buf).await {
                Ok(r) => return Ok(r),
                // Windows reports "port unreachable" of an earlier packet here
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    async fn send(&self, buf: &[u8]) -> Result<usize> {
        Ok(self.socket.send(buf).await?)
    }
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> Result<usize> {
        let now = Instant::now();
        let mut free = self.free_at.lock().unwrap();
        let start = (*free).max(now);
        if start - now < Duration::from_millis(250) && rand::random::<f64>() >= self.loss {
            *free = start + Duration::from_secs_f64(buf.len() as f64 * 8e-6 / self.mbps);
            let _ = self.queue.send((*free + self.delay, buf.to_vec(), target));
        }
        Ok(buf.len())
    }
    fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.socket.local_addr()?)
    }
    fn remote_addr(&self) -> Option<SocketAddr> {
        None
    }
    async fn close(&self) -> Result<()> {
        Ok(())
    }
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}
