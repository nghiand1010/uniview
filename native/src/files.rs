//! File transfer between the two machines over the "files" DataChannel, in both directions.
//!
//! Text messages carry `Msg` as JSON, binary messages are [id, 8 bytes] + data. Transfers outlive the connection: when
//! the session is resumed, the sender offers unfinished files again and the receiver says how much it already has.
//! Files arrive in the Downloads folder under a cleaned name, never replace anything and are never opened.
//!
//! If the user of the controlled computer allows it (`Policy::Browse`), the other side may also look at its folders,
//! fetch files from them and choose the folder where a file arrives. The controlling computer never allows this.

use crate::browse::{self, Entry, Folder};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;
use webrtc::data_channel::RTCDataChannel;

const CHUNK: usize = 16 * 1024;
/// Unfinished transfers accepted from the other side at the same time
const MAX_OPEN: usize = 100;
/// We offer fewer than that at the same time; the others wait
const MAX_OFFERED: usize = 50;
/// Files that the other side may fetch at the same time
const MAX_FETCHED: usize = 5000;
/// Text in one message with folder entries, well below what a DataChannel can take (64 KB)
const MAX_PART: usize = 24_000;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Msg {
    /// Sender: I would like to send this
    Offer {
        id: u64,
        name: String,
        size: u64,
        /// Folder to put it in, only if `Policy::Browse` allows it
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dir: Option<String>,
    },
    /// Receiver: yes, starting at this position
    Accept { id: u64, from: u64 },
    Refuse { id: u64 },
    /// Sender: that was all
    End { id: u64, sha256: String },
    /// Receiver: whether the file arrived intact
    Result { id: u64, ok: bool },
    /// Either side
    Cancel { id: u64 },
    /// Send me this file, as an offer with this number
    Fetch { id: u64, path: String },
    /// What is in this folder?
    List { req: u64, path: String },
    /// Answer to `List`, in one or more parts
    Folder {
        req: u64,
        entries: Vec<Entry>,
        /// With the last part
        end: Option<FolderEnd>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct FolderEnd {
    parent: Option<String>,
    separator: String,
    more: bool,
    error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Incoming: the user has to decide
    Asking,
    /// Outgoing, or fetched from the other side: no answer yet
    Waiting,
    Active,
    /// Outgoing: everything sent, the other side is checking
    Checking,
    Done,
    Refused,
    Cancelled,
    Failed(String),
}

impl State {
    pub fn is_final(&self) -> bool {
        matches!(self, State::Done | State::Refused | State::Cancelled | State::Failed(_))
    }
}

/// What to do with files the other side offers
#[derive(Clone, Copy, PartialEq)]
pub enum Policy {
    /// Accept, and let the other side use all folders
    Browse,
    Accept,
    Ask,
    Refuse,
}

struct Io {
    file: File,
    hash: Sha256,
}

struct Transfer {
    id: u64,
    incoming: bool,
    name: String,
    size: u64,
    done: u64,
    state: State,
    /// Outgoing: the file. Incoming: the unfinished file, then the final one
    path: PathBuf,
    /// Incoming: folder to put it in instead of Downloads
    dir: Option<PathBuf>,
    /// Where it is on the other computer: the file to fetch, or the folder to send it to
    there: Option<String>,
    io: Option<Io>,
    /// Message to the other side that has not been sent yet
    tell: Option<Msg>,
}

impl Transfer {
    fn fail(&mut self, why: impl std::fmt::Display) {
        log::warn!("file {}: {why}", self.name);
        self.stop(State::Failed(why.to_string()));
        self.tell = Some(Msg::Cancel { id: self.id });
    }

    fn stop(&mut self, state: State) {
        self.state = state;
        self.io = None;
        if self.incoming && !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path); // only ever the unfinished file
            self.path.clear();
        }
    }
}

/// For the user interface
pub struct View {
    pub id: u64,
    pub incoming: bool,
    pub name: String,
    pub size: u64,
    pub done: u64,
    pub state: State,
    pub path: PathBuf,
}

/// Folders of the other computer
#[derive(Default)]
struct Browsing {
    /// The one shown here, and the number of our request for it
    shown: Folder,
    req: u64,
    /// Parts of the answer so far
    arriving: Vec<Entry>,
    /// Request that has not been sent yet
    ask: bool,
    /// The other side's latest request, waiting to be answered, and the answers on their way
    asked: Option<(u64, String)>,
    reading: bool,
    answers: VecDeque<Msg>,
}

