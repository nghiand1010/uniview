//! H.264 encoding: the GPU where available (codec_win.rs), otherwise openh264 on the CPU.

use crate::convert::I420;
use openh264_sys2::*;
use std::ffi::c_int;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub w: usize,
    pub h: usize,
    pub fps: u32,
    pub bitrate: u32,
    /// Worst quality allowed: 51 = whatever fits the bitrate, lower = sharper but more data
    pub max_qp: u8,
}

pub trait VideoEncoder: Send {
    fn name(&self) -> &str;
    /// One picture in, its data out. Empty = the encoder skipped it.
    fn encode(&mut self, pic: &I420, key: bool) -> anyhow::Result<Vec<u8>>;
    fn set_bitrate(&mut self, bps: u32);
}

/// Largest picture: 3840x2160, also in portrait. Both encoders are limited to about this size.
pub const MAX_LONG: usize = 3840;
pub const MAX_SHORT: usize = 2160;

pub fn open(s: Settings, gpu: bool) -> anyhow::Result<Box<dyn VideoEncoder>> {
    #[cfg(windows)]
    if gpu && std::env::var_os("UNIVIEW_NO_GPU").is_none() && crate::codec_win::available() {
        match crate::codec_win::MfEncoder::new(s) {
            Ok(e) => return Ok(Box::new(e)),
            Err(e) => log::info!("no GPU encoder, using the CPU: {e:#}"),
        }
    }
    let _ = gpu;
    Ok(Box::new(Cpu::new(s)?))
}

/// openh264 through its C interface, because the `openh264` crate always encodes on a single thread.
pub struct Cpu {
    api: DynamicAPI,
    enc: *mut ISVCEncoder,
    s: Settings,
}

// The encoder is only used by the thread that owns it
unsafe impl Send for Cpu {}

impl Cpu {
    pub fn new(s: Settings) -> anyhow::Result<Self> {
        let api = DynamicAPI::from_source();
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4) as u32;
        unsafe {
            let mut enc: *mut ISVCEncoder = std::ptr::null_mut();
            anyhow::ensure!(api.WelsCreateSVCEncoder(&mut enc) == 0 && !enc.is_null(), "create encoder");
            let me = Self { api, enc, s };
            let v = **enc;
            let mut p = SEncParamExt::default();
            (v.GetDefaultParams.unwrap())(enc, &mut p);
            p.iUsageType = SCREEN_CONTENT_REAL_TIME;
            p.iComplexityMode = LOW_COMPLEXITY;
            p.iRCMode = RC_BITRATE_MODE;
            p.iPicWidth = s.w as c_int;
            p.iPicHeight = s.h as c_int;
            p.iTargetBitrate = s.bitrate as c_int;
            p.iMaxBitrate = UNSPECIFIED_BIT_RATE as c_int;
            p.fMaxFrameRate = s.fps as f32;
            // Dropping frames is up to the sender, which knows the state of the network
            p.bEnableFrameSkip = false;
            p.iMinQp = 10;
            p.iMaxQp = s.max_qp as c_int;
            p.uiIntraPeriod = 0;
            p.bEnableAdaptiveQuant = false;
            p.bEnableBackgroundDetection = false;
            p.iMultipleThreadIdc = threads as _;
            p.iSpatialLayerNum = 1;
            p.iTemporalLayerNum = 1;
            let l = &mut p.sSpatialLayers[0];
            l.iVideoWidth = s.w as c_int;
            l.iVideoHeight = s.h as c_int;
            l.fFrameRate = s.fps as f32;
            l.iSpatialBitrate = s.bitrate as c_int;
            l.iMaxSpatialBitrate = UNSPECIFIED_BIT_RATE as c_int;
            l.sSliceArgument.uiSliceMode = SM_FIXEDSLCNUM_SLICE;
            l.sSliceArgument.uiSliceNum = threads;
            anyhow::ensure!((v.InitializeExt.unwrap())(enc, &p) == 0, "openh264 refused {s:?}");
            let mut format = videoFormatI420 as c_int;
            (v.SetOption.unwrap())(enc, ENCODER_OPTION_DATAFORMAT, (&raw mut format).cast());
            let mut quiet = 0 as c_int;
            (v.SetOption.unwrap())(enc, ENCODER_OPTION_TRACE_LEVEL, (&raw mut quiet).cast());
            Ok(me)
        }
    }
}

impl VideoEncoder for Cpu {
    fn name(&self) -> &str {
        "CPU"
    }

    fn encode(&mut self, pic: &I420, key: bool) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!((pic.w, pic.h) == (self.s.w, self.s.h), "wrong picture size");
        let (y, u, v) = pic.planes();
        let src = SSourcePicture {
            iColorFormat: videoFormatI420 as c_int,
            iStride: [pic.w as c_int, pic.w as c_int / 2, pic.w as c_int / 2, 0],
            pData: [y.as_ptr().cast_mut(), u.as_ptr().cast_mut(), v.as_ptr().cast_mut(), std::ptr::null_mut()],
            iPicWidth: pic.w as c_int,
            iPicHeight: pic.h as c_int,
            ..Default::default()
        };
        let mut info = SFrameBSInfo::default();
        let mut out = Vec::new();
        unsafe {
            let v = **self.enc;
            if key {
                (v.ForceIntraFrame.unwrap())(self.enc, true);
            }
            let r = (v.EncodeFrame.unwrap())(self.enc, &src, &mut info);
            anyhow::ensure!(r == 0, "openh264 error {r}");
            for l in &info.sLayerInfo[..info.iLayerNum as usize] {
                let len: c_int = (0..l.iNalCount as usize).map(|i| *l.pNalLengthInByte.add(i)).sum();
                out.extend_from_slice(std::slice::from_raw_parts(l.pBsBuf, len as usize));
            }
        }
        Ok(out)
    }

    fn set_bitrate(&mut self, bps: u32) {
        self.s.bitrate = bps;
        let mut info = SBitrateInfo { iLayer: SPATIAL_LAYER_ALL, iBitrate: bps as c_int };
        unsafe {
            (((**self.enc).SetOption).unwrap())(self.enc, ENCODER_OPTION_BITRATE, (&raw mut info).cast());
        }
    }
}

impl Drop for Cpu {
    fn drop(&mut self) {
        unsafe {
            ((**self.enc).Uninitialize.unwrap())(self.enc);
            self.api.WelsDestroySVCEncoder(self.enc);
        }
    }
}
