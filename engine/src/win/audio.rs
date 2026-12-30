// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::{ffi::c_void, io, slice};

use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
        IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eMultimedia, eRender,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize, STGM_READ,
        StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
    },
};
use windows::core::{GUID, PWSTR};

use super::Result;
use super::ipc::Handle;

mod capture_timeline;
pub(crate) use capture_timeline::{CaptureTimeline, source_fresh as checked_source_fresh};
mod ds5_pcm_probe;
mod process_loopback;
pub use ds5_pcm_probe::{list_render_formats, probe_ds5_pcm};
pub use process_loopback::{ProcessTarget, list_processes};

pub struct Com;

impl Com {
    pub fn initialize() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct TaskMemory<T>(*mut T);

impl<T> Drop for TaskMemory<T> {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast::<c_void>())) };
    }
}

#[derive(Clone, Copy)]
enum Encoding {
    F32,
    U8,
    I16,
    I24,
    I32,
}

impl Encoding {
    fn decode(self, bytes: &[u8]) -> f32 {
        // A truncated sample is silence. Never let malformed float samples
        // poison the envelopes on subsequent frames.
        match (self, bytes) {
            (Self::F32, &[a, b, c, d]) => {
                let sample = f32::from_le_bytes([a, b, c, d]);
                if sample.is_finite() { sample } else { 0.0 }
            }
            (Self::U8, &[a]) => (f32::from(a) - 128.0) / 128.0,
            (Self::I16, &[a, b]) => f32::from(i16::from_le_bytes([a, b])) / 32_768.0,
            (Self::I24, &[a, b, c]) => i32::from_le_bytes([0, a, b, c]) as f32 / 2_147_483_648.0,
            (Self::I32, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
            _ => 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Format {
    rate: u32,
    channels: usize,
    stride: usize,
    sample_size: usize,
    encoding: Encoding,
}

impl Format {
    fn parse(raw: &TaskMemory<WAVEFORMATEX>) -> Result<Self> {
        if raw.0.is_null() {
            return Err("Windows returned an empty playback format".into());
        }
        // GetMixFormat returns an extensible header when the additional bytes are present.
        let base = unsafe { raw.0.read_unaligned() };
        let tag = if base.wFormatTag == 0xfffe && base.cbSize >= 22 {
            let extended = unsafe { raw.0.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned() };
            let subtype = extended.SubFormat;
            match subtype {
                x if x == GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71) => 1,
                x if x == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71) => 3,
                _ => return Err("Unsupported extensible Windows playback format".into()),
            }
        } else {
            base.wFormatTag
        };
        let encoding = match (tag, base.wBitsPerSample) {
            (3, 32) => Encoding::F32,
            (1, 8) => Encoding::U8,
            (1, 16) => Encoding::I16,
            (1, 24) => Encoding::I24,
            (1, 32) => Encoding::I32,
            _ => return Err("Unsupported Windows playback format".into()),
        };
        let channels = base.nChannels as usize;
        let sample_size = base.wBitsPerSample as usize / 8;
        let stride = base.nBlockAlign as usize;
        let rate = base.nSamplesPerSec;
        if channels == 0 || channels * sample_size != stride || !(8_000..=384_000).contains(&rate) {
            return Err("Invalid Windows playback format".into());
        }
        Ok(Self {
            rate,
            channels,
            stride,
            sample_size,
            encoding,
        })
    }

    fn sample(self, frame: &[u8], channel: usize) -> f32 {
        if frame.len() != self.stride || channel >= self.channels {
            return 0.0;
        }
        let start = channel * self.sample_size;
        frame
            .get(start..start + self.sample_size)
            .map_or(0., |bytes| self.encoding.decode(bytes))
    }

    fn rear(self, frame: &[u8]) -> [f32; 2] {
        if self.channels != 4 {
            [0.; 2]
        } else {
            [self.sample(frame, 2), self.sample(frame, 3)]
        }
    }

    fn stereo(self, frame: &[u8]) -> [f32; 2] {
        let left = self.sample(frame, 0);
        [
            left,
            if self.channels == 1 {
                left
            } else {
                self.sample(frame, 1)
            },
        ]
    }
}

pub struct RearEndpoint {
    pub id: String,
    pub mask: u32,
    pub rate: u32,
    pub name: String,
}

fn rear_mask(raw: &TaskMemory<WAVEFORMATEX>) -> Option<u32> {
    if raw.0.is_null() {
        return None;
    }
    let base = unsafe { raw.0.read_unaligned() };
    (base.wFormatTag == 0xfffe && base.cbSize >= 22).then(|| unsafe {
        raw.0
            .cast::<WAVEFORMATEXTENSIBLE>()
            .read_unaligned()
            .dwChannelMask
    })
}

fn valid_rear_mask(mask: Option<u32>) -> Option<u32> {
    mask.filter(|m| matches!(*m, 0x33 | 0x603))
}

pub fn list_rear_endpoints() -> Result<Vec<RearEndpoint>> {
    let enumerator = device_enumerator()?;
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let mut result = Vec::new();
    for index in 0..unsafe { devices.GetCount()? } {
        let device = unsafe { devices.Item(index)? };
        let id = take_string(unsafe { device.GetId()? })?;
        let name = endpoint_name(&device).unwrap_or_default();
        let Ok(client) = (unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
            continue;
        };
        let Ok(raw) = (unsafe { client.GetMixFormat() }) else {
            continue;
        };
        let raw = TaskMemory(raw);
        let Ok(format) = Format::parse(&raw) else {
            continue;
        };
        let Some(mask) = valid_rear_mask(rear_mask(&raw)) else {
            continue;
        };
        if format.channels == 4 {
            result.push(RearEndpoint {
                id,
                mask,
                rate: format.rate,
                name,
            });
        }
    }
    Ok(result)
}

/// QueryPerformanceCounter counts are converted to 100ns, as WASAPI's
/// pu64QPCPosition already uses 100ns. No wall-clock/Instant epoch mixing.
pub(crate) fn checked_capture_now() -> Result<u64> {
    let freq = super::apex_ring::qpc_frequency()?;
    capture_timeline::qpc_100ns(super::apex_ring::qpc_now()?, freq)
        .ok_or_else(|| "Invalid capture QPC".into())
}

pub(crate) struct CheckedDrain {
    pub reset: bool,
    pub oldest_packet_100ns: Option<u64>,
}

pub struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: Format,
    pub(super) ready_event: Option<Handle>,
    pub id: String,
    pub name: String,
}

fn device_enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn default_device() -> Result<IMMDevice> {
    unsafe { Ok(device_enumerator()?.GetDefaultAudioEndpoint(eRender, eMultimedia)?) }
}

fn take_string(text: PWSTR) -> Result<String> {
    let allocation = TaskMemory(text.0);
    let text = unsafe { text.to_string()? };
    drop(allocation);
    Ok(text)
}

fn endpoint_name(device: &IMMDevice) -> Result<String> {
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let mut name = store.GetValue(&PKEY_Device_FriendlyName)?;
        let text = PropVariantToStringAlloc(&name);
        let _ = PropVariantClear(&mut name);
        take_string(text?)
    }
}

