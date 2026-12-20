//! Delivers screen updates over a network that loses, delays and limits packets (since 0.4).
//!
//! Updates must arrive complete and in order, but waiting must be short. So: lost packets are sent again as soon
//! as the viewer notices; with a long round trip, extra parity packets repair most losses without asking; and the
//! sending rate follows the measured delay, so that packets do not queue up in some router.
//! No input or output here: `now` is in microseconds, packets are byte vectors. That makes it testable.

use std::collections::{BTreeMap, VecDeque};

const HEADER: usize = 23;
/// Fits the usual MTU together with the RTP, SRTP, UDP and IP headers, also through VPNs
const DATA: usize = 1100;
const PARITY: u8 = 1;
const KEY: u8 = 2;
const WHOLE_FRAME: u16 = u16::MAX;

const MIN_RATE: f64 = 400e3;
const MAX_RATE: f64 = 100e6;
/// Grows quickly from here while nothing speaks against it
const START_RATE: f64 = 5e6;
/// Give up on a missing packet after this time and ask for a fresh picture
const GIVE_UP: u64 = 1_000_000;

struct Header {
    seq: u32,
    /// Sender's clock, wraps
    sent: u32,
    frame: u32,
    idx: u16,
    count: u16,
    rtt_ms: u16,
    /// Number of parity groups: packet i belongs to group i % groups
    groups: u16,
    /// Length of the data in the last packet
    last: u16,
    flags: u8,
}

impl Header {
    fn write(&self, data: &[u8]) -> Vec<u8> {
        let mut p = Vec::with_capacity(HEADER + data.len());
        p.extend(self.seq.to_le_bytes());
        p.extend(self.sent.to_le_bytes());
        p.extend(self.frame.to_le_bytes());
        for v in [self.idx, self.count, self.rtt_ms, self.groups, self.last] {
            p.extend(v.to_le_bytes());
        }
        p.push(self.flags);
        p.extend_from_slice(data);
        p
    }
    fn read(p: &[u8]) -> Option<(Self, &[u8])> {
        let (h, data) = p.split_at_checked(HEADER)?;
        let u32_at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        let u16_at = |i: usize| u16::from_le_bytes(h[i..i + 2].try_into().unwrap());
        let h = Header {
            seq: u32_at(0),
            sent: u32_at(4),
            frame: u32_at(8),
            idx: u16_at(12),
            count: u16_at(14),
            rtt_ms: u16_at(16),
            groups: u16_at(18),
            last: u16_at(20),
            flags: h[22],
        };
        (h.count > 0 && h.count as usize <= MAX_PACKETS && h.groups <= h.count && data.len() <= DATA && h.last as usize <= DATA).then_some((h, data))
    }
}

/// Longest update, far more than needed in practice
const MAX_PACKETS: usize = 8_000;
pub const MAX_FRAME: usize = DATA * MAX_PACKETS;

fn xor(into: &mut [u8], data: &[u8]) {
    into.iter_mut().zip(data).for_each(|(a, b)| *a ^= b);
}

// ---------------------------------------------------------------- sender

struct SentFrame {
    id: u32,
    key: bool,
    data: Vec<u8>,
    parity: Vec<Vec<u8>>,
}

impl SentFrame {
    fn count(&self) -> usize {
        self.data.len().div_ceil(DATA)
    }
}

pub struct Sender {
    seq: u32,
    next: u32,
    frames: VecDeque<SentFrame>,
    queue: VecDeque<(u32, u16)>,
    queued: usize,
    again: VecDeque<(u32, u16)>,
    /// Bytes we may send now; negative = wait
    credit: f64,
    credit_at: u64,
    last_sent: u64,
    key_at: u64,
    pub estimate: Estimate,
    pub viewer: Pace,
}

impl Sender {
    pub fn new(now: u64) -> Self {
        Self {
            seq: 0,
            next: 0,
            frames: VecDeque::new(),
            queue: VecDeque::new(),
            queued: 0,
            again: VecDeque::new(),
            credit: 0.0,
            credit_at: now,
            last_sent: now,
            key_at: 0,
            estimate: Estimate::new(),
            viewer: Pace::default(),
        }
    }

