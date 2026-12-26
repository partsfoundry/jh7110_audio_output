//! **The ring's sizes and its accounting**: the sizes a client asks for when it opens the output,
//! as the driver adjusts them; where each write's frames go, and how many of the frames played were
//! the client's and how many were silence.
//!
//! The ring is `blocks` blocks of `block_frames` frames, and the engine plays them in order,
//! looping. Frames are counted by absolute position from the start of playback, so a position's
//! slot is its remainder by the ring size. The engine is always inside one block, the block in
//! flight; a client's frames never go into it, only into the blocks after it, so what a block will
//! play is fixed the moment it enters flight. A frame of that block the client did not write is
//! zero, which the converter plays as silence, and counts as silence.
//!
//! The limits a driver serves are parameters ([`Limits`]), so this module depends on no crate that
//! defines them; the driver passes the numbers of the interface it implements.

/// **What bounds a ring**: the limits of the interface the driver serves, and the driver's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Limits {
    /// The shortest block, in milliseconds at the rate, that the interface allows.
    pub minimum_block_milliseconds: u32,
    /// The fewest blocks in a ring. A ring never has fewer than 2, the fewest a looping chain
    /// takes, so a 0 or a 1 here means 2.
    pub minimum_ring_blocks: u32,
    /// The largest ring, in bytes, that the interface allows.
    pub maximum_ring_bytes: u32,
    /// The largest block, in frames: the engine's
    /// [`MAXIMUM_BLOCK_ITEMS`](crate::direct_memory_access::MAXIMUM_BLOCK_ITEMS) for one frame an
    /// item.
    pub maximum_block_frames: u32,
    /// The most blocks in a ring: the descriptors the driver keeps room for.
    pub maximum_ring_blocks: u32,
}

/// The default block, 20 milliseconds, and ring, 160 milliseconds: OpenBSD `sndiod`'s defaults.
pub const DEFAULT_BLOCK_MILLISECONDS: u32 = 20;
/// See [`DEFAULT_BLOCK_MILLISECONDS`].
pub const DEFAULT_RING_MILLISECONDS: u32 = 160;

/// The descriptors this driver keeps room for, which caps a ring at 64 blocks: one page of 64-byte
/// descriptors. A ring of up to 64 KiB holds more than 64 blocks only when its blocks are under
/// 1,024 bytes.
pub const MAXIMUM_RING_BLOCKS: u32 = 64;

/// Why a ring's sizes were refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeometryError {
    /// A block of no frames.
    ZeroBlockFrames,
    /// Fewer than 2 blocks, the fewest a looping chain takes.
    TooFewBlocks,
    /// The ring's frames, a block's times the count, do not fit in 32 bits.
    TooManyFrames,
}

impl core::fmt::Display for GeometryError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::ZeroBlockFrames => "a block holds no frames",
            Self::TooFewBlocks => "a ring needs at least 2 blocks",
            Self::TooManyFrames => "the ring's frames do not fit in 32 bits",
        })
    }
}

impl core::error::Error for GeometryError {}

/// **A ring's sizes, in frames**: a block of at least one frame, at least 2 blocks, and a ring
/// whose frames fit in 32 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Geometry {
    // The frames in one block, at least 1.
    block_frames: u32,
    // The blocks in the ring, at least 2.
    blocks: u32,
}

impl Geometry {
    /// A ring of `blocks` blocks of `block_frames` frames.
    ///
    /// ```
    /// use jh7110_audio_output::ring::{Geometry, GeometryError};
    ///
    /// # fn main() -> Result<(), GeometryError> {
    /// let geometry = Geometry::new(960, 8)?;
    /// assert_eq!(geometry.block_frames(), 960);
    /// assert_eq!(geometry.blocks(), 8);
    /// assert_eq!(geometry.ring_frames(), 7_680);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The first rule the sizes break, in this order:
    ///
    /// - [`GeometryError::ZeroBlockFrames`] for a block of no frames.
    /// - [`GeometryError::TooFewBlocks`] for fewer than 2 blocks.
    /// - [`GeometryError::TooManyFrames`] for a ring of more than `u32::MAX` frames.
    pub const fn new(block_frames: u32, blocks: u32) -> Result<Self, GeometryError> {
        if block_frames == 0 {
            return Err(GeometryError::ZeroBlockFrames);
        }
        if blocks < 2 {
            return Err(GeometryError::TooFewBlocks);
        }
        if block_frames.checked_mul(blocks).is_none() {
            return Err(GeometryError::TooManyFrames);
        }
        Ok(Self {
            block_frames,
            blocks,
        })
    }

    /// The frames in one block, at least 1.
    #[must_use]
    pub const fn block_frames(self) -> u32 {
        self.block_frames
    }

