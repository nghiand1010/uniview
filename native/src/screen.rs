//! What changed on the screen, and how to send it (since 0.4).
//!
//! The screen is divided into tiles of 32x32 pixels. For every captured frame, the host (`Planner`) picks the
//! cheapest way to update each changed tile:
//! - scrolled content: copied from the viewer's own picture,
//! - small changes: exact pixels (compressed without loss),
//! - everything else: H.264, whose blurry tiles are replaced with exact pixels once they stop changing.
//! The viewer (`Canvas`) applies the updates in order. Both are plain data in, data out.

use crate::convert::I420;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const TILE: usize = 32;
/// A tile that has not changed for this long is worth sending exactly, even after it was sent as video.
const STILL: Duration = Duration::from_millis(120);
/// Tiles per compressed batch: large enough for text to repeat, small enough to run in parallel
const BATCH: usize = 64;

/// Size of the tile grid
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Grid {
    pub w: usize,
    pub h: usize,
}

impl Grid {
    pub fn cols(self) -> usize {
        self.w.div_ceil(TILE)
    }
    pub fn count(self) -> usize {
        self.cols() * self.h.div_ceil(TILE)
    }
    /// x, y, width, height of a tile in pixels; tiles at the right and bottom may be smaller
    pub fn rect(self, t: usize) -> (usize, usize, usize, usize) {
        let (x, y) = (t % self.cols() * TILE, t / self.cols() * TILE);
        (x, y, TILE.min(self.w - x), TILE.min(self.h - y))
    }
    /// The tile's rows as byte ranges of an RGBA picture, moved down by `dy`
    fn rows(self, t: usize, dy: i32) -> impl Iterator<Item = std::ops::Range<usize>> {
        let (x, y, w, h) = self.rect(t);
        (0..h).map(move |r| {
            let at = (((y + r) as i32 + dy) as usize * self.w + x) * 4;
            at..at + w * 4
        })
    }
}

/// Run `f` for each item on a few threads, keeping the order.
fn parallel<T: Sync, R: Send>(items: &[T], min_per_thread: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let cpus = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4);
    let threads = (items.len() / min_per_thread.max(1)).clamp(1, cpus);
    if threads == 1 {
        return items.iter().map(f).collect();
    }
    std::thread::scope(|s| {
        let f = &f;
        let jobs: Vec<_> = items
            .chunks(items.len().div_ceil(threads))
            .map(|c| s.spawn(move || c.iter().map(f).collect::<Vec<R>>()))
            .collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    })
}

// ---------------------------------------------------------------- messages

/// One step from the previous picture to the next
#[derive(Default, Debug, PartialEq, Clone)]
pub struct Update {
    pub w: u16,
    pub h: u16,
    /// When the screen was captured, host clock in microseconds
    pub time: u64,
    /// Does not depend on earlier updates
    pub key: bool,
    /// These tiles are equal to the previous picture `dy` pixels further down
    pub dy: i16,
    pub copies: Vec<u16>,
    pub video: Option<Video>,
    pub batches: Vec<Batch>,
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct Video {
    pub w: u16,
    pub h: u16,
    pub data: Vec<u8>,
    /// Tiles to take from the video picture. Others are already better than that.
    pub tiles: Vec<u16>,
}

#[derive(Debug, PartialEq, Clone, Default)]
pub struct Batch {
    pub photo: bool,
    pub tiles: Vec<u16>,
    pub data: Vec<u8>,
}

fn put_tiles(out: &mut Vec<u8>, tiles: &[u16]) {
    // Ascending lists of neighbours: (start, length) pairs
    let mut runs: Vec<(u16, u16)> = Vec::new();
    for &t in tiles {
        match runs.last_mut() {
            Some((a, n)) if *a as u32 + *n as u32 == t as u32 => *n += 1,
            _ => runs.push((t, 1)),
        }
    }
    out.extend((runs.len() as u16).to_le_bytes());
    for (a, n) in runs {
        out.extend(a.to_le_bytes());
        out.extend(n.to_le_bytes());
    }
}

fn put_data(out: &mut Vec<u8>, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes(b.try_into().unwrap()))
    }
    fn tiles(&mut self) -> Option<Vec<u16>> {
        let mut out = Vec::new();
        for _ in 0..self.u16()? {
            let (a, n) = (self.u16()?, self.u16()?);
            let end = a.checked_add(n)?;
            out.extend(a..end);
            if out.len() > u16::MAX as usize {
                return None;
            }
        }
        Some(out)
    }
    fn data(&mut self) -> Option<Vec<u8>> {
        let n = u32::from_le_bytes(self.take(4)?.try_into().unwrap());
        self.take(n as usize).map(|d| d.to_vec())
    }
}