pub struct Files {
    list: Mutex<Vec<Transfer>>,
    browsing: Mutex<Browsing>,
    /// Number of the connection in use; 0 = not connected
    link: AtomicU64,
    links: AtomicU64,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Files {
    pub fn new(changed: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { list: Mutex::default(), browsing: Mutex::default(), link: AtomicU64::new(0), links: AtomicU64::new(0), changed: Box::new(changed) })
    }

    pub fn connected(&self) -> bool {
        self.link.load(Ordering::Relaxed) != 0
    }

    pub fn view(&self) -> Vec<View> {
        let view = |t: &Transfer| View {
            id: t.id,
            incoming: t.incoming,
            name: t.name.clone(),
            size: t.size,
            done: t.done,
            state: t.state.clone(),
            path: t.path.clone(),
        };
        self.list.lock().unwrap().iter().map(view).collect()
    }

    /// Offer a file to the other side.
    pub fn send(&self, path: &Path) -> std::io::Result<()> {
        self.send_to(path, None)
    }

    /// ... for this folder there; None = Downloads.
    pub fn send_to(&self, path: &Path, there: Option<String>) -> std::io::Result<()> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(std::io::ErrorKind::IsADirectory.into());
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (id, size) = (rand::random(), meta.len());
        log::info!("offering {size} bytes");
        self.list.lock().unwrap().push(Transfer {
            id,
            incoming: false,
            tell: Some(Msg::Offer { id, name: name.clone(), size, dir: there.clone() }),
            name,
            size,
            done: 0,
            state: State::Waiting,
            path: path.into(),
            dir: None,
            there,
            io: None,
        });
        Ok(())
    }

    /// Get a file from the other computer into the folder `dir` here.
    pub fn fetch(&self, name: &str, size: u64, there: String, dir: PathBuf) {
        let id = rand::random();
        self.list.lock().unwrap().push(Transfer {
            id,
            incoming: true,
            tell: Some(Msg::Fetch { id, path: there.clone() }),
            name: clean_name(name),
            size,
            done: 0,
            state: State::Waiting,
            path: PathBuf::new(),
            dir: Some(dir),
            there: Some(there),
            io: None,
        });
    }

    /// Show a folder of the other computer: see `folder`.
    pub fn browse(&self, path: &str) {
        let mut b = self.browsing.lock().unwrap();
        b.req += 1;
        b.ask = true;
        b.arriving.clear();
        // Reading the same folder again: keep showing it until the answer is there
        if b.shown.path != path {
            b.shown = Folder { path: path.into(), ..Default::default() };
        }
        b.shown.loading = true;
    }

    pub fn folder(&self) -> Folder {
        self.browsing.lock().unwrap().shown.clone()
    }

    /// Answer the other side's request for a folder. May take a while.
    fn answer_folder(&self, req: u64, path: &str) {
        let folder = browse::read(path);
        let end = FolderEnd { parent: folder.parent, separator: folder.separator, more: folder.more, error: folder.error };
        let mut parts = Vec::new();
        let (mut part, mut size) = (Vec::new(), 0);
        for e in folder.entries {
            // Every byte of a name can become 6 in JSON
            let len = 80 + 6 * (e.name.len() + e.path.as_ref().map_or(0, String::len));
            if size + len > MAX_PART && !part.is_empty() {
                parts.push(Msg::Folder { req, entries: std::mem::take(&mut part), end: None });
                size = 0;
            }
            size += len;
            part.push(e);
        }
        parts.push(Msg::Folder { req, entries: part, end: Some(end) });
        let mut b = self.browsing.lock().unwrap();
        b.answers.extend(parts);
        b.reading = false;
    }

    /// The next request to answer, one at a time
    fn next_request(&self) -> Option<(u64, String)> {
        let mut b = self.browsing.lock().unwrap();
        if b.reading || !b.answers.is_empty() {
            return None;
        }
        let r = b.asked.take()?;
        b.reading = true;
        Some(r)
    }

    /// The user's answer to a file in state `Asking`.
    pub fn answer(&self, id: u64, yes: bool) {
        let mut list = self.list.lock().unwrap();
        if let Some(t) = list.iter_mut().find(|t| t.id == id && t.state == State::Asking) {
            if yes {
                begin(t);
            } else {
                t.stop(State::Cancelled);
                t.tell = Some(Msg::Refuse { id });
            }
        }
    }

    pub fn cancel(&self, id: u64) {
        let mut list = self.list.lock().unwrap();
        if let Some(t) = list.iter_mut().find(|t| t.id == id && !t.state.is_final()) {
            t.stop(State::Cancelled);
            t.tell = Some(Msg::Cancel { id });
        }
    }

    /// Remove what is finished from the list (not from the disk).
    pub fn clear(&self) {
        self.list.lock().unwrap().retain(|t| !t.state.is_final() || t.tell.is_some());
    }

    /// The session is over for good.
    pub fn end(&self) {
        self.link.store(0, Ordering::Relaxed);
        for t in self.list.lock().unwrap().iter_mut() {
            if !t.state.is_final() {
                t.stop(State::Cancelled);
            }
            t.tell = None;
        }
        // Keep counting, so that late answers are not taken for new ones
        let mut b = self.browsing.lock().unwrap();
        *b = Browsing { req: b.req + 1, reading: b.reading, ..Default::default() };
        drop(b);
        (self.changed)();
    }

    /// Use this channel until `stop`. While something more important needs the network,
    /// `limit` says how many bits per second are left for files.
    pub fn attach(self: &Arc<Self>, dc: Arc<RTCDataChannel>, rt: Handle, stop: Arc<AtomicBool>, limit: impl Fn() -> Option<f64> + Send + 'static, policy: impl Fn() -> Policy + Send + 'static) {
        let link = self.links.fetch_add(1, Ordering::Relaxed) + 1;
        // Bounded: a slow disk slows the sender down
        let (tx, mut rx) = tokio::sync::mpsc::channel::<DataChannelMessage>(64);
        dc.on_message(Box::new(move |m| {
            let tx = tx.clone();
            Box::pin(async move {
                let _ = tx.send(m).await;
            })
        }));
        let me = self.clone();
        let run = move || {
            while dc.ready_state() != RTCDataChannelState::Open {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            me.link.store(link, Ordering::Relaxed);
            (me.changed)();
            me.offer_again();
            let mut flow = Flow::new();
            let mut painted = Instant::now();
            let mut buffer = vec![0; CHUNK + 8];
            while !stop.load(Ordering::Relaxed) && me.link.load(Ordering::Relaxed) == link && dc.ready_state() == RTCDataChannelState::Open {
                for msg in me.to_tell() {
                    let text = serde_json::to_string(&msg).unwrap_or_default();
                    let _ = rt.block_on(dc.send_text(text));
                    (me.changed)();
                }
                if let Some((req, path)) = me.next_request() {
                    let me = me.clone();
                    std::thread::spawn(move || me.answer_folder(req, &path));
                }
                // Leave the connection to the mouse and keyboard while a lot is on its way
                if flow.checked.elapsed() > Duration::from_millis(10) {
                    flow.checked = Instant::now();
                    if let Some(rate) = limit() {
                        flow.gap = Duration::from_secs_f64(CHUNK as f64 * 8.0 / rate);
                        flow.back_until = Instant::now() + Duration::from_millis(300);
                    }
                }
                let room = flow.room(rt.block_on(dc.buffered_amount()));
                let sent = if room { me.next_chunk(&mut buffer) } else { None };
                if let Some(n) = sent {
                    if rt.block_on(dc.send(&Bytes::copy_from_slice(&buffer[..n]))).is_ok() {
                        flow.sent(n);
                    }
                }
                let wait = Duration::from_millis(if sent.is_some() { 0 } else if !room { 1 } else { 20 });
                let mut next = match rx.try_recv() {
                    Ok(m) => Some(m),
                    Err(_) if wait.is_zero() => None,
                    Err(_) => rt.block_on(async { tokio::time::timeout(wait, rx.recv()).await.ok().flatten() }),
                };
                while let Some(m) = next {
                    me.receive(&m, &policy);
                    next = rx.try_recv().ok();
                }
                if painted.elapsed() > Duration::from_millis(150) {
                    painted = Instant::now();
                    if me.list.lock().unwrap().iter().any(|t| !t.state.is_final()) {
                        (me.changed)();
                    }
                }
            }
            let _ = me.link.compare_exchange(link, 0, Ordering::Relaxed, Ordering::Relaxed);
            (me.changed)();
        };
        if let Err(e) = std::thread::Builder::new().name("files".into()).spawn(run) {
            log::error!("thread files: {e}");
        }
    }

    /// A new connection: unfinished files continue where the receiver says.
    fn offer_again(&self) {
        for t in self.list.lock().unwrap().iter_mut().filter(|t| !t.incoming && !t.state.is_final()) {
            t.state = State::Waiting;
            t.io = None;
            t.tell = Some(Msg::Offer { id: t.id, name: t.name.clone(), size: t.size, dir: t.there.clone() });
        }
        for t in self.list.lock().unwrap().iter_mut().filter(|t| t.incoming && t.state == State::Waiting) {
            t.tell = t.there.clone().map(|path| Msg::Fetch { id: t.id, path });
        }
        let mut b = self.browsing.lock().unwrap();
        b.ask = b.shown.loading;
        b.arriving.clear();
        b.asked = None;
        b.answers.clear();
    }

    fn to_tell(&self) -> Vec<Msg> {
        let mut list = self.list.lock().unwrap();
        let mut offered = list.iter().filter(|t| !t.incoming && !t.state.is_final() && t.tell.is_none()).count();
        let mut out = Vec::new();
        for t in list.iter_mut() {
            if matches!(t.tell, Some(Msg::Offer { .. })) {
                if offered >= MAX_OFFERED {
                    continue;
                }
                offered += 1;
            }
            out.extend(t.tell.take());
        }
        drop(list);
        let mut b = self.browsing.lock().unwrap();
        if std::mem::take(&mut b.ask) {
            out.push(Msg::List { req: b.req, path: b.shown.path.clone() });
        }
        out.extend(b.answers.drain(..));
        out
    }

    /// Fill `buffer` with the next data message. None = nothing to send.
    fn next_chunk(&self, buffer: &mut [u8]) -> Option<usize> {
        let mut list = self.list.lock().unwrap();
        let t = list.iter_mut().find(|t| !t.incoming && t.state == State::Active)?;
        let io = t.io.as_mut()?;
        let want = (t.size - t.done).min(CHUNK as u64) as usize;
        if want == 0 {
            t.state = State::Checking;
            t.tell = Some(Msg::End { id: t.id, sha256: hex(io.hash.finalize_reset().as_slice()) });
            t.io = None;
            return None;
        }
        let (head, data) = buffer.split_at_mut(8);
        head.copy_from_slice(&t.id.to_le_bytes());
        match io.file.read_exact(&mut data[..want]) {
            Ok(()) => {
                io.hash.update(&data[..want]);
                t.done += want as u64;
                Some(want + 8)
            }
            Err(e) => {
                t.fail(e);
                None
            }
        }
    }

    fn receive(&self, m: &DataChannelMessage, policy: &impl Fn() -> Policy) {
        if m.is_string {
            match serde_json::from_slice(&m.data) {
                Ok(msg) => self.on_msg(msg, policy),
                Err(e) => log::warn!("file message: {e}"),
            }
            return;
        }
        let Some((id, data)) = m.data.split_first_chunk::<8>() else { return };
        let id = u64::from_le_bytes(*id);
        let mut list = self.list.lock().unwrap();
        let Some(t) = list.iter_mut().find(|t| t.id == id && t.incoming && t.state == State::Active) else { return };
        if data.len() as u64 > t.size - t.done {
            return t.fail("more data than announced");
        }
        let Some(io) = t.io.as_mut() else { return };
        match io.file.write_all(data) {
            Ok(()) => {
                io.hash.update(data);
                t.done += data.len() as u64;
            }
            Err(e) => t.fail(e),
        }
    }

    fn on_msg(&self, msg: Msg, policy: &impl Fn() -> Policy) {
        let mut list = self.list.lock().unwrap();
        match msg {
            Msg::Offer { id, name, size, dir } => {
                if let Some(t) = list.iter_mut().find(|t| t.id == id) {
                    // The file that we wanted
                    if t.incoming && t.state == State::Waiting {
                        t.size = size;
                        return begin(t);
                    }
                    // Known from an earlier connection of this session
                    t.tell = match t.state {
                        _ if !t.incoming || t.size != size => Some(Msg::Refuse { id }),
                        State::Active => Some(Msg::Accept { id, from: t.done }),
                        State::Done => Some(Msg::Result { id, ok: true }),
                        State::Asking => None,
                        _ => Some(Msg::Refuse { id }),
                    };
                    return;
                }
                let open = list.iter().filter(|t| t.incoming && !t.state.is_final()).count();
                let mut policy = if open >= MAX_OPEN { Policy::Refuse } else { policy() };
                let dir = dir.map(|d| browse::check(&d).ok().filter(|d| d.is_dir()));
                if dir.is_some() && (policy != Policy::Browse || dir == Some(None)) {
                    policy = Policy::Refuse;
                }
                let mut t = Transfer {
                    id,
                    incoming: true,
                    name: clean_name(&name),
                    size,
                    done: 0,
                    state: State::Asking,
                    path: PathBuf::new(),
                    dir: dir.flatten(),
                    there: None,
                    io: None,
                    tell: None,
                };
                log::info!("the other side offers {size} bytes");
                match policy {
                    Policy::Ask => {}
                    Policy::Accept | Policy::Browse => begin(&mut t),
                    Policy::Refuse => {
                        t.state = State::Refused;
                        t.tell = Some(Msg::Refuse { id });
                        // Finished entries must not pile up without limit either
                        if list.len() >= 2 * MAX_OPEN {
                            if let Some(i) = list.iter().position(|t| t.incoming && t.state.is_final()) {
                                list.remove(i);
                            }
                        }
                    }
                }
                list.push(t);
            }
            Msg::Accept { id, from } => {
                let Some(i) = list.iter().position(|t| t.id == id && !t.incoming && t.state == State::Waiting) else { return };
                let (path, size) = (list[i].path.clone(), list[i].size);
                // Reading what the receiver already has may take a while
                drop(list);
                let io = open_at(&path, size, from);
                let mut list = self.list.lock().unwrap();
                let Some(t) = list.iter_mut().find(|t| t.id == id && t.state == State::Waiting) else { return };
                match io {
                    Ok(io) => {
                        log::info!("sending from {from}");
                        t.io = Some(io);
                        t.done = from;
                        t.state = State::Active;
                    }
                    Err(e) => t.fail(e),
                }
            }
            Msg::Refuse { id } => {
                if let Some(t) = list.iter_mut().find(|t| t.id == id && (!t.incoming || t.state == State::Waiting) && !t.state.is_final()) {
                    t.stop(State::Refused);
                }
            }
            Msg::Fetch { id, path } => {
                if list.iter().any(|t| t.id == id) {
                    return; // asked again after an interruption; it is offered again as well
                }
                let mut t = Transfer {
                    id,
                    incoming: false,
                    name: String::new(),
                    size: 0,
                    done: 0,
                    state: State::Refused,
                    path: PathBuf::new(),
                    dir: None,
                    there: None,
                    io: None,
                    tell: Some(Msg::Refuse { id }),
                };
                let open = list.iter().filter(|t| !t.incoming && !t.state.is_final()).count();
                let found = browse::check(&path).and_then(|p| Ok((std::fs::metadata(&p)?, p)));
                match found {
                    Ok((meta, p)) if policy() == Policy::Browse && open < MAX_FETCHED && meta.is_file() => {
                        t.name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        t.size = meta.len();
                        t.path = p;
                        t.state = State::Waiting;
                        t.tell = Some(Msg::Offer { id, name: t.name.clone(), size: t.size, dir: None });
                        log::info!("the other side fetches {} bytes", t.size);
                        list.push(t);
                    }
                    _ => {
                        // Not worth showing, only the answer matters
                        drop(list);
                        self.browsing.lock().unwrap().answers.push_back(Msg::Refuse { id });
                    }
                }
            }
            Msg::List { req, path } => {
                let mut b = self.browsing.lock().unwrap();
                if policy() == Policy::Browse {
                    b.asked = Some((req, path));
                } else {
                    let error = Some(std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string());
                    let end = FolderEnd { parent: None, separator: String::new(), more: false, error };
                    b.answers.push_back(Msg::Folder { req, entries: Vec::new(), end: Some(end) });
                }
            }
            Msg::Folder { req, entries, end } => {
                let mut b = self.browsing.lock().unwrap();
                if req != b.req || !b.shown.loading {
                    return;
                }
                b.arriving.extend(entries);
                if b.arriving.len() > browse::MAX_ENTRIES {
                    b.arriving.truncate(browse::MAX_ENTRIES);
                }
                if let Some(end) = end {
                    b.shown = Folder {
                        path: std::mem::take(&mut b.shown.path),
                        parent: end.parent,
                        separator: end.separator,
                        entries: std::mem::take(&mut b.arriving),
                        more: end.more,
                        error: end.error,
                        loading: false,
                    };
                }
            }
            Msg::End { id, sha256 } => {
                let Some(t) = list.iter_mut().find(|t| t.id == id && t.incoming && t.state == State::Active) else { return };
                let Some(mut io) = t.io.take() else { return };
                let intact = t.done == t.size && hex(io.hash.finalize_reset().as_slice()) == sha256;
                let saved = if intact { io.file.sync_all() } else { Err(std::io::Error::other("the content does not match")) };
                drop(io);
                match saved.and_then(|_| finish(&t.path, &t.name)) {
                    Ok(path) => {
                        log::info!("received {} bytes", t.size);
                        t.path = path;
                        t.state = State::Done;
                        t.tell = Some(Msg::Result { id, ok: true });
                    }
                    Err(e) => {
                        t.fail(e);
                        t.tell = Some(Msg::Result { id, ok: false });
                    }
                }
            }
            Msg::Result { id, ok } => {
                if let Some(t) = list.iter_mut().find(|t| t.id == id && !t.incoming && !t.state.is_final()) {
                    log::info!("file arrived: {ok}");
                    t.done = if ok { t.size } else { t.done };
                    t.stop(if ok { State::Done } else { State::Failed("SHA-256".into()) });
                }
            }
            Msg::Cancel { id } => {
                if let Some(t) = list.iter_mut().find(|t| t.id == id && !t.state.is_final()) {
                    t.stop(State::Cancelled);
                }
            }
        }
    }
}

