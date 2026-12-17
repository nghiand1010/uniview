//! Giao thức giữa 2 máy qua WebRTC DataChannel.
//! - Kênh "video": các khung hình H.264 (Annex B) được cắt thành nhiều mảnh.
//! - Kênh "input": sự kiện chuột/bàn phím dạng JSON (viewer -> host).

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Input {
    /// Toạ độ chuẩn hoá 0..1 trên màn hình host
    Move { x: f32, y: f32 },
    /// b: 0 trái, 1 phải, 2 giữa
    Button { b: u8, down: bool, x: f32, y: f32 },
    Wheel { dx: f32, dy: f32 },
    /// Phím đặc biệt / tổ hợp phím (tên theo egui::Key, hoặc "Ctrl", "Shift", "Alt", "Meta")
    Key { k: String, down: bool },
    /// Chuỗi ký tự đã gõ (hỗ trợ tiếng Việt / unicode)
    Text { s: String },
    /// Viewer yêu cầu host gửi lại khung hình đầy đủ (I-frame)
    Keyframe,
}

pub const CHUNK: usize = 16 * 1024;
const START: u8 = 0xF0;
const CONT: u8 = 0xF1;

/// Cắt 1 khung hình đã nén thành các mảnh nhỏ để gửi qua DataChannel.
pub fn chunk_frame(frame: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::with_capacity(frame.len() / CHUNK + 1);
    let mut first = Vec::with_capacity(CHUNK + 5);
    first.push(START);
    first.extend_from_slice(&(frame.len() as u32).to_be_bytes());
    let take = frame.len().min(CHUNK);
    first.extend_from_slice(&frame[..take]);
    out.push(first);
    let mut pos = take;
    while pos < frame.len() {
        let end = (pos + CHUNK).min(frame.len());
        let mut c = Vec::with_capacity(end - pos + 1);
        c.push(CONT);
        c.extend_from_slice(&frame[pos..end]);
        out.push(c);
        pos = end;
    }
    out
}

/// Ghép các mảnh lại thành khung hình (kênh có thứ tự + tin cậy nên chỉ cần nối tiếp).
#[derive(Default)]
pub struct Reassembler {
    buf: Vec<u8>,
    want: usize,
}

impl Reassembler {
    pub fn push(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let (&tag, rest) = data.split_first()?;
        match tag {
            START if rest.len() >= 4 => {
                self.want = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
                self.buf.clear();
                self.buf.extend_from_slice(&rest[4..]);
            }
            CONT if self.want > 0 => self.buf.extend_from_slice(rest),
            _ => return None,
        }
        if self.want > 0 && self.buf.len() >= self.want {
            self.want = 0;
            return Some(std::mem::take(&mut self.buf));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        for len in [0usize, 1, CHUNK - 1, CHUNK, CHUNK + 1, 5 * CHUNK + 123] {
            let frame: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let mut r = Reassembler::default();
            let mut got = None;
            for c in chunk_frame(&frame) {
                if let Some(f) = r.push(&c) {
                    got = Some(f);
                }
            }
            if len == 0 {
                assert!(got.is_none());
            } else {
                assert_eq!(got.unwrap(), frame);
            }
        }
    }
}