    /// The blocks in the ring, at least 2.
    #[must_use]
    pub const fn blocks(self) -> u32 {
        self.blocks
    }

    /// The frames in the ring. [`Geometry::new`] checked the product, so this cannot overflow.
    #[must_use]
    pub const fn ring_frames(self) -> u32 {
        self.block_frames * self.blocks
    }
}

/// `numerator / denominator`, rounded to nearest, half up.
const fn nearest(numerator: u64, denominator: u64) -> u64 {
    (numerator + denominator / 2) / denominator
}

/// Why [`adjust`] found no ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AdjustError {
    /// The rate is 0 hertz.
    ZeroRate,
    /// A frame is 0 bytes.
    ZeroFrameBytes,
    /// The limits allow fewer blocks than a ring needs.
    TooFewBlocksAllowed,
    /// No block length meets the limits at this rate and frame size.
    NoBlockFits,
}

impl core::fmt::Display for AdjustError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::ZeroRate => "the rate is 0 hertz",
            Self::ZeroFrameBytes => "a frame is 0 bytes",
            Self::TooFewBlocksAllowed => "the limits allow fewer blocks than a ring needs",
            Self::NoBlockFits => "no block length meets the limits at this rate and frame size",
        })
    }
}

impl core::error::Error for AdjustError {}

/// **What a client asks for**: the rate, the bytes of a frame, and the ring and block it wants in
/// frames. A ring or a block of 0 takes the driver's default; a rate or a frame of 0 is refused.
///
/// ```
/// use jh7110_audio_output::ring::Request;
///
/// let request = Request::new()
///     .with_rate_hertz(48_000)
///     .with_frame_bytes(4);
/// assert_eq!(request.rate_hertz(), 48_000);
/// assert_eq!(request.frame_bytes(), 4);
/// assert_eq!(request.ring_frames(), 0);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Request {
    rate_hertz: u32,
    frame_bytes: u32,
    ring_frames: u32,
    block_frames: u32,
}

impl Request {
    /// A request with every field 0: a rate and a frame size to set, and the driver's default
    /// ring and block.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            rate_hertz: 0,
            frame_bytes: 0,
            ring_frames: 0,
            block_frames: 0,
        }
    }

    /// Sets the rate, in hertz.
    #[must_use]
    pub const fn with_rate_hertz(mut self, rate_hertz: u32) -> Self {
        self.rate_hertz = rate_hertz;
        self
    }

    /// The rate, in hertz.
    #[must_use]
    pub const fn rate_hertz(self) -> u32 {
        self.rate_hertz
    }

    /// Sets the bytes of a frame.
    #[must_use]
    pub const fn with_frame_bytes(mut self, frame_bytes: u32) -> Self {
        self.frame_bytes = frame_bytes;
        self
    }

    /// The bytes of a frame.
    #[must_use]
    pub const fn frame_bytes(self) -> u32 {
        self.frame_bytes
    }

    /// Sets the ring's frames; 0 takes the driver's default.
    #[must_use]
    pub const fn with_ring_frames(mut self, ring_frames: u32) -> Self {
        self.ring_frames = ring_frames;
        self
    }

    /// The ring's frames; 0 takes the driver's default.
    #[must_use]
    pub const fn ring_frames(self) -> u32 {
        self.ring_frames
    }

    /// Sets the block's frames; 0 takes the driver's default.
    #[must_use]
    pub const fn with_block_frames(mut self, block_frames: u32) -> Self {
        self.block_frames = block_frames;
        self
    }

    /// The block's frames; 0 takes the driver's default.
    #[must_use]
    pub const fn block_frames(self) -> u32 {
        self.block_frames
    }
}

