use std::{ffi::c_void, io, slice};

use windows::Win32::{
    Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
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

mod process_loopback;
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
        match self {
            Self::F32 => f32::from_le_bytes(bytes[..4].try_into().unwrap()),
            Self::U8 => (f32::from(bytes[0]) - 128.0) / 128.0,
            Self::I16 => f32::from(i16::from_le_bytes(bytes[..2].try_into().unwrap())) / 32_768.0,
            Self::I24 => {
                (i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) as f32) / 2_147_483_648.0
            }
            Self::I32 => {
                (i32::from_le_bytes(bytes[..4].try_into().unwrap()) as f32) / 2_147_483_648.0
            }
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

    fn stereo(self, frame: &[u8]) -> [f32; 2] {
        let mut channels = frame.chunks_exact(self.sample_size);
        let left = self.encoding.decode(channels.next().unwrap());
        let right = if self.channels > 1 {
            self.encoding.decode(channels.next().unwrap())
        } else {
            left
        };
        // Front left and front right preserve stereo position on surround endpoints.
        [left, right]
    }
}

pub struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: Format,
    _ready_event: Option<Handle>,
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

pub fn default_endpoint_name() -> Result<String> {
    endpoint_name(&default_device()?)
}

impl Capture {
    pub fn start() -> Result<Self> {
        let device = default_device()?;
        let id = take_string(unsafe { device.GetId()? })?;
        let name = endpoint_name(&device).unwrap_or_else(|_| "Windows 默认播放设备".into());
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let raw = TaskMemory(client.GetMixFormat()?);
            let format = Format::parse(&raw)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                1_000_000,
                0,
                raw.0,
                None,
            )?;
            let capture = client.GetService::<IAudioCaptureClient>()?;
            client.Start()?;
            Ok(Self {
                client,
                capture,
                format,
                _ready_event: None,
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
                        process_frame([0.0; 2]);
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
                        process_frame(self.format.stereo(frame));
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
    fn reads_signed_24_bit_pcm_and_preserves_stereo() {
        let pcm = Format {
            rate: 48_000,
            channels: 2,
            stride: 6,
            sample_size: 3,
            encoding: Encoding::I24,
        };
        assert_eq!(pcm.stereo(&[0, 0, 128, 0, 0, 64]), [-1.0, 0.5]);
    }

    #[test]
    fn duplicates_mono_into_both_grips() {
        let pcm = Format {
            rate: 48_000,
            channels: 1,
            stride: 2,
            sample_size: 2,
            encoding: Encoding::I16,
        };
        assert_eq!(pcm.stereo(&[0, 64]), [0.5, 0.5]);
    }
}
