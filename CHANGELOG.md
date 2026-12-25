# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## Unreleased

- Make every register offset a `u32`, so an offset has one width on every target the crate builds for.
- Add `converter::Divider`, and take it in `control_word` and `sample_rate_hertz`, which no longer return a `Result`, so a caller checks a divider once.
- Return `Result` from `core_clock_hertz`, so a clock divider of 0 names its cause as `DividerError::Zero`.
- Make the fields of `FieldStore` private behind `offset`, `mask` and `value`, so only `pin_routing` builds a store.
- Derive `Hash` on `DutyCycle`, `Pad`, `StereoPads` and `FieldStore`, and order `DutyCycle` and `Pad`, so a caller can use them as keys.
- Package only the sources, the falsification patches, the README, the changelog and the licenses, and name the documentation page, so a download holds what a user of the crate needs.

## 0.1.0-pre.2

- Rename the public field `ring::Placement.second` to `ring::Placement.wrapped`, the length of the wrapped run, because the shared naming check refuses an ordinal past `first`.

## 0.1.0-pre.1

- First version.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.
