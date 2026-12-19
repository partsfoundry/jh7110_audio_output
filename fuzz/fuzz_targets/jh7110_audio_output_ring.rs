//! Drives a ring's state machine with writes, starts, stops and engine positions, and checks the
//! accounting after every operation.

#![no_main]

use jh7110_audio_output::ring::{Geometry, Ring};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 3 {
        return;
    }
    let block_frames = 1 + u32::from(u16::from_le_bytes([data[0], data[1]])) % 2048;
    let blocks = 2 + u32::from(data[2]) % 63;
    let geometry = Geometry::new(block_frames, blocks).unwrap();
    let mut ring = Ring::new(geometry);
    let ring_frames = geometry.ring_frames();

    for pair in data[3..].chunks_exact(2) {
        let (operation, argument) = (pair[0] % 4, pair[1]);
        let (before_played, before_silence) = ring.position();
        match operation {
            0 => {
                let offered = u32::from(argument) * 17;
                let free = ring.free_frames();
                let placement = ring.write(offered);
                assert!(placement.frames <= offered);
                assert!(placement.frames <= free);
                assert!(placement.first.0 < ring_frames);
                assert!(placement.first.0 + placement.first.1 <= ring_frames);
                assert_eq!(placement.first.1 + placement.wrapped, placement.frames);
                if placement.wrapped > 0 {
                    assert_eq!(placement.first.0 + placement.first.1, ring_frames);
                }
            }
            1 => {
                ring.start();
                assert_eq!(ring.position(), (0, 0));
            }
            2 => {
                let slot = u32::from(argument) % (blocks + 1);
                let running = ring.is_running();
                let finished = ring.engine_at(slot);
                assert!(finished.count < blocks);
                let (now_played, now_silence) = ring.position();
                let grew = (now_played + now_silence) - (before_played + before_silence);
                if running {
                    assert_eq!(grew, u64::from(finished.count) * u64::from(block_frames));
                } else {
                    assert_eq!(grew, 0);
                }
            }
            _ => ring.stop(),
        }
        assert!(ring.free_frames() <= ring_frames);
        assert!(ring.in_flight_slot() < blocks);
        let (now_played, now_silence) = ring.position();
        if operation != 1 {
            assert!(now_played >= before_played);
            assert!(now_silence >= before_silence);
        }
    }
});
