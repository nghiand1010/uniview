//! Measurements, not tests: `cargo test --release bench -- --ignored --nocapture --test-threads 1`
//! UNIVIEW_PAGES = directory with page<width>.raw (BGRA, a tall page to scroll through).

use openh264::decoder::Decoder;
use openh264::formats::YUVBuffer;
use std::time::Instant;

pub struct Page {
    pub w: usize,
    rgba: Vec<u8>,
}

impl Page {
    pub fn load(w: usize) -> Option<Self> {
        let dir = std::env::var("UNIVIEW_PAGES").ok()?;
        let mut rgba = std::fs::read(format!("{dir}/page{w}.raw")).ok()?;
        rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        Some(Self { w, rgba })
    }
    /// The part of the page visible at scroll position y
    pub fn view(&self, h: usize, y: usize) -> &[u8] {
        &self.rgba[y * self.w * 4..(y + h) * self.w * 4]
    }
}

/// PSNR in dB over R, G and B: how close the picture is to the original. Identical = 99.
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .map(|(p, q)| (0..3).map(|i| (p[i] as i64 - q[i] as i64).pow(2) as u64).sum::<u64>())
        .sum();
    let mse = sum as f64 / (a.len() / 4 * 3) as f64;
    if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
}

pub fn upscale(src: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    if (w, h) == (dw, dh) {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * h as f32 / dh as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (y0, ty) = (fy as usize, fy.fract());
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * w as f32 / dw as f32 - 0.5).clamp(0.0, (w - 1) as f32);
            let (x0, tx) = (fx as usize, fx.fract());
            let at = |x: usize, y: usize, c: usize| src[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c] as f32;
            for c in 0..4 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x0 + 1, y0, c) * tx;
                let bot = at(x0, y0 + 1, c) * (1.0 - tx) + at(x0 + 1, y0 + 1, c) * tx;
                out[(y * dw + x) * 4 + c] = (top * (1.0 - ty) + bot * ty + 0.5) as u8;
            }
        }
    }
    out
}

#[test]
#[ignore]
fn bench_old() {
    for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
        let Some(page) = Page::load(w) else { return };
        let mut enc = crate::video::new_encoder().unwrap();
        let mut dec = Decoder::new().unwrap();
        let (mut tc, mut te, mut td, mut tr, mut bytes) = (0.0, 0.0, 0.0, 0.0, 0);
        let n = 60;
        for i in 0..n {
            // scroll for 50 frames, then stand still
            let src = page.view(h, (i.min(50) * 24) % 1200);
            let t = Instant::now();
            let (ew, eh, yuv) = crate::video::rgba_to_i420(w as u32, h as u32, src);
            tc += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let data = enc.encode(&YUVBuffer::from_vec(yuv, ew as usize, eh as usize)).unwrap().to_vec();
            te += t.elapsed().as_secs_f64();
            bytes += data.len();
            let t = Instant::now();
            let mut got = None;
            if let Ok(Some(out)) = dec.decode(&data) {
                td += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let mut rgba = vec![0u8; (ew * eh * 4) as usize];
                out.write_rgba8(&mut rgba);
                tr += t.elapsed().as_secs_f64();
                got = Some(rgba);
            }
            if i == 0 || i == 49 || i == 59 {
                let q = got.map(|g| psnr(&upscale(&g, ew as usize, eh as usize, w, h), src));
                println!("{w}x{h} frame {i}: psnr {:.1?} dB, {} KB", q, data.len() / 1024);
            }
        }
        let ms = |t: f64| t * 1000.0 / n as f64;
        println!("{w}x{h}: convert {:.1} encode {:.1} decode {:.1} rgba {:.1} ms; {:.1} Mbps at 25 fps",
            ms(tc), ms(te), ms(td), ms(tr), bytes as f64 * 8.0 * 25.0 / n as f64 / 1e6);
    }
}

fn decode(dec: &mut Decoder, data: &[u8], w: usize, h: usize) -> Option<crate::convert::I420> {
    use openh264::formats::YUVSource;
    let pic = dec.decode(data).ok()??;
    let mut out = crate::convert::I420::new(w, h);
    let (sy, su, sv) = pic.strides();
    let (y, u, v) = out.planes_mut();
    for (dst, src, stride, w) in [(y, pic.y(), sy, w), (u, pic.u(), su, w / 2), (v, pic.v(), sv, w / 2)] {
        dst.chunks_exact_mut(w).zip(src.chunks(stride)).for_each(|(d, s)| d.copy_from_slice(&s[..w]));
    }
    Some(out)
}