/// How much may be on its way. Files get what the picture and the input leave over: as soon as data starts to queue
/// up in the network, which shows as a growing delay, there is less.
struct Flow {
    sent: u64,
    /// One measurement at a time: when this many bytes have arrived, that is the delay
    probe: Option<(Instant, u64)>,
    /// Shortest delay of the current and of the previous period
    base: [Duration; 2],
    period: Instant,
    limit: usize,
    /// Until then next to nothing is sent, to see the delay without our own data
    drain: Option<Instant>,
    /// When `limit` was asked, until when to follow it, the time between chunks by it, and when the last one was sent
    checked: Instant,
    back_until: Instant,
    gap: Duration,
    last: Instant,
}

impl Flow {
    const MIN: usize = CHUNK;
    const MAX: usize = 4 << 20;
    const QUEUE: f64 = 0.02;

    fn new() -> Self {
        let now = Instant::now();
        Self { checked: now, back_until: now, gap: Duration::ZERO, last: now, sent: 0, probe: None, base: [Duration::MAX; 2], period: now, limit: Self::MIN, drain: None }
    }

    fn room(&mut self, buffered: usize) -> bool {
        if let Some((at, target)) = self.probe {
            if self.sent.saturating_sub(buffered as u64) >= target {
                self.probe = None;
                self.measured(at.elapsed());
            }
        }
        if self.drain.is_some_and(|until| Instant::now() > until) {
            self.drain = None;
        }
        if Instant::now() < self.back_until {
            return buffered < self.limit && self.last.elapsed() >= self.gap;
        }
        buffered < if self.drain.is_some() { Self::MIN } else { self.limit }
    }

