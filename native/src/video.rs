//! Screen capture, and the H.264 stream for versions before 0.4 (see stream.rs for the current one).

use crate::proto;
use bytes::Bytes;
use openh264::decoder::Decoder;
use openh264::encoder::{Encoder, EncoderConfig};
use openh264::formats::{YUVBuffer, YUVSource};
use openh264::OpenH264API;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use webrtc::data_channel::RTCDataChannel;

const FPS: u32 = 25;
const MAX_WIDTH: u32 = 1920;
/// Most encoded video allowed to wait in the send queue. Kept small so a slow network drops
/// frames (lower fps) instead of building up seconds of delay; input shares the same connection.
const MAX_BUFFERED: usize = 192 * 1024;
const BITRATE: u32 = 3_000_000;

/// The monitor with this number, otherwise the primary one
fn monitor(id: u32) -> anyhow::Result<xcap::Monitor> {
    let monitors = xcap::Monitor::all()?;
    let wanted = monitors.iter().position(|m| id != 0 && m.id().is_ok_and(|i| i == id || fake(i) == Some(id)));
    let i = wanted.or_else(|| monitors.iter().position(|m| m.is_primary().unwrap_or(false))).unwrap_or(0);
    monitors.into_iter().nth(i).ok_or_else(|| anyhow::anyhow!("no monitor found"))
}

/// For tests on computers with one monitor: UNIVIEW_FAKE_SCREEN=1 makes each monitor appear twice.
fn fake(id: u32) -> Option<u32> {
    (cfg!(debug_assertions) && std::env::var_os("UNIVIEW_FAKE_SCREEN").is_some()).then(|| id ^ 1 << 31)
}

pub fn screens() -> Vec<proto::Screen> {
    let describe = |m: &xcap::Monitor| {
        Some(proto::Screen {
            id: m.id().ok()?,
            name: m.friendly_name().or_else(|_| m.name()).unwrap_or_default(),
            x: m.x().ok()?,
            y: m.y().ok()?,
            w: m.width().ok()?,
            h: m.height().ok()?,
            primary: m.is_primary().unwrap_or(false),
        })
    };
    let mut list: Vec<_> = xcap::Monitor::all().unwrap_or_default().iter().filter_map(describe).collect();
    let copies: Vec<_> = list.iter().filter_map(|s| Some(proto::Screen { id: fake(s.id)?, primary: false, ..s.clone() })).collect();
    list.extend(copies);
    // The same order as on the desk
    list.sort_by_key(|s| (s.x, s.y));
    list
}

