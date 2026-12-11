use std::{collections::BTreeSet, mem::ManuallyDrop, path::Path, sync::mpsc, time::Duration};

use windows::Win32::{
    Foundation::{FILETIME, S_OK, WAIT_OBJECT_0},
    Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
        ActivateAudioInterfaceAsync, AudioSessionStateExpired, DEVICE_STATE_ACTIVE,
        IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
        IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
        IAudioSessionControl2, IAudioSessionManager2,
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        WAVEFORMATEX, eRender,
    },
    System::{
        Com::{
            BLOB, CLSCTX_ALL, CoTaskMemAlloc, IAgileObject, IAgileObject_Impl,
            StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0},
        },
        Threading::{
            CreateEventW, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
            WaitForSingleObject,
        },
        Variant::VT_BLOB,
    },
};
use windows::core::{HRESULT, Interface, PWSTR, Ref, implement};

use super::{Capture, Encoding, Format, Handle, Result, device_enumerator};

pub struct ProcessTarget {
    handle: Handle,
    pid: u32,
    created: u64,
    name: String,
}

impl ProcessTarget {
    fn read(pid: u32) -> Result<Self> {
        let handle = Handle(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )?
        });
        let mut created = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        unsafe {
            GetProcessTimes(handle.0, &mut created, &mut exit, &mut kernel, &mut user)?;
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut length,
            )?;
        }
        let path = String::from_utf16_lossy(&path[..length as usize]);
        let name = Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&path)
            .to_owned();
        Ok(Self {
            handle,
            pid,
            created: (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime),
            name,
        })
    }

    pub fn open(id: &str) -> Result<Self> {
        let (pid, created) = id.split_once(':').ok_or("Invalid audio process identity")?;
        let target = Self::read(pid.parse()?).map_err(|_| "AUDIO_PROCESS_EXITED")?;
        if target.created != created.parse::<u64>()? || target.exited() {
            return Err("AUDIO_PROCESS_EXITED".into());
        }
        Ok(target)
    }

    pub fn exited(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.0, 0) == WAIT_OBJECT_0 }
    }
}

pub fn list_processes() -> Result<Vec<(String, u32, String)>> {
    let devices = unsafe { device_enumerator()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let mut pids = BTreeSet::new();
    unsafe {
        for index in 0..devices.GetCount()? {
            let Ok(device) = devices.Item(index) else {
                continue;
            };
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                continue;
            };
            for index in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(session) = sessions.GetSession(index) else {
                    continue;
                };
                if !session
                    .GetState()
                    .is_ok_and(|state| state != AudioSessionStateExpired)
                {
                    continue;
                }
                let Ok(session) = session.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                if session.IsSystemSoundsSession() != S_OK
                    && let Ok(pid) = session.GetProcessId()
                    && pid != 0
                {
                    pids.insert(pid);
                }
            }
        }
    }
    Ok(pids
        .into_iter()
        .filter_map(|pid| {
            let target = ProcessTarget::read(pid).ok()?;
            (!target.exited()).then(|| (format!("{}:{}", pid, target.created), pid, target.name))
        })
        .collect())
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct ActivationComplete(mpsc::Sender<()>);

impl IAgileObject_Impl for ActivationComplete_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationComplete_Impl {
    fn ActivateCompleted(
        &self,
        _: Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

fn process_activation_params(pid: u32) -> Result<PROPVARIANT> {
    let config = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    let config_size = size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>();
    let blob = unsafe { CoTaskMemAlloc(config_size) }.cast::<AUDIOCLIENT_ACTIVATION_PARAMS>();
    if blob.is_null() {
        return Err("Could not allocate Windows audio activation parameters".into());
    }
    unsafe { blob.write(config) };
    // PROPVARIANT owns the blob and frees it with the COM allocator.
    Ok(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: config_size as u32,
                        pBlobData: blob.cast(),
                    },
                },
                ..Default::default()
            }),
        },
    })
}

impl Capture {
    pub fn start_process(target: &ProcessTarget) -> Result<Self> {
        if target.exited() {
            return Err("AUDIO_PROCESS_EXITED".into());
        }
        let params = process_activation_params(target.pid)?;
        let (send, receive) = mpsc::channel();
        let callback: IActivateAudioInterfaceCompletionHandler = ActivationComplete(send).into();
        let operation = unsafe {
            ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&params),
                &callback,
            )?
        };
        receive
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "AUDIO_PROCESS_ACTIVATION_TIMEOUT")?;
        let mut result = HRESULT::default();
        let mut interface = None;
        unsafe { operation.GetActivateResult(&mut result, &mut interface)? };
        result.ok()?;
        let client: IAudioClient = interface
            .ok_or("Windows returned an empty process capture interface")?
            .cast()?;

        // Use the shared-mode PCM format supported by the Windows process-loopback sample.
        let pcm = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 2,
            nSamplesPerSec: 44100,
            nAvgBytesPerSec: 176400,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let ready = Handle(unsafe { CreateEventW(None, false, false, None)? });
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                0,
                0,
                &pcm,
                None,
            )?;
            client.SetEventHandle(ready.0)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(Self {
                client,
                capture,
                format: Format {
                    rate: pcm.nSamplesPerSec,
                    channels: 2,
                    stride: 4,
                    sample_size: 2,
                    encoding: Encoding::I16,
                },
                _ready_event: Some(ready),
                id: "game-process".to_owned(),
                name: format!("{} · PID {}", target.name, target.pid),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_blob_targets_the_process_tree_and_can_be_cleared() {
        let _com = crate::win::audio::Com::initialize().unwrap();
        let params = process_activation_params(42).unwrap();
        unsafe {
            let variant = &*params.Anonymous.Anonymous;
            assert_eq!(variant.vt, VT_BLOB);
            let blob = variant.Anonymous.blob;
            assert_eq!(
                blob.cbSize as usize,
                size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>()
            );
            let config = blob
                .pBlobData
                .cast::<AUDIOCLIENT_ACTIVATION_PARAMS>()
                .read();
            assert_eq!(config.Anonymous.ProcessLoopbackParams.TargetProcessId, 42);
            assert_eq!(
                config.Anonymous.ProcessLoopbackParams.ProcessLoopbackMode,
                PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
            );
        }
        drop(params);
    }
}