    fn sent(&mut self, bytes: usize) {
        self.sent += bytes as u64;
        self.last = Instant::now();
        self.probe.get_or_insert((Instant::now(), self.sent));
    }

    fn measured(&mut self, delay: Duration) {
        // The route may have become longer: forget old measurements
        if self.period.elapsed() > Duration::from_secs(10) {
            self.base = [Duration::MAX, self.base[0]];
            self.period = Instant::now();
            self.drain = Some(Instant::now() + (2 * delay).min(Duration::from_millis(500)));
        }
        self.base[0] = self.base[0].min(delay);
        if self.drain.is_some() {
            return;
        }
        let queue = (delay - self.base[0].min(self.base[1])).as_secs_f64();
        let change = (1.0 + 0.25 * (1.0 - queue / Self::QUEUE)).clamp(0.6, 1.25);
        self.limit = ((self.limit as f64 * change) as usize).clamp(Self::MIN, Self::MAX);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn downloads() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var_os("UNIVIEW_DOWNLOADS") {
        return Some(d.into());
    }
    dirs::download_dir().or_else(dirs::home_dir)
}

/// Start receiving into a new file next to where it will end up.
fn begin(t: &mut Transfer) {
    let part = t.dir.clone().or_else(downloads).ok_or(std::io::ErrorKind::NotFound.into()).and_then(|dir| {
        std::fs::create_dir_all(&dir)?;
        create_new(&dir, &format!("{}.uvpart", t.name))
    });
    match part {
        Ok((path, file)) => {
            t.path = path;
            t.io = Some(Io { file, hash: Sha256::new() });
            t.state = State::Active;
            t.tell = Some(Msg::Accept { id: t.id, from: 0 });
        }
        Err(e) => {
            t.fail(e);
            t.tell = Some(Msg::Refuse { id: t.id });
        }
    }
}

fn open_at(path: &Path, size: u64, from: u64) -> std::io::Result<Io> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != size || from > size {
        return Err(std::io::Error::other("the file has changed"));
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    let mut left = from;
    while left > 0 {
        let n = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])?;
        hash.update(&buffer[..n]);
        left -= n as u64;
    }
    Ok(Io { file, hash })
}

