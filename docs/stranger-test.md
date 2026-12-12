# The stranger cadence

The release's whole claim is that a stranger, given this repository and nothing else, can build
the crate and run its proofs from the README alone. A real agent runs that check on a
cadence, and the weekly `stranger cadence` job fails when the
last run is past 28 days.

What a run is:

1. Clone the repository fresh.
2. Follow the README and nothing else: build, test, and run the proofs.
   The README must name the build and test commands (with any feature a test target needs), the
   bare-metal build with `rustup target add`, the Kani install before the first `cargo kani`, how
   long the proofs take and how to run one harness, what a passing run prints that looks alarming,
   how to run and revert one falsification patch, and how to check the minimum Rust version.
   Each one it lacks is a finding.
3. Note every place the README lied, omitted, or assumed. Those are findings against the README,
   not against the stranger.
4. Record the date on the line below.

Last run: 2026-12-12

Result of that run: the crate built, passed its tests and its proof, and the falsification patch
turned the proof red, but the README names no way to install Rust or a C linker, claims
documentation tests the crate does not have, and its minimum Rust version steps fail until you add the
target to the 1.88 toolchain. The report is
[docs/stranger-test-runs/2026-12-12.md](stranger-test-runs/2026-12-12.md); it lists its findings,
and the issues filed from them are #3, #4, #5, #6, #7 and #8. The run's own debrief withdrew
findings 7 and 9.