/// RGBA -> I420 (BT.601), also rounds to even dimensions and downscales by 1/2 if the screen is very wide (2K/4K).
/// Hand-written with integer math because openh264's generic converter is slow (~70ms/frame).
pub fn rgba_to_i420(sw: u32, sh: u32, src: &[u8]) -> (u32, u32, Vec<u8>) {
    let step = if sw > MAX_WIDTH { 2usize } else { 1 };
    let (sw, sh) = (sw as usize, sh as usize);
    let w = (sw / step) & !1;
    let h = (sh / step) & !1;
    let (cw, ch) = (w / 2, h / 2);
    let mut out = vec![0u8; w * h + 2 * cw * ch];
    if w == 0 || h == 0 || src.len() < sw * sh * 4 {
        return (0, 0, Vec::new());
    }
    let (y_plane, uv) = out.split_at_mut(w * h);
    let (u_plane, v_plane) = uv.split_at_mut(cw * ch);
    let row_stride = sw * 4;
    for cy in 0..ch {
        let r0 = &src[(cy * 2 * step) * row_stride..][..row_stride];
        let r1 = &src[((cy * 2 + 1) * step) * row_stride..][..row_stride];
        let (y0, y1) = y_plane[cy * 2 * w..(cy * 2 + 2) * w].split_at_mut(w);
        for cx in 0..cw {
            let (mut sr, mut sg, mut sb) = (0i32, 0i32, 0i32);
            for dx in 0..2 {
                let x = cx * 2 + dx;
                let i = x * step * 4;
                for (row, yrow) in [(r0, &mut *y0), (r1, &mut *y1)] {
                    let (r, g, b) = (row[i] as i32, row[i + 1] as i32, row[i + 2] as i32);
                    yrow[x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
                    sr += r;
                    sg += g;
                    sb += b;
                }
            }
            let (r, g, b) = (sr >> 2, sg >> 2, sb >> 2);
            u_plane[cy * cw + cx] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
            v_plane[cy * cw + cx] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
        }
    }
    (w as u32, h as u32, out)
}

/// Frame source: continuous capture (Windows/macOS) or one screenshot at a time (Linux / fallback).
pub enum Source {
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    Stream { _rec: xcap::VideoRecorder, rx: xcap::FrameReceiver },
    Shot(xcap::Monitor),
}

impl Source {
    pub fn open(fps: u32, screen: u32) -> anyhow::Result<Self> {
        let _ = fps; // only for continuous capture
        let monitor = monitor(screen)?;
        // Linux: xcap has no continuous capture yet -> take individual screenshots
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let opts = xcap::VideoRecorderOptions::default().fps(fps);
            match monitor.video_recorder_with_options(opts) {
                Ok((rec, rx)) => match rec.start() {
                    Ok(()) => return Ok(Source::Stream { _rec: rec, rx }),
                    Err(e) => log::warn!("failed to start continuous screen capture: {e}"),
                },
                Err(e) => log::warn!("video_recorder: {e}"),
            }
        }
        Ok(Source::Shot(monitor))
    }

    /// Screenshots have no pace of their own: keep to about 30 per second.
    pub fn pace(&self, since: Instant) {
        if let Source::Shot(_) = self {
            std::thread::sleep(Duration::from_millis(33).saturating_sub(since.elapsed()));
        }
    }

    /// New frame (width, height, RGBA). None = screen unchanged / no new frame within `wait`.
    pub fn next(&mut self, wait: Duration) -> Option<(u32, u32, Vec<u8>)> {
        match self {
            Source::Stream { rx, .. } => {
                let mut frame = rx.recv_timeout(wait).ok()?;
                while let Ok(f) = rx.try_recv() {
                    frame = f; // keep only the newest frame
                }
                (!frame.raw.is_empty()).then_some((frame.width, frame.height, frame.raw))
            }
            Source::Shot(m) => match m.capture_image() {
                Ok(img) => Some((img.width(), img.height(), img.into_raw())),
                Err(e) => {
                    log::warn!("capture: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                    None
                }
            },
        }
    }
}

pub fn new_encoder() -> anyhow::Result<Encoder> {
    use openh264::encoder::{BitRate, Complexity, FrameRate, UsageType};
    let cfg = EncoderConfig::new()
        .usage_type(UsageType::ScreenContentRealTime)
        .complexity(Complexity::Low)
        .bitrate(BitRate::from_bps(BITRATE))
        .max_frame_rate(FrameRate::from_hz(FPS as f32));
    Ok(Encoder::with_api_config(OpenH264API::from_source(), cfg)?)
}

/// Host-side loop: capture -> encode -> send, until `stop`.
pub fn stream_screen(dc: Arc<RTCDataChannel>, rt: Handle, stop: Arc<AtomicBool>, keyframe: Arc<AtomicBool>) {
    let mut source = match Source::open(FPS, 0) {
        Ok(s) => s,
        Err(e) => {
            log::error!("failed to open screen: {e}");
            return;
        }
    };
    let mut encoder: Option<(Encoder, u32, u32)> = None;
    let mut last: Option<(u32, u32, Vec<u8>)> = None;
    let frame_time = Duration::from_millis(1000 / FPS as u64);
    let mut sent = 0u64;

    while !stop.load(Ordering::Relaxed) {
        let t0 = Instant::now();
        // Slow network: skip this round instead of queueing up (lower latency)
        if rt.block_on(dc.buffered_amount()) > MAX_BUFFERED {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        let want_key = keyframe.swap(false, Ordering::Relaxed);
        let (w, h, i420) = match source.next(Duration::from_millis(200)) {
            Some((sw, sh, raw)) => {
                let p = rgba_to_i420(sw, sh, &raw);
                last = Some(p.clone());
                p
            }
            // Screen is static: only resend when the viewer requests a keyframe
            None => match (&last, want_key) {
                (Some(l), true) => l.clone(),
                _ => {
                    if want_key {
                        keyframe.store(true, Ordering::Relaxed);
                    }
                    continue;
                }
            },
        };
        if w == 0 || h == 0 {
            continue;
        }
        if encoder.as_ref().map(|(_, ew, eh)| (*ew, *eh)) != Some((w, h)) {
            match new_encoder() {
                Ok(e) => encoder = Some((e, w, h)),
                Err(e) => {
                    log::error!("encoder: {e}");
                    return;
                }
            }
        }
        let (enc, _, _) = encoder.as_mut().unwrap();
        if want_key {
            enc.force_intra_frame();
        }
        let t_cap = t0.elapsed();
        let yuv = YUVBuffer::from_vec(i420, w as usize, h as usize);
        let t_yuv = t0.elapsed();
        let data = match enc.encode(&yuv) {
            Ok(bs) => bs.to_vec(),
            Err(e) => {
                log::warn!("encode: {e}");
                continue;
            }
        };
        if data.is_empty() {
            continue;
        }
        for chunk in proto::chunk_frame(&data) {
            if rt.block_on(dc.send(&Bytes::from(chunk))).is_err() {
                return; // channel closed
            }
        }
        sent += 1;
        if sent == 1 || sent % 100 == 0 {
            log::info!(
                "sent frame #{sent} {w}x{h} ({} KB) capture {:?} yuv {:?} total {:?}",
                data.len() / 1024,
                t_cap,
                t_yuv - t_cap,
                t0.elapsed()
            );
        }
        if let Some(rest) = frame_time.checked_sub(t0.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

/// Decoded frame, ready to display.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Viewer-side decoder. `on_frame` receives new images; `on_error` is used to request a keyframe.
pub fn spawn_decoder(
    on_frame: impl Fn(Frame) + Send + 'static,
    on_error: impl Fn() + Send + 'static,
) -> std::sync::mpsc::Sender<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::Builder::new()
        .name("decode".into())
        .spawn(move || {
            let mut decoder = match Decoder::new() {
                Ok(d) => d,
                Err(e) => {
                    log::error!("decoder: {e}");
                    return;
                }
            };
            let mut last_err = Instant::now() - Duration::from_secs(10);
            while let Ok(first) = rx.recv() {
                // If several frames piled up: decode all of them (H.264 needs the full sequence) but only display the last
                let mut pending = vec![first];
                while let Ok(f) = rx.try_recv() {
                    pending.push(f);
                }
                let n = pending.len();
                for (i, data) in pending.into_iter().enumerate() {
                    match decoder.decode(&data) {
                        Ok(Some(yuv)) if i + 1 == n => {
                            let (w, h) = yuv.dimensions();
                            let mut rgba = vec![0u8; w * h * 4];
                            yuv.write_rgba8(&mut rgba);
                            on_frame(Frame { width: w, height: h, rgba });
                        }
                        Ok(_) => {}
                        Err(e) => {
                            if last_err.elapsed() > Duration::from_secs(1) {
                                log::warn!("decode: {e}");
                                last_err = Instant::now();
                                on_error();
                            }
                        }
                    }
                }
            }
        })
        .expect("spawn decode thread");
    tx
}