/// Create "name.ext", or "name (2).ext" and so on if that exists.
fn create_new(dir: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    let dot = name.rfind('.').map(|i| if name[..i].ends_with(".tar") { i - 4 } else { i });
    let (stem, ext) = name.split_at(dot.unwrap_or(name.len()));
    for n in 1..10_000 {
        let path = dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") });
        match File::options().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Give the complete file its name.
fn finish(part: &Path, name: &str) -> std::io::Result<PathBuf> {
    let dir = part.parent().ok_or(std::io::ErrorKind::NotFound)?;
    // Reserving the name first makes sure that nothing is replaced
    let (path, file) = create_new(dir, name)?;
    drop(file);
    if let Err(e) = std::fs::rename(part, &path) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    // "From the internet", so that Windows warns before running it
    #[cfg(windows)]
    {
        let mut mark = path.clone().into_os_string();
        mark.push(":Zone.Identifier");
        let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    Ok(path)
}

/// A harmless file name from whatever the other side sent.
fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let invisible = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let name: String = last
        .chars()
        .filter(|&c| !c.is_control() && !invisible(c))
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let mut name = name.trim_matches([' ', '.']).to_string();
    // Keep the ending of long names
    while name.len() > 180 {
        let middle = name.char_indices().nth(name.chars().count() / 2).map_or(0, |(i, _)| i);
        name.remove(middle);
    }
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if name.is_empty() || device {
        name.insert(0, '_');
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        for (from, to) in [
            ("báo cáo.pdf", "báo cáo.pdf"),
            ("../../etc/passwd", "passwd"),
            ("C:\\Windows\\evil.exe", "evil.exe"),
            ("a:b.txt", "a_b.txt"),
            ("..", "_"),
            ("", "_"),
            ("x/", "_"),
            ("nul.txt", "_nul.txt"),
            ("COM1", "_COM1"),
            ("bill\u{202e}fdp.exe", "billfdp.exe"),
            ("trick.exe. . ", "trick.exe"),
            ("line\nbreak", "linebreak"),
        ] {
            assert_eq!(clean_name(from), to, "{from:?}");
        }
        let long = clean_name(&format!("{}.docx", "ă".repeat(500)));
        assert!(long.len() <= 180 && long.ends_with(".docx"));
    }

    fn text(m: &Msg) -> DataChannelMessage {
        DataChannelMessage { is_string: true, data: serde_json::to_vec(m).unwrap().into() }
    }

    /// Pass messages back and forth; the connection breaks after `messages` data messages.
    fn exchange(a: &Files, b: &Files, policy: Policy, mut messages: usize) {
        let mut buffer = vec![0; CHUNK + 8];
        a.offer_again();
        for _ in 0..10_000 {
            let (from_a, from_b) = (a.to_tell(), b.to_tell());
            let quiet = from_a.is_empty() && from_b.is_empty();
            from_a.iter().for_each(|m| b.receive(&text(m), &|| policy));
            from_b.iter().for_each(|m| a.receive(&text(m), &|| policy));
            match a.next_chunk(&mut buffer) {
                Some(_) if messages == 0 => return,
                Some(n) => {
                    messages -= 1;
                    b.receive(&DataChannelMessage { is_string: false, data: Bytes::copy_from_slice(&buffer[..n]) }, &|| policy);
                }
                None if quiet && a.list.lock().unwrap().iter().all(|t| t.tell.is_none()) => return,
                None => {}
            }
        }
        panic!("does not come to an end");
    }

    /// All in one test, because the target folder is set for the whole process
    #[test]
    fn transfers() {
        let dir = std::env::temp_dir().join(format!("uniview-test-{}", std::process::id()));
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::env::set_var("UNIVIEW_DOWNLOADS", &to);
        let content: Vec<u8> = (0..300_001u32).map(|i| (i * 7 + i / 256) as u8).collect();
        let source = from.join("a.bin");
        std::fs::write(&source, &content).unwrap();
        let new = || Files::new(|| {});
        let state = |f: &Files| f.view().last().unwrap().state.clone();
        let count = || std::fs::read_dir(&to).map_or(0, |d| d.count());

        // Interrupted twice, then complete
        let (a, b) = (new(), new());
        a.send(&source).unwrap();
        exchange(&a, &b, Policy::Accept, 3);
        assert_eq!((state(&b), b.view()[0].done), (State::Active, 3 * CHUNK as u64));
        exchange(&a, &b, Policy::Accept, 2);
        assert_eq!(b.view()[0].done, 5 * CHUNK as u64);
        exchange(&a, &b, Policy::Accept, 1000);
        assert_eq!((state(&a), state(&b), count()), (State::Done, State::Done, 1));
        assert_eq!(std::fs::read(to.join("a.bin")).unwrap(), content);

        // The same name again does not replace the first file; empty files work
        std::fs::write(&source, b"").unwrap();
        a.send(&source).unwrap();
        exchange(&a, &b, Policy::Accept, 1000);
        assert_eq!((state(&a), state(&b)), (State::Done, State::Done));
        assert_eq!(std::fs::read(to.join("a.bin")).unwrap(), content);
        assert_eq!(std::fs::read(to.join("a (2).bin")).unwrap(), b"");

        // Not allowed; asking first; cancelling leaves nothing behind
        std::fs::write(&source, &content).unwrap();
        a.send(&source).unwrap();
        exchange(&a, &b, Policy::Refuse, 1000);
        assert_eq!((state(&a), count()), (State::Refused, 2));
        a.send(&source).unwrap();
        exchange(&a, &b, Policy::Ask, 1000);
        assert_eq!((state(&b), count()), (State::Asking, 2));
        b.answer(b.view().last().unwrap().id, true);
        exchange(&a, &b, Policy::Ask, 2);
        assert_eq!((state(&b), count()), (State::Active, 3));
        a.cancel(a.view().last().unwrap().id);
        exchange(&a, &b, Policy::Ask, 1000);
        assert_eq!((state(&a), state(&b), count()), (State::Cancelled, State::Cancelled, 2));

        // Damaged or too much data is noticed, and nothing is kept
        let c = new();
        let policy = || Policy::Accept;
        for (data, sha) in [(&b"abc"[..], "00"), (&b"abcdefgh"[..], "00")] {
            c.receive(&text(&Msg::Offer { id: 9, name: "x".into(), size: 3, dir: None }), &policy);
            c.receive(&DataChannelMessage { is_string: false, data: [&9u64.to_le_bytes()[..], data].concat().into() }, &policy);
            c.receive(&text(&Msg::End { id: 9, sha256: sha.into() }), &policy);
            assert!(matches!(state(&c), State::Failed(_)) && count() == 2);
            c.to_tell();
            c.clear();
        }

        // Fetching a file and choosing the folder, if that is allowed
        let place = dir.join("elsewhere");
        std::fs::create_dir_all(&place).unwrap();
        let there = || source.to_str().unwrap().to_string();
        for (policy, want) in [(Policy::Accept, State::Refused), (Policy::Browse, State::Done)] {
            let (v, h) = (new(), new());
            v.fetch("../a.bin", 0, there(), place.clone());
            exchange(&h, &v, policy, 0);
            exchange(&h, &v, policy, 1000);
            assert_eq!(state(&v), want);
            v.send_to(&source, Some(place.to_str().unwrap().into())).unwrap();
            exchange(&v, &h, policy, 1000);
            assert_eq!(state(&h), want);
        }
        assert_eq!((count(), std::fs::read_dir(&place).unwrap().count()), (2, 2));
        assert_eq!(std::fs::read(place.join("a (2).bin")).unwrap(), content);
        // Neither folders, missing files nor places that are not allowed
        for path in [place.to_str().unwrap(), "\\\\evil\\share\\x", "a.bin", ""] {
            let (v, h) = (new(), new());
            v.fetch("x", 0, path.into(), place.clone());
            exchange(&h, &v, Policy::Browse, 10);
            assert_eq!((state(&v), h.view().len()), (State::Refused, 0), "{path}");
            v.send_to(&source, Some(if path == place.to_str().unwrap() { there() } else { path.into() })).unwrap();
            exchange(&v, &h, Policy::Browse, 10);
            assert_eq!(state(&v), State::Refused, "{path}");
        }

        // More files than may be open at the same time
        let (v, h) = (new(), new());
        std::fs::write(&source, b"x").unwrap();
        (0..MAX_OPEN + 20).for_each(|_| v.fetch("many", 1, there(), place.clone()));
        exchange(&h, &v, Policy::Browse, 1000);
        assert!(v.view().iter().all(|t| t.state == State::Done));
        std::fs::write(&source, &content).unwrap();

        // Looking at a folder, in several parts
        let many = dir.join("many");
        std::fs::create_dir_all(&many).unwrap();
        (0..300).for_each(|i| std::fs::write(many.join(format!("{i:03} {}", "ă".repeat(40))), b"").unwrap());
        for (policy, want) in [(Policy::Accept, 0), (Policy::Browse, 300)] {
            v.browse(many.to_str().unwrap());
            exchange(&v, &h, policy, 0);
            if let Some((req, path)) = h.next_request() {
                h.answer_folder(req, &path);
                assert!(h.browsing.lock().unwrap().answers.len() > 3);
            }
            exchange(&v, &h, policy, 0);
            let f = v.folder();
            assert_eq!((f.entries.len(), f.loading, f.error.is_some()), (want, false, want == 0));
        }
        assert!(v.folder().entries.is_sorted_by_key(|e| e.name.clone()));

        // The session ends in the middle
        a.send(&source).unwrap();
        exchange(&a, &b, Policy::Accept, 2);
        b.end();
        assert_eq!((state(&b), count()), (State::Cancelled, 2));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
