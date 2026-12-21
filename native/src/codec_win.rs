//! H.264 encoding on the GPU through Media Foundation (Intel, AMD, NVIDIA).

use crate::codec::{Settings, VideoEncoder};
use crate::convert::I420;
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VARIANT;

pub struct MfEncoder {
    mft: IMFTransform,
    events: IMFMediaEventGenerator,
    api: ICodecAPI,
    name: String,
    s: Settings,
    n: i64,
    /// The encoder has asked for this many pictures
    wanted: u32,
    /// Pictures given to the encoder that have not come out yet
    inside: u32,
    /// MFTs may leave allocating the output to us
    out_size: Option<u32>,
}

// Used by one thread at a time, and hardware MFTs are free-threaded
unsafe impl Send for MfEncoder {}

/// Media Foundation is missing from some editions of Windows (N, KN, Server without the Media Foundation feature).
/// The program loads it only when it is first used (see build.rs), so it must not be used then.
pub fn available() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let name: Vec<u16> = "mfplat.dll".encode_utf16().chain(Some(0)).collect();
        // SAFETY: the name ends with a zero. The library stays loaded, for the encoder.
        let found = unsafe { !LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32).is_null() };
        if !found {
            log::warn!("Media Foundation is missing: encoding on the CPU");
        }
        found
    })
}

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

