use super::Result;
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};

#[link(name = "hid")]
unsafe extern "system" {
    fn HidD_GetPreparsedData(
        handle: *mut core::ffi::c_void,
        data: *mut *mut core::ffi::c_void,
    ) -> u8;
    fn HidD_FreePreparsedData(data: *mut core::ffi::c_void) -> u8;
    fn HidP_GetCaps(data: *mut core::ffi::c_void, caps: *mut u16) -> i32;
    fn HidD_GetAttributes(handle: *mut core::ffi::c_void, attributes: *mut u32) -> u8;
}

// Volatile output commands from the bundled compatibility worker. No flash,
// configuration, pairing or calibration commands.
pub struct NativeMotors {
    file: File,
    last: [[u8; 64]; 5],
    sent: [Option<std::time::Instant>; 5],
    writes: u64,
}
impl NativeMotors {
    pub fn open(path: &str, product: u16) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(3)
            .open(path)?;
        let handle = file.as_raw_handle();
        let mut attributes = [12u32, 0, 0];
        let mut prep = std::ptr::null_mut();
        unsafe {
            if HidD_GetAttributes(handle, attributes.as_mut_ptr()) == 0
                || attributes[1] & 0xffff != 0x20bc
                || attributes[1] >> 16 != u32::from(product)
            {
                return Err("Native controller identity changed".into());
            }
            if HidD_GetPreparsedData(handle, &mut prep) == 0 {
                return Err("Native HID metadata unavailable".into());
            }
            let mut caps = [0u16; 32];
            let valid = HidP_GetCaps(prep, caps.as_mut_ptr()) == 0x110000
                && caps[0] == 3
                && caps[1] == 0xff
                && caps[3] == 64;
            HidD_FreePreparsedData(prep);
            if !valid {
                return Err("Native HID output interface mismatch".into());
            }
        }
        Ok(Self {
            file,
            last: [[0; 64]; 5],
            sent: [None; 5],
            writes: 0,
        })
    }
    pub fn drive(&mut self, levels: [u8; 6], trigger: [[u8; 3]; 2]) -> Result<()> {
        let packets = packets(levels, trigger);
        for (i, packet) in packets.iter().enumerate() {
            let changed = self.sent[i].is_none() || self.last[i] != *packet;
            let stopping = if i < 2 {
                levels[i] == 0
            } else if i == 2 {
                levels[2] == 0 && levels[3] == 0
            } else {
                levels[i + 1] == 0
            };
            let due = self.sent[i].is_none_or(|last| {
                last.elapsed() >= std::time::Duration::from_millis(if i >= 3 { 20 } else { 10 })
            });
            if changed && (stopping || due) {
                self.file.write_all(packet)?;
                self.writes += 1;
                self.last[i] = *packet;
                self.sent[i] = Some(std::time::Instant::now());
            }
        }
        Ok(())
    }
    pub fn silence(&mut self) -> Result<()> {
        let mut error = None;
        for (i, packet) in packets([0; 6], [[0; 3]; 2]).iter().enumerate() {
            match self.file.write_all(packet) {
                Ok(()) => {
                    self.last[i] = *packet;
                    self.sent[i] = Some(std::time::Instant::now());
                    self.writes += 1;
                }
                Err(e) => {
                    error = Some(e);
                }
            }
        }
        error.map_or(Ok(()), |e| Err(e.into()))
    }
    pub fn take_writes(&mut self) -> u64 {
        std::mem::take(&mut self.writes)
    }
}
impl Drop for NativeMotors {
    fn drop(&mut self) {
        let _ = self.silence();
    }
}

pub fn packets(levels: [u8; 6], trigger: [[u8; 3]; 2]) -> [[u8; 64]; 5] {
    let mut packets = [[0; 64]; 5];
    for side in 0..2 {
        packets[side][..5].copy_from_slice(&[2, 0x76, 1, 4 + side as u8, levels[side]]);
        let packet = &mut packets[3 + side];
        packet[..3].copy_from_slice(&[2, 0x56, side as u8]);
        if levels[4 + side] > 0 && trigger[side][1] > 0 {
            let force = (u32::from(levels[4 + side]) * u32::from(trigger[side][1]) / 255)
                .clamp(1, 60) as u8;
            packet[3..8].copy_from_slice(&[
                2,
                trigger[side][0].min(40),
                force,
                force,
                trigger[side][2].clamp(1, 63),
            ]);
        }
    }
    packets[2][..6].copy_from_slice(&[2, 0x16, levels[2], levels[3], 0, 0]);
    packets
}

pub fn test(path: &str, product: u16, channel: usize) -> Result<()> {
    if channel >= 6 {
        return Err("Invalid motor channel".into());
    }
    let mut motors = NativeMotors::open(path, product)?;
    let mut levels = [0; 6];
    levels[channel] = if channel >= 4 { 255 } else { 45 };
    for _ in 0..2 {
        motors.drive(levels, [[3, 12, 20]; 2])?;
        std::thread::sleep(std::time::Duration::from_millis(130));
        motors.silence()?;
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    println!("MOTOR_TEST_COMPLETE");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_pulse_addresses_one_motor_and_stop_clears_all_effects() {
        for channel in 0..6 {
            let mut levels = [0; 6];
            levels[channel] = 100;
            let p = packets(levels, [[3, 12, 20]; 2]);
            assert_eq!(p[0][4], if channel == 0 { 100 } else { 0 });
            assert_eq!(p[1][4], if channel == 1 { 100 } else { 0 });
            assert_eq!(p[2][2], if channel == 2 { 100 } else { 0 });
            assert_eq!(p[2][3], if channel == 3 { 100 } else { 0 });
            assert_eq!(p[3][3], if channel == 4 { 2 } else { 0 });
            assert_eq!(p[4][3], if channel == 5 { 2 } else { 0 });
        }
        let stopped = packets([0; 6], [[0; 3]; 2]);
        assert_eq!(&stopped[2][2..], &[0; 62]);
        for p in &stopped[3..] {
            assert!(p[3..].iter().all(|&x| x == 0))
        }
        let muted_strength = packets([255; 6], [[3, 0, 20]; 2]);
        assert_eq!(muted_strength[3][3], 0);
        assert_eq!(muted_strength[4][3], 0);
    }
}
