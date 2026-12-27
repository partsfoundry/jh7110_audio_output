# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## 0.1.0-pre.3

- Add `ring::Request`, a builder for the rate, frame size, ring and block a client asks for, and take it in `ring::adjust`, so a caller sets each size by name and reads it back.
- Derive `Hash` on `ring::Limits`, `ring::Geometry`, `ring::Placement` and `ring::Finished`, so a caller can use the ring's value types as keys.
- Make every register offset a `u32`, so an offset has one width on every target the crate builds for.
- Add `converter::Divider`, and take it in `control_word` and `sample_rate_hertz`, which no longer return a `Result`, so a caller checks a divider once.
- Return `Result` from `core_clock_hertz`, so a clock divider of 0 names its cause as `DividerError::Zero`.
- Make the fields of `FieldStore` private behind `offset`, `mask` and `value`, so only `pin_routing` builds a store.
- Derive `Hash` on `DutyCycle`, `Pad`, `StereoPads` and `FieldStore`, and order `DutyCycle` and `Pad`, so a caller can use them as keys.
- Package only the sources, the falsification patches, the README, the changelog and the licenses, and name the documentation page, so a download holds what a user of the crate needs.
- Return `Result` from `Channel::new`, with `ChannelError::PastChannels`, so a caller learns why a number is not a channel.
- Take the channel as an argument of `LoopingChain::start` and `LoopingChain::stop`, so a driver that shares the engine can pass a channel other than `CHANNEL`.
- Derive `Hash` on `Channel`, `Descriptor` and `LoopingChain`, and order `Channel`, so a caller can use them as keys.
- Split `ChainError::BlockSize`, `NotAligned` and `OutsideRegion` into `ZeroBlockFrames`, `TooManyBlockFrames`, `DescriptorsNotAligned`, `RingNotAligned`, `DescriptorsOutsideRegion` and `RingOutsideRegion`, so an error names the one cause to fix.
- Add `ChainLayout`, take it in `LoopingChain::new`, and add `ChainError::MissingRegionBase`, `MissingRegionSize`, `MissingDescriptors`, `MissingRing`, `MissingBlockFrames` and `MissingBlocks`, so a layout names what six bare numbers could swap and an error names the value left out.
- Add `ring::FrameRun` as the type of `ring::Placement.first`, so a caller reads the slot and length by name.
- Add `ring::Position` and return it from `ring::Ring::position`, so a caller cannot swap the counts.
- Return `Result` from `ring::Ring::engine_at`, with `ring::EngineSlotError::PastRing` for a slot at or past the ring's block count, so a caller reads the refusal by name.
- Mark `ring::Ring::write` `#[must_use]`, so a caller never ignores a write that took fewer frames than the caller offered.
- End each register offset, and each function that answers one, in `_REGISTER` or `_register`, so neither reads as a register's value: `SAMPLE_PORT`, `CONTROL`, `PIN_OUTPUT_ENABLE`, `PIN_OUTPUT_SELECT`, `CONFIGURATION`, `CHANNEL_ENABLE`, `RESET` and the seven `channel_` functions. `channel_source_physical_address` is now `channel_source_address_register`, because it answers an offset and not an address.
- Rename `INTERRUPT_ERRORS` to `INTERRUPT_ERROR_MASK`, because it holds several bits.

## 0.1.0-pre.2

- Rename the public field `ring::Placement.second` to `ring::Placement.wrapped`, the length of the wrapped run, because the shared naming check refuses an ordinal past `first`.

## 0.1.0-pre.1

- First version.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.