impl Update {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![self.key as u8 | (self.video.is_some() as u8) << 1];
        out.extend(self.w.to_le_bytes());
        out.extend(self.h.to_le_bytes());
        out.extend(self.time.to_le_bytes());
        out.extend(self.dy.to_le_bytes());
        put_tiles(&mut out, &self.copies);
        if let Some(v) = &self.video {
            out.extend(v.w.to_le_bytes());
            out.extend(v.h.to_le_bytes());
            put_tiles(&mut out, &v.tiles);
            put_data(&mut out, &v.data);
        }
        out.extend((self.batches.len() as u16).to_le_bytes());
        for b in &self.batches {
            out.push(b.photo as u8);
            put_tiles(&mut out, &b.tiles);
            put_data(&mut out, &b.data);
        }
        out
    }

    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        let mut r = Reader(data);
        let flags = r.u8()?;
        let mut u = Update { key: flags & 1 != 0, w: r.u16()?, h: r.u16()?, ..Default::default() };
        u.time = u64::from_le_bytes(r.take(8)?.try_into().unwrap());
        u.dy = r.u16()? as i16;
        u.copies = r.tiles()?;
        if flags & 2 != 0 {
            u.video = Some(Video { w: r.u16()?, h: r.u16()?, tiles: r.tiles()?, data: r.data()? });
        }
        for _ in 0..r.u16()? {
            u.batches.push(Batch { photo: r.u8()? != 0, tiles: r.tiles()?, data: r.data()? });
        }
        Some(u)
    }

    pub fn is_empty(&self) -> bool {
        self.copies.is_empty() && self.video.is_none() && self.batches.is_empty()
    }
}

// ---------------------------------------------------------------- exact tiles

/// Text and user interfaces: plain pixels compress best, since letters repeat exactly.
/// Photos never repeat: there, store the difference from the pixel to the left, with the lowest 2 bits removed.
fn pack(src: &[u8], grid: Grid, tiles: &[u16]) -> Batch {
    thread_local!(static ZSTD: std::cell::RefCell<zstd::bulk::Compressor<'static>> =
        std::cell::RefCell::new(zstd::bulk::Compressor::new(1).expect("zstd")));
    let compress = |buf: &[u8]| ZSTD.with(|z| z.borrow_mut().compress(buf).unwrap_or_default());
    let mut buf = Vec::with_capacity(tiles.len() * TILE * TILE * 3);
    for &t in tiles {
        for row in grid.rows(t as usize, 0) {
            src[row].chunks_exact(4).for_each(|p| buf.extend_from_slice(&p[..3]));
        }
    }
    let exact = compress(&buf);
    if exact.len() * 3 < buf.len() {
        return Batch { photo: false, tiles: tiles.to_vec(), data: exact };
    }
    buf.clear();
    for &t in tiles {
        for c in [1, 0, 2] {
            let mut up = 0u8;
            for row in grid.rows(t as usize, 0) {
                let mut left = up;
                for (i, p) in src[row].chunks_exact(4).enumerate() {
                    let g = p[1] >> 2;
                    let v = if c == 1 { g } else { (p[c] >> 2).wrapping_sub(g) };
                    buf.push(v.wrapping_sub(left));
                    left = v;
                    if i == 0 {
                        up = v;
                    }
                }
            }
        }
    }
    let photo = compress(&buf);
    if photo.len() < exact.len() {
        Batch { photo: true, tiles: tiles.to_vec(), data: photo }
    } else {
        Batch { photo: false, tiles: tiles.to_vec(), data: exact }
    }
}

