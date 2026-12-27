//! Chat between the two people of a session, over the "chat" DataChannel in both directions, as JSON.
//!
//! Messages outlive the connection: whatever the other side has not confirmed is sent again when the session is
//! resumed. Nothing is written to disk or to the log, and the conversation is gone when the session ends.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;
use webrtc::data_channel::RTCDataChannel;

/// Characters in one message
pub const MAX_LEN: usize = 2000;
/// Older messages are dropped
const MAX_LINES: usize = 1000;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Msg {
    /// First message on every connection: this version has a chat. Versions before 0.5 ignore the channel.
    Hello,
    /// Numbers start at 1 and grow within a session
    Say { id: u64, text: String },
    /// Message `id` has arrived
    Got { id: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    id: u64,
    pub mine: bool,
    pub text: String,
    /// Mine: the other side has it
    pub delivered: bool,
}

#[derive(Default)]
struct State {
    /// Number of the connection in use
    link: u64,
    out: Option<UnboundedSender<Msg>>,
    supported: bool,
    lines: Vec<Line>,
    last_sent: u64,
    last_received: u64,
    unread: usize,
}

impl State {
    fn add(&mut self, line: Line) {
        self.lines.push(line);
        if self.lines.len() > MAX_LINES {
            self.lines.remove(0);
        }
    }

    fn tell(&self, msg: Msg) {
        if let Some(out) = &self.out {
            let _ = out.send(msg);
        }
    }

    fn undelivered(&self) -> Vec<Msg> {
        self.lines.iter().filter(|l| l.mine && !l.delivered).map(|l| Msg::Say { id: l.id, text: l.text.clone() }).collect()
    }

    fn receive(&mut self, msg: Msg) {
        match msg {
            Msg::Hello => self.supported = true,
            Msg::Say { id, text } => {
                self.tell(Msg::Got { id });
                // Sent again because our confirmation got lost
                if id <= self.last_received {
                    return;
                }
                self.last_received = id;
                let text = clean(&text);
                if !text.is_empty() {
                    self.unread += 1;
                    self.add(Line { id, mine: false, text, delivered: true });
                }
            }
            Msg::Got { id } => {
                if let Some(l) = self.lines.iter_mut().find(|l| l.mine && l.id == id) {
                    l.delivered = true;
                }
            }
        }
    }
}

/// Without characters that could make a message look like something else, and not longer than allowed.
fn clean(text: &str) -> String {
    let hidden = |c: char| (c.is_control() && c != '\n') || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.trim().chars().filter(|c| !hidden(*c)).take(MAX_LEN).collect()
}

/// Split a message into (text, is it a web address?). Addresses are shown in full, so what is clicked is what opens.
pub fn parts(text: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = [rest.find("https://"), rest.find("http://")].into_iter().flatten().min() {
        let (before, link) = rest.split_at(start);
        let end = link.find(char::is_whitespace).unwrap_or(link.len());
        let end = link[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"', '\'', '>']).len();
        if !before.is_empty() {
            out.push((before, false));
        }
        out.push((&link[..end], link[..end].len() > "https://".len()));
        rest = &link[end..];
    }
    if !rest.is_empty() {
        out.push((rest, false));
    }
    out
}

pub struct Chat {
    state: Mutex<State>,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Chat {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { state: Mutex::default(), changed: Box::new(changed) })
    }

    /// The other side has a chat too. Stays true while a session is being resumed.
    pub fn supported(&self) -> bool {
        self.state.lock().unwrap().supported
    }

    pub fn lines(&self) -> Vec<Line> {
        self.state.lock().unwrap().lines.clone()
    }

    pub fn unread(&self) -> usize {
        self.state.lock().unwrap().unread
    }

    pub fn mark_read(&self) {
        self.state.lock().unwrap().unread = 0;
    }

    pub fn say(&self, text: &str) {
        let text = clean(text);
        if text.is_empty() {
            return;
        }
        let mut s = self.state.lock().unwrap();
        s.last_sent += 1;
        let id = s.last_sent;
        s.add(Line { id, mine: true, text: text.clone(), delivered: false });
        s.tell(Msg::Say { id, text });
    }

    /// The session is over for good.
    pub fn end(&self) {
        let mut s = self.state.lock().unwrap();
        *s = State { link: s.link + 1, ..Default::default() };
    }

    /// Use this channel until `stop`.
    pub fn attach(self: &Arc<Self>, dc: Arc<RTCDataChannel>, stop: Arc<AtomicBool>) {
        let (tx, mut rx) = unbounded_channel();
        let link = {
            let mut s = self.state.lock().unwrap();
            s.link += 1;
            s.out = Some(tx);
            s.link
        };
        let me = self.clone();
        dc.on_message(Box::new(move |m: DataChannelMessage| {
            let mut s = me.state.lock().unwrap();
            if s.link == link {
                match serde_json::from_slice(&m.data) {
                    Ok(msg) => s.receive(msg),
                    Err(_) => log::warn!("invalid chat message"),
                }
            }
            drop(s);
            (me.changed)();
            Box::pin(async {})
        }));
        let me = self.clone();
        tokio::spawn(async move {
            while dc.ready_state() != RTCDataChannelState::Open {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            // Messages written before the channel opened are also in `rx`; the other side ignores the second copy
            let mut first = vec![Msg::Hello];
            first.extend(me.state.lock().unwrap().undelivered());
            for msg in first {
                send(&dc, &msg).await;
            }
            // Ends when `end` or the next `attach` drops the sender
            while let Some(msg) = rx.recv().await {
                if stop.load(Ordering::Relaxed) || !send(&dc, &msg).await {
                    return;
                }
            }
        });
    }
}

async fn send(dc: &RTCDataChannel, msg: &Msg) -> bool {
    dc.send_text(serde_json::to_string(msg).unwrap_or_default()).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(c: &Chat) -> Vec<String> {
        c.lines().into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn nothing_is_lost_or_doubled_when_the_connection_breaks() {
        let (a, b) = (Chat::new(|| {}), Chat::new(|| {}));
        let deliver = |msgs: Vec<Msg>| msgs.into_iter().for_each(|m| b.state.lock().unwrap().receive(m));
        a.say("one");
        a.say("two");
        // Both arrive, but only the first confirmation comes back
        deliver(a.state.lock().unwrap().undelivered());
        a.state.lock().unwrap().receive(Msg::Got { id: 1 });
        a.say("three");
        let again = a.state.lock().unwrap().undelivered();
        assert_eq!(again.len(), 2);
        deliver(again);
        assert_eq!(texts(&b), ["one", "two", "three"]);
        assert_eq!(b.unread(), 3);
        b.end();
        assert!(b.lines().is_empty() && b.unread() == 0);
        // Numbers start again with the next session
        deliver(vec![Msg::Say { id: 1, text: "new".into() }]);
        assert_eq!(texts(&b), ["new"]);
    }

    #[test]
    fn messages_are_cleaned_and_limited() {
        assert_eq!(clean("  Xin chào\u{202e}\u{7}\nbạn ệ "), "Xin chào\nbạn ệ");
        assert_eq!(clean(&"ệ".repeat(MAX_LEN + 5)).chars().count(), MAX_LEN);
        let c = Chat::new(|| {});
        c.say(" \n ");
        assert!(c.lines().is_empty());
        (0..MAX_LINES + 5).for_each(|i| c.say(&i.to_string()));
        assert_eq!((c.lines().len(), c.lines()[0].text.as_str()), (MAX_LINES, "5"));
    }

    #[test]
    fn only_web_addresses_are_links() {
        assert_eq!(parts("xem https://a.vn/x?y=1, nhé"), [("xem ", false), ("https://a.vn/x?y=1", true), (", nhé", false)]);
        assert_eq!(parts("http://a.vn https://b.vn"), [("http://a.vn", true), (" ", false), ("https://b.vn", true)]);
        assert_eq!(parts("file:///c:/x javascript:x"), [("file:///c:/x javascript:x", false)]);
        for odd in ["https://", "https://...", "http://\nệ", "ệhttps://ệ"] {
            assert_eq!(parts(odd).iter().map(|p| p.0).collect::<String>(), odd);
        }
    }
}
