//! TURN over TCP or TLS, for networks that block UDP.
//!
//! The WebRTC library only speaks UDP with TURN servers. So it gets a UDP port on this computer as its server, and
//! what it sends there is passed on through one TCP or TLS connection to the real server, and back. The messages are
//! the same; over TCP, data messages are padded to a multiple of 4 bytes (RFC 8656, 12.5). The credentials stay with
//! the library, and the session's data is encrypted between the two computers as always.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UdpSocket;
use tokio_rustls::rustls;
use webrtc::ice_transport::ice_server::RTCIceServer;

/// UDP is preferred if it answers within this time
const UDP_FIRST: Duration = Duration::from_millis(1200);
/// Give up looking for a way to the server
const DEADLINE: Duration = Duration::from_secs(5);
/// Time before also trying the next address
const NEXT: Duration = Duration::from_millis(400);
/// The library sends something at least every few minutes while it uses the server
const IDLE: Duration = Duration::from_secs(600);
/// What may wait in the system for a slow connection. More would only make the picture late.
const SEND_BUFFER: u32 = 256 << 10;
const MAX_FRAME: usize = 4 + 0xFFFF + 3;

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

#[derive(Debug, Clone, PartialEq)]
struct Address {
    tls: bool,
    udp: bool,
    host: String,
    port: u16,
}

/// "turn:host:port?transport=udp" and so on (RFC 7065)
fn parse(url: &str) -> Option<Address> {
    let (scheme, rest) = url.split_once(':')?;
    let tls = match scheme {
        "turn" => false,
        "turns" => true,
        _ => return None,
    };
    let (place, query) = rest.split_once('?').unwrap_or((rest, ""));
    let udp = match query {
        "" => !tls,
        "transport=udp" => true,
        "transport=tcp" => false,
        _ => return None,
    };
    let (host, port) = match place.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => (host, port.parse().ok()?),
        _ => (place, if tls { 5349 } else { 3478 }),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
    (!host.is_empty() && !(tls && udp)).then_some(Address { tls, udp, host, port })
}

/// Can the WebRTC library use this address by itself?
pub fn is_udp(url: &str) -> bool {
    parse(url).is_some_and(|a| a.udp)
}

pub fn is_tcp(url: &str) -> bool {
    parse(url).is_some_and(|a| !a.udp)
}

/// What the library should use of these servers: those it reaches over UDP, or a tunnel if UDP does not get through.
/// The tunnel lasts until `stop`.
pub async fn prepare(servers: Vec<RTCIceServer>, stop: &Arc<AtomicBool>) -> Vec<RTCIceServer> {
    let only = |f: fn(&str) -> bool| -> Vec<RTCIceServer> {
        let pick = |s: &RTCIceServer| RTCIceServer { urls: s.urls.iter().filter(|u| f(u)).cloned().collect(), ..s.clone() };
        servers.iter().map(pick).filter(|s| !s.urls.is_empty()).collect()
    };
    let (udp, tcp) = (only(is_udp), only(is_tcp));
    if tcp.is_empty() {
        return udp;
    }
    let direct = async {
        let answers = udp.iter().flat_map(|s| &s.urls).filter_map(|u| parse(u)).map(|a| Box::pin(udp_answers(a)));
        first(answers.collect()).await
    };
    let connect = async {
        let mut all: Vec<_> = tcp.iter().flat_map(|s| s.urls.iter().filter_map(|u| parse(u)).map(move |a| (a, s))).collect();
        all.sort_by_key(|(a, _)| rank(a));
        let tries = all.into_iter().enumerate().map(|(i, (a, s))| {
            Box::pin(async move {
                tokio::time::sleep(NEXT * i as u32).await;
                match open(&a).await {
                    Ok(stream) => Some((stream, a, s.clone())),
                    Err(e) => {
                        log::info!("relay {}:{} (tls: {}): {e}", a.host, a.port, a.tls);
                        None
                    }
                }
            })
        });
        first(tries.collect()).await
    };
    tokio::pin!(direct, connect);
    let started = Instant::now();
    let mut stream = None;
    let (mut udp_done, mut tcp_done) = (false, false);
    while started.elapsed() < DEADLINE && !(udp_done && tcp_done) {
        // Once there is a tunnel, UDP does not have much time left
        let left = if stream.is_some() { UDP_FIRST } else { DEADLINE }.saturating_sub(started.elapsed());
        tokio::select! {
            r = &mut direct, if !udp_done => {
                if r.is_some() {
                    return udp.clone();
                }
                udp_done = true;
            }
            r = &mut connect, if !tcp_done => {
                tcp_done = true;
                stream = r;
            }
            _ = tokio::time::sleep(left) => break,
        }
    }
    let Some((stream, a, server)) = stream else { return udp.clone() };
    match start(stream, stop.clone()).await {
        Ok(port) => {
            log::info!("UDP does not get through, using {}:{} over {}", a.host, a.port, if a.tls { "TLS" } else { "TCP" });
            vec![RTCIceServer { urls: vec![format!("turn:127.0.0.1:{port}?transport=udp")], ..server }]
        }
        Err(e) => {
            log::warn!("tunnel: {e}");
            udp.clone()
        }
    }
}