fn unpack(b: &Batch, grid: Grid, dst: &mut [u8]) -> bool {
    thread_local!(static ZSTD: std::cell::RefCell<zstd::bulk::Decompressor<'static>> =
        std::cell::RefCell::new(zstd::bulk::Decompressor::new().expect("zstd")));
    if b.tiles.iter().any(|&t| t as usize >= grid.count()) {
        return false;
    }
    let size: usize = b.tiles.iter().map(|&t| grid.rect(t as usize)).map(|(_, _, w, h)| w * h * 3).sum();
    let Ok(buf) = ZSTD.with(|z| z.borrow_mut().decompress(&b.data, size)) else { return false };
    if buf.len() != size {
        return false;
    }
    let mut at = 0;
    for &t in &b.tiles {
        let (_, _, w, h) = grid.rect(t as usize);
        let tile = &buf[at..at + w * h * 3];
        at += w * h * 3;
        if !b.photo {
            for (row, src) in grid.rows(t as usize, 0).zip(tile.chunks_exact(w * 3)) {
                for (d, s) in dst[row].chunks_exact_mut(4).zip(src.chunks_exact(3)) {
                    d[..3].copy_from_slice(s);
                }
            }
            continue;
        }
        for (plane, c) in tile.chunks_exact(w * h).zip([1, 0, 2]) {
            let mut up = 0u8;
            for (row, src) in grid.rows(t as usize, 0).zip(plane.chunks_exact(w)) {
                let mut left = up;
                for (i, (d, s)) in dst[row].chunks_exact_mut(4).zip(src).enumerate() {
                    left = left.wrapping_add(*s);
                    d[c] = left;
                    if i == 0 {
                        up = left;
                    }
                }
            }
        }
        for row in grid.rows(t as usize, 0) {
            for d in dst[row].chunks_exact_mut(4) {
                let g = d[1];
                let full = |v: u8| v << 2 | (v >> 4 & 3);
                d[0] = full(d[0].wrapping_add(g) & 63);
                d[2] = full(d[2].wrapping_add(g) & 63);
                d[1] = full(g);
            }
        }
    }
    true
}

// ---------------------------------------------------------------- host

pub struct Planner {
    pub grid: Grid,
    prev: Arc<Vec<u8>>,
    /// The viewer has the exact pixels of this tile
    sharp: Vec<bool>,
    /// The same in detail, for each pixel row of each tile column: 0 = exact, otherwise when it changed (see `clock`).
    /// Scrolling moves this along with the pixels.
    blurry: Vec<u32>,
    start: Instant,
    /// Compressed size last time, for guessing whether exact tiles are affordable
    cost: Vec<u32>,
    key: bool,
}

/// The result of looking at a new frame
pub struct Plan {
    pub update: Update,
    /// Encode the frame as video for all tiles that are not exact: see `video_tiles`
    pub needs_video: bool,
}

impl Planner {
    pub fn new(w: usize, h: usize) -> Self {
        let grid = Grid { w, h };
        let n = grid.count();
        Self { grid, prev: Arc::default(), sharp: vec![false; n], blurry: vec![1; h * grid.cols()], start: Instant::now(), cost: vec![300; n], key: true }
    }

    /// The viewer lost track: start over with a picture that does not depend on earlier ones.
    pub fn reset(&mut self) {
        self.sharp.fill(false);
        self.key = true;
    }

    /// Milliseconds, never 0
    fn clock(&self) -> u32 {
        self.start.elapsed().as_millis() as u32 + 1
    }

    /// Entries of `blurry` for a tile
    fn detail(&self, t: usize) -> impl Iterator<Item = usize> + use<> {
        let (_, y, _, h) = self.grid.rect(t);
        let cols = self.grid.cols();
        (y..y + h).map(move |y| y * cols + t % cols)
    }

    pub fn has_blurry(&self) -> bool {
        self.sharp.contains(&false)
    }

    /// The next update has to be a complete picture
    pub fn needs_key(&self) -> bool {
        self.key
    }

    pub fn frame(&self) -> Arc<Vec<u8>> {
        self.prev.clone()
    }

    /// Tiles that the next video picture should replace
    pub fn video_tiles(&self) -> Vec<u16> {
        (0..self.sharp.len()).filter(|&t| !self.sharp[t]).map(|t| t as u16).collect()
    }

    fn message(&mut self, time: u64) -> Update {
        Update { w: self.grid.w as u16, h: self.grid.h as u16, time, key: std::mem::take(&mut self.key), ..Default::default() }
    }