    pub fn push(&mut self, data: Vec<u8>, key: bool, now: u64) {
        if data.is_empty() || data.len() > MAX_FRAME {
            return;
        }
        if key {
            // Nothing before a key frame matters any more
            self.frames.clear();
            self.queue.clear();
            self.again.clear();
            self.queued = 0;
            self.key_at = now;
        }
        let mut f = SentFrame { id: self.next, key, data, parity: Vec::new() };
        self.next = self.next.wrapping_add(1);
        let n = f.count();
        if self.estimate.loss > 0.004 && self.estimate.rtt > 25_000 {
            let per_group = if self.estimate.loss < 0.02 { 10 } else { 5 };
            let groups = n.div_ceil(per_group);
            f.parity = vec![vec![0; DATA]; groups];
            f.data.chunks(DATA).enumerate().for_each(|(i, d)| xor(&mut f.parity[i % groups], d));
        }
        for i in 0..n + f.parity.len() {
            self.queue.push_back((f.id, i as u16));
        }
        self.queued += f.data.len() + f.parity.len() * DATA;
        self.frames.push_back(f);
    }

    /// How long the waiting data will take to send, in microseconds
    pub fn backlog(&self) -> u64 {
        ((self.queued + self.again.len() * DATA) as f64 * 8e6 / self.estimate.rate) as u64
    }

    /// The next packet, or how long to wait for it (microseconds).
    pub fn poll(&mut self, now: u64) -> Result<Vec<u8>, u64> {
        // A little faster than the estimate, so that the estimate can grow
        let speed = self.estimate.rate * 1.25 / 8e6;
        let most = (speed * 5_000.0).max(2.0 * DATA as f64);
        self.credit = (self.credit + now.saturating_sub(self.credit_at) as f64 * speed).min(most);
        self.credit_at = now;
        if self.credit < 0.0 {
            return Err((-self.credit / speed) as u64 + 1);
        }
        if self.queue.is_empty() && self.again.is_empty() {
            // If the very last packet got lost, the viewer cannot know: repeat it until confirmed
            let wait = (self.estimate.rtt + 10_000).max(20_000);
            match self.frames.back() {
                Some(f) if now.saturating_sub(self.last_sent) >= wait => self.again.push_back((f.id, f.count() as u16 - 1)),
                _ => return Err(5_000),
            }
        }
        let (id, idx) = match self.again.pop_front() {
            Some(p) => p,
            None => {
                let (id, idx) = self.queue.pop_front().unwrap();
                self.estimate.busy = true;
                (id, idx)
            }
        };
        let Some(f) = self.frames.iter().find(|f| f.id == id) else { return Err(0) };
        let (n, i) = (f.count(), idx as usize);
        let (data, parity) = if i < n { (&f.data[i * DATA..f.data.len().min((i + 1) * DATA)], 0) } else { (&f.parity[i - n][..], PARITY) };
        let h = Header {
            seq: self.seq,
            sent: now as u32,
            frame: id,
            idx,
            count: n as u16,
            rtt_ms: (self.estimate.rtt.max(self.estimate.rtt_now) / 1000).min(5_000) as u16,
            groups: f.parity.len() as u16,
            last: (f.data.len() - (n - 1) * DATA) as u16,
            flags: parity | if f.key { KEY } else { 0 },
        };
        let packet = h.write(data);
        self.seq = self.seq.wrapping_add(1);
        self.queued = if self.queue.is_empty() { 0 } else { self.queued.saturating_sub(data.len()) };
        self.credit -= packet.len() as f64;
        self.last_sent = now;
        Ok(packet)
    }

