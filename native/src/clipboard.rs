//! Clipboard sync (text and images) between the two machines over the "clip" DataChannel.
//!
//! Each side runs one thread: it periodically reads the local clipboard and sends it when it changes;
//! content received from the other machine is written to the local clipboard (and remembered so it is not echoed back).
//! When the controller presses Ctrl+V, the viewer sends the latest clipboard with a "paste now" flag so
//! the controlled machine pastes exactly the content just received (not stale content).
//!
//! Packet (reassembled from proto::chunk_frame pieces): [kind | flags] + data
//!   kind 1 = UTF-8 text, 2 = PNG image, 3 = paste only; flag 0x80 = paste right after writing.

use crate::proto::{chunk_frame, Reassembler};
use bytes::Bytes;
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;

const TEXT: u8 = 1;
const IMAGE: u8 = 2;
const PASTE_ONLY: u8 = 3;
const PASTE: u8 = 0x80;
const MAX_TEXT: usize = 4 * 1024 * 1024;
const MAX_IMAGE_PX: usize = 8192 * 8192;
const POLL: Duration = Duration::from_millis(300);
/// Reading images is more expensive: on macOS/Linux (no clipboard sequence number) only check every 1 second
const IMAGE_POLL: Duration = Duration::from_millis(1000);

enum Cmd {
    Incoming(Vec<u8>),
    Paste,
}

/// Handle that lets the UI request a "paste" (Ctrl+V) through the clipboard channel.
pub struct Clip {
    tx: Sender<Cmd>,
}

impl Clip {
    pub fn paste(&self) {
        let _ = self.tx.send(Cmd::Paste);
    }
}

#[derive(Clone)]
enum Content {
    Text(String),
    Image { w: usize, h: usize, rgba: Vec<u8> },
}

/// A single clipboard object kept for the program's lifetime (on Linux, content we set only persists while it is alive).
fn board() -> &'static Mutex<Option<arboard::Clipboard>> {
    static B: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
    B.get_or_init(|| {
        Mutex::new(match arboard::Clipboard::new() {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("failed to open clipboard: {e}");
                None
            }
        })
    })
}

fn read(with_image: bool) -> Option<Content> {
    let mut g = board().lock().unwrap();
    let cb = g.as_mut()?;
    if let Ok(t) = cb.get_text() {
        if !t.is_empty() {
            return Some(Content::Text(t));
        }
    }
    if with_image {
        if let Ok(img) = cb.get_image() {
            return Some(Content::Image { w: img.width, h: img.height, rgba: img.bytes.into_owned() });
        }
    }
    None
}

fn write(c: Content) {
    let mut g = board().lock().unwrap();
    let Some(cb) = g.as_mut() else { return };
    let r = match c {
        Content::Text(t) => cb.set_text(t),
        Content::Image { w, h, rgba } => cb.set_image(arboard::ImageData { width: w, height: h, bytes: Cow::Owned(rgba) }),
    };
    if let Err(e) = r {
        log::warn!("ghi clipboard: {e}");
    }
}

fn hash(c: &Option<Content>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match c {
        None => 0u8.hash(&mut h),
        Some(Content::Text(t)) => (1u8, t).hash(&mut h),
        Some(Content::Image { w, h: ht, rgba }) => (2u8, w, ht, rgba).hash(&mut h),
    }
    h.finish()
}

/// Windows clipboard sequence number: increments whenever the clipboard changes (very cheap to check).
#[cfg(windows)]
fn seq() -> Option<u32> {
    Some(unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() })
}
#[cfg(not(windows))]
fn seq() -> Option<u32> {
    None
}

fn encode(c: &Content, flags: u8) -> Option<Vec<u8>> {
    match c {
        Content::Text(t) => {
            if t.len() > MAX_TEXT {
                return None;
            }
            let mut out = Vec::with_capacity(t.len() + 1);
            out.push(TEXT | flags);
            out.extend_from_slice(t.as_bytes());
            Some(out)
        }
        Content::Image { w, h, rgba } => {
            if w * h > MAX_IMAGE_PX || rgba.len() != w * h * 4 {
                return None;
            }
            let mut out = vec![IMAGE | flags];
            let enc = image::codecs::png::PngEncoder::new_with_quality(
                &mut out,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::Adaptive,
            );
            use image::ImageEncoder;
            enc.write_image(rgba, *w as u32, *h as u32, image::ExtendedColorType::Rgba8).ok()?;
            Some(out)
        }
    }
}

