//! Drives a ring's state machine with writes, starts, stops and engine positions, and checks the
//! accounting after every operation.

#![no_main]

use jh7110_audio_output::ring::{EngineSlotError, Geometry, Ring};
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
        let before = ring.position();
        match operation {
            0 => {
                let offered = u32::from(argument) * 17;
                let free = ring.free_frames();
                let placement = ring.write(offered);
                assert!(placement.frames <= offered);
                assert!(placement.frames <= free);
                assert!(placement.first.slot() < ring_frames);
                assert!(placement.first.slot() + placement.first.frames() <= ring_frames);
                assert_eq!(
                    placement.first.frames() + placement.wrapped,
                    placement.frames
                );
                if placement.wrapped > 0 {
                    assert_eq!(
                        placement.first.slot() + placement.first.frames(),
                        ring_frames
                    );
                }
            }
            1 => {
                ring.start();
                let position = ring.position();
                assert_eq!(position.played_frames(), 0);
                assert_eq!(position.silence_frames(), 0);
            }
            2 => {
                let slot = u32::from(argument) % (blocks + 1);
                let running = ring.is_running();
                if slot == blocks {
                    let before_call = ring;
                    assert_eq!(ring.engine_at(slot), Err(EngineSlotError::PastRing));
                    assert_eq!(ring, before_call);
                } else {
                    let finished = ring.engine_at(slot).unwrap();
                    assert!(finished.count < blocks);
                    let now = ring.position();
                    let grew = (now.played_frames() + now.silence_frames())
                        - (before.played_frames() + before.silence_frames());
                    if running {
                        assert_eq!(grew, u64::from(finished.count) * u64::from(block_frames));
                    } else {
                        assert_eq!(grew, 0);
                    }
                }
            }
            _ => ring.stop(),
        }
        assert!(ring.free_frames() <= ring_frames);
        assert!(ring.in_flight_slot() < blocks);
        let now = ring.position();
        if operation != 1 {
            assert!(now.played_frames() >= before.played_frames());
            assert!(now.silence_frames() >= before.silence_frames());
        }
    }
});