    /// true = the viewer needs a fresh picture that does not depend on earlier ones
    pub fn feedback(&mut self, data: &[u8], now: u64) -> bool {
        let Some(f) = Feedback::read(data) else { return false };
        self.estimate.update(&f, self.backlog() > 0, now);
        self.viewer = f.viewer;
        while self.frames.front().is_some_and(|s| (s.id.wrapping_sub(f.done) as i32) < 0) {
            self.frames.pop_front();
        }
        for (id, idx) in f.missing {
            let Some(s) = self.frames.iter().find(|s| s.id == id) else { continue };
            let n = s.count() as u16;
            // Packets still waiting in the queue are not lost
            let waiting = self.queue.front().copied();
            let sent = |i: u16| waiting.is_none_or(|(qid, qi)| (id.wrapping_sub(qid) as i32) < 0 || (id == qid && i < qi));
            let range = if idx == WHOLE_FRAME { 0..n } else { idx..idx.saturating_add(1).min(n) };
            for i in range.filter(|&i| sent(i)) {
                if !self.again.contains(&(id, i)) {
                    self.again.push_back((id, i));
                }
            }
        }
        f.reset && now.saturating_sub(self.key_at) > self.estimate.rtt * 3 + 500_000
    }
}

/// What the network can take, judged by the viewer's reports
pub struct Estimate {
    /// Never go faster than this
    pub most: f64,
    /// Bits per second
    pub rate: f64,
    /// Share of packets lost lately, 0 to 1
    pub loss: f64,
    /// Round trip in microseconds
    pub rtt: u64,
    rtt_now: u64,
    /// Data was waiting since the last report
    busy: bool,
    /// (time, bytes received until then, was busy)
    reports: VecDeque<(u64, u64, bool)>,
    last: Option<(u32, u32)>,
    /// Lowest one-way delay in the previous and the current 10 seconds; the clocks differ, so only changes count
    floor: [Option<i32>; 2],
    floor_at: u64,
    raised: u64,
    lowered: u64,
}

impl Estimate {
    fn new() -> Self {
        Self {
            most: f64::MAX,
            rate: START_RATE,
            loss: 0.0,
            rtt: 50_000,
            rtt_now: 50_000,
            busy: false,
            reports: VecDeque::new(),
            last: None,
            floor: [None; 2],
            floor_at: 0,
            raised: 0,
            lowered: 0,
        }
    }