    /// New frame. `budget`: bytes that can be sent without noticeable delay.
    pub fn plan(&mut self, frame: Vec<u8>, time: u64, budget: usize) -> Plan {
        let now = self.clock();
        let grid = self.grid;
        if self.prev.len() != frame.len() || self.key {
            self.prev = Arc::new(frame);
            self.blurry.fill(now);
            self.sharp.fill(false);
            return Plan { update: self.message(time), needs_video: true };
        }
        let old = std::mem::replace(&mut self.prev, Arc::new(frame));
        let new = &self.prev;
        let rows: Vec<usize> = (0..grid.count() / grid.cols()).collect();
        let changed: Vec<usize> = parallel(&rows, 4, |&r| {
            let first = r * grid.cols();
            (first..first + grid.cols()).filter(|&t| grid.rows(t, 0).any(|p| old[p.clone()] != new[p])).collect::<Vec<_>>()
        })
        .concat();
        let mut u = self.message(time);
        if changed.is_empty() {
            return Plan { update: u, needs_video: false };
        }

        // Scrolling: the same pixels somewhere else. What is still blurry at the viewer moves along as it is, and gets
        // sharp while it moves.
        let mut rest: Vec<usize> = Vec::new();
        let dy = if changed.len() >= 12 { find_scroll(&old, &self.prev, grid, &changed) } else { 0 };
        let was = if dy != 0 { self.blurry.clone() } else { Vec::new() };
        for &t in &changed {
            let (_, y, _, h) = grid.rect(t);
            let from = y as i32 + dy;
            let moved = dy != 0
                && from >= 0
                && from as usize + h <= grid.h
                && grid.rows(t, 0).zip(grid.rows(t, dy)).all(|(a, b)| self.prev[a] == old[b]);
            if moved {
                u.copies.push(t as u16);
                let shift = dy as isize * grid.cols() as isize;
                self.detail(t).for_each(|i| self.blurry[i] = was[(i as isize + shift) as usize]);
                self.sharp[t] = self.detail(t).all(|i| self.blurry[i] == 0);
            } else {
                rest.push(t);
                self.sharp[t] = false;
                self.detail(t).for_each(|i| self.blurry[i] = now);
            }
        }
        u.dy = if u.copies.is_empty() { 0 } else { dy as i16 };
        if rest.is_empty() {
            return Plan { update: u, needs_video: false };
        }

        // Few or simple tiles: send them exactly right away
        let guess: usize = rest.iter().map(|&t| self.cost[t] as usize).sum();
        if guess <= budget * 2 {
            let batches = self.pack(&rest);
            if batches.iter().map(|b| b.data.len()).sum::<usize>() <= budget {
                self.mark(&batches);
                u.batches = batches;
                return Plan { update: u, needs_video: false };
            }
        }
        Plan { update: u, needs_video: true }
    }

    fn pack(&mut self, tiles: &[usize]) -> Vec<Batch> {
        let tiles: Vec<u16> = tiles.iter().map(|&t| t as u16).collect();
        let groups: Vec<&[u16]> = tiles.chunks(BATCH).collect();
        let batches = parallel(&groups, 2, |g| pack(&self.prev, self.grid, g));
        for b in &batches {
            for &t in &b.tiles {
                self.cost[t as usize] = (b.data.len() / b.tiles.len()) as u32;
            }
        }
        batches
    }

    fn mark(&mut self, batches: &[Batch]) {
        for &t in batches.iter().flat_map(|b| &b.tiles) {
            self.sharp[t as usize] = true;
            self.detail(t as usize).for_each(|i| self.blurry[i] = 0);
        }
    }

    /// Exact pixels for tiles that stopped moving, nearest to `focus` (the mouse) first.
    pub fn sharpen(&mut self, time: u64, budget: usize, focus: (i32, i32)) -> Option<Update> {
        let before = self.clock().saturating_sub(STILL.as_millis() as u32);
        let mut still: Vec<usize> =
            (0..self.sharp.len()).filter(|&t| !self.sharp[t] && self.detail(t).all(|i| self.blurry[i] <= before)).collect();
        if still.is_empty() || self.prev.is_empty() || self.key {
            return None;
        }
        let distance = |t: usize| {
            let (x, y, _, _) = self.grid.rect(t);
            // In steps of a few tiles, so that neighbours stay together and compress better
            (x as i32 - focus.0).abs().max((y as i32 - focus.1).abs()) / (TILE as i32 * 4)
        };
        still.sort_by_key(|&t| (distance(t), t));
        let mut n = 0;
        let mut guess = 0;
        while n < still.len() && guess < budget {
            guess += self.cost[still[n]] as usize;
            n += 1;
        }
        still.truncate(n);
        still.sort_unstable();
        let batches = self.pack(&still);
        self.mark(&batches);
        let mut u = self.message(time);
        u.batches = batches;
        Some(u)
    }
}

