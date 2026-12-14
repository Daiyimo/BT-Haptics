// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::time::{Duration, Instant};
use windows::Win32::{
    Media::Audio::{DEVICE_STATE_ACTIVE, IAudioClient, IMMDevice, WAVEFORMATEXTENSIBLE, eRender},
    System::Com::CLSCTX_ALL,
};

use super::{Capture, Format, Result, TaskMemory, device_enumerator, endpoint_name, take_string};

fn mix_format(device: &IMMDevice) -> Result<(Format, Option<u32>)> {
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let raw = TaskMemory(client.GetMixFormat()?);
        let parsed = Format::parse(&raw)?;
        let base = raw.0.read_unaligned();
        let mask = (base.wFormatTag == 0xfffe && base.cbSize >= 22).then(|| {
            raw.0
                .cast::<WAVEFORMATEXTENSIBLE>()
                .read_unaligned()
                .dwChannelMask
        });
        Ok((parsed, mask))
    }
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

pub fn list_render_formats() -> Result<()> {
    let enumerator = device_enumerator()?;
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    println!("ENDPOINT\tCHANNELS\tRATE_HZ\tMASK\tNAME");
    for index in 0..unsafe { devices.GetCount()? } {
        let device = unsafe { devices.Item(index)? };
        let id = take_string(unsafe { device.GetId()? })?;
        let name = endpoint_name(&device).unwrap_or_default();
        if let Ok((format, mask)) = mix_format(&device) {
            let mask = mask.map_or_else(|| "-".into(), |m| format!("0x{m:08x}"));
            println!(
                "{}\t{}\t{}\t{}\t{}",
                clean(&id),
                format.channels,
                format.rate,
                mask,
                clean(&name)
            );
        } else {
            println!("{}\t-\t-\t-\t{}", clean(&id), clean(&name));
        }
    }
    Ok(())
}

fn quad(format: Format, frame: &[u8]) -> [f32; 4] {
    std::array::from_fn(|i| {
        let start = i * format.sample_size;
        format
            .encoding
            .decode(&frame[start..start + format.sample_size])
    })
}

#[derive(Clone, Copy, Default)]
struct Lane {
    peak: f32,
    square_sum: f64,
    finite: u64,
    active: u64,
}

#[derive(Default)]
struct Measurement {
    frames: u64,
    lanes: [Lane; 4],
}

impl Measurement {
    fn push(&mut self, frame: [f32; 4]) {
        self.frames += 1;
        for (lane, value) in self.lanes.iter_mut().zip(frame) {
            if value.is_finite() {
                let magnitude = value.abs();
                lane.peak = lane.peak.max(magnitude);
                lane.square_sum += f64::from(magnitude).powi(2);
                lane.finite += 1;
                lane.active += u64::from(magnitude >= 0.0001);
            }
        }
    }

    fn result(&self) -> &'static str {
        if self.frames == 0 {
            "no-frames"
        } else if self.lanes[2..].iter().any(|lane| lane.active > 0) {
            "rear-pcm-observed"
        } else if self.lanes[..2].iter().any(|lane| lane.active > 0) {
            "front-only-observed"
        } else {
            "no-signal-above-threshold"
        }
    }
}

pub fn probe_ds5_pcm(id: &str, seconds: u32) -> Result<()> {
    if id.trim().is_empty() || !(1..=30).contains(&seconds) {
        return Err("Provide one explicit endpoint ID and 1–30 seconds".into());
    }
    let enumerator = device_enumerator()?;
    // Restrict to a matching active *render* endpoint. Never fall back to the
    // default device, a microphone, or a different endpoint.
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)? };
    let mut matching = None;
    for index in 0..unsafe { devices.GetCount()? } {
        let device = unsafe { devices.Item(index)? };
        if take_string(unsafe { device.GetId()? })? == id {
            matching = Some(device);
            break;
        }
    }
    let device = matching.ok_or("Requested active render endpoint was not found")?;
    let (format, _) = mix_format(&device)?;
    if format.channels != 4 {
        return Err("Requested endpoint is not four-channel; no capture started".into());
    }
    let capture = Capture::open_endpoint(&device, false)?;
    if capture.format.channels != 4 {
        return Err("Endpoint format changed during startup".into());
    }
    let mut measurement = Measurement::default();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(u64::from(seconds)) {
        capture.drain_raw(|frame| {
            measurement.push(frame.map_or([0.0; 4], |bytes| quad(capture.format, bytes)))
        })?;
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "SUMMARY\t{}\t{}\t{}",
        measurement.result(),
        measurement.frames,
        capture.rate()
    );
    println!("CHANNEL\tPEAK\tRMS\tACTIVE_FRAMES\tFINITE_FRAMES");
    for (ix, lane) in measurement.lanes.iter().enumerate() {
        let rms = (lane.square_sum / lane.finite.max(1) as f64).sqrt();
        println!(
            "{}\t{:.6}\t{:.6}\t{}\t{}",
            ix + 1,
            lane.peak,
            rms,
            lane.active,
            lane.finite
        );
    }
    Ok(())
}