    fn update(&mut self, f: &Feedback, waiting: bool, now: u64) {
        let rtt = (now as u32).wrapping_sub(f.echo).wrapping_sub(f.held) as u64;
        if rtt < 10_000_000 {
            self.rtt_now = rtt;
            self.rtt = if self.last.is_none() { rtt } else { (self.rtt * 7 + rtt) / 8 };
        }
        if let Some((seq, count)) = self.last {
            let (sent, got) = (f.highest.wrapping_sub(seq), f.count.wrapping_sub(count));
            if sent > 0 && sent < 1 << 30 {
                let lost = 1.0 - (got as f64 / sent as f64).min(1.0);
                let k = (sent as f64 / 200.0).min(0.5); // an average over about the last 200 packets
                self.loss += (lost - self.loss) * k;
            } else if sent == 0 {
                return; // nothing new to learn from
            }
        }
        self.last = Some((f.highest, f.count));
        let busy = std::mem::take(&mut self.busy) && waiting;
        self.reports.push_back((now, f.bytes, busy));
        while self.reports.len() > 2 && now - self.reports[0].0 > 300_000 {
            self.reports.pop_front();
        }

        let lower = |a: Option<i32>| a.map_or(f.delay, |a| if f.delay.wrapping_sub(a) < 0 { f.delay } else { a });
        if now - self.floor_at > 10_000_000 {
            self.floor = [self.floor[1], None];
            self.floor_at = now;
        }
        self.floor[1] = Some(lower(self.floor[1]));
        let floor = lower(self.floor[0]).min(self.floor[1].unwrap());
        let queueing = f.delay.wrapping_sub(floor).max(0);

        let (t0, b0, _) = self.reports[0];
        let delivered = (now - t0 > 100_000).then(|| (f.bytes - b0) as f64 * 8e6 / (now - t0) as f64);
        // The best 100 ms lately: with data queueing up in the network, that is what the slowest link can do
        let peak = (1..self.reports.len())
            .filter_map(|i| {
                let (t1, b1, _) = self.reports[i];
                let (t0, b0, _) = self.reports.iter().take(i).rev().find(|r| t1 - r.0 >= 90_000)?;
                Some((b1 - b0) as f64 * 8e6 / (t1 - t0) as f64)
            })
            .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))));
        let steady = self.reports.iter().filter(|r| r.2).count() * 3 > self.reports.len() * 2;

        if queueing > 45_000 || self.loss > 0.12 {
            if now - self.lowered > self.rtt + 150_000 {
                self.lowered = now;
                // The longer the queue, the more it has to shrink
                let factor = (0.9 - queueing as f64 / 1e6).max(0.5);
                self.rate = (peak.unwrap_or(self.rate).min(self.rate) * factor).max(MIN_RATE);
                // Judge the new rate by packets sent at the new rate
                if self.loss > 0.12 {
                    self.loss = 0.05;
                }
            }
        } else if busy && queueing < 20_000 && now - self.raised > 100_000 && (self.lowered == 0 || now - self.lowered > self.rtt + 300_000) {
            self.raised = now;
            // Faster while there is no sign of a limit and none was found lately
            let step = match now - self.lowered {
                _ if queueing >= 5_000 => 1.06,
                _ if self.lowered == 0 => 1.4,
                5_000_000.. => 1.2,
                _ => 1.06,
            };
            // Short bursts say little about what the network can carry for longer
            let most = match (steady, delivered, peak) {
                (true, Some(d), _) => d * 2.0 + 1e6,
                (_, _, Some(p)) => p * 1.5 + 2e6,
                _ => MAX_RATE,
            };
            self.rate = (self.rate * step).min(most.max(self.rate)).min(MAX_RATE);
        }
        self.rate = self.rate.min(self.most);
    }
}

// ---------------------------------------------------------------- reports from viewer to host

/// How well the viewer's computer keeps up
#[derive(Debug, PartialEq, Default, Clone, Copy)]
pub struct Pace {
    /// Complete updates that it has not shown yet
    pub waiting: u16,
    /// Time it needs per update, in units of 0.1 ms
    pub work: u16,
}

#[derive(Debug, PartialEq, Default)]
struct Feedback {
    highest: u32,
    count: u32,
    bytes: u64,
    /// Average arrival time minus sending time since the last report (different clocks, wraps)
    delay: i32,
    /// `sent` of the newest packet and how long ago it arrived
    echo: u32,
    held: u32,
    /// All frames before this one are complete
    done: u32,
    viewer: Pace,
    reset: bool,
    missing: Vec<(u32, u16)>,
}

impl Feedback {
    fn write(&self) -> Vec<u8> {
        let mut p = Vec::with_capacity(40 + self.missing.len() * 6);
        p.extend(self.highest.to_le_bytes());
        p.extend(self.count.to_le_bytes());
        p.extend(self.bytes.to_le_bytes());
        p.extend(self.delay.to_le_bytes());
        p.extend(self.echo.to_le_bytes());
        p.extend(self.held.to_le_bytes());
        p.extend(self.done.to_le_bytes());
        p.extend(self.viewer.waiting.to_le_bytes());
        p.extend(self.viewer.work.to_le_bytes());
        p.push(self.reset as u8);
        for (f, i) in &self.missing {
            p.extend(f.to_le_bytes());
            p.extend(i.to_le_bytes());
        }
        p
    }
    fn read(p: &[u8]) -> Option<Self> {
        let (h, list) = p.split_at_checked(37)?;
        let u32_at = |p: &[u8], i: usize| u32::from_le_bytes(p[i..i + 4].try_into().unwrap());
        Some(Self {
            highest: u32_at(h, 0),
            count: u32_at(h, 4),
            bytes: u64::from_le_bytes(h[8..16].try_into().unwrap()),
            delay: u32_at(h, 16) as i32,
            echo: u32_at(h, 20),
            held: u32_at(h, 24),
            done: u32_at(h, 28),
            viewer: Pace { waiting: u16::from_le_bytes([h[32], h[33]]), work: u16::from_le_bytes([h[34], h[35]]) },
            reset: h[36] != 0,
            missing: list.chunks_exact(6).map(|c| (u32_at(c, 0), u16::from_le_bytes([c[4], c[5]]))).collect(),
        })
    }
}