/// How far the content moved vertically: rows of `new` found in `old`, by vote. 0 = not a scroll.
fn find_scroll(old: &[u8], new: &[u8], grid: Grid, changed: &[usize]) -> i32 {
    // The columns with the most changes
    let mut per_col = vec![0u32; grid.cols()];
    changed.iter().for_each(|&t| per_col[t % grid.cols()] += 1);
    let mut cols: Vec<usize> = (0..grid.w / TILE).filter(|&c| per_col[c] >= 4).collect();
    cols.sort_by_key(|&c| std::cmp::Reverse(per_col[c]));
    cols.truncate(16);
    let hash = |p: &[u8]| {
        p.chunks_exact(8).fold(0u64, |h, b| {
            (h.rotate_left(5) ^ u64::from_le_bytes(b.try_into().unwrap())).wrapping_mul(0x517c_c1b7_2722_0a95)
        })
    };
    let votes = parallel(&cols, 4, |&c| {
        let row = |y: usize| (y * grid.w + c * TILE) * 4..(y * grid.w + (c + 1) * TILE) * 4;
        let mut seen: HashMap<u64, Option<usize>> = HashMap::with_capacity(grid.h);
        for y in 0..grid.h {
            // Rows that occur twice say nothing about where they went
            seen.entry(hash(&old[row(y)])).and_modify(|v| *v = None).or_insert(Some(y));
        }
        let mut votes: HashMap<i32, u32> = HashMap::new();
        for y in 0..grid.h {
            if let Some(Some(from)) = seen.get(&hash(&new[row(y)])) {
                if *from != y {
                    *votes.entry(*from as i32 - y as i32).or_default() += 1;
                }
            }
        }
        votes
    });
    let mut all: HashMap<i32, u32> = HashMap::new();
    votes.into_iter().flatten().for_each(|(d, n)| *all.entry(d).or_default() += n);
    all.into_iter().max_by_key(|&(_, n)| n).filter(|&(_, n)| n >= 24).map_or(0, |(d, _)| d)
}

// ---------------------------------------------------------------- viewer

/// The viewer's copy of the remote screen
#[derive(Default)]
pub struct Canvas {
    pub grid: Grid,
    pub rgba: Vec<u8>,
    /// Rows changed since the display last looked
    pub dirty: Option<(usize, usize)>,
}

impl Canvas {
    pub fn resize(&mut self, w: usize, h: usize) {
        if self.grid != (Grid { w, h }) {
            self.grid = Grid { w, h };
            self.rgba = [0, 0, 0, 255].repeat(w * h);
            self.touch(0, h);
        }
    }

    pub fn touch(&mut self, from: usize, to: usize) {
        let (a, b) = self.dirty.unwrap_or((from, to));
        self.dirty = Some((a.min(from), b.max(to)));
    }

    /// `decode` turns the video data into a picture. false = the update does not fit what we have.
    pub fn apply(&mut self, u: &Update, pic: Option<&I420>) -> bool {
        let (w, h) = (u.w as usize, u.h as usize);
        if w == 0 || h == 0 || (!u.key && self.grid != (Grid { w, h })) {
            return false;
        }
        self.resize(w, h);
        let grid = self.grid;
        let all = u.copies.iter().chain(u.video.iter().flat_map(|v| &v.tiles)).chain(u.batches.iter().flat_map(|b| &b.tiles));
        for &t in all {
            if t as usize >= grid.count() {
                return false;
            }
            let (_, y, _, th) = grid.rect(t as usize);
            self.touch(y, y + th);
        }
        if !u.copies.is_empty() {
            // Only the rows that tiles are copied from
            let dy = u.dy as i32;
            let (first, last) = (u.copies[0] as usize, u.copies[u.copies.len() - 1] as usize);
            let top = grid.rect(first).1 as i32 + dy;
            let (_, y, _, th) = grid.rect(last);
            let bottom = (y + th) as i32 + dy;
            if top < 0 || bottom > h as i32 || top >= bottom {
                return false;
            }
            let skip = top as usize * w * 4;
            let old = self.rgba[skip..bottom as usize * w * 4].to_vec();
            for &t in &u.copies {
                for (to, from) in grid.rows(t as usize, 0).zip(grid.rows(t as usize, dy)) {
                    let Some(src) = from.start.checked_sub(skip).and_then(|a| old.get(a..a + from.len())) else {
                        return false;
                    };
                    self.rgba[to].copy_from_slice(src);
                }
            }
        }
        if let (Some(v), Some(pic)) = (&u.video, pic) {
            self.draw_video(&v.tiles, pic);
        }
        u.batches.iter().all(|b| unpack(b, grid, &mut self.rgba))
    }