/// Returns (content, whether to paste immediately)
fn decode(data: &[u8]) -> Option<(Option<Content>, bool)> {
    let (&head, body) = data.split_first()?;
    let paste = head & PASTE != 0;
    match head & !PASTE {
        TEXT => Some((Some(Content::Text(String::from_utf8_lossy(body).into_owned())), paste)),
        IMAGE => {
            let img = image::load_from_memory_with_format(body, image::ImageFormat::Png).ok()?.to_rgba8();
            let (w, h) = (img.width() as usize, img.height() as usize);
            if w * h > MAX_IMAGE_PX {
                return None;
            }
            Some((Some(Content::Image { w, h, rgba: img.into_raw() }), paste))
        }
        PASTE_ONLY => Some((None, true)),
        _ => None,
    }
}

/// Attach clipboard sync to channel `dc`.
/// - `allowed`: whether syncing is currently allowed (controlled machine: only when control is allowed).
/// - `on_paste`: the controlled machine passes a function that presses Ctrl+V; the viewer passes None.
pub fn attach(
    dc: Arc<RTCDataChannel>,
    rt: tokio::runtime::Handle,
    stop: Arc<AtomicBool>,
    allowed: Arc<dyn Fn() -> bool + Send + Sync>,
    on_paste: Option<Box<dyn Fn() + Send>>,
) -> Clip {
    let (tx, rx) = channel::<Cmd>();
    {
        let tx = tx.clone();
        let re = Mutex::new(Reassembler::default());
        dc.on_message(Box::new(move |m: DataChannelMessage| {
            if let Some(data) = re.lock().unwrap().push(&m.data) {
                let _ = tx.send(Cmd::Incoming(data));
            }
            Box::pin(async {})
        }));
    }

    let send = move |payload: Vec<u8>| {
        let dc = dc.clone();
        log::info!("clipboard: sent kind {} ({} bytes)", payload[0], payload.len());
        let chunks = chunk_frame(&payload);
        rt.block_on(async move {
            for c in chunks {
                if dc.send(&Bytes::from(c)).await.is_err() {
                    break;
                }
            }
        });
    };

    std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            // Do not send content already present at connect time; only send when the user copies something new
            let mut last = hash(&read(true));
            let mut last_seq = seq();
            let mut last_image_check = Instant::now();
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                match rx.recv_timeout(POLL) {
                    Ok(Cmd::Incoming(data)) => {
                        if !allowed() {
                            continue;
                        }
                        log::info!("clipboard: received kind {} ({} bytes)", data.first().copied().unwrap_or(0), data.len());
                        let Some((content, paste)) = decode(&data) else { continue };
                        if let Some(c) = content {
                            write(c);
                            // Read back exactly as the polling loop would, so it is not sent back to the other machine
                            last = hash(&read(true));
                            last_seq = seq();
                        }
                        if paste {
                            if let Some(f) = &on_paste {
                                f();
                            }
                        }
                    }
                    Ok(Cmd::Paste) => {
                        let cur = read(true);
                        let h = hash(&cur);
                        last_seq = seq();
                        let payload = match &cur {
                            Some(c) if h != last => encode(c, PASTE),
                            _ => None,
                        };
                        last = h;
                        send(payload.unwrap_or_else(|| vec![PASTE_ONLY]));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if !allowed() {
                            continue;
                        }
                        // Windows: only read when the clipboard sequence number changes
                        let with_image = match seq() {
                            Some(s) => {
                                if Some(s) == last_seq {
                                    continue;
                                }
                                last_seq = Some(s);
                                true
                            }
                            None => {
                                let due = last_image_check.elapsed() >= IMAGE_POLL;
                                if due {
                                    last_image_check = Instant::now();
                                }
                                due
                            }
                        };
                        let cur = read(with_image);
                        // Not yet time to check for images and no text: leave unchanged
                        if cur.is_none() && !with_image {
                            continue;
                        }
                        let h = hash(&cur);
                        if h != last {
                            last = h;
                            if let Some(payload) = cur.as_ref().and_then(|c| encode(c, 0)) {
                                send(payload);
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        })
        .ok();

    Clip { tx }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let t = Content::Text("Xin chào ệ".into());
        let (c, p) = decode(&encode(&t, PASTE).unwrap()).unwrap();
        assert!(p);
        assert!(matches!(c, Some(Content::Text(s)) if s == "Xin chào ệ"));
        let img = Content::Image { w: 3, h: 2, rgba: (0..24).collect() };
        let (c, p) = decode(&encode(&img, 0).unwrap()).unwrap();
        assert!(!p);
        match c {
            Some(Content::Image { w, h, rgba }) => assert_eq!((w, h, rgba), (3, 2, (0..24).collect::<Vec<u8>>())),
            _ => panic!(),
        }
        assert!(matches!(decode(&[PASTE_ONLY]), Some((None, true))));
    }
}