// ---------------------------------------------------------------- receiver

struct Partial {
    count: usize,
    last: usize,
    groups: usize,
    got: Vec<Option<Vec<u8>>>,
    parity: Vec<Option<Vec<u8>>>,
    have: usize,
    /// Highest packet seen: the ones before it are late or lost
    top: usize,
}

impl Partial {
    fn add(&mut self, i: usize, data: &[u8]) {
        if i < self.count && self.got[i].is_none() && data.len() == self.len(i) {
            self.got[i] = Some(data.to_vec());
            self.have += 1;
            if self.groups > 0 {
                self.repair(i % self.groups);
            }
        }
    }
    fn len(&self, i: usize) -> usize {
        if i + 1 == self.count { self.last } else { DATA }
    }
    /// One packet missing in a group = parity xor all others
    fn repair(&mut self, g: usize) {
        let Some(Some(parity)) = self.parity.get(g) else { return };
        let mut missing = (g..self.count).step_by(self.groups).filter(|&i| self.got[i].is_none());
        if let (Some(i), None) = (missing.next(), missing.next()) {
            let mut data = parity.clone();
            (g..self.count).step_by(self.groups).filter_map(|i| self.got[i].as_ref()).for_each(|d| xor(&mut data, d));
            data.truncate(self.len(i));
            self.got[i] = Some(data);
            self.have += 1;
        }
    }
}

#[derive(Default)]
pub struct Receiver {
    frames: BTreeMap<u32, Partial>,
    /// Next frame to hand out
    next: u32,
    started: bool,
    reset: bool,
    highest: Option<u32>,
    count: u32,
    pub bytes: u64,
    /// To be set before `report`
    pub pace: Pace,
    delay_sum: i64,
    delay_n: i64,
    delay_base: Option<i32>,
    delay_min: Option<i32>,
    rtt_min: Option<u64>,
    /// (sent, arrived) of the newest packet
    newest: (u32, u64),
    rtt: u64,
    /// When a packet was first missed and last asked for
    asked: BTreeMap<(u32, u16), (u64, u64)>,
    /// Waiting for the frame `next` since
    stuck: Option<u64>,
    reported: u64,
    pub lost: u64,
}

impl Receiver {
    pub fn new() -> Self {
        Self { reset: true, rtt: 50_000, ..Default::default() }
    }

    pub fn rtt(&self) -> u64 {
        self.rtt
    }

    /// What to add to "our clock minus the host's clock" (wraps) to get the true difference in time: the fastest
    /// packet is assumed to have taken half of the shortest round trip.
    pub fn clock_offset(&self) -> u32 {
        (self.rtt_min.unwrap_or(0) as u32 / 2).wrapping_sub(self.delay_min.unwrap_or(0) as u32)
    }