#[test]
#[ignore]
fn bench_codecs() {
    use crate::codec::{open, Settings};
    use crate::convert::{to_i420, to_rgba, I420};
    for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
        let Some(page) = Page::load(w) else { return };
        for (gpu, mbps) in [(true, 10), (true, 20), (true, 60), (false, 20)] {
            let s = Settings { w, h, fps: 60, bitrate: mbps * 1_000_000, max_qp: 51 };
            let mut enc = open(s, gpu).unwrap();
            let mut dec = Decoder::new().unwrap();
            let (mut tc, mut te, mut td, mut worst, mut bytes, mut scroll_q, mut lost) = (0.0, 0.0, 0.0, 0.0f64, 0, 0.0, 0);
            let mut pic = I420::new(w, h);
            let n = 60;
            let mut still = String::new();
            for i in 0..n {
                let src = page.view(h, (i.min(40) * 24) % 1200);
                let t = Instant::now();
                to_i420(src, w, &mut pic);
                tc += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let data = enc.encode(&pic, i == 0).unwrap();
                let e = t.elapsed().as_secs_f64();
                te += e;
                worst = if i > 0 { worst.max(e) } else { worst };
                if i <= 40 { bytes += data.len() }
                let t = Instant::now();
                let got = decode(&mut dec, &data, w, h);
                td += t.elapsed().as_secs_f64();
                if got.is_none() { lost += 1 }
                if [20, 30, 40, 42, 45, 50, 59].contains(&i) {
                    let q = got.map_or(0.0, |g| psnr(&to_rgba(&g), src));
                    if i < 40 { scroll_q += q / 2.0 } else { still += &format!(" +{}:{q:.1}({}K)", i - 40, data.len() / 1024) }
                }
            }
            let ms = |t: f64| t * 1000.0 / n as f64;
            println!("{w}x{h} {:<28} {mbps} Mbps: convert {:.1} encode {:.1} (max {:.0}) decode {:.1} ms; scrolling {:.0} Mbps@60 {scroll_q:.1} dB; still{still}; lost {lost}",
                enc.name(), ms(tc), ms(te), worst * 1000.0, ms(td), bytes as f64 * 8.0 * 60.0 / 41.0 / 1e6);
        }
    }
}

#[test]
#[ignore]
fn bench_screen() {
    use crate::screen::{Canvas, Planner};
    for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
        let Some(page) = Page::load(w) else { return };
        let (mut p, mut c) = (Planner::new(w, h), Canvas::default());
        let first = p.plan(page.view(h, 0).to_vec(), 0, 0).update;
        c.apply(&first, None);
        std::thread::sleep(std::time::Duration::from_millis(130));
        let (t, mut size, mut steps) = (Instant::now(), 0, 0);
        while let Some(u) = p.sharpen(0, 50_000, (w as i32 / 2, h as i32 / 2)) {
            size += u.to_bytes().len();
            steps += 1;
            c.apply(&u, None);
        }
        println!("{w}x{h} whole screen exact: {} KB in {steps} steps, {:.0} ms of work; equal: {}",
            size / 1024, t.elapsed().as_secs_f64() * 1e3, c.rgba == page.view(h, 0));
        for (name, fps) in [("scroll", 60), ("type", 60)] {
            let (mut th, mut tv, mut size, mut video) = (0.0, 0.0, 0, 0);
            for i in 1..=30 {
                let mut f = page.view(h, if name == "scroll" { i * 24 } else { 720 }).to_vec();
                if name == "type" { (0..18).for_each(|y| f[((500 + y) * w + 400) * 4..][..40 * i].chunks_exact_mut(4).for_each(|p| p[..3].fill(90))) }
                let t = Instant::now();
                let plan = p.plan(f.clone(), 0, 200_000);
                let bytes = plan.update.to_bytes();
                th += t.elapsed().as_secs_f64();
                size += bytes.len();
                video += plan.needs_video as u32;
                let t = Instant::now();
                c.apply(&crate::screen::Update::from_bytes(&bytes).unwrap(), None);
                tv += t.elapsed().as_secs_f64();
                assert!(plan.needs_video || c.rgba == f);
            }
            println!("  {name}: host {:.1} ms, viewer {:.1} ms, {:.1} KB per frame = {:.1} Mbps at {fps} fps; frames needing video {video}/30",
                th / 30.0 * 1e3, tv / 30.0 * 1e3, size as f64 / 30.0 / 1024.0, size as f64 / 30.0 * 8.0 * fps as f64 / 1e6);
        }
    }
}

#[test]
#[ignore]
fn bench_bitrate_change() {
    use crate::codec::{open, Settings};
    use crate::convert::{to_i420, I420};
    let (w, h) = (1920, 1080);
    let Some(page) = Page::load(w) else { return };
    for gpu in [false, true] {
        let mut enc = open(Settings { w, h, fps: 60, bitrate: 4_000_000, max_qp: 48 }, gpu).unwrap();
        let mut pic = I420::new(w, h);
        let mut line = String::new();
        for mbps in [4, 20, 60, 8, 2] {
            enc.set_bitrate(mbps * 1_000_000);
            let mut size = 0;
            for i in 0..40 {
                let mut f = page.view(h, (i * 7) % 1200).to_vec();
                f.iter_mut().enumerate().for_each(|(j, p)| *p = p.wrapping_add((i * 5 + j / 9000) as u8)); // hard to predict
                to_i420(&f, w, &mut pic);
                let d = enc.encode(&pic, false).unwrap_or_default();
                if i >= 10 { size += d.len() }
            }
            line += &format!(" {mbps}->{:.1}", size as f64 * 8.0 * 60.0 / 30.0 / 1e6);
        }
        println!("{}: Mbps asked->got{line}", enc.name());
    }
}