// GetDefaultAudioEndpoint returns E_NOTFOUND when Windows has no active render endpoint.
const E_NOTFOUND: i32 = 0x8007_0490_u32 as i32;

pub fn default_endpoint_name() -> Result<Option<String>> {
    let enumerator = device_enumerator()?;
    match unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) } {
        Ok(device) => Ok(Some(endpoint_name(&device)?)),
        Err(error) if error.code().0 == E_NOTFOUND => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn active_rear_device(id: &str, mask: u32) -> Result<(IMMDevice, Format)> {
    if id.trim().is_empty() || !matches!(mask, 0x33 | 0x603) {
        return Err(
            "Rear capture requires an explicit active four-channel endpoint and mask".into(),
        );
    }
    let enumerator = device_enumerator()?;
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    for index in 0..unsafe { devices.GetCount()? } {
        let device = unsafe { devices.Item(index)? };
        if take_string(unsafe { device.GetId()? })? != id {
            continue;
        }
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let raw = TaskMemory(unsafe { client.GetMixFormat()? });
        let format = Format::parse(&raw)?;
        let actual_mask = valid_rear_mask(rear_mask(&raw));
        if format.channels != 4 || actual_mask != Some(mask) {
            return Err("Rear endpoint is no longer the requested four-channel mask".into());
        }
        return Ok((device, format));
    }
    Err("Requested active rear render endpoint was not found".into())
}

impl Capture {
    pub fn start() -> Result<Self> {
        let device = default_device()?;
        // Older loopback drivers may reject event mode. Activate a fresh
        // client on the same endpoint for the timer fallback.
        Self::open_endpoint(&device, true).or_else(|_| Self::open_endpoint(&device, false))
    }

    pub fn start_rear(id: &str, mask: u32) -> Result<Self> {
        let (device, _) = active_rear_device(id, mask)?;
        let mut capture = Self::open_endpoint_checked(&device, false, Some(mask))?;
        capture.id = format!("rear-pcm:{}", capture.id);
        capture.name = format!("{} · Rear PCM", capture.name);
        Ok(capture)
    }

    pub fn validate_rear(id: &str, mask: u32) -> Result<u32> {
        let (_, format) = active_rear_device(id, mask)?;
        Ok(format.rate)
    }

    fn open_endpoint(device: &IMMDevice, events: bool) -> Result<Self> {
        Self::open_endpoint_checked(device, events, None)
    }

    fn open_endpoint_checked(
        device: &IMMDevice,
        events: bool,
        expected_rear: Option<u32>,
    ) -> Result<Self> {
        let id = take_string(unsafe { device.GetId()? })?;
        let name = endpoint_name(device).unwrap_or_else(|_| "Windows 默认播放设备".into());
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let raw = TaskMemory(client.GetMixFormat()?);
            let format = Format::parse(&raw)?;
            if let Some(mask) = expected_rear
                && (format.channels != 4 || valid_rear_mask(rear_mask(&raw)) != Some(mask))
            {
                return Err("Rear endpoint format changed during startup".into());
            }
            let mut flags = AUDCLNT_STREAMFLAGS_LOOPBACK;
            let ready_event = if events {
                flags |= AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
                Some(Handle(windows::Win32::System::Threading::CreateEventW(
                    None, false, false, None,
                )?))
            } else {
                None
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                if events { 0 } else { 1_000_000 },
                0,
                raw.0,
                None,
            )?;
            if let Some(ready) = &ready_event {
                client.SetEventHandle(ready.0)?;
            }
            let capture = client.GetService::<IAudioCaptureClient>()?;
            client.Start()?;
            Ok(Self {
                client,
                capture,
                format,
                ready_event,
                id,
                name,
            })
        }
    }

    pub fn default_endpoint_id() -> Result<String> {
        take_string(unsafe { default_device()?.GetId()? })
    }

    pub fn rate(&self) -> u32 {
        self.format.rate
    }

    pub fn drain(&self, mut process_frame: impl FnMut([f32; 2])) -> Result<bool> {
        self.drain_raw(|frame| process_frame(frame.map_or([0.0; 2], |b| self.format.stereo(b))))
    }

    /// Flydigi direct only: stage a bounded timestamp-checked contiguous batch
    /// before invoking any DSP. Legacy North capture is deliberately untouched.
    /// If a gap/invalid timestamp is encountered, return an empty batch and
    /// reset=true; caller must clear DSP/frontend, invalidate output and observe
    /// the zero barrier, then wait for a subsequent fresh batch.
    pub(crate) fn drain_checked(
        &self,
        rear: bool,
        timeline: &mut CaptureTimeline,
        frames: &mut Vec<[f32; 2]>,
    ) -> Result<CheckedDrain> {
        frames.clear();
        if rear && self.format.channels != 4 {
            return Err("Rear capture requires an exact four-channel format".into());
        }
        let freq = super::apex_ring::qpc_frequency()?;
        let clock = || -> Result<u64> {
            capture_timeline::qpc_100ns(super::apex_ring::qpc_now()?, freq)
                .ok_or_else(|| "Invalid capture QPC".into())
        };
        let max_frames = (self.rate().saturating_mul(50) / 1000) as usize;
        let mut reset = false;
        let mut oldest = None;
        for _ in 0..16 {
            unsafe {
                if self.capture.GetNextPacketSize()? == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut count = 0;
                let mut flags = 0;
                let mut pos = 0u64;
                let mut qpc = 0u64;
                self.capture.GetBuffer(
                    &mut data,
                    &mut count,
                    &mut flags,
                    Some(&mut pos),
                    Some(&mut qpc),
                )?;
                // Always release a successful GetBuffer even on malformed metadata
                // or QPC conversion failure. Do not invoke external callback here.
                let result = (|| -> Result<()> {
                    if count == 0 {
                        return Ok(());
                    }
                    let valid = timeline.packet(
                        qpc,
                        pos,
                        count,
                        clock()?,
                        self.rate(),
                        flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0,
                        flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0,
                    );
                    if !valid || frames.len().saturating_add(count as usize) > max_frames {
                        reset = true;
                        frames.clear();
                        return Ok(());
                    }
                    if reset {
                        return Ok(());
                    }
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                    if silent {
                        frames.resize(frames.len() + count as usize, [0.; 2]);
                    } else {
                        if data.is_null() {
                            return Err("Windows returned a null audio buffer".into());
                        }
                        let size = (count as usize)
                            .checked_mul(self.format.stride)
                            .ok_or("Audio packet size overflow")?;
                        let pcm = slice::from_raw_parts(data, size);
                        frames.extend(pcm.chunks_exact(self.format.stride).map(|f| {
                            if rear {
                                self.format.rear(f)
                            } else {
                                self.format.stereo(f)
                            }
                        }));
                    }
                    oldest.get_or_insert(qpc);
                    Ok(())
                })();
                self.capture.ReleaseBuffer(count)?;
                result?;
            }
        }
        if unsafe { self.capture.GetNextPacketSize()? } != 0 {
            // Continued queued data after bounded work is not real-time capture.
            // Abort rather than repeatedly revive an old queue.
            return Err("WASAPI capture backlog".into());
        }
        if let Some(qpc) = oldest
            && !checked_source_fresh(qpc, clock()?)
        {
            reset = true;
        }
        if reset {
            frames.clear();
            oldest = None;
        }
        Ok(CheckedDrain {
            reset,
            oldest_packet_100ns: oldest,
        })
    }

    fn drain_raw(&self, mut process_frame: impl FnMut(Option<&[u8]>)) -> Result<bool> {
        let mut received = false;
        // Limit work per iteration so stop and configuration changes cannot starve.
        for _ in 0..16 {
            unsafe {
                if self.capture.GetNextPacketSize()? == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut count = 0;
                let mut flags = 0;
                self.capture
                    .GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                received |= count > 0;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    for _ in 0..count {
                        process_frame(None);
                    }
                } else if count > 0 {
                    if data.is_null() {
                        self.capture.ReleaseBuffer(count)?;
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Windows returned a null audio buffer",
                        )
                        .into());
                    }
                    let frames = slice::from_raw_parts(data, count as usize * self.format.stride);
                    for frame in frames.chunks_exact(self.format.stride) {
                        process_frame(Some(frame));
                    }
                }
                self.capture.ReleaseBuffer(count)?;
            }
        }
        Ok(received)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_frames_are_silent() {
        for (encoding, sample_size) in [
            (Encoding::F32, 4),
            (Encoding::I32, 4),
            (Encoding::U8, 1),
            (Encoding::I16, 2),
            (Encoding::I24, 3),
        ] {
            for n in 0..sample_size {
                assert_eq!(encoding.decode(&[1; 4][..n]), 0.);
            }
            let f = Format {
                rate: 48000,
                channels: 2,
                stride: sample_size * 2,
                encoding,
                sample_size,
            };
            for n in 0..f.stride {
                assert_eq!(f.stereo(&[1; 8][..n]), [0.; 2]);
            }
            assert_eq!(f.stereo(&[1; 9]), [0.; 2]);
        }
        assert_eq!(Encoding::F32.decode(&f32::NAN.to_le_bytes()), 0.);
    }

    #[test]
    fn rear_only_accepts_quad_masks_and_excludes_front() {
        for mask in [
            None,
            Some(0),
            Some(3),
            Some(0x3f),
            Some(0x63),
            Some(0x603 | 0x4),
        ] {
            assert_eq!(valid_rear_mask(mask), None);
        }
        assert_eq!(valid_rear_mask(Some(0x33)), Some(0x33));
        assert_eq!(valid_rear_mask(Some(0x603)), Some(0x603));
        let f = Format {
            rate: 48000,
            channels: 4,
            stride: 8,
            sample_size: 2,
            encoding: Encoding::I16,
        };
        let bytes: Vec<u8> = [30000i16, -30000i16, 8192i16, -16384i16]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        assert_eq!(f.rear(&bytes), [0.25, -0.5]);
        assert_ne!(f.stereo(&bytes), f.rear(&bytes));
        assert_eq!(f.rear(&bytes[..7]), [0.; 2]);
        assert_eq!(
            Format {
                channels: 2,
                stride: 4,
                ..f
            }
            .rear(&bytes[..4]),
            [0.; 2]
        );
    }

    #[test]
    fn mono_duplicates_and_surround_uses_front_pair() {
        let f = Format {
            rate: 48000,
            channels: 1,
            stride: 3,
            encoding: Encoding::I24,
            sample_size: 3,
        };
        assert_eq!(f.stereo(&[0, 0, 128]), [-1.; 2]);
        let surround = Format {
            channels: 3,
            stride: 9,
            ..f
        };
        assert_eq!(
            surround.stereo(&[0, 0, 64, 0, 0, 192, 0, 0, 0]),
            [0.5, -0.5]
        );
    }
}