    /// Returns the updates that are now complete, in order.
    pub fn packet(&mut self, p: &[u8], now: u64) -> Vec<Vec<u8>> {
        let Some((h, data)) = Header::read(p) else { return Vec::new() };
        self.count = self.count.wrapping_add(1);
        self.bytes += p.len() as u64;
        self.rtt = h.rtt_ms as u64 * 1000;
        let delay = (now as u32).wrapping_sub(h.sent) as i32;
        let base = *self.delay_base.get_or_insert(delay);
        self.delay_sum += delay.wrapping_sub(base) as i64;
        self.delay_n += 1;
        if self.delay_min.is_none_or(|m| delay.wrapping_sub(m) < 0) {
            self.delay_min = Some(delay);
        }
        if self.count > 100 {
            // The first packets carry a guess
            self.rtt_min = Some(self.rtt_min.map_or(self.rtt, |m| m.min(self.rtt)));
        }
        if self.highest.is_none_or(|s| (h.seq.wrapping_sub(s) as i32) > 0) {
            self.highest = Some(h.seq);
            self.newest = (h.sent, now);
        }
        let key = h.flags & KEY != 0;
        if key && (!self.started || h.frame > self.next || self.reset && h.frame >= self.next) {
            // Start here, forget what came before
            self.started = true;
            self.reset = false;
            self.next = h.frame;
            self.stuck = None;
            self.frames = self.frames.split_off(&h.frame);
            self.asked = self.asked.split_off(&(h.frame, 0));
        }
        if !self.started || self.reset || h.frame < self.next || h.frame > self.next + 2_000 {
            return Vec::new();
        }
        let (count, groups) = (h.count as usize, h.groups as usize);
        let f = self.frames.entry(h.frame).or_insert_with(|| Partial {
            count,
            last: h.last as usize,
            groups,
            got: vec![None; count],
            parity: vec![None; groups],
            have: 0,
            top: 0,
        });
        if f.count != count || f.groups != groups {
            return Vec::new();
        }
        let i = h.idx as usize;
        f.top = f.top.max(i.min(count));
        if h.flags & PARITY == 0 {
            f.add(i, data);
        } else if let Some(slot @ None) = i.checked_sub(count).and_then(|g| f.parity.get_mut(g)) {
            *slot = Some(data.to_vec());
            f.repair(i - count);
        }
        let mut out = Vec::new();
        while self.frames.get(&self.next).is_some_and(|f| f.have == f.count) {
            let f = self.frames.remove(&self.next).unwrap();
            out.push(f.got.into_iter().flatten().flatten().collect());
            self.next += 1;
            self.stuck = None;
        }
        if !out.is_empty() {
            self.asked = self.asked.split_off(&(self.next, 0));
        }
        out
    }

    /// Call every few milliseconds: a report for the host, if one is due.
    pub fn report(&mut self, now: u64) -> Option<Vec<u8>> {
        let highest = self.highest?;
        let mut missing = Vec::new();
        if let (true, false, Some((&newest, _))) = (self.started, self.reset, self.frames.last_key_value()) {
            let mut lost = Vec::new();
            for id in self.next..=newest {
                match self.frames.get(&id) {
                    None => lost.push((id, WHOLE_FRAME)),
                    Some(f) => {
                        let end = if id < newest { f.count } else { f.top };
                        lost.extend((0..end).filter(|&i| f.got[i].is_none()).take(300).map(|i| (id, i as u16)));
                    }
                }
                if lost.len() > 300 {
                    break;
                }
            }
            for p in lost {
                let (since, last) = self.asked.entry(p).or_insert_with(|| {
                    self.lost += 1;
                    (now, 0)
                });
                // Packets may overtake each other a little; afterwards, wait for the answer before asking again
                if now - *since >= 3_000 && (*last == 0 || now - *last > self.rtt * 5 / 4 + 10_000) {
                    *last = now;
                    missing.push(p);
                }
            }
            let since = *self.stuck.get_or_insert(now);
            if now - since > GIVE_UP + self.rtt * 2 {
                self.reset = true;
                self.frames.clear();
                self.asked.clear();
                self.stuck = None;
            }
        } else {
            self.stuck = None;
        }
        if missing.is_empty() && now - self.reported < 20_000 {
            return None;
        }
        self.reported = now;
        let base = self.delay_base.unwrap_or(0);
        let delay = if self.delay_n > 0 { (self.delay_sum / self.delay_n) as i32 } else { 0 };
        (self.delay_sum, self.delay_n) = (0, 0);
        Some(
            Feedback {
                highest,
                count: self.count,
                bytes: self.bytes,
                delay: base.wrapping_add(delay),
                echo: self.newest.0,
                held: (now - self.newest.1) as u32,
                done: self.next,
                viewer: self.pace,
                reset: self.reset,
                missing,
            }
            .write(),
        )
    }