/// **The ring a client gets when it opens the output**: the sizes in `request`, each 0 for the
/// driver's default, adjusted to `limits` at the request's `rate_hertz` and `frame_bytes`. The
/// block is set first: the one asked for, or 20 milliseconds, held between the shortest `limits`
/// allow and the largest that fits the fewest blocks in the ring. Then the ring: the whole number
/// of those blocks nearest the size asked for, or nearest 160 milliseconds, held between the
/// fewest blocks and the most that fit. A ring never has fewer than 2 blocks, the fewest a looping
/// chain takes, so the fewest is the larger of `limits.minimum_ring_blocks` and 2.
///
/// ```
/// use jh7110_audio_output::ring::{
///     adjust, AdjustError, Limits, Request, MAXIMUM_RING_BLOCKS,
/// };
///
/// # fn main() -> Result<(), AdjustError> {
/// let limits = Limits {
///     minimum_block_milliseconds: 1,
///     minimum_ring_blocks: 2,
///     maximum_ring_bytes: 65_536,
///     maximum_block_frames: 65_536,
///     maximum_ring_blocks: MAXIMUM_RING_BLOCKS,
/// };
/// let request = Request::new()
///     .with_rate_hertz(48_000)
///     .with_frame_bytes(4);
/// let geometry = adjust(&limits, request)?;
/// assert_eq!(geometry.block_frames(), 960);
/// assert_eq!(geometry.blocks(), 8);
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// The first rule the request breaks, in this order:
///
/// - [`AdjustError::ZeroRate`] for a rate of 0.
/// - [`AdjustError::ZeroFrameBytes`] for a frame of 0 bytes.
/// - [`AdjustError::TooFewBlocksAllowed`] when `limits.maximum_ring_blocks` is below the fewest.
/// - [`AdjustError::NoBlockFits`] when the shortest block the limits allow is longer than the
///   longest.
pub const fn adjust(limits: &Limits, request: Request) -> Result<Geometry, AdjustError> {
    let fewest = if limits.minimum_ring_blocks < 2 {
        2
    } else {
        limits.minimum_ring_blocks as u64
    };
    if request.rate_hertz == 0 {
        return Err(AdjustError::ZeroRate);
    }
    if request.frame_bytes == 0 {
        return Err(AdjustError::ZeroFrameBytes);
    }
    if (limits.maximum_ring_blocks as u64) < fewest {
        return Err(AdjustError::TooFewBlocksAllowed);
    }
    let rate = request.rate_hertz as u64;
    let shortest = (rate * limits.minimum_block_milliseconds as u64).div_ceil(1_000);
    let shortest = if shortest == 0 { 1 } else { shortest };
    let fitting = limits.maximum_ring_bytes as u64 / request.frame_bytes as u64 / fewest;
    let longest = if fitting < limits.maximum_block_frames as u64 {
        fitting
    } else {
        limits.maximum_block_frames as u64
    };
    if shortest > longest {
        return Err(AdjustError::NoBlockFits);
    }
    let asked = if request.block_frames == 0 {
        nearest(rate * DEFAULT_BLOCK_MILLISECONDS as u64, 1_000)
    } else {
        request.block_frames as u64
    };
    let block = if asked < shortest {
        shortest
    } else if asked > longest {
        longest
    } else {
        asked
    };
    let room = limits.maximum_ring_bytes as u64 / (block * request.frame_bytes as u64);
    let most = if room < limits.maximum_ring_blocks as u64 {
        room
    } else {
        limits.maximum_ring_blocks as u64
    };
    let asked_ring = if request.ring_frames == 0 {
        nearest(rate * DEFAULT_RING_MILLISECONDS as u64, 1_000)
    } else {
        request.ring_frames as u64
    };
    let blocks = nearest(asked_ring, block);
    let blocks = if blocks < fewest {
        fewest
    } else if blocks > most {
        most
    } else {
        blocks
    };
    // The block is at least 1, the count is at least `fewest`, and `block * blocks * frame_bytes`
    // is at most `maximum_ring_bytes`, so the product fits in `u32` and both sizes fit too.
    Ok(Geometry {
        block_frames: block as u32,
        blocks: blocks as u32,
    })
}

/// The largest count either counter reaches: each holds there rather than wrap, so it fits a signed
/// 64-bit count.
pub const MAXIMUM_COUNT: u64 = (1 << 63) - 1;

/// A run of frames in the ring, by the frame slot it starts at and its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameRun {
    slot: u32,
    frames: u32,
}

impl FrameRun {
    /// The frame slot the run starts at.
    #[must_use]
    pub const fn slot(self) -> u32 {
        self.slot
    }

    /// The frames in the run.
    #[must_use]
    pub const fn frames(self) -> u32 {
        self.frames
    }
}

/// **Where an accepted write's frames go**: `frames` frames, the first `first.frames()` of them at
/// frame slot `first.slot()` of the ring and the rest at slot 0. Slots count frames, not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Placement {
    /// The frames accepted, which may be fewer than offered.
    pub frames: u32,
    /// The slot and length of the first run.
    pub first: FrameRun,
    /// The length of the wrapped run, which starts at slot 0; 0 when the write does not wrap.
    pub wrapped: u32,
}

/// **Blocks the engine finished**: `count` blocks from block slot `first_slot`, wrapping. The
/// driver zeroes each and marks its descriptor valid again before the engine comes round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Finished {
    /// The first finished block's slot.
    pub first_slot: u32,
    /// The blocks finished.
    pub count: u32,
}

/// Why [`Ring::engine_at`] refused a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineSlotError {
    /// The slot is the ring's block count or more.
    PastRing,
}

impl core::fmt::Display for EngineSlotError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::PastRing => "the slot is past the ring's last block",
        })
    }
}

impl core::error::Error for EngineSlotError {}

/// **The position**: the client's frames played and the silence played, each counted when its
/// block finishes. Their sum is every frame played since playback started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    played_frames: u64,
    silence_frames: u64,
}

