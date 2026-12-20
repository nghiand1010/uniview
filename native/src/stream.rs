//! Connects capture, planning, encoding and transport (host), and transport, decoding and the canvas (viewer).

use crate::codec::{self, Settings, VideoEncoder};
use crate::convert::{self, I420};
use crate::proto;
use crate::screen::{Canvas, Grid, Planner, Update, Video};
use crate::transport::{Pace, Receiver, Sender};
use crate::video::Source;
use bytes::Bytes;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Handle;
use webrtc::data_channel::RTCDataChannel;
use webrtc::rtp::packet::Packet;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
use webrtc::track::track_local::TrackLocalWriter;
use webrtc::track::track_remote::TrackRemote;

pub const FPS: u32 = 60;

fn micros() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

/// Windows wakes threads up to 15 ms late by default, which is a whole frame.
fn precise_timers() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::*;
        windows_sys::Win32::Media::timeBeginPeriod(1);
        // Also while our window is minimized, which is normal for the controlled computer
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        log::error!("thread {name}: {e}");
    }
}

// ---------------------------------------------------------------- host

/// Through a relay server, whose traffic costs money: bits per second for the picture, and for files
pub const RELAY_RATE: f64 = 8e6;

/// Shared by the threads of the host side and the handlers of the viewer's messages
pub struct HostStream {
    sender: Mutex<Sender>,
    wake: Condvar,
    reset: AtomicBool,
    /// Through a relay server: use less of the network
    relayed: Arc<AtomicBool>,
    /// The viewer prefers sharp video over many frames
    pub sharp: AtomicBool,
    /// Mouse position, in 1/65536 of the screen: what is near it gets sharp first
    pub focus: (AtomicI32, AtomicI32),
    pub encoder: Mutex<String>,
    /// The monitor to show, 0 = the primary one
    pub screen: AtomicU32,
    pub screens: Mutex<Vec<proto::Screen>>,
    /// Open the monitor again: another one was chosen, or it has changed
    reopen: AtomicBool,
}