    fn draw_video(&mut self, tiles: &[u16], pic: &I420) {
        if pic.w < 2 || pic.h < 2 {
            return;
        }
        let grid = self.grid;
        let mut wanted = vec![false; grid.count()];
        tiles.iter().for_each(|&t| wanted[t as usize] = true);
        let (y_plane, u_plane, v_plane) = pic.planes();
        // Video may be smaller than the screen: positions in 1/256 of a video pixel
        let steps = |n: usize, d: usize| -> Vec<(usize, usize, i32)> {
            (0..n)
                .map(|i| {
                    let p = (((2 * i + 1) * d * 128 / n) as i32 - 128).clamp(0, (d as i32 - 1) * 256);
                    (p as usize >> 8, (p as usize >> 8).saturating_add(1).min(d - 1), p & 255)
                })
                .collect()
        };
        let same = (grid.w & !1, grid.h & !1) == (pic.w, pic.h);
        let (xs, ys) = (steps(grid.w, pic.w), steps(grid.h, pic.h));
        let (cxs, cys) = (steps(grid.w, pic.w / 2), steps(grid.h, pic.h / 2));
        let rows = grid.h.div_ceil(TILE);
        let band = rows.div_ceil(4) * TILE * grid.w * 4;
        std::thread::scope(|s| {
            for (i, part) in self.rgba.chunks_mut(band).enumerate() {
                let (wanted, xs, ys, cxs, cys) = (&wanted, &xs, &ys, &cxs, &cys);
                s.spawn(move || {
                    let top = i * rows.div_ceil(4) * TILE;
                    for (r, row) in part.chunks_exact_mut(grid.w * 4).enumerate() {
                        let y = top + r;
                        let flags = &wanted[y / TILE * grid.cols()..][..grid.cols()];
                        let (ya, yb, yk) = ys[y];
                        let (ca, cb, ck) = cys[y];
                        for (c, tile) in row.chunks_mut(TILE * 4).enumerate().filter(|(c, _)| flags[*c]) {
                            for (j, p) in tile.chunks_exact_mut(4).enumerate() {
                                let x = c * TILE + j;
                                let lum = if same {
                                    y_plane[ya * pic.w + xs[x].0] as i32
                                } else {
                                    blend(y_plane, pic.w, xs[x], (ya, yb, yk))
                                };
                                let cu = blend(u_plane, pic.w / 2, cxs[x], (ca, cb, ck)) - 128;
                                let cv = blend(v_plane, pic.w / 2, cxs[x], (ca, cb, ck)) - 128;
                                p[0] = (lum + ((1613 * cv + 512) >> 10)).clamp(0, 255) as u8;
                                p[1] = (lum - ((192 * cu + 479 * cv + 512) >> 10)).clamp(0, 255) as u8;
                                p[2] = (lum + ((1900 * cu + 512) >> 10)).clamp(0, 255) as u8;
                            }
                        }
                    }
                });
            }
        });
    }
}