impl Position {
    /// The client's frames played.
    #[must_use]
    pub const fn played_frames(self) -> u64 {
        self.played_frames
    }

    /// The frames played as silence.
    #[must_use]
    pub const fn silence_frames(self) -> u64 {
        self.silence_frames
    }
}

/// **One open ring's accounting**.
///
/// ```
/// use jh7110_audio_output::ring::{Geometry, Ring};
///
/// let geometry = Geometry::new(100, 4).unwrap();
/// let mut ring = Ring::new(geometry);
/// assert_eq!(ring.free_frames(), 400);
/// ring.start();
/// assert!(ring.is_running());
/// assert_eq!(ring.in_flight_slot(), 0);
/// assert_eq!(ring.free_frames(), 300);
/// ring.stop();
/// assert!(!ring.is_running());
/// assert_eq!(ring.free_frames(), ring.geometry().ring_frames());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ring {
    geometry: Geometry,
    running: bool,
    /// The position after the last frame a client wrote, or after the block in flight if that is
    /// later.
    written_end: u64,
    /// The first position of the block in flight; 0 while stopped.
    in_flight_start: u64,
    /// How many of the block in flight's frames are the client's.
    in_flight_written: u32,
    played_frames: u64,
    silence_frames: u64,
}

impl Ring {
    /// A stopped, empty ring of `geometry`. A [`Geometry`] cannot be zero, so [`Ring::write`]
    /// cannot divide by zero.
    #[must_use]
    pub const fn new(geometry: Geometry) -> Self {
        Self {
            geometry,
            running: false,
            written_end: 0,
            in_flight_start: 0,
            in_flight_written: 0,
            played_frames: 0,
            silence_frames: 0,
        }
    }

    /// The ring's sizes.
    #[must_use]
    pub const fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Whether the engine runs.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running
    }

    /// **The frames a write may fill now**: while stopped, what is left of the ring; while
    /// running, every slot not ahead of the client and not in the block in flight.
    #[must_use]
    pub const fn free_frames(&self) -> u32 {
        let end = self.in_flight_start + self.geometry.ring_frames() as u64;
        if self.written_end >= end {
            0
        } else {
            (end - self.written_end) as u32
        }
    }

    /// **Accepts as many of `frames` as fit**, at most [`Ring::free_frames`], and says where they
    /// go. The driver copies them there. While stopped, a driver refuses a write past the free
    /// frames before calling this; while running, the driver holds the rest and offers it again
    /// after the next finished block.
    ///
    /// ```
    /// use jh7110_audio_output::ring::{Geometry, Ring};
    ///
    /// let mut ring = Ring::new(Geometry::new(100, 4).unwrap());
    /// let _ = ring.write(150);
    /// ring.start();
    /// ring.engine_at(1).unwrap();
    /// let placement = ring.write(300);
    /// assert_eq!(placement.frames, 300);
    /// assert_eq!(placement.first.slot(), 200);
    /// assert_eq!(placement.first.frames(), 200);
    /// assert_eq!(placement.wrapped, 100);
    /// ```
    #[must_use = "a write may take fewer frames than it was offered"]
    pub const fn write(&mut self, frames: u32) -> Placement {
        let free = self.free_frames();
        let frames = if frames < free { frames } else { free };
        let ring = self.geometry.ring_frames();
        let slot = (self.written_end % ring as u64) as u32;
        let room = ring - slot;
        let first = if frames < room { frames } else { room };
        self.written_end += frames as u64;
        Placement {
            frames,
            first: FrameRun {
                slot,
                frames: first,
            },
            wrapped: frames - first,
        }
    }

    /// Makes the block at `start` the one in flight, fixing how much of it is the client's.
    const fn enter_flight(&mut self, start: u64) {
        let block = self.geometry.block_frames as u64;
        self.in_flight_start = start;
        self.in_flight_written = if self.written_end <= start {
            0
        } else if self.written_end - start >= block {
            block as u32
        } else {
            (self.written_end - start) as u32
        };
        if self.written_end < start + block {
            self.written_end = start + block;
        }
    }

    /// **Playback starts**: both counters to zero and block 0 in flight. The driver then starts the
    /// engine.
    pub const fn start(&mut self) {
        self.played_frames = 0;
        self.silence_frames = 0;
        self.running = true;
        self.enter_flight(0);
    }

    /// The block slot in flight.
    #[must_use]
    pub const fn in_flight_slot(&self) -> u32 {
        ((self.in_flight_start / self.geometry.block_frames as u64) % self.geometry.blocks as u64)
            as u32
    }

    /// **The engine is now in block slot `engine_slot`**: every block from the one in flight up
    /// to it has finished. Each counts its client frames as played and the rest as silence. The
    /// driver calls this at each poll, with the slot the channel's source address gives
    /// (`LoopingChain::block_in_flight`). A slot equal
    /// to the one in flight means no block finished; an engine that lapped the whole ring between
    /// two calls is not seen (see the crate's BUGS).
    ///
    /// ```
    /// use jh7110_audio_output::ring::{EngineSlotError, Geometry, Ring};
    ///
    /// let mut ring = Ring::new(Geometry::new(100, 4).unwrap());
    /// ring.start();
    /// let finished = ring.engine_at(1).unwrap();
    /// assert_eq!(finished.first_slot, 0);
    /// assert_eq!(finished.count, 1);
    /// assert_eq!(ring.engine_at(4), Err(EngineSlotError::PastRing));
    /// ```
    ///
    /// # Errors
    ///
    /// [`EngineSlotError::PastRing`] when `engine_slot` is the ring's block count or more, even
    /// while playback is stopped. A refusal changes nothing in the ring.
    pub const fn engine_at(&mut self, engine_slot: u32) -> Result<Finished, EngineSlotError> {
        let blocks = self.geometry.blocks;
        let first_slot = self.in_flight_slot();
        if engine_slot >= blocks {
            return Err(EngineSlotError::PastRing);
        }
        if !self.running {
            return Ok(Finished {
                first_slot,
                count: 0,
            });
        }
        let count = (engine_slot + blocks - first_slot) % blocks;
        let block = self.geometry.block_frames;
        let mut done = 0;
        while done < count {
            let written = self.in_flight_written as u64;
            self.played_frames = saturate(self.played_frames + written);
            self.silence_frames = saturate(self.silence_frames + (block as u64 - written));
            self.enter_flight(self.in_flight_start + block as u64);
            done += 1;
        }
        Ok(Finished { first_slot, count })
    }

    /// **Playback stops, once the block in flight has finished**: the engine halted, the ring
    /// emptied. The driver zeroes every slot. The counters keep their values until playback starts
    /// again.
    pub const fn stop(&mut self) {
        self.running = false;
        self.written_end = 0;
        self.in_flight_start = 0;
        self.in_flight_written = 0;
    }

    /// **The position**: the client's frames played and the silence played, each counted when its
    /// block finishes. Their sum is every frame played since playback started.
    ///
    /// ```
    /// use jh7110_audio_output::ring::{Geometry, Ring};
    ///
    /// let mut ring = Ring::new(Geometry::new(100, 4).unwrap());
    /// let _ = ring.write(150);
    /// ring.start();
    /// ring.engine_at(1).unwrap();
    /// let position = ring.position();
    /// assert_eq!(position.played_frames(), 100);
    /// assert_eq!(position.silence_frames(), 0);
    /// ```
    #[must_use]
    pub const fn position(&self) -> Position {
        Position {
            played_frames: self.played_frames,
            silence_frames: self.silence_frames,
        }
    }
}

