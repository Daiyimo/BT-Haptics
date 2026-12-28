// SPDX-License-Identifier: GPL-3.0-only
//! In-memory model only. No transport, persistent storage, or device calls.
//! The pinned client probe in tools/check-kp70c-light.mjs verifies the layout.
use super::{Feedback, Instant, Lightbar, rgb_frame};

type Block = [u8; 48];

fn render(mut block: Block, zones: [[u8; 3]; 3]) -> Block {
    let off = zones == [[0; 3]; 3];
    // Steady indicator and grips. Keep user brightness, vibration and key settings.
    block[4] = 1;
    block[8] = (block[8] & !0x41) | if off { 0x40 } else { 0 };
    block[20] = 1;
    // Grip animation 2 = no trigger link. The upper six bits in byte 29 are reserved.
    block[28] = (2 << 2) | if off { 3 } else { 0 };
    block[29] &= !3;
    for (offset, [r, g, b]) in [5, 21, 24].into_iter().zip(zones) {
        block[offset..offset + 3].copy_from_slice(&[b, g, r]);
    }
    block
}

// Only model an already-loaded, clean configuration. Losing the exclusive
// session must never replay a stale snapshot over a new user profile.
struct Session<'a> {
    memory: &'a mut Block,
    original: Block,
    last: Block,
}

impl<'a> Session<'a> {
    fn begin(memory: &'a mut Block, pending_save: bool) -> Option<Self> {
        if pending_save {
            return None;
        }
        Some(Self {
            original: *memory,
            last: *memory,
            memory,
        })
    }

    fn follow(&mut self, command: Lightbar) -> bool {
        let next = match command {
            Lightbar::None => return false,
            Lightbar::Released => self.original,
            Lightbar::Rgb(r, g, b) => render(self.original, [[r, g, b]; 3]),
        };
        if next == self.last || *self.memory != self.last {
            return false;
        }
        *self.memory = next;
        self.last = next;
        true
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.follow(Lightbar::Released);
    }
}

#[test]
fn client_layout_matches_independent_zones_and_black() {
    let original = std::array::from_fn(|i| (i * 37 + 11) as u8);
    let mut expected = original;
    expected[4..9].copy_from_slice(&[1, 0x56, 0x34, 0x12, 0x32]);
    expected[20..27].copy_from_slice(&[1, 0xef, 0xcd, 0xab, 0xbc, 0x9a, 0x78]);
    expected[28] = 8;
    assert_eq!(
        render(
            original,
            [[0x12, 0x34, 0x56], [0xab, 0xcd, 0xef], [0x78, 0x9a, 0xbc]]
        ),
        expected
    );
    expected[5..8].fill(0);
    expected[21..27].fill(0);
    expected[8] |= 0x40;
    expected[28] |= 3;
    assert_eq!(render(original, [[0; 3]; 3]), expected);
}

#[test]
fn host_rgb_black_release_and_exit_restore_the_exact_snapshot() {
    let mut feedback = Feedback::default();
    let original = [0xff; 48];
    let mut memory = original;
    assert!(Session::begin(&mut memory, true).is_none());
    let mut session = Session::begin(&mut memory, false).unwrap();
    let mut apply = |session: &mut Session<'_>, flags, rgb| {
        assert!(feedback.accept(&rgb_frame(flags, rgb), Instant::now()));
        session.follow(feedback.lightbar())
    };
    assert!(!apply(&mut session, 0, [1, 2, 3]));
    assert!(apply(&mut session, 4, [1, 2, 3]));
    for start in [5, 21, 24] {
        assert_eq!(session.memory[start..start + 3], [3, 2, 1]);
    }
    assert!(!apply(&mut session, 4, [1, 2, 3]));
    assert!(apply(&mut session, 4, [0; 3]));
    assert_eq!(session.memory[8] & 0x40, 0x40);
    assert_eq!(session.memory[28] & 3, 3);
    assert!(apply(&mut session, 12, [1; 3]));
    assert_eq!(*session.memory, original);
    assert!(apply(&mut session, 4, [9, 8, 7]));
    drop(session);
    assert_eq!(memory, original);
    let mut session = Session::begin(&mut memory, false).unwrap();
    assert!(apply(&mut session, 4, [4, 5, 6]));
    *session.memory = [42; 48];
    drop(session);
    assert_eq!(memory, [42; 48]);
}