#[inline(always)]
fn blend(p: &[u8], w: usize, (x0, x1, kx): (usize, usize, i32), (y0, y1, ky): (usize, usize, i32)) -> i32 {
    let at = |x: usize, y: usize| p[y * w + x] as i32;
    let top = at(x0, y0) * (256 - kx) + at(x1, y0) * kx;
    let bottom = at(x0, y1) * (256 - kx) + at(x1, y1) * kx;
    (top * (256 - ky) + bottom * ky + 32768) >> 16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something like text: pseudo-random but made of few colors
    fn page(w: usize, h: usize, scroll: usize) -> Vec<u8> {
        (0..h)
            .flat_map(|y| {
                (0..w).flat_map(move |x| {
                    let k = ((x / 2) as u64 * 31 + (y + scroll) as u64 * 1_000_003).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    let k = (k ^ k >> 29).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 61;
                    let c = k as u8 * 30;
                    [c, c, c, 255]
                })
            })
            .collect()
    }

    fn send(p: &mut Planner, c: &mut Canvas, frame: Vec<u8>) -> Plan {
        let plan = p.plan(frame, 1, usize::MAX / 4);
        let u = Update::from_bytes(&plan.update.to_bytes()).unwrap();
        assert_eq!(u, plan.update);
        assert!(c.apply(&u, None));
        plan
    }

    #[test]
    fn viewer_ends_up_with_the_same_pixels() {
        let (w, h) = (330, 290); // not a multiple of the tile size
        let (mut p, mut c) = (Planner::new(w, h), Canvas::default());
        let first = page(w, h, 0);
        assert!(send(&mut p, &mut c, first.clone()).needs_video);
        std::thread::sleep(STILL);
        while let Some(u) = p.sharpen(1, 3000, (100, 100)) {
            assert!(c.apply(&u, None));
        }
        assert!(!p.has_blurry() && c.rgba == first);

        // Typing: one tile, few bytes
        let mut typed = first.clone();
        typed[(50 * w + 50) * 4] = 99;
        let plan = send(&mut p, &mut c, typed.clone());
        assert!(!plan.needs_video && plan.update.batches[0].tiles.len() == 1 && c.rgba == typed);

        // Nothing changed: nothing to send
        assert!(send(&mut p, &mut c, typed).update.is_empty());
    }

    #[test]
    fn scrolling_is_copied() {
        let (w, h) = (640, 480);
        let (mut p, mut c) = (Planner::new(w, h), Canvas::default());
        send(&mut p, &mut c, page(w, h, 100));
        std::thread::sleep(STILL);
        c.apply(&p.sharpen(1, usize::MAX, (0, 0)).unwrap(), None);
        for scroll in [140, 117] {
            let frame = page(w, h, scroll);
            let plan = send(&mut p, &mut c, frame.clone());
            assert!(plan.update.copies.len() > 200, "{}", plan.update.copies.len());
            assert!(!plan.needs_video && c.rgba == frame);
        }
    }

    #[test]
    fn gets_sharp_while_scrolling() {
        let (w, h) = (640, 480);
        let (mut p, mut c) = (Planner::new(w, h), Canvas::default());
        // The viewer starts without any of the right pixels
        send(&mut p, &mut c, page(w, h, 100));
        std::thread::sleep(STILL);
        let mut frame = Vec::new();
        for i in 1..30 {
            frame = page(w, h, 100 + i * 7);
            assert!(send(&mut p, &mut c, frame.clone()).update.copies.len() > 200);
            if let Some(u) = p.sharpen(1, 20_000, (0, 0)) {
                assert!(c.apply(&u, None));
            }
        }
        assert!(!p.has_blurry() && c.rgba == frame);
    }

    #[test]
    fn photos_are_nearly_exact() {
        let (w, h) = (64, 64);
        let mut x = 1u32;
        let src: Vec<u8> = (0..w * h * 4)
            .map(|i| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                if i % 4 == 3 { 255 } else { (i / 64) as u8 ^ (x >> 28) as u8 }
            })
            .collect();
        let grid = Grid { w, h };
        let b = pack(&src, grid, &[0, 1, 2, 3]);
        let mut out = vec![255; src.len()];
        assert!(b.photo && unpack(&b, grid, &mut out));
        assert!(src.iter().zip(&out).all(|(a, b)| a.abs_diff(*b) < 4));
    }

    #[test]
    fn broken_messages_are_refused() {
        let mut c = Canvas::default();
        let u = Update { w: 64, h: 64, key: true, batches: vec![Batch { tiles: vec![500], ..Default::default() }], ..Default::default() };
        assert!(!c.apply(&u, None));
        let bytes = u.to_bytes();
        assert!((0..bytes.len()).all(|n| Update::from_bytes(&bytes[..n]).is_none()));
        for (dy, copies) in [(-40, vec![0]), (64, vec![0]), (0, vec![3, 0])] {
            let u = Update { w: 64, h: 64, key: true, dy, copies, ..Default::default() };
            c.apply(&u, None); // must not panic
        }
    }
}
