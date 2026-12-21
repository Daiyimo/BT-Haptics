// SPDX-License-Identifier: GPL-3.0-only
//! XInput to ASB14 input mapping. The engine executable owns the USB session.

#[repr(C)]
#[derive(Default, Copy, Clone)]
struct Pad {
    buttons: u16,
    lt: u8,
    rt: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}

type Report = [u8; 33];

fn report(p: Pad) -> Report {
    let mut bytes = [0; 33];
    let axis = |v: i16| ((i32::from(v) + 32768) >> 8) as u8;
    let invert = |v: i16| ((32768 - i32::from(v)) >> 8).min(255) as u8;
    bytes[..7].copy_from_slice(&[
        axis(p.lx),
        invert(p.ly),
        axis(p.rx),
        invert(p.ry),
        p.lt,
        p.rt,
        (p.buttons & 15) as u8,
    ]);
    let mut keys = p.buttons & 0x300;
    for (source, target) in [
        (14, 4),
        (12, 5),
        (13, 6),
        (15, 7),
        (5, 12),
        (4, 13),
        (6, 14),
        (7, 15),
    ] {
        keys |= ((p.buttons >> source) & 1) << target;
    }
    keys |= (u16::from(p.lt > 30) << 10) | (u16::from(p.rt > 30) << 11);
    bytes[7..9].copy_from_slice(&keys.to_le_bytes());
    bytes[32] = 0xc0; // request 2 kHz interleaved haptics
    bytes
}

#[unsafe(no_mangle)]
extern "C" fn bth_touch_active(p: Pad) -> u8 {
    u8::from(
        p.buttons & 0x20 != 0
            && (p.buttons & 0x80 != 0 || p.rx.unsigned_abs().max(p.ry.unsigned_abs()) >= 5000),
    )
}

// The host checks the destination span before pinning it for this call.
#[unsafe(no_mangle)]
unsafe extern "C" fn bth_map(dst: &mut Report, filtered: Pad, raw: Pad) {
    *dst = report(filtered);
    if bth_touch_active(raw) == 0 {
        return;
    }
    dst[2..4].fill(128);
    dst[8] &= 0x6f;
    if raw.buttons & 0x80 != 0 {
        dst[7] |= 2;
    }
    let x = ((i32::from(raw.rx) + 32768) * 1920 / 65536) as u16;
    let y = ((32767 - i32::from(raw.ry)) * 1080 / 65536) as u16;
    dst[9..11].copy_from_slice(&x.to_le_bytes());
    dst[11..13].copy_from_slice(&y.to_le_bytes());
    dst[13] = 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asb14_layout() {
        assert_eq!(size_of::<Pad>(), 12);
        let neutral = report(Pad::default());
        assert_eq!(&neutral[..4], &[128; 4]);
        assert_eq!(neutral[32], 0xc0);
        let p = Pad {
            buttons: 0x1009,
            lx: i16::MIN,
            ly: i16::MAX,
            lt: 31,
            rt: 30,
            ..Default::default()
        };
        assert_eq!(&report(p)[..9], &[0, 0, 128, 128, 31, 30, 9, 0x20, 4]);
        let p = Pad {
            buttons: 0xa0,
            rx: i16::MAX,
            ry: i16::MIN,
            ..Default::default()
        };
        let mut data = neutral;
        unsafe { bth_map(&mut data, p, p) };
        assert_eq!(&data[7..14], &[2, 0, 127, 7, 55, 4, 1]);
    }
}