impl MfEncoder {
    pub fn new(s: Settings) -> anyhow::Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
            let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
            let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count = 0;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&input),
                Some(&output),
                &mut list,
                &mut count,
            )?;
            let found: Vec<IMFActivate> = (0..count as usize).filter_map(|i| (*list.add(i)).take()).collect();
            CoTaskMemFree(Some(list.cast()));
            let mut last = anyhow::anyhow!("none installed");
            for a in found {
                match Self::start(&a, s) {
                    Ok(e) => return Ok(e),
                    Err(e) => last = e,
                }
            }
            Err(last)
        }
    }

    unsafe fn start(activate: &IMFActivate, s: Settings) -> anyhow::Result<Self> {
        let mut buf = [0u16; 128];
        let mut len = 0;
        let _ = activate.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, Some(&mut len));
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        let mft: IMFTransform = activate.ActivateObject()?;
        let attrs = mft.GetAttributes()?;
        attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
        let api: ICodecAPI = mft.cast()?;
        let set = |what: &GUID, v: VARIANT| {
            if let Err(e) = api.SetValue(what, &v) {
                log::debug!("encoder option {what:?}: {e}");
            }
        };
        set(&CODECAPI_AVLowLatencyMode, true.into());
        // Intel ignores later changes of the bitrate in the other modes
        set(&CODECAPI_AVEncCommonRateControlMode, (eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32).into());
        set(&CODECAPI_AVEncCommonMaxBitRate, s.bitrate.saturating_mul(2).into());
        set(&CODECAPI_AVEncCommonMeanBitRate, s.bitrate.into());
        set(&CODECAPI_AVEncCommonQualityVsSpeed, 50u32.into());
        set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0u32.into());
        // Keyframes only on request: they are large
        set(&CODECAPI_AVEncMPVGOPSize, u32::MAX.into());
        set(&CODECAPI_AVScenarioInfo, 1u32.into()); // display remoting
        set(&CODECAPI_AVEncVideoMaxQP, (s.max_qp as u32).into());

        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        t.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(s.w as u32, s.h as u32))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        mft.SetOutputType(0, &t, 0)?;

        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(s.w as u32, s.h as u32))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        mft.SetInputType(0, &t, 0)?;

        let info = mft.GetOutputStreamInfo(0)?;
        let provides = MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0;
        let out_size = (info.dwFlags & provides as u32 == 0).then_some(info.cbSize.max((s.w * s.h * 2) as u32));
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        let events = mft.cast()?;
        Ok(Self { mft, events, api, name, s, n: 0, wanted: 0, inside: 0, out_size })
    }

    /// Wait for the next event of the encoder. None = nothing happened in time.
    unsafe fn event(&self, until: Instant) -> anyhow::Result<Option<u32>> {
        loop {
            match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(e) => return Ok(Some(e.GetType()?)),
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => {}
                Err(e) => return Err(e.into()),
            }
            if Instant::now() >= until {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    unsafe fn sample(&self, pic: &I420) -> anyhow::Result<IMFSample> {
        let (y, u, v) = pic.planes();
        let buffer = MFCreateMemoryBuffer(pic.data.len() as u32)?;
        let mut ptr = std::ptr::null_mut();
        buffer.Lock(&mut ptr, None, None)?;
        let dst = std::slice::from_raw_parts_mut(ptr, pic.data.len());
        dst[..y.len()].copy_from_slice(y);
        for ((d, u), v) in dst[y.len()..].chunks_exact_mut(2).zip(u).zip(v) {
            d[0] = *u;
            d[1] = *v;
        }
        buffer.Unlock()?;
        buffer.SetCurrentLength(pic.data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        let length = 10_000_000 / self.s.fps as i64;
        sample.SetSampleTime(self.n * length)?;
        sample.SetSampleDuration(length)?;
        Ok(sample)
    }

    unsafe fn output(&mut self, out: &mut Vec<u8>) -> anyhow::Result<()> {
        let mut data = [MFT_OUTPUT_DATA_BUFFER::default()];
        if let Some(size) = self.out_size {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
            data[0].pSample = std::mem::ManuallyDrop::new(Some(sample));
        }
        let mut status = 0;
        let r = self.mft.ProcessOutput(0, &mut data, &mut status);
        let [MFT_OUTPUT_DATA_BUFFER { pSample, pEvents, .. }] = data;
        let sample = std::mem::ManuallyDrop::into_inner(pSample);
        drop(std::mem::ManuallyDrop::into_inner(pEvents));
        match r {
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let t = self.mft.GetOutputAvailableType(0, 0)?;
                self.mft.SetOutputType(0, &t, 0)?;
                return Ok(());
            }
            r => r?,
        }
        self.inside = self.inside.saturating_sub(1);
        if let Some(sample) = sample {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            out.extend_from_slice(std::slice::from_raw_parts(ptr, len as usize));
            buffer.Unlock()?;
        }
        Ok(())
    }
}

impl VideoEncoder for MfEncoder {
    fn name(&self) -> &str {
        &self.name
    }

    fn encode(&mut self, pic: &I420, key: bool) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!((pic.w, pic.h) == (self.s.w, self.s.h), "wrong picture size");
        let mut out = Vec::new();
        let until = Instant::now() + Duration::from_millis(500);
        unsafe {
            while self.wanted == 0 {
                match self.event(until)? {
                    Some(e) if e == METransformNeedInput.0 as u32 => self.wanted += 1,
                    Some(e) if e == METransformHaveOutput.0 as u32 => self.output(&mut out)?,
                    Some(_) => {}
                    None => anyhow::bail!("the GPU encoder stopped responding"),
                }
            }
            if key {
                let _ = self.api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &1u32.into());
            }
            let sample = self.sample(pic)?;
            // After a change of the bitrate, the encoder may refuse input it has just asked for
            while let Err(e) = self.mft.ProcessInput(0, &sample, 0) {
                if e.code() != MF_E_NOTACCEPTING || Instant::now() >= until {
                    return Err(e.into());
                }
                match self.event(Instant::now() + Duration::from_millis(5))? {
                    Some(e) if e == METransformNeedInput.0 as u32 => self.wanted += 1,
                    Some(e) if e == METransformHaveOutput.0 as u32 => self.output(&mut out)?,
                    _ => {}
                }
            }
            self.n += 1;
            self.wanted = self.wanted.saturating_sub(1);
            self.inside += 1;
            while self.inside > 0 {
                match self.event(until)? {
                    Some(e) if e == METransformNeedInput.0 as u32 => self.wanted += 1,
                    Some(e) if e == METransformHaveOutput.0 as u32 => self.output(&mut out)?,
                    Some(_) => {}
                    None => anyhow::bail!("the GPU encoder stopped responding"),
                }
            }
        }
        Ok(out)
    }

    fn set_bitrate(&mut self, bps: u32) {
        self.s.bitrate = bps;
        unsafe {
            for (what, v) in [(&CODECAPI_AVEncCommonMaxBitRate, bps.saturating_mul(2)), (&CODECAPI_AVEncCommonMeanBitRate, bps)] {
                if let Err(e) = self.api.SetValue(what, &v.into()) {
                    log::debug!("bitrate {v}: {e}");
                }
            }
        }
    }
}

impl Drop for MfEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}
