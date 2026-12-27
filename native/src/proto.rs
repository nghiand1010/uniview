//! Protocol between the two machines over WebRTC DataChannels.
//! - "video" channel: H.264 frames (Annex B) split into chunks.
//! - "input" channel: mouse/keyboard events as JSON (viewer -> host).

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Input {
    /// Normalized 0..1 coordinates on the host screen
    Move { x: f32, y: f32 },
    /// b: 0 left, 1 right, 2 middle
    Button { b: u8, down: bool, x: f32, y: f32 },
    Wheel { dx: f32, dy: f32 },
    /// Special key / key combination (name per egui::Key, or "Ctrl", "Shift", "Alt", "Meta")
    Key { k: String, down: bool },
    /// Typed text (supports Vietnamese / Unicode)
    Text { s: String },
    /// Viewer asks the host to resend a full frame (I-frame)
    Keyframe,
}

/// Version of the messages between the two machines, sent with "connect" and "connect-response".
/// 1 (since 0.4): `Control` messages, resuming a session, waiting for the user to accept,
/// and the screen as exact tiles plus video over an RTP track (stream.rs) instead of the "video" channel.
pub const VERSION: u64 = 1;

/// Session messages, sent over the "input" channel in both directions. Older versions ignore them.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Control {
    /// Host -> viewer: secret that lets the viewer come back to this session without the password
    Session { token: String },
    /// The user ended the session (works even when the signaling server is unreachable)
    Bye,
    /// Host -> viewer: mouse pointer position (0..1) and shape, where it is not part of the picture
    Cursor { x: f32, y: f32, icon: String },
    /// Host -> viewer: what encodes the video
    Info { encoder: String },
    /// Viewer -> host: prefer sharp moving pictures (true) or fluent ones
    Quality { sharp: bool },
    /// Host -> viewer: what the viewer may do, and the host's operating system ("windows", "macos", "linux")
    /// `browse`: use all folders (files.rs); None = the host's version cannot do that (before 0.5)
    Access {
        control: bool,
        files: bool,
        #[serde(default)]
        browse: Option<bool>,
        os: String,
    },
    /// Host -> viewer: the monitors and which one is shown
    Screens { list: Vec<Screen>, current: u32 },
    /// Viewer -> host: show this monitor
    Show { id: u32 },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Screen {
    pub id: u32,
    pub name: String,
    /// Position and size on the host's desktop
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub primary: bool,
}

pub const CHUNK: usize = 16 * 1024;
const START: u8 = 0xF0;
const CONT: u8 = 0xF1;

/// Split one encoded frame into small chunks for sending over a DataChannel.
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

/// Reassemble chunks into a frame (the channel is ordered + reliable, so simple concatenation suffices).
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