impl HostStream {
    pub fn new(relayed: Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self {
            relayed,
            sender: Mutex::new(Sender::new(micros())),
            wake: Condvar::new(),
            reset: AtomicBool::new(true),
            sharp: AtomicBool::new(false),
            focus: (AtomicI32::new(32768), AtomicI32::new(32768)),
            encoder: Mutex::default(),
            screen: AtomicU32::new(0),
            screens: Mutex::default(),
            reopen: AtomicBool::new(false),
        })
    }

    pub fn show(&self, id: u32) {
        if self.screens.lock().unwrap().iter().any(|s| s.id == id) && self.current().is_none_or(|s| s.id != id) {
            log::info!("showing another screen");
            self.screen.store(id, Ordering::Relaxed);
            self.reopen.store(true, Ordering::Relaxed);
        }
    }

    /// The monitor being shown
    pub fn current(&self) -> Option<proto::Screen> {
        let id = self.screen.load(Ordering::Relaxed);
        let list = self.screens.lock().unwrap();
        list.iter().find(|s| s.id == id).or_else(|| list.iter().find(|s| s.primary)).or(list.first()).cloned()
    }

    /// Notice monitors being connected, removed or changed.
    fn watch_screens(&self, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let list = crate::video::screens();
            let before = self.current();
            if !list.is_empty() && *self.screens.lock().unwrap() != list {
                *self.screens.lock().unwrap() = list;
                if before.is_some() && self.current() != before {
                    self.reopen.store(true, Ordering::Relaxed);
                }
            }
            for _ in 0..20 {
                if !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    /// While the picture could use more of the network than it gets: how much files may take, in bits per second.
    pub fn share_for_files(&self) -> Option<f64> {
        let s = self.sender.lock().unwrap();
        let share = (s.backlog() > 0 && s.estimate.rate < 8e6).then(|| s.estimate.rate.max(1e6));
        if self.relayed.load(Ordering::Relaxed) { Some(share.unwrap_or(RELAY_RATE)) } else { share }
    }

    pub fn feedback(&self, data: &[u8]) {
        let mut sender = self.sender.lock().unwrap();
        sender.estimate.most = if self.relayed.load(Ordering::Relaxed) { RELAY_RATE } else { f64::MAX };
        let reset = sender.feedback(data, micros());
        drop(sender);
        if reset {
            log::info!("viewer needs a new picture");
            self.reset.store(true, Ordering::Relaxed);
        }
        self.wake.notify_all();
    }

    fn push(&self, u: &Update) {
        let data = u.to_bytes();
        self.sender.lock().unwrap().push(data, u.key, micros());
        self.wake.notify_all();
    }

    pub fn start(self: &Arc<Self>, track: Arc<TrackLocalStaticRTP>, rt: Handle, stop: Arc<AtomicBool>) {
        precise_timers();
        let (me, done) = (self.clone(), stop.clone());
        spawn("screens", move || me.watch_screens(&done));
        let (me, done) = (self.clone(), stop.clone());
        spawn("send", move || {
            let mut packet = Packet::default();
            packet.header.version = 2;
            while !done.load(Ordering::Relaxed) {
                let mut s = me.sender.lock().unwrap();
                match s.poll(micros()) {
                    Ok(data) => {
                        drop(s);
                        packet.header.sequence_number = packet.header.sequence_number.wrapping_add(1);
                        packet.payload = Bytes::from(data);
                        let _ = rt.block_on(track.write_rtp(&packet));
                    }
                    Err(0) => {}
                    Err(wait) if wait < 2_000 => {
                        drop(s);
                        std::thread::sleep(Duration::from_micros(wait.max(300)));
                    }
                    Err(wait) => drop(me.wake.wait_timeout(s, Duration::from_micros(wait))),
                }
            }
        });
        let me = self.clone();
        spawn("capture", move || {
            if let Err(e) = me.capture(&stop) {
                log::error!("screen: {e:#}");
            }
        });
    }

    /// Looks at each frame and decides how to send it. Encoding runs in a second thread, so that the next frame
    /// can be looked at in the meantime.
    fn capture(self: &Arc<Self>, stop: &Arc<AtomicBool>) -> anyhow::Result<()> {
        let mut source = Source::open(FPS, self.screen.load(Ordering::Relaxed))?;
        let mut planner = Planner::new(0, 0);
        let (jobs, rx) = std::sync::mpsc::sync_channel::<Job>(1);
        let me = self.clone();
        spawn("encode", move || me.encode(rx));
        let (mut since, mut sent, mut videos, mut work) = (Instant::now(), 0u32, 0u32, Duration::ZERO);
        let mut last = Instant::now();
        // When video was last needed, and when exact tiles may follow next
        let (mut moved, mut sharpen_at) = (last, last);
        #[cfg(debug_assertions)]
        let mut changed = 0;
        while !stop.load(Ordering::Relaxed) {
            if self.reopen.swap(false, Ordering::Relaxed) {
                match Source::open(FPS, self.screen.load(Ordering::Relaxed)) {
                    Ok(s) => {
                        source = s;
                        planner = Planner::new(0, 0);
                    }
                    Err(e) => {
                        log::warn!("screen: {e:#}");
                        self.reopen.store(true, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                }
            }
            if self.reset.swap(false, Ordering::Relaxed) {
                planner.reset();
            }
            let (backlog, rate, viewer) = {
                let s = self.sender.lock().unwrap();
                (s.backlog(), s.estimate.rate, s.viewer)
            };
            // The network is busy: the next frame should show the screen as it will be then, not now
            if backlog > 25_000 {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            // The same if the viewer's computer is too slow: leave it a bit more time than it needs
            let slow = Duration::from_micros(viewer.work as u64 * 115);
            if viewer.waiting > 6 || (viewer.waiting > 1 && last.elapsed() < slow) {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            // Bytes that can be sent in `ms`
            let bytes = |ms: f64| (rate / 8000.0 * ms) as usize;
            let wait = if planner.has_blurry() { 4 } else { 100 };
            let start = Instant::now();
            let frame = source.next(Duration::from_millis(wait));
            let t = Instant::now();
            let plan = match frame {
                Some((w, h, raw)) => {
                    let (w, h) = (w as usize, h as usize);
                    if raw.len() != w * h * 4 || w < 16 || h < 16 {
                        continue;
                    }
                    if planner.grid != (Grid { w, h }) {
                        planner = Planner::new(w, h);
                    }
                    // Larger changes become video. "Sharp" rather takes longer for exact pixels
                    let budget = if self.sharp.load(Ordering::Relaxed) { bytes(35.0).max(24_000) } else { bytes(20.0).max(10_000) };
                    Some(planner.plan(raw, micros(), budget))
                }
                // The viewer needs a complete picture, but nothing moves: use the last frame again
                None if planner.needs_key() && !planner.frame().is_empty() => {
                    Some(planner.plan(planner.frame().to_vec(), micros(), 0))
                }
                None => None,
            };
            work += t.elapsed();
            if let Some(plan) = plan.filter(|p| p.needs_video || !p.update.is_empty()) {
                sent += 1;
                last = t;
                #[cfg(debug_assertions)]
                {
                    changed = plan.update.time;
                }
                videos += plan.needs_video as u32;
                if plan.needs_video {
                    moved = t;
                }
                let video = plan.needs_video.then(|| (planner.frame(), planner.video_tiles()));
                if jobs.send(Job { update: plan.update, video, rate }).is_err() {
                    break;
                }
            }
            if planner.has_blurry() && Instant::now() >= sharpen_at && self.sender.lock().unwrap().backlog() < 15_000 {
                let g = planner.grid;
                let at = |v: &AtomicI32, n: usize| ((v.load(Ordering::Relaxed) as i64 * n as i64) >> 16) as i32;
                let focus = (at(&self.focus.0, g.w), at(&self.focus.1, g.h));
                if let Some(update) = planner.sharpen(micros(), bytes(20.0).max(8_000), focus) {
                    // While something else needs video, leave most of the network to it
                    if moved.elapsed() < Duration::from_millis(150) {
                        let size: usize = update.batches.iter().map(|b| b.data.len()).sum();
                        sharpen_at = Instant::now() + Duration::from_secs_f64(size as f64 * 8.0 * 4.0 / rate);
                    }
                    #[cfg(debug_assertions)]
                    {
                        changed = update.time;
                    }
                    if jobs.send(Job { update, video: None, rate }).is_err() {
                        break;
                    }
                }
            }
            source.pace(start);
            if since.elapsed() > Duration::from_secs(2) {
                let s = self.sender.lock().unwrap();
                log::info!(
                    "sent {sent} frames, {videos} with video, {:.1?} per frame; estimate {:.1} Mbps, rtt {} ms, loss {:.1}%, exact: {}",
                    work / sent.max(1),
                    s.estimate.rate / 1e6,
                    s.estimate.rtt / 1000,
                    s.estimate.loss * 100.0,
                    !planner.has_blurry()
                );
                #[cfg(debug_assertions)]
                if sent == 0 && !planner.has_blurry() {
                    dump(&planner.frame(), changed);
                }
                (since, sent, videos, work) = (Instant::now(), 0, 0, Duration::ZERO);
            }
        }
        Ok(())
    }

    /// Adds the video to the updates that need it and sends all of them in order.
    fn encode(&self, jobs: std::sync::mpsc::Receiver<Job>) {
        let mut part = VideoPart::default();
        let (mut since, mut n, mut size, mut work) = (Instant::now(), 0u32, 0, Duration::ZERO);
        for Job { mut update, video, rate } in jobs {
            if let Some((frame, tiles)) = video {
                let t = Instant::now();
                let dims = (update.w as usize, update.h as usize);
                match part.encode(&frame, dims, update.key, self.sharp.load(Ordering::Relaxed), rate) {
                    Ok(Some(v)) => {
                        n += 1;
                        size += v.data.len();
                        update.video = Some(Video { tiles, ..v });
                    }
                    Ok(None) => {}
                    Err(e) => {
                        log::warn!("encoder: {e:#}");
                        part.broken();
                        self.reset.store(true, Ordering::Relaxed);
                    }
                }
                *self.encoder.lock().unwrap() = part.name();
                work += t.elapsed();
            }
            self.push(&update);
            if n > 0 && since.elapsed() > Duration::from_secs(2) {
                log::info!("encoded {n} pictures, {} KB and {:.1?} each", size / 1024 / n as usize, work / n);
                (since, n, size, work) = (Instant::now(), 0, 0, Duration::ZERO);
            }
        }
    }
}

/// What the capturing thread hands to the encoding thread
struct Job {
    update: Update,
    /// The frame and the tiles to show as video
    video: Option<(Arc<Vec<u8>>, Vec<u16>)>,
    rate: f64,
}

/// The encoder for what moves
#[derive(Default)]
struct VideoPart {
    encoder: Option<(Box<dyn VideoEncoder>, Settings)>,
    pic: I420,
    no_gpu: bool,
    /// Longest side of fluent video, reduced if this computer is too slow. 0 = not decided yet
    long: usize,
    /// Size for the speed of the network, in quarters, and since when
    quarters: usize,
    sized: Option<Instant>,
    /// Average time per picture, and how many pictures it is from
    ms: f64,
    n: u32,
}

impl VideoPart {
    fn name(&self) -> String {
        self.encoder.as_ref().map(|(e, _)| e.name().to_string()).unwrap_or_default()
    }

    fn broken(&mut self) {
        self.encoder = None;
        self.no_gpu = true;
    }

    fn encode(&mut self, rgba: &[u8], (w, h): (usize, usize), mut key: bool, sharp: bool, rate: f64) -> anyhow::Result<Option<Video>> {
        // Moving pictures may be smaller than the screen: that keeps them fluent, and exact pixels follow anyway
        let start = Instant::now();
        if self.long == 0 {
            self.long = w.max(h).min(2560);
        }
        if !sharp && self.n > 20 && self.ms > 20.0 && self.long > 1280 {
            self.long = (self.long * 3 / 4).max(1280);
            log::info!("{:.0} ms per picture is too slow, smaller video", self.ms);
        }
        // With few bits, a smaller picture looks better and stays fluent. Full size needs about 10 Mbps in Full HD
        let full = (self.long * self.long) as f64 * 2.7;
        let for_rate = |r: f64| if r > full { 4 } else if r > full / 2.0 { 3 } else { 2 };
        // Larger only with some reserve, so that it does not go back and forth
        let fits = for_rate(rate).min(for_rate(rate / 1.4).max(self.quarters));
        if self.quarters != fits && self.sized.is_none_or(|t| t.elapsed() > Duration::from_secs(if fits > self.quarters { 4 } else { 1 })) {
            (self.quarters, self.sized) = (fits, Some(Instant::now()));
        }
        let (long, short) = if sharp && self.quarters == 4 {
            (codec::MAX_LONG, codec::MAX_SHORT)
        } else if sharp {
            (w.max(h).min(codec::MAX_LONG) * 3 / 4, codec::MAX_SHORT)
        } else { (self.long * self.quarters / 4, 1600) };
        let (vw, vh) = convert::fit(w, h, long, short);
        let fps = if sharp { 30 } else { FPS };
        // More than this is hardly visible in motion, and large pictures take time to encode and send
        let useful = (vw * vh) as f64 * fps as f64 * 0.15;
        let bitrate = (rate * 0.8).min(useful) as u32;
        let want = Settings { w: vw, h: vh, fps, bitrate, max_qp: if sharp { 42 } else { 48 } };
        if self.encoder.as_ref().is_none_or(|(_, s)| Settings { bitrate, ..*s } != want) {
            let e = codec::open(want, !self.no_gpu)?;
            log::info!("video {vw}x{vh} on {}", e.name());
            self.encoder = Some((e, want));
            (self.ms, self.n) = (0.0, 0);
            key = true;
        }
        let (e, s) = self.encoder.as_mut().unwrap();
        if bitrate.abs_diff(s.bitrate) > s.bitrate / 10 {
            s.bitrate = bitrate;
            e.set_bitrate(bitrate);
        }
        if (self.pic.w, self.pic.h) != (vw, vh) {
            self.pic = I420::new(vw, vh);
        }
        if (vw, vh) == (w & !1, h & !1) {
            convert::to_i420(rgba, w, &mut self.pic);
        } else {
            convert::to_i420(&convert::shrink(rgba, w, h, vw, vh), vw, &mut self.pic);
        }
        let data = e.encode(&self.pic, key)?;
        self.n += 1;
        if self.n > 3 {
            // The first ones also prepare the encoder
            average(&mut self.ms, start);
        }
        Ok((!data.is_empty()).then(|| Video { w: vw as u16, h: vh as u16, data, tiles: Vec::new() }))
    }
}

// ---------------------------------------------------------------- viewer

#[derive(Default, Clone)]
pub struct Stats {
    pub fps: u32,
    pub mbps: f64,
    /// From capturing the screen to having the picture here
    pub latency_ms: f64,
    pub rtt_ms: u64,
    pub lost: u64,
    /// Time to decode a picture and to draw it
    pub decode_ms: f64,
    pub draw_ms: f64,
    /// Share of frames that needed video, 0 to 1
    pub video: f64,
}

/// Receives the remote screen into `canvas`, until `stop`.
pub fn view(
    track: Arc<TrackRemote>,
    reports: Arc<Mutex<Option<Arc<RTCDataChannel>>>>,
    canvas: Arc<Mutex<Canvas>>,
    stats: Arc<Mutex<Stats>>,
    on_change: impl Fn() + Send + 'static,
    rt: Handle,
    stop: Arc<AtomicBool>,
) {
    precise_timers();
    let (tx, rx) = std::sync::mpsc::channel::<(u64, Bytes)>();
    let done = stop.clone();
    rt.spawn(async move {
        while !done.load(Ordering::Relaxed) {
            match track.read_rtp().await {
                Ok((p, _)) if tx.send((micros(), p.payload.clone())).is_ok() => {}
                _ => break,
            }
        }
    });

    let restart = Arc::new(AtomicBool::new(false));
    let offset = Arc::new(AtomicU32::new(0)); // see Receiver::clock_offset
    let (update_tx, update_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let waiting = Arc::new(AtomicU32::new(0));
    {
        let (restart, offset, stats, stop) = (restart.clone(), offset.clone(), stats.clone(), stop.clone());
        let waiting = waiting.clone();
        spawn("receive", move || {
            let mut r = Receiver::new();
            let (mut since, mut bytes) = (Instant::now(), 0);
            while !stop.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(4)) {
                    Ok((at, p)) => {
                        for u in r.packet(&p, at) {
                            waiting.fetch_add(1, Ordering::Relaxed);
                            let _ = update_tx.send(u);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if restart.swap(false, Ordering::Relaxed) {
                    r.restart();
                }
                r.pace = {
                    let s = stats.lock().unwrap();
                    Pace { waiting: waiting.load(Ordering::Relaxed) as u16, work: (s.decode_ms.max(s.draw_ms) * 10.0) as u16 }
                };
                if let Some(report) = r.report(micros()) {
                    let dc = reports.lock().unwrap().clone();
                    if let Some(dc) = dc {
                        let _ = rt.block_on(dc.send(&Bytes::from(report)));
                    }
                }
                if since.elapsed() >= Duration::from_secs(1) {
                    let mut s = stats.lock().unwrap();
                    s.mbps = (r.bytes - bytes) as f64 * 8e-6 / since.elapsed().as_secs_f64();
                    s.rtt_ms = r.rtt() / 1000;
                    s.lost = r.lost;
                    offset.store(r.clock_offset(), Ordering::Relaxed);
                    (since, bytes) = (Instant::now(), r.bytes);
                }
            }
        });
    }
    // Decoding and drawing run side by side, so that each has the full time of a frame
    let (pic_tx, pic_rx) = std::sync::mpsc::sync_channel::<(Update, Option<Option<I420>>)>(1);
    let (times, done, again) = (stats.clone(), waiting.clone(), restart.clone());
    spawn("decode", move || {
        let mut decoder: Option<openh264::decoder::Decoder> = None;
        for data in update_rx {
            let Some(u) = Update::from_bytes(&data) else {
                log::warn!("invalid update, asking for a new picture");
                done.fetch_sub(1, Ordering::Relaxed);
                again.store(true, Ordering::Relaxed);
                continue;
            };
            let t = Instant::now();
            let pic = u.video.as_ref().map(|v| {
                if decoder.is_none() {
                    decoder = openh264::decoder::Decoder::new().ok();
                }
                decoder.as_mut().and_then(|d| decode(d, v))
            });
            match &pic {
                Some(None) => decoder = None,
                Some(_) => average(&mut times.lock().unwrap().decode_ms, t),
                None => times.lock().unwrap().decode_ms *= 0.9,
            }
            if pic_tx.send((u, pic)).is_err() {
                break;
            }
        }
    });
    spawn("draw", move || {
        let (mut since, mut frames, mut videos, mut latency) = (Instant::now(), 0u32, 0u32, 0.0);
        let mut broken = true;
        let mut first = true;
        #[cfg(debug_assertions)]
        let mut shown = 0;
        while !stop.load(Ordering::Relaxed) {
            let next = match pic_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(d) => Some(d),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if next.is_some() {
                waiting.fetch_sub(1, Ordering::Relaxed);
            }
            if let Some((u, pic)) = next.filter(|(u, _)| u.key || !broken) {
                let t = Instant::now();
                broken = matches!(pic, Some(None)) || !canvas.lock().unwrap().apply(&u, pic.flatten().as_ref());
                average(&mut stats.lock().unwrap().draw_ms, t);
                if broken {
                    log::warn!("could not show an update, asking for a new picture");
                    restart.store(true, Ordering::Relaxed);
                } else if std::mem::take(&mut first) {
                    log::info!("decoded frame #1 {}x{}", u.w, u.h);
                }
                on_change();
                #[cfg(debug_assertions)]
                {
                    shown = u.time;
                }
                if !u.is_empty() {
                    frames += 1;
                    videos += u.video.is_some() as u32;
                    let age = (micros() as u32).wrapping_sub(u.time as u32).wrapping_add(offset.load(Ordering::Relaxed));
                    latency += (age as i32).max(0) as f64 / 1000.0;
                }
            }
            if since.elapsed() >= Duration::from_secs(1) {
                #[cfg(debug_assertions)]
                if frames == 0 {
                    dump(&canvas.lock().unwrap().rgba, shown);
                }
                let mut s = stats.lock().unwrap();
                s.fps = (frames as f64 / since.elapsed().as_secs_f64()).round() as u32;
                if frames > 0 {
                    s.latency_ms = latency / frames as f64;
                    s.video = videos as f64 / frames as f64;
                    log::info!(
                        "viewing {} fps, {:.1} Mbps, latency {:.0} ms, rtt {} ms, lost {}, video {:.0}%, decode {:.1} draw {:.1} ms",
                        s.fps,
                        s.mbps,
                        s.latency_ms,
                        s.rtt_ms,
                        s.lost,
                        s.video * 100.0,
                        s.decode_ms,
                        s.draw_ms
                    );
                }
                (since, frames, videos, latency) = (Instant::now(), 0, 0, 0.0);
            }
        }
    });
}

/// For tests that compare both sides: UNIVIEW_DUMP=folder gets the picture whenever nothing moves, named after the
/// last update that changed it
#[cfg(debug_assertions)]
fn dump(rgba: &[u8], time: u64) {
    if let Some(dir) = std::env::var_os("UNIVIEW_DUMP") {
        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{time}.raw")), rgba);
    }
}

fn average(ms: &mut f64, since: Instant) {
    *ms += (since.elapsed().as_secs_f64() * 1e3 - *ms) * 0.1;
}

fn decode(d: &mut openh264::decoder::Decoder, v: &Video) -> Option<I420> {
    use openh264::formats::YUVSource;
    let yuv = match d.decode(&v.data) {
        Ok(y) => y?,
        Err(e) => {
            log::warn!("decode: {e}");
            return None;
        }
    };
    let (w, h) = (v.w as usize, v.h as usize);
    if yuv.dimensions() != (w, h) || w < 2 || h < 2 {
        return None;
    }
    let mut out = I420::new(w, h);
    let (sy, su, sv) = yuv.strides();
    let (y, u, vv) = out.planes_mut();
    for (dst, src, stride, w) in [(y, yuv.y(), sy, w), (u, yuv.u(), su, w / 2), (vv, yuv.v(), sv, w / 2)] {
        dst.chunks_exact_mut(w).zip(src.chunks(stride)).for_each(|(d, s)| d.copy_from_slice(&s[..w]));
    }
    Some(out)
}

// ---------------------------------------------------------------- mouse pointer of the host

/// Position (0..1 on `screen`) and shape of the mouse pointer. Elsewhere it is part of the picture.
#[cfg(windows)]
pub fn pointer(screen: Option<proto::Screen>) -> Option<(f32, f32, &'static str)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let mut info: CURSORINFO = std::mem::zeroed();
        info.cbSize = size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut info) == 0 {
            return None;
        }
        let s = screen?;
        let (x, y) = (info.ptScreenPos.x - s.x, info.ptScreenPos.y - s.y);
        let here = (0..s.w as i32).contains(&x) && (0..s.h as i32).contains(&y);
        let shape = if info.flags & CURSOR_SHOWING == 0 || !here {
            "none"
        } else {
            [
                (IDC_ARROW, "arrow"),
                (IDC_IBEAM, "text"),
                (IDC_HAND, "hand"),
                (IDC_WAIT, "wait"),
                (IDC_APPSTARTING, "progress"),
                (IDC_CROSS, "cross"),
                (IDC_SIZEWE, "ew"),
                (IDC_SIZENS, "ns"),
                (IDC_SIZENWSE, "nwse"),
                (IDC_SIZENESW, "nesw"),
                (IDC_SIZEALL, "move"),
                (IDC_NO, "no"),
            ]
            .into_iter()
            .find(|(id, _)| LoadCursorW(std::ptr::null_mut(), *id) == info.hCursor)
            .map_or("arrow", |(_, name)| name)
        };
        if !here {
            return Some((0.0, 0.0, shape));
        }
        Some((x as f32 / s.w.max(1) as f32, y as f32 / s.h.max(1) as f32, shape))
    }
}

#[cfg(not(windows))]
pub fn pointer(_screen: Option<proto::Screen>) -> Option<(f32, f32, &'static str)> {
    None
}