/// The ports that firewalls most often leave open come first.
fn rank(a: &Address) -> u8 {
    match (a.tls, a.port) {
        (true, 443) => 0,
        (true, _) => 1,
        (false, 80) => 2,
        _ => 3,
    }
}

/// The first result of several futures; None once all have failed.
async fn first<T, F: std::future::Future<Output = Option<T>> + Unpin>(futures: Vec<F>) -> Option<T> {
    use futures_util::StreamExt;
    let mut all: futures_util::stream::FuturesUnordered<F> = futures.into_iter().collect();
    while let Some(r) = all.next().await {
        if r.is_some() {
            return r;
        }
    }
    None
}

/// STUN binding request: every TURN server answers it, without any credentials.
fn ping() -> [u8; 20] {
    let mut m = [0; 20];
    m[..8].copy_from_slice(&[0, 1, 0, 0, 0x21, 0x12, 0xA4, 0x42]);
    m[8..].copy_from_slice(&rand::random::<[u8; 12]>());
    m
}

fn answers(ping: &[u8; 20], m: &[u8]) -> bool {
    m.len() >= 20 && m[..2] == [1, 1] && m[4..20] == ping[4..]
}

async fn udp_answers(a: Address) -> Option<()> {
    // Testing: as if a firewall blocked UDP. Not in released builds.
    #[cfg(debug_assertions)]
    if no_udp() {
        return None;
    }
    let to: Vec<SocketAddr> = tokio::net::lookup_host((a.host.as_str(), a.port)).await.ok()?.filter(SocketAddr::is_ipv4).collect();
    let socket = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    socket.connect(to.first()?).await.ok()?;
    let ping = ping();
    let mut buffer = [0; 1500];
    for _ in 0..10 {
        let _ = socket.send(&ping).await;
        let until = tokio::time::Instant::now() + Duration::from_millis(300);
        // Errors ("port unreachable") arrive at once: wait anyway
        while let Ok(r) = tokio::time::timeout_at(until, socket.recv(&mut buffer)).await {
            match r {
                Ok(n) if answers(&ping, &buffer[..n]) => return Some(()),
                Ok(_) => {}
                Err(_) => tokio::time::sleep_until(until).await,
            }
        }
    }
    None
}

#[cfg(debug_assertions)]
pub fn no_udp() -> bool {
    std::env::var_os("UNIVIEW_NO_UDP").is_some()
}

/// Connect, and make sure that a TURN server is at the other end.
async fn open(a: &Address) -> anyhow::Result<Box<dyn Stream>> {
    let mut last = anyhow::anyhow!("unknown host");
    for to in tokio::net::lookup_host((a.host.as_str(), a.port)).await? {
        match tokio::time::timeout(Duration::from_secs(3), open_at(a, to)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last = e,
            Err(_) => last = anyhow::anyhow!("no answer"),
        }
    }
    Err(last)
}

async fn open_at(a: &Address, to: SocketAddr) -> anyhow::Result<Box<dyn Stream>> {
    let socket = if to.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
    socket.set_send_buffer_size(SEND_BUFFER)?;
    let tcp = socket.connect(to).await?;
    tcp.set_nodelay(true)?;
    let mut stream: Box<dyn Stream> = if a.tls {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        // ring, like the connection to the signaling server: the alternative needs more tools to build
        #[allow(deprecated)]
        let config = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(a.host.clone())?;
        Box::new(tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, tcp).await?)
    } else {
        Box::new(tcp)
    };
    let ping = ping();
    stream.write_all(&ping).await?;
    stream.flush().await?;
    let mut buffer = vec![0; MAX_FRAME];
    let n = read_frame(&mut stream, &mut buffer).await?;
    anyhow::ensure!(answers(&ping, &buffer[..n]), "not a TURN server");
    Ok(stream)
}