    /// The viewer could not use an update: ask for a fresh start.
    pub fn restart(&mut self) {
        self.reset = true;
        self.frames.clear();
        self.asked.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, Rng, SeedableRng};

    struct Link {
        mbps: f64,
        /// One way, microseconds
        delay: u64,
        loss: f64,
        /// Router buffer in microseconds of sending time
        buffer: u64,
        free_at: u64,
        flying: BTreeMap<(u64, u64), Vec<u8>>,
        n: u64,
    }

    impl Link {
        fn new(mbps: f64, rtt_ms: u64, loss: f64) -> Self {
            Self { mbps, delay: rtt_ms * 500, loss, buffer: 300_000, free_at: 0, flying: BTreeMap::new(), n: 0 }
        }
        fn send(&mut self, p: Vec<u8>, now: u64, rng: &mut StdRng) {
            let start = self.free_at.max(now);
            if start - now > self.buffer {
                return;
            }
            self.free_at = start + (p.len() as f64 * 8.0 / self.mbps) as u64;
            if rng.gen_bool(self.loss) {
                return;
            }
            self.n += 1;
            self.flying.insert((self.free_at + self.delay + rng.gen_range(0..1_000), self.n), p);
        }
        fn arrive(&mut self, now: u64) -> Vec<Vec<u8>> {
            let later = self.flying.split_off(&(now + 1, 0));
            std::mem::replace(&mut self.flying, later).into_values().collect()
        }
    }

    struct Result {
        mbps: f64,
        rate: f64,
        median_ms: u64,
        p95_ms: u64,
        longest_gap_ms: u64,
        resets: u32,
    }

    /// Video that always has something to send, like a game or a film
    fn simulate(link: impl Fn(u64) -> Link, seconds: u64) -> Result {
        let mut rng = StdRng::seed_from_u64(5);
        let (mut s, mut r) = (Sender::new(1), Receiver::new());
        let mut down = link(0);
        let mut up = Link::new(1000.0, down.delay / 500, down.loss);
        let (mut next_frame, mut wait, mut key) = (0, 0, true);
        let (mut ages, mut last, mut gap, mut resets, mut bytes) = (Vec::new(), 0, 0, 0, 0);
        for now in (1_000..seconds * 1_000_000).step_by(500) {
            if now % 1_000_000 == 0 {
                let l = link(now / 1_000_000);
                (down.mbps, down.loss, down.delay) = (l.mbps, l.loss, l.delay);
            }
            if now >= next_frame && (s.backlog() < 40_000 || key) {
                let size = (s.estimate.rate * 0.85 / 8.0 / 60.0 * rng.gen_range(0.5..1.5)) as usize;
                let mut data = now.to_le_bytes().to_vec();
                data.resize(size * if key { 8 } else { 1 } + 8, 7);
                s.push(data, key, now);
                key = false;
                next_frame = now + 16_000;
            }
            while now >= wait {
                match s.poll(now) {
                    Ok(p) => down.send(p, now, &mut rng),
                    Err(w) => wait = now + w.max(500),
                }
            }
            for p in down.arrive(now) {
                for f in r.packet(&p, now) {
                    let sent = u64::from_le_bytes(f[..8].try_into().unwrap());
                    if now > 3_000_000 {
                        ages.push((now - sent) / 1000);
                        gap = gap.max(now - last);
                        bytes += f.len();
                    }
                    last = now;
                }
            }
            if now % 5_000 == 0 {
                if let Some(f) = r.report(now) {
                    up.send(f, now, &mut rng);
                }
            }
            for f in up.arrive(now) {
                if s.feedback(&f, now) {
                    key = true;
                    resets += 1;
                }
            }
        }
        gap = gap.max(seconds * 1_000_000 - last);
        ages.sort();
        Result {
            mbps: bytes as f64 * 8.0 / (seconds - 3) as f64 / 1e6,
            rate: s.estimate.rate / 1e6,
            median_ms: ages[ages.len() / 2],
            p95_ms: ages[ages.len() * 95 / 100],
            longest_gap_ms: gap / 1000,
            resets,
        }
    }