/// `count`, held at [`MAXIMUM_COUNT`].
const fn saturate(count: u64) -> u64 {
    if count > MAXIMUM_COUNT {
        MAXIMUM_COUNT
    } else {
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An audio-out interface's limits, and this driver's.
    const LIMITS: Limits = Limits {
        minimum_block_milliseconds: 1,
        minimum_ring_blocks: 2,
        maximum_ring_bytes: 65_536,
        maximum_block_frames: 65_536,
        maximum_ring_blocks: MAXIMUM_RING_BLOCKS,
    };
    const RATE: u32 = 48_340;
    const FRAME: u32 = 4;

    fn request(rate_hertz: u32, frame_bytes: u32, ring_frames: u32, block_frames: u32) -> Request {
        Request::new()
            .with_rate_hertz(rate_hertz)
            .with_frame_bytes(frame_bytes)
            .with_ring_frames(ring_frames)
            .with_block_frames(block_frames)
    }

    /// The rules an audio-out interface checks on an opened ring: what the driver adjusts to must
    /// pass them.
    fn limits_accept(rate: u32, frame_bytes: u32, geometry: Geometry) -> bool {
        let block = u64::from(geometry.block_frames());
        let ring = u64::from(geometry.ring_frames());
        block * 1_000 >= u64::from(rate)
            && ring >= block * 2
            && ring % block == 0
            && ring * u64::from(frame_bytes) <= 65_536
    }

    #[test]
    fn defaults_are_twenty_and_one_hundred_sixty_milliseconds() {
        let geometry = adjust(&LIMITS, request(RATE, FRAME, 0, 0)).unwrap();
        assert_eq!(geometry.block_frames(), 967);
        assert_eq!(geometry.blocks(), 8);
        let at_48_000 = adjust(&LIMITS, request(48_000, FRAME, 0, 0)).unwrap();
        assert_eq!(
            (at_48_000.block_frames(), at_48_000.ring_frames()),
            (960, 7_680)
        );
    }

    #[test]
    fn asked_sizes_are_kept_when_they_fit() {
        let geometry = adjust(&LIMITS, request(48_000, FRAME, 7_680, 960)).unwrap();
        assert_eq!(geometry, Geometry::new(960, 8).unwrap());
    }

    #[test]
    fn sizes_are_held_to_the_limits() {
        // A block under a millisecond grows to one.
        assert_eq!(
            adjust(&LIMITS, request(RATE, FRAME, 0, 10))
                .unwrap()
                .block_frames(),
            49
        );
        // The shortest block is the rate times the minimum milliseconds, rounded up.
        let five_milliseconds = Limits {
            minimum_block_milliseconds: 5,
            ..LIMITS
        };
        assert_eq!(
            adjust(&five_milliseconds, request(48_000, FRAME, 0, 10))
                .unwrap()
                .block_frames(),
            240
        );
        // A block too large for two in 64 KiB shrinks to half of it.
        assert_eq!(
            adjust(&LIMITS, request(RATE, FRAME, 0, 60_000))
                .unwrap()
                .block_frames(),
            8_192
        );
        // A ring of one block grows to two.
        assert_eq!(
            adjust(&LIMITS, request(RATE, FRAME, 900, 960))
                .unwrap()
                .blocks(),
            2
        );
        // A ring past 64 KiB shrinks to fit.
        let big = adjust(&LIMITS, request(RATE, FRAME, 1_000_000, 960)).unwrap();
        assert_eq!(big.blocks(), 17);
        // Small blocks stop at the descriptor budget.
        assert_eq!(
            adjust(&LIMITS, request(RATE, FRAME, 16_000, 49))
                .unwrap()
                .blocks(),
            64
        );
        // A ring between whole blocks goes to the nearest.
        assert_eq!(
            adjust(&LIMITS, request(RATE, FRAME, 2_500, 1_000))
                .unwrap()
                .blocks(),
            3
        );
        assert_eq!(
            adjust(&LIMITS, request(RATE, FRAME, 2_400, 1_000))
                .unwrap()
                .blocks(),
            2
        );
    }

    #[test]
    fn impossible_limits_are_refused_by_cause() {
        assert_eq!(
            adjust(&LIMITS, request(0, FRAME, 0, 0)),
            Err(AdjustError::ZeroRate)
        );
        assert_eq!(
            adjust(&LIMITS, request(RATE, 0, 0, 0)),
            Err(AdjustError::ZeroFrameBytes)
        );
        let tight = Limits {
            maximum_ring_bytes: 100,
            ..LIMITS
        };
        assert_eq!(
            adjust(&tight, request(RATE, FRAME, 0, 0)),
            Err(AdjustError::NoBlockFits)
        );
        // The most blocks must reach the fewest, which is at least 2: equal is accepted, one
        // below is refused.
        for (minimum, fewest) in [(0, 2), (1, 2), (2, 2), (5, 5)] {
            let limits = Limits {
                minimum_ring_blocks: minimum,
                maximum_ring_blocks: fewest,
                ..LIMITS
            };
            assert_eq!(
                adjust(&limits, request(RATE, FRAME, 0, 0))
                    .unwrap()
                    .blocks(),
                fewest
            );
            let below = Limits {
                maximum_ring_blocks: fewest - 1,
                ..limits
            };
            assert_eq!(
                adjust(&below, request(RATE, FRAME, 0, 0)),
                Err(AdjustError::TooFewBlocksAllowed)
            );
        }
        // The shortest block is the longest: accepted; one more millisecond: refused.
        let one_size = Limits {
            maximum_block_frames: 49,
            ..LIMITS
        };
        assert_eq!(
            adjust(&one_size, request(RATE, FRAME, 0, 0))
                .unwrap()
                .block_frames(),
            49
        );
        let one_more = Limits {
            minimum_block_milliseconds: 2,
            ..one_size
        };
        assert_eq!(
            adjust(&one_more, request(RATE, FRAME, 0, 0)),
            Err(AdjustError::NoBlockFits)
        );
    }

    #[test]
    fn a_request_answers_what_it_was_given() {
        assert_eq!(Request::new(), Request::default());
        let empty = Request::new();
        assert_eq!(empty.rate_hertz(), 0);
        assert_eq!(empty.frame_bytes(), 0);
        assert_eq!(empty.ring_frames(), 0);
        assert_eq!(empty.block_frames(), 0);
        let filled = Request::new()
            .with_rate_hertz(48_000)
            .with_frame_bytes(4)
            .with_ring_frames(7_680)
            .with_block_frames(960);
        assert_eq!(filled.rate_hertz(), 48_000);
        assert_eq!(filled.frame_bytes(), 4);
        assert_eq!(filled.ring_frames(), 7_680);
        assert_eq!(filled.block_frames(), 960);
    }

    #[test]
    fn the_value_types_hash() {
        fn hash<T: core::hash::Hash>() {}
        hash::<Limits>();
        hash::<Geometry>();
        hash::<FrameRun>();
        hash::<Placement>();
        hash::<Finished>();
        hash::<Position>();
        hash::<Request>();
    }

    #[test]
    fn a_geometry_is_checked_where_it_is_built() {
        assert_eq!(Geometry::new(0, 0), Err(GeometryError::ZeroBlockFrames));
        assert_eq!(Geometry::new(0, 8), Err(GeometryError::ZeroBlockFrames));
        assert_eq!(Geometry::new(1, 0), Err(GeometryError::TooFewBlocks));
        assert_eq!(Geometry::new(1, 1), Err(GeometryError::TooFewBlocks));
        assert!(Geometry::new(1, 2).is_ok());
        assert_eq!(
            Geometry::new(u32::MAX / 3, 3).unwrap().ring_frames(),
            u32::MAX
        );
        assert_eq!(
            Geometry::new(u32::MAX / 3 + 1, 3),
            Err(GeometryError::TooManyFrames)
        );
        assert_eq!(
            Geometry::new(65_536, 65_536),
            Err(GeometryError::TooManyFrames)
        );
    }

    #[test]
    fn ring_errors_read_plainly() {
        assert_eq!(
            GeometryError::ZeroBlockFrames.to_string(),
            "a block holds no frames"
        );
        assert_eq!(
            GeometryError::TooFewBlocks.to_string(),
            "a ring needs at least 2 blocks"
        );
        assert_eq!(
            GeometryError::TooManyFrames.to_string(),
            "the ring's frames do not fit in 32 bits"
        );
        assert_eq!(AdjustError::ZeroRate.to_string(), "the rate is 0 hertz");
        assert_eq!(
            AdjustError::ZeroFrameBytes.to_string(),
            "a frame is 0 bytes"
        );
        assert_eq!(
            AdjustError::TooFewBlocksAllowed.to_string(),
            "the limits allow fewer blocks than a ring needs"
        );
        assert_eq!(
            AdjustError::NoBlockFits.to_string(),
            "no block length meets the limits at this rate and frame size"
        );
        assert_eq!(
            EngineSlotError::PastRing.to_string(),
            "the slot is past the ring's last block"
        );
    }

    /// Every adjusted geometry passes the limits, over rates, frame sizes and asked sizes.
    #[test]
    fn every_adjusted_ring_passes_the_limits() {
        let sizes = [
            0,
            1,
            2,
            3,
            47,
            48,
            49,
            100,
            960,
            967,
            1_000,
            4_095,
            4_096,
            7_680,
            8_192,
            16_383,
            16_384,
            16_385,
            32_768,
            65_535,
            65_536,
            65_537,
            u32::MAX,
        ];
        for rate in [4_000, 8_000, 44_100, 48_000, 48_340, 96_000, 192_000] {
            for frame_bytes in [2, 4] {
                for ring in sizes {
                    for block in sizes {
                        let geometry =
                            adjust(&LIMITS, request(rate, frame_bytes, ring, block)).unwrap();
                        assert!(
                            limits_accept(rate, frame_bytes, geometry),
                            "{rate} {frame_bytes} {ring} {block} -> {geometry:?}"
                        );
                        assert_eq!(
                            Geometry::new(geometry.block_frames(), geometry.blocks()),
                            Ok(geometry)
                        );
                        assert!(geometry.blocks() <= MAXIMUM_RING_BLOCKS);
                    }
                }
            }
        }
    }

    fn small_ring() -> Ring {
        Ring::new(Geometry::new(100, 4).unwrap())
    }

    #[test]
    fn a_stopped_ring_fills_once() {
        let mut ring = small_ring();
        assert_eq!(ring.free_frames(), 400);
        let placement = ring.write(250);
        assert_eq!(
            placement,
            Placement {
                frames: 250,
                first: FrameRun {
                    slot: 0,
                    frames: 250
                },
                wrapped: 0
            }
        );
        assert_eq!(ring.free_frames(), 150);
        let placement = ring.write(500);
        assert_eq!(
            placement,
            Placement {
                frames: 150,
                first: FrameRun {
                    slot: 250,
                    frames: 150
                },
                wrapped: 0
            }
        );
        assert_eq!(ring.free_frames(), 0);
        assert_eq!(ring.write(1).frames, 0);
    }

    #[test]
    fn a_full_ring_plays_without_silence() {
        let mut ring = small_ring();
        let _ = ring.write(400);
        ring.start();
        assert_eq!(ring.free_frames(), 0);
        assert_eq!(
            ring.engine_at(1).unwrap(),
            Finished {
                first_slot: 0,
                count: 1
            }
        );
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 100,
                silence_frames: 0
            }
        );
        // Block 0's slot is free again, and a write wraps into it.
        assert_eq!(ring.free_frames(), 100);
        assert_eq!(
            ring.write(100),
            Placement {
                frames: 100,
                first: FrameRun {
                    slot: 0,
                    frames: 100
                },
                wrapped: 0
            }
        );
        assert_eq!(
            ring.engine_at(3).unwrap(),
            Finished {
                first_slot: 1,
                count: 2
            }
        );
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 300,
                silence_frames: 0
            }
        );
        assert_eq!(
            ring.engine_at(0).unwrap(),
            Finished {
                first_slot: 3,
                count: 1
            }
        );
        assert_eq!(
            ring.engine_at(1).unwrap(),
            Finished {
                first_slot: 0,
                count: 1
            }
        );
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 500,
                silence_frames: 0
            }
        );
    }

    #[test]
    fn a_late_client_counts_silence() {
        let mut ring = small_ring();
        let _ = ring.write(150);
        ring.start();
        // Block 0 is the client's; block 1 holds 50 of its frames when it enters flight.
        ring.engine_at(1).unwrap();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 100,
                silence_frames: 0
            }
        );
        // A write now cannot reach block 1, which is in flight: it starts at block 2.
        assert_eq!(
            ring.write(10),
            Placement {
                frames: 10,
                first: FrameRun {
                    slot: 200,
                    frames: 10
                },
                wrapped: 0
            }
        );
        ring.engine_at(2).unwrap();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 150,
                silence_frames: 50
            }
        );
        ring.engine_at(3).unwrap();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 160,
                silence_frames: 140
            }
        );
        // Nothing written: whole blocks of silence, the ring looping.
        ring.engine_at(1).unwrap();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 160,
                silence_frames: 340
            }
        );
        let position = ring.position();
        assert_eq!(
            position.played_frames() + position.silence_frames(),
            5 * 100
        );
    }

    #[test]
    fn a_write_wraps_in_two_runs() {
        let mut ring = small_ring();
        let _ = ring.write(400);
        ring.start();
        ring.engine_at(3).unwrap();
        // Blocks 0 to 2 are free: 300 frames from slot 0.
        assert_eq!(ring.free_frames(), 300);
        let _ = ring.write(250);
        ring.engine_at(1).unwrap();
        // Blocks 3 and 0 finished; block 1 is in flight. The free run is slots 250 to 399, then
        // block 0 again: 250 frames, wrapping.
        assert_eq!(ring.free_frames(), 250);
        let placement = ring.write(200);
        assert_eq!(
            placement,
            Placement {
                frames: 200,
                first: FrameRun {
                    slot: 250,
                    frames: 150
                },
                wrapped: 50
            }
        );
        let mut wrapping = small_ring();
        let _ = wrapping.write(350);
        wrapping.start();
        wrapping.engine_at(2).unwrap();
        assert_eq!(
            wrapping.write(100),
            Placement {
                frames: 100,
                first: FrameRun {
                    slot: 350,
                    frames: 50
                },
                wrapped: 50
            }
        );
    }

    #[test]
    fn start_zeroes_the_counters_and_stop_empties_the_ring() {
        let mut ring = small_ring();
        ring.start();
        assert!(ring.is_running());
        ring.engine_at(2).unwrap();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 0,
                silence_frames: 200
            }
        );
        ring.stop();
        assert!(!ring.is_running());
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 0,
                silence_frames: 200
            }
        );
        assert_eq!(ring.free_frames(), 400);
        assert_eq!(ring.engine_at(1).unwrap().count, 0);
        let _ = ring.write(100);
        ring.start();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 0,
                silence_frames: 0
            }
        );
        ring.engine_at(1).unwrap();
        assert_eq!(
            ring.position(),
            Position {
                played_frames: 100,
                silence_frames: 0
            }
        );
    }

    #[test]
    fn a_slot_past_the_ring_is_refused() {
        let mut ring = small_ring();
        for running in [false, true] {
            if running {
                ring.start();
            } else {
                ring.stop();
            }
            let before = ring;
            let in_flight = ring.in_flight_slot();
            for slot in [ring.geometry().blocks(), u32::MAX] {
                assert_eq!(ring.engine_at(slot), Err(EngineSlotError::PastRing));
                assert_eq!(ring, before);
            }
            assert_eq!(ring.engine_at(in_flight).unwrap().count, 0);
            assert_eq!(ring, before);
        }
    }

    #[test]
    fn counters_hold_at_the_ceiling() {
        assert_eq!(saturate(MAXIMUM_COUNT + 1), MAXIMUM_COUNT);
        assert_eq!(saturate(5), 5);
        assert_eq!(MAXIMUM_COUNT, i64::MAX as u64);
    }
}