/// Length of a message by its first 4 bytes, and with the padding used over TCP
fn frame_len(head: [u8; 4]) -> Option<(usize, usize)> {
    let len = u16::from_be_bytes([head[2], head[3]]) as usize;
    match head[0] >> 6 {
        0 => Some((20 + len, 20 + len)),
        1 => Some((4 + len, (4 + len).next_multiple_of(4))),
        _ => None,
    }
}

/// Reads one message into `buffer`, which has room for the largest one, and returns its length without padding.
async fn read_frame(stream: &mut (impl AsyncRead + Unpin), buffer: &mut [u8]) -> std::io::Result<usize> {
    let bad = || std::io::Error::other("not a TURN message");
    stream.read_exact(&mut buffer[..4]).await?;
    let (len, padded) = frame_len([buffer[0], buffer[1], buffer[2], buffer[3]]).ok_or_else(bad)?;
    let rest = buffer.get_mut(4..padded).ok_or_else(bad)?;
    stream.read_exact(rest).await?;
    Ok(len)
}

/// Pass messages between a new UDP port on this computer, which is returned, and `stream`.
async fn start(stream: Box<dyn Stream>, stop: Arc<AtomicBool>) -> std::io::Result<u16> {
    let local = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let port = local.local_addr()?.port();
    let (mut from_server, mut to_server) = tokio::io::split(stream);
    // Whoever sends first is the library; nobody else on this computer has any business here
    let (client_tx, client_rx) = tokio::sync::watch::channel::<Option<SocketAddr>>(None);
    let out = local.clone();
    let up = async move {
        let mut buffer = vec![0; MAX_FRAME];
        loop {
            // While the connection is busy, packets are lost here, as they would be with UDP
            let received = tokio::time::timeout(IDLE, out.recv_from(&mut buffer)).await.map_err(|_| std::io::ErrorKind::TimedOut)?;
            let (n, from) = match received {
                Ok(r) => r,
                // Windows reports "port unreachable" of an earlier packet here
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                Err(e) => return Err(e),
            };
            if client_tx.borrow().is_some_and(|c| c != from) || n < 4 {
                continue;
            }
            let Some((len, padded)) = frame_len([buffer[0], buffer[1], buffer[2], buffer[3]]).filter(|l| l.0 <= n) else { continue };
            if client_tx.borrow().is_none() {
                client_tx.send_replace(Some(from));
            }
            buffer[len..padded].fill(0);
            to_server.write_all(&buffer[..padded]).await?;
            to_server.flush().await?;
        }
        #[allow(unreachable_code)]
        std::io::Result::Ok(())
    };
    let down = async move {
        let mut buffer = vec![0; MAX_FRAME];
        loop {
            let n = read_frame(&mut from_server, &mut buffer).await?;
            let to = *client_rx.borrow();
            if let Some(to) = to {
                let _ = local.send_to(&buffer[..n], to).await;
            }
        }
        #[allow(unreachable_code)]
        std::io::Result::Ok(())
    };
    let stopped = async move {
        while !stop.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // The library still says goodbye to the server
        tokio::time::sleep(Duration::from_secs(2)).await;
    };
    tokio::spawn(async move {
        let end = tokio::select! {
            r = up => r,
            r = down => r,
            _ = stopped => Ok(()),
        };
        match end {
            Ok(()) => log::debug!("tunnel closed"),
            Err(e) => log::warn!("tunnel: {e}"),
        }
    });
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = |tls, udp, host: &str, port| Some(Address { tls, udp, host: host.into(), port });
        assert_eq!(parse("turn:a.b:80?transport=tcp"), a(false, false, "a.b", 80));
        assert_eq!(parse("turns:a.b"), a(true, false, "a.b", 5349));
        assert_eq!(parse("turn:a.b"), a(false, true, "a.b", 3478));
        assert_eq!(parse("turn:[2001:db8::1]:99"), a(false, true, "2001:db8::1", 99));
        assert_eq!(parse("turn:[2001:db8::1]"), a(false, true, "2001:db8::1", 3478));
        for odd in ["", "stun:a:1", "turn:", "turn:a:x", "turn:a:99999", "turns:a?transport=udp", "turn:a?x=y", "http://a"] {
            assert_eq!(parse(odd), None, "{odd}");
        }
        let mut all: Vec<_> = ["turn:a:3478?transport=tcp", "turn:a:80?transport=tcp", "turns:a:5349", "turns:a:443"].map(|u| parse(u).unwrap()).into();
        all.sort_by_key(rank);
        assert_eq!(all.iter().map(|a| a.port).collect::<Vec<_>>(), [443, 5349, 80, 3478]);
    }

    /// A TCP server that answers pings and returns everything else
    async fn echo(answer: bool) -> u16 {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut c, _) = server.accept().await.unwrap();
            let mut b = vec![0; MAX_FRAME];
            while let Ok(n) = read_frame(&mut c, &mut b).await {
                if b[..2] == [0, 1] && answer {
                    b[0] = 1;
                }
                let padded = frame_len([b[0], b[1], b[2], b[3]]).unwrap().1;
                assert!(b[n..padded].iter().all(|x| *x == 0));
                // In pieces, as TCP may deliver it
                for part in b[..padded].chunks(7001) {
                    c.write_all(part).await.unwrap();
                }
            }
        });
        port
    }

    fn server(urls: &[String]) -> RTCIceServer {
        RTCIceServer { urls: urls.to_vec(), username: "u".into(), credential: "c".into() }
    }

    #[tokio::test]
    async fn messages_pass_unchanged() {
        let port = echo(true).await;
        let stop = Arc::new(AtomicBool::new(false));
        let used = prepare(vec![server(&["turn:127.0.0.1:9?transport=udp".into(), format!("turn:127.0.0.1:{port}?transport=tcp")])], &stop).await;
        assert_eq!((used.len(), used[0].username.as_str(), used[0].credential.as_str()), (1, "u", "c"));
        let local = parse(&used[0].urls[0]).unwrap();
        assert!(local.udp && local.host == "127.0.0.1" && local.port != 9);
        let me = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        me.connect(("127.0.0.1", local.port)).await.unwrap();
        let mut b = vec![0; 70_000];
        // macOS sends at most 9216 bytes in one UDP packet by default
        let large = if cfg!(target_os = "macos") { 9000 } else { 60_000 };
        for len in [0u16, 1, 2, 3, 4, 1201, 9000, large] {
            let mut m = vec![0x40, 1];
            m.extend(len.to_be_bytes());
            m.extend((0..len).map(|i| i as u8 | 1));
            me.send(&m).await.unwrap();
            let n = tokio::time::timeout(Duration::from_secs(5), me.recv(&mut b)).await.unwrap().unwrap();
            assert!(b[..n] == m[..], "{len}");
        }
        // Somebody else gets nothing through
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        other.send_to(&[0x40, 1, 0, 0], ("127.0.0.1", local.port)).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(200), other.recv(&mut b)).await.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(50), me.recv(&mut b)).await.is_err());
    }

    #[tokio::test]
    async fn udp_is_preferred_and_strangers_are_not_used() {
        // Not a TURN server: the UDP address stays, in case it works after all
        let (stop, udp) = (Arc::default(), "turn:127.0.0.1:9?transport=udp".to_string());
        let used = prepare(vec![server(&[udp.clone(), format!("turn:127.0.0.1:{}?transport=tcp", echo(false).await)])], &stop).await;
        assert_eq!(used[0].urls, [udp]);
        // Both work
        let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp = format!("turn:127.0.0.1:{}?transport=udp", s.local_addr().unwrap().port());
        tokio::spawn(async move {
            let mut b = [0; 99];
            while let Ok((n, from)) = s.recv_from(&mut b).await {
                b[0] = 1;
                let _ = s.send_to(&b[..n], from).await;
            }
        });
        let used = prepare(vec![server(&[udp.clone(), format!("turn:127.0.0.1:{}?transport=tcp", echo(true).await)])], &stop).await;
        assert_eq!(used[0].urls, [udp]);
    }

    /// Needs the internet: cargo test cloudflare -- --ignored
    #[tokio::test]
    #[ignore]
    async fn cloudflare() {
        for url in ["turns:turn.cloudflare.com:443?transport=tcp", "turns:turn.cloudflare.com:5349?transport=tcp", "turn:turn.cloudflare.com:80?transport=tcp", "turn:turn.cloudflare.com:3478?transport=tcp"] {
            let r = open(&parse(url).unwrap()).await;
            assert!(r.is_ok(), "{url}: {:?}", r.err());
        }
        assert!(udp_answers(parse("turn:turn.cloudflare.com:3478").unwrap()).await.is_some());
        // The certificate has to be for this name
        let wrong = tokio::net::lookup_host("turn.cloudflare.com:443").await.unwrap().next().unwrap();
        assert!(open_at(&parse("turns:example.com:443").unwrap(), wrong).await.is_err());
    }
}
