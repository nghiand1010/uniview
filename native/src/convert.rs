//! Color conversion between RGBA screens and the planes that H.264 works with.
//! Full-range BT.709, unlike the limited-range BT.601 used for versions before 0.4 (see video.rs).

/// Planar 4:2:0 picture without padding
#[derive(Clone, Default)]
pub struct I420 {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl I420 {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, data: vec![0; w * h * 3 / 2] }
    }
    pub fn planes(&self) -> (&[u8], &[u8], &[u8]) {
        let (y, uv) = self.data.split_at(self.w * self.h);
        let (u, v) = uv.split_at(uv.len() / 2);
        (y, u, v)
    }
    pub fn planes_mut(&mut self) -> (&mut [u8], &mut [u8], &mut [u8]) {
        let (y, uv) = self.data.split_at_mut(self.w * self.h);
        let half = uv.len() / 2;
        let (u, v) = uv.split_at_mut(half);
        (y, u, v)
    }
}

#[inline(always)]
fn luma(r: i32, g: i32, b: i32) -> u8 {
    ((54 * r + 183 * g + 19 * b + 128) >> 8) as u8
}
#[inline(always)]
fn cb(r: i32, g: i32, b: i32) -> u8 {
    (((-29 * r - 99 * g + 128 * b + 128) >> 8) + 128).clamp(0, 255) as u8
}
#[inline(always)]
fn cr(r: i32, g: i32, b: i32) -> u8 {
    (((128 * r - 116 * g - 12 * b + 128) >> 8) + 128).clamp(0, 255) as u8
}

/// Split `0..rows` (rows of 2 pixels) into bands and run them in parallel.
fn bands(rows: usize) -> Vec<std::ops::Range<usize>> {
    let n = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4).min(rows.max(1));
    (0..n).map(|i| rows * i / n..rows * (i + 1) / n).collect()
}

/// Largest picture the encoders accept, keeping the shape; both sides even.
pub fn fit(w: usize, h: usize, max_long: usize, max_short: usize) -> (usize, usize) {
    let (long, short) = (w.max(h) as f64, w.min(h) as f64);
    let k = (max_long as f64 / long).min(max_short as f64 / short).min(1.0);
    (((w as f64 * k) as usize) & !1, ((h as f64 * k) as usize) & !1)
}

/// Shrink with area averaging, so that thin lines get lighter instead of disappearing.
pub fn shrink(src: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    let spans = |n: usize, d: usize| -> Vec<Vec<(usize, u32)>> {
        // For each output pixel: the input pixels it covers and their share, in 1/256
        (0..d)
            .map(|i| {
                let (a, b) = (i as f64 * n as f64 / d as f64, (i + 1) as f64 * n as f64 / d as f64);
                let mut v: Vec<(usize, u32)> = (a as usize..(b.ceil() as usize).min(n))
                    .map(|s| (s, (((b.min(s as f64 + 1.0) - a.max(s as f64)) / (b - a)) * 256.0).round() as u32))
                    .filter(|x| x.1 > 0)
                    .collect();
                let sum: u32 = v.iter().map(|x| x.1).sum();
                v[0].1 = v[0].1 + 256 - sum; // exactly 1 in total
                v
            })
            .collect()
    };
    let (xs, ys) = (spans(w, dw), spans(h, dh));
    let mut out = vec![0u8; dw * dh * 4];
    let chunk = dh.div_ceil(4);
    std::thread::scope(|s| {
        for (part, ys) in out.chunks_mut(chunk * dw * 4).zip(ys.chunks(chunk)) {
            let xs = &xs;
            s.spawn(move || {
                let mut acc = vec![0u32; w * 4];
                for (row, y) in part.chunks_exact_mut(dw * 4).zip(ys) {
                    acc.fill(0);
                    for &(sy, k) in y {
                        for (a, p) in acc.iter_mut().zip(&src[sy * w * 4..][..w * 4]) {
                            *a += *p as u32 * k;
                        }
                    }
                    for (px, x) in row.chunks_exact_mut(4).zip(xs) {
                        for c in 0..4 {
                            px[c] = (x.iter().map(|&(sx, k)| acc[sx * 4 + c] * k).sum::<u32>() >> 16) as u8;
                        }
                    }
                }
            });
        }
    });
    out
}

/// RGBA (`stride` pixels per row) -> 4:2:0. Output size must be even.
pub fn to_i420(src: &[u8], stride: usize, out: &mut I420) {
    let (w, h) = (out.w, out.h);
    let (mut y, mut u, mut v) = out.planes_mut();
    std::thread::scope(|s| {
        for band in bands(h / 2) {
            let n = band.len();
            let (y0, u0, v0);
            (y0, y) = std::mem::take(&mut y).split_at_mut(n * 2 * w);
            (u0, u) = std::mem::take(&mut u).split_at_mut(n * w / 2);
            (v0, v) = std::mem::take(&mut v).split_at_mut(n * w / 2);
            s.spawn(move || {
                for (i, row) in band.enumerate() {
                    let r0 = &src[row * 2 * stride * 4..][..w * 4];
                    let r1 = &src[(row * 2 + 1) * stride * 4..][..w * 4];
                    let (ya, yb) = y0[i * 2 * w..][..2 * w].split_at_mut(w);
                    for (y, p) in ya.iter_mut().zip(r0.chunks_exact(4)) {
                        *y = luma(p[0] as i32, p[1] as i32, p[2] as i32);
                    }
                    for (y, p) in yb.iter_mut().zip(r1.chunks_exact(4)) {
                        *y = luma(p[0] as i32, p[1] as i32, p[2] as i32);
                    }
                    let us = &mut u0[i * w / 2..][..w / 2];
                    let vs = &mut v0[i * w / 2..][..w / 2];
                    for (((u, v), a), b) in us.iter_mut().zip(vs).zip(r0.chunks_exact(8)).zip(r1.chunks_exact(8)) {
                        let sum = |c: usize| (a[c] as i32 + a[c + 4] as i32 + b[c] as i32 + b[c + 4] as i32 + 2) >> 2;
                        let (r, g, bl) = (sum(0), sum(1), sum(2));
                        *u = cb(r, g, bl);
                        *v = cr(r, g, bl);
                    }
                }
            });
        }
    });
}

#[cfg(test)]
pub fn yuv_to_rgb(y: u8, u: f32, v: f32) -> [u8; 3] {
    let (y, u, v) = (y as f32, u - 128.0, v - 128.0);
    [y + 1.5748 * v, y - 0.1873 * u - 0.4681 * v, y + 1.8556 * u].map(|c| c.round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
pub fn to_rgba(main: &I420) -> Vec<u8> {
    let (w, h) = (main.w, main.h);
    let (y, u, v) = main.planes();
    let mut out = vec![255u8; w * h * 4];
    for py in 0..h {
        for px in 0..w {
            let c = py / 2 * (w / 2) + px / 2;
            let (cu, cv) = (u[c] as f32, v[c] as f32);
            out[(py * w + px) * 4..][..3].copy_from_slice(&yuv_to_rgb(y[py * w + px], cu, cv));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(fit(2560, 1440, 3840, 2160), (2560, 1440));
        assert_eq!(fit(1921, 1081, 3840, 2160), (1920, 1080));
        assert_eq!(fit(5120, 1440, 3840, 2160), (3840, 1080));
        assert_eq!(fit(1440, 5120, 3840, 2160), (1080, 3840));
        let gray = vec![100u8; 50 * 30 * 4];
        assert!(shrink(&gray, 50, 30, 34, 20).iter().all(|&p| p == 100));
    }
}
