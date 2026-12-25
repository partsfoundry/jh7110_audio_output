# jh7110_audio_output

[![check](https://github.com/partsfoundry/jh7110_audio_output/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/partsfoundry/jh7110_audio_output/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/partsfoundry/jh7110_audio_output/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/partsfoundry/jh7110_audio_output/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/partsfoundry/jh7110_audio_output#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.88%2B-blue.svg)](https://github.com/partsfoundry/jh7110_audio_output/blob/main/Cargo.toml)

Sound out of a `StarFive` JH7110's headphone jack, as pure logic: what an audio-out driver for the
chip computes before it stores anything. It holds three modules:

- `converter`: the pulse-width-modulation digital-to-analog converter (PWMDAC) that drives the
  jack. It covers its two registers, its control word, the sample rate its clocks give, and the pin
  routing that sends its two outputs to the pair of pads the caller names (the `VisionFive` 2
  jack's are a constant).
- `direct_memory_access`: the part of the chip's direct memory access (DMA) engine, a Synopsys
  `DesignWare AXI DMA` controller, that playback uses. That is one channel and one looping chain of
  descriptors over a ring, paced by the converter's handshake.
- `ring`: the ring's sizes, adjusted to the caller's limits and the engine's, and the accounting
  of what a client wrote, what played and what played as silence.

The driver stores what these compute. The crate does no input or output, has no unsafe code and
needs no allocator. It is `no_std` and dual licensed `MIT OR Apache-2.0`. A Kani harness in the
tree proves its one range check, and a falsification patch shows what turns the harness red.

## EXAMPLES

Pick the converter's divider for 48 kilohertz, then build the chain that loops over eight blocks of
960 frames:

```rust
use jh7110_audio_output::converter::{
    control_word, core_clock_hertz, nearest_divider, pin_routing, sample_rate_hertz, Divider,
    DividerError, DutyCycle, Pad, PadError, StereoPads, VISIONFIVE_2_JACK,
};
use jh7110_audio_output::direct_memory_access::{ChainError, ChainLayout, LoopingChain};

// Phase-locked loop 2 at 1,188 megahertz, divided by 8 and by 12, clocks the converter.
let core = core_clock_hertz(1_188_000_000, 8, 12).unwrap();
let divider = nearest_divider(core, 48_000);
assert_eq!(sample_rate_hertz(core, divider), 48_340); // the nearest the clocks give
assert_eq!(control_word(divider, DutyCycle::Center), 0x4009);
assert_eq!(Divider::new(0), Err(DividerError::Zero)); // the control word cannot hold 0

// Route the two outputs to the VisionFive 2's jack; a pad past GPIO63, or one pad for both
// outputs, is refused.
let stores = pin_routing(VISIONFIVE_2_JACK);
assert_eq!(stores[0].offset(), 0x60);
assert_eq!(Pad::new(64), Err(PadError::PastLast));
let left = VISIONFIVE_2_JACK.left();
assert_eq!(StereoPads::new(left, left), Err(PadError::Same));

// A 64 KiB DMA region: the descriptors at its start, the ring 4 KiB in.
let region = 0x8000_0000;
let layout = ChainLayout::new()
    .with_region_base_physical_address(region)
    .with_region_size_bytes(0x1_0000)
    .with_descriptors_physical_address(region)
    .with_ring_physical_address(region + 0x1000)
    .with_block_frames(960)
    .with_blocks(8);
let chain = LoopingChain::new(layout).unwrap();
assert_eq!(chain.block_physical_address(1), Some(region + 0x1000 + 960 * 4));
// The chain's last descriptor links back to its first.
assert_eq!(chain.descriptor(7).unwrap().words()[3], region);

// A ring that runs past the region is refused, so the engine never reads outside it.
assert_eq!(
    LoopingChain::new(layout.with_ring_physical_address(region + 0xf000)),
    Err(ChainError::RingOutsideRegion),
);
```

## What is proven

Kani, a model checker that proves a property for every input, checks one property:

- The range check under every address the chain hands the engine accepts exactly the ranges that
  fit their region. For every base, size, address and length it answers yes only when the range
  starts at or above the base and ends at or below the region's end, with neither end wrapping
  past 2^64. It never panics.

A host test checks every descriptor of chains of 2, 3 and 64 blocks, and of one whose region ends at
the ring's last byte. Each descriptor and its block lie inside the region, its block lies inside the
ring, and its link is the next descriptor, the last wrapping to the first. That is tested, not
proven.

The host tests cover the rest (the register encodings, the rate arithmetic and the ring's
accounting); no proof does.

## Building and testing

Install Rust with the installer at <https://rustup.rs>. `cargo test` links host programs, so it
needs a C toolchain too: for example `apt install build-essential` on Debian or Ubuntu, or
`xcode-select --install` on macOS.

```sh
cargo build
cargo test
rustup target add riscv64imac-unknown-none-elf aarch64-unknown-none-softfloat x86_64-unknown-none
cargo build --lib --target riscv64imac-unknown-none-elf
cargo build --lib --target aarch64-unknown-none-softfloat
cargo build --lib --target x86_64-unknown-none
```

`cargo test` runs the unit tests and the documentation tests. Run `rustup target add` once, before
the first bare-metal build. Without it, that build stops with `can't find crate for core`.

### Running the proofs

The proofs need Kani, which `rustup` does not install. Run `cargo install --locked kani-verifier
--version 0.68.0`, then `cargo kani setup`. The installation took under a minute. The setup step
downloads a model checker of about 140 megabytes (the Kani 0.68.0 release asset for `x86_64` Linux),
so it needs network access; it took under a minute on a fast connection. CI uses version 0.68.0, and
another version may verify differently.

Then `cargo kani`, from the crate's directory, runs the one harness. After the build, it took under 2 seconds on an
`x86_64` Linux machine and peaked near 140 megabytes of resident memory.
To run the harness by name, give its full path and `--exact`:

```sh
cargo kani --harness verification::an_accepted_range_lies_inside_the_region --exact
```

A passing run prints some things that look alarming. None of them means a failure:

- `warning: use of an unstable feature`, from Kani's own toolchain.
- An `aborting path on assume(false)` line in `region_contains`, and a check described as
  `"unreachable code"`. They mark paths the solver proved no input reaches.

Trust the last line of the run: `Complete - 1 successfully verified harnesses, 0 failures, 1 total.`

### Running one falsification patch

```sh
patch -p1 --no-backup-if-mismatch < falsifications/verification.an_accepted_range_lies_inside_the_region.patch
cargo kani --harness verification::an_accepted_range_lies_inside_the_region --exact   # ends VERIFICATION:- FAILED
patch -R -p1 --no-backup-if-mismatch < falsifications/verification.an_accepted_range_lies_inside_the_region.patch
```

The patch drops the check that a range ends inside its region. The run ends with
`Complete - 0 successfully verified harnesses, 1 failures, 1 total.`, and the failed check is
`"an accepted range ends past the region: the engine would touch a byte outside it"`.
The second `patch -R` reverts it, which works in a crates.io download as well as a checkout.

## What a reader reaches for instead

No crate peer exists. Sound out of the StarFive JH7110 is one block of one silicon part, and
crates.io holds no crate that computes any of it: no divider, no control word, no looping
descriptor chain, no ring accounting. A comparison would need a second program for the same block,
and there is none.

A reader who wants the block working today reads a kernel. Linux drives the converter in
`sound/soc/starfive/jh7110_pwmdac.c` and takes its samples through the chip's DesignWare direct
memory access engine. Beside that, StarFive's technical reference manual describes the block, and
its U-Boot device trees give the clock tree and the pin routing. None of them decides anything for
you: a driver maps the window, stores to it, and works with the register values inline, and the
documents describe the block from outside.

The driver's file name is the only evidence of what this crate read. It names no revision, and the
tree records none, so this section cites no comparison and the tree carries no
`docs/compared-crates.toml`.

What this crate adds is the decisions as values: `nearest_divider`, `control_word` and the rate
arithmetic a host test calls with no board, the chain built to stay inside its region, and the
ring's accounting. It maps nothing, so a driver of any shape can carry the answers.

## BUGS

- Nothing here has run on a board. Only a board can answer which half of a stereo word plays on
  the left, how deep the converter's queue is, and whether a zero sample is silence. A board also
  has to show which block the engine's source-address and link-pointer registers name mid-chain.
  A driver can log both readings (`LoopingChain::block_in_flight` and `LoopingChain::block_at`).
- `ring::Ring::engine_at` cannot see an engine that lapped the whole ring between two block
  interrupts; it counts none of those blocks.
- A client's frames may land in the block after the one in flight just as the engine fetches its
  descriptor at a block's end. Whether the engine reads the block's frames before or after the copy
  is a race the ring does not close.
- The chain assumes no cache maintenance: it takes the engine's reads and write-backs to be coherent
  with the processors' caches. No source describes this engine's path to memory.
- The converter's register meanings come from one GPL driver alone, read for facts.
- The crate leaves the pads' bias and drive strength as the boot firmware set them.

## Minimum Rust version

Rust 1.88, as `rust-version` in `Cargo.toml` says. A target belongs to one toolchain, so the
target you added above is not on 1.88. To check it, run
`rustup toolchain install 1.88 --profile minimal`, then
`rustup target add --toolchain 1.88 riscv64imac-unknown-none-elf`, then `cargo +1.88 test` and
`cargo +1.88 build --lib --target riscv64imac-unknown-none-elf`.

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License,
Version 2.0 (`LICENSE-APACHE`), at your option.
