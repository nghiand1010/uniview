//! Đồng bộ clipboard (chữ và ảnh) giữa 2 máy qua DataChannel "clip".
//!
//! Mỗi bên có 1 luồng: định kỳ đọc clipboard của máy mình, thấy đổi thì gửi sang;
//! nhận được từ máy kia thì ghi vào clipboard máy mình (và ghi nhớ để không gửi ngược lại).
//! Khi người điều khiển bấm Ctrl+V, viewer gửi clipboard mới nhất kèm cờ "dán ngay" để
//! máy được điều khiển dán đúng nội dung vừa nhận (tránh dán nội dung cũ).
//!
//! Gói tin (đã ghép từ các mảnh của proto::chunk_frame): [loại | cờ] + dữ liệu
//!   loại 1 = chữ UTF-8, 2 = ảnh PNG, 3 = chỉ dán; cờ 0x80 = dán ngay sau khi ghi.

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
/// Đọc ảnh tốn thời gian hơn: trên macOS/Linux (không có số thứ tự clipboard) chỉ kiểm tra mỗi 1 giây
const IMAGE_POLL: Duration = Duration::from_millis(1000);

enum Cmd {
    Incoming(Vec<u8>),
    Paste,
}

/// Tay cầm để giao diện yêu cầu "dán" (Ctrl+V) qua kênh clipboard.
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

/// Một đối tượng clipboard dùng suốt đời chương trình (trên Linux, nội dung ta ghi chỉ còn khi nó còn sống).
fn board() -> &'static Mutex<Option<arboard::Clipboard>> {
    static B: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
    B.get_or_init(|| {
        Mutex::new(match arboard::Clipboard::new() {
            Ok(c) => Some(c),
            Err(e) => {
                log::warn!("không mở được clipboard: {e}");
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

/// Số thứ tự clipboard của Windows: tăng mỗi khi clipboard đổi (kiểm tra rất rẻ).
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

/// Trả về (nội dung, có dán ngay không)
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

/// Gắn đồng bộ clipboard vào kênh `dc`.
/// - `allowed`: có được phép đồng bộ lúc này không (máy được điều khiển: chỉ khi cho phép điều khiển).
/// - `on_paste`: máy được điều khiển truyền vào hàm bấm Ctrl+V; viewer truyền None.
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
        log::info!("clipboard: gửi loại {} ({} byte)", payload[0], payload.len());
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
            // Không gửi nội dung đang có sẵn lúc mới kết nối, chỉ gửi khi người dùng copy cái mới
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
                        log::info!("clipboard: nhận loại {} ({} byte)", data.first().copied().unwrap_or(0), data.len());
                        let Some((content, paste)) = decode(&data) else { continue };
                        if let Some(c) = content {
                            write(c);
                            // Đọc lại đúng như vòng kiểm tra sẽ đọc, để không gửi ngược sang máy kia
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
                        // Windows: chỉ đọc khi số thứ tự clipboard đổi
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
                        // Chưa tới lượt kiểm tra ảnh và không có chữ: giữ nguyên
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