    #[test]
    fn simulated_networks() {
        // name, Mbps, round trip, loss, at least this share of the bandwidth used, p95 delay at most, longest gap at most
        let cases = [
            ("LAN", 900.0, 2, 0.0, 0.07, 60, 100),
            ("home fiber", 40.0, 20, 0.0, 0.5, 120, 250),
            ("busy wifi", 20.0, 10, 0.02, 0.5, 130, 250),
            ("4G", 8.0, 60, 0.01, 0.5, 250, 400),
            ("far and lossy", 10.0, 100, 0.03, 0.5, 300, 500),
            ("slow", 2.0, 40, 0.0, 0.5, 350, 600),
            ("very lossy", 10.0, 60, 0.08, 0.35, 350, 600),
        ];
        let mut bad = Vec::new();
        let (runs, drop, outage) = std::thread::scope(|s| {
            let runs = cases.map(|c| s.spawn(move || simulate(|_| Link::new(c.1, c.2, c.3), 20)));
            let drop = s.spawn(|| simulate(|s| Link::new(if (8..14).contains(&s) { 3.0 } else { 30.0 }, 30, 0.005), 22));
            let outage = s.spawn(|| simulate(|s| Link::new(20.0, 30, if (8..11).contains(&s) { 1.0 } else { 0.0 }), 18));
            (runs.map(|r| r.join().unwrap()), drop.join().unwrap(), outage.join().unwrap())
        });
        for ((name, mbps, rtt, loss, share, p95, gap), r) in cases.into_iter().zip(runs) {
            println!(
                "{name:<14} {mbps} Mbps rtt {rtt} loss {loss}: {:.1} Mbps (estimate {:.1}), delay {} / p95 {} ms, longest gap {} ms, resets {}",
                r.mbps, r.rate, r.median_ms, r.p95_ms, r.longest_gap_ms, r.resets
            );
            if r.mbps < mbps * share || r.p95_ms > p95 || r.longest_gap_ms > gap || r.resets > 1 {
                bad.push(name);
            }
        }
        // From 30 to 3 Mbps and back
        let r = drop;
        println!("bandwidth drop: {:.1} Mbps (estimate {:.1}), delay {} / p95 {} ms, longest gap {} ms, resets {}",
            r.mbps, r.rate, r.median_ms, r.p95_ms, r.longest_gap_ms, r.resets);
        if r.rate < 10.0 || r.longest_gap_ms > 1_500 {
            bad.push("bandwidth drop");
        }
        // Nothing gets through for 3 seconds
        let r = outage;
        println!("outage: longest gap {} ms, resets {}", r.longest_gap_ms, r.resets);
        if r.longest_gap_ms > 4_500 {
            bad.push("outage");
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn garbage_does_not_panic() {
        std::thread::scope(|s| (0..8).for_each(|seed| drop(s.spawn(move || garbage(seed)))));
    }

    fn garbage(seed: u64) {
        let mut rng = StdRng::seed_from_u64(seed);
        let (mut s, mut r) = (Sender::new(0), Receiver::new());
        s.push(vec![1; 5000], true, 0);
        let good = s.poll(10).unwrap();
        for now in 0..2_500u64 {
            let mut p = good.clone();
            p.truncate(rng.gen_range(0..=good.len()));
            for _ in 0..rng.gen_range(0..6) {
                if !p.is_empty() {
                    let i = rng.gen_range(0..p.len().min(30));
                    p[i] = rng.gen();
                }
            }
            r.packet(&p, now);
            r.report(now);
            s.feedback(&p, now);
        }
    }
}
