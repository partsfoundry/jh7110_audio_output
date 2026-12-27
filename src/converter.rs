//! **The PWMDAC**: the pulse-width-modulation digital-to-analog converter at `0x100b_0000` whose two
//! outputs, filtered on the board, are the headphone jack's left and right.
//!
//! It has two registers: a sample port and a control word. Each stereo frame is one 32-bit store
//! to the port, and the converter turns each sample into a pulse width over a period of
//! [`PERIOD_CLOCKS`] core clocks, divided again by the control word's divider. It raises no
//! interrupt; the DMA engine feeds it through handshake [`DIRECT_MEMORY_ACCESS_HANDSHAKE`]. The register meanings come
//! from Linux's `sound/soc/starfive/jh7110_pwmdac.c`, read for facts only; the clock, reset and
//! pin-mux facts come from the JH7110 technical reference manual, cited by table.
//!
//! **The pads and the duty cycle are the caller's.** Linux and the BSDs take the converter's pads
//! from the board's device tree, through a separate pin-control driver, and Linux's driver fixes
//! the duty cycle at [`DutyCycle::Center`]. This crate computes the pin-mux stores itself, from
//! the pair of pads its caller names ([`StereoPads`]), so a driver needs no pin-control driver to
//! route the outputs; it takes the duty cycle as a parameter of [`control_word`]; and
//! [`VISIONFIVE_2_JACK`] names one board's pads. Linux's pin-control core refuses a second claim on
//! a pin a device already holds; [`StereoPads::new`] refuses one pad for both outputs in the same
//! spirit, before any store is computed.

/// The block's base, `0x100b_0000`: the `PWMDAC` row of the manual's system memory map, which gives
/// it a 64 KiB window, and Linux's `jh7110.dtsi` agrees on the base.
pub const BASE_PHYSICAL_ADDRESS: u64 = 0x100b_0000;

/// The binding Linux's `jh7110.dtsi` gives the block.
pub const COMPATIBLE: &[u8] = b"starfive,jh7110-pwmdac";

/// **The sample port**, offset `0x00`, Linux's `JH7110_PWMDAC_WDATA`: one 32-bit store is one
/// stereo frame of two signed 16-bit samples.
#[doc(alias = "JH7110_PWMDAC_WDATA")]
pub const SAMPLE_PORT_REGISTER: u32 = 0x00;

/// **The control word**, offset `0x04`, Linux's `JH7110_PWMDAC_CTRL`.
#[doc(alias = "JH7110_PWMDAC_CTRL")]
pub const CONTROL_REGISTER: u32 = 0x04;

/// Bit 0 of [`CONTROL_REGISTER`]: the converter runs. Linux's `JH7110_PWMDAC_ENABLE`.
#[doc(alias = "JH7110_PWMDAC_ENABLE")]
pub const CONTROL_ENABLE: u32 = 1;

/// Bit 1 of [`CONTROL_REGISTER`]: a 10-bit pulse width rather than 8. Linux's `JH7110_PWMDAC_SHIFT`, which
/// its driver leaves clear.
#[doc(alias = "JH7110_PWMDAC_SHIFT")]
pub const CONTROL_TEN_BIT_WIDTH: u32 = 1 << 1;

/// The lowest bit of [`CONTROL_REGISTER`]'s two-bit duty-cycle position field, bits 3:2. Linux's
/// `JH7110_PWMDAC_DUTY_CYCLE_LOW`.
#[doc(alias = "JH7110_PWMDAC_DUTY_CYCLE_LOW")]
pub const CONTROL_DUTY_CYCLE_SHIFT: u32 = 2;

/// Where in its period a pulse sits: the values of [`CONTROL_REGISTER`] bits 3:2. The order is that of the
/// field's values, not of the pulse's position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u32)]
pub enum DutyCycle {
    /// The pulse starts the period. Linux's `PWMDAC_CYCLE_LEFT`.
    Left = 0,
    /// The pulse ends it. Linux's `PWMDAC_CYCLE_RIGHT`.
    Right = 1,
    /// The pulse is centered in it, which Linux's driver chooses. `PWMDAC_CYCLE_CENTER`.
    Center = 2,
}

/// The lowest bit of [`CONTROL_REGISTER`]'s nine-bit divider field, bits 12:4, which holds the divider
/// minus one. Linux's `JH7110_PWMDAC_CNT_N_LOW`.
#[doc(alias = "JH7110_PWMDAC_CNT_N_LOW")]
pub const CONTROL_DIVIDER_SHIFT: u32 = 4;

/// The largest divider bits 12:4 hold.
pub const MAXIMUM_DIVIDER: u32 = 1 << 9;

/// Bit 13 of [`CONTROL_REGISTER`]: data change. Linux's `JH7110_PWMDAC_DATA_CHANGE`, which its driver
/// leaves clear; what it does is a bench question.
#[doc(alias = "JH7110_PWMDAC_DATA_CHANGE")]
pub const CONTROL_DATA_CHANGE: u32 = 1 << 13;

/// Bit 14 of [`CONTROL_REGISTER`]: the converter inverts each sample's top bit, turning a signed sample
/// into the unsigned pulse width it needs, so a zero sample is half width, which is silence.
/// Linux's `JH7110_PWMDAC_DATA_MODE`, which its driver sets.
#[doc(alias = "JH7110_PWMDAC_DATA_MODE")]
pub const CONTROL_INVERT_MOST_SIGNIFICANT_BIT: u32 = 1 << 14;

/// The lowest bit of [`CONTROL_REGISTER`]'s three-bit left-shift field, bits 17:15. Linux's
/// `JH7110_PWMDAC_DATA_SHIFT_LOW`; this crate leaves it 0, as Linux's driver does.
#[doc(alias = "JH7110_PWMDAC_DATA_SHIFT_LOW")]
pub const CONTROL_LEFT_SHIFT_SHIFT: u32 = 15;

/// Core clocks per sample at a divider of 1: the rate is the core clock over this and over the
/// divider. Linux's driver computes its rates this way.
pub const PERIOD_CLOCKS: u64 = 256;

/// The DMA engine's request line for the converter, the `tx` entry of Linux's `jh7110.dtsi`
/// `dmas` property.
pub const DIRECT_MEMORY_ACCESS_HANDSHAKE: u32 = 22;

/// Why a divider was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DividerError {
    /// A divider of 0: the converter's, which [`Divider::new`] refuses because its field holds the
    /// divider minus one, or one of the two clock dividers [`core_clock_hertz`] takes.
    Zero,
    /// The divider is past [`MAXIMUM_DIVIDER`], which bits 12:4 cannot hold; [`Divider::new`]
    /// refuses it.
    AboveMaximum,
}

impl core::fmt::Display for DividerError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Zero => f.write_str("the divider is 0"),
            Self::AboveMaximum => write!(f, "the divider is above {MAXIMUM_DIVIDER}"),
        }
    }
}

impl core::error::Error for DividerError {}

/// The system pin mux's last pad, GPIO63: its 16 output-enable words, from [`PIN_OUTPUT_ENABLE_REGISTER`]
/// to [`PIN_OUTPUT_SELECT_REGISTER`], hold four pads each, GPIO0 to GPIO63.
pub const LAST_PAD: u32 = 63;

/// Why a pad was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PadError {
    /// The pad is past [`LAST_PAD`].
    PastLast,
    /// The left and right pads are the same pad.
    Same,
}

impl core::fmt::Display for PadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::PastLast => write!(f, "the pad is past GPIO{LAST_PAD}"),
            Self::Same => write!(f, "the left and right pads are the same pad"),
        }
    }
}

impl core::error::Error for PadError {}

/// **A pad of the system pin mux**, GPIO0 to GPIO63 ([`LAST_PAD`]). [`Pad::new`] is the only way
/// to build one, so every pad [`pin_routing`] takes has a field in the pin-mux words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pad(u32);

impl Pad {
    /// The pad with GPIO number `number`.
    ///
    /// # Errors
    ///
    /// - [`PadError::PastLast`] for a number past [`LAST_PAD`].
    pub const fn new(number: u32) -> Result<Self, PadError> {
        if number > LAST_PAD {
            Err(PadError::PastLast)
        } else {
            Ok(Self(number))
        }
    }

    /// The pad's GPIO number.
    #[must_use]
    pub const fn number(self) -> u32 {
        self.0
    }
}

/// **The two pads a board wires to its left and right outputs**, two different pads.
/// [`StereoPads::new`] and [`VISIONFIVE_2_JACK`] are the only ways to get one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StereoPads {
    // The pad the left output drives.
    left: Pad,
    // The pad the right output drives.
    right: Pad,
}

impl StereoPads {
    /// The pair that sends the left output to `left` and the right to `right`.
    ///
    /// # Errors
    ///
    /// - [`PadError::Same`] when `left` and `right` are the same pad.
    pub const fn new(left: Pad, right: Pad) -> Result<Self, PadError> {
        if left.0 == right.0 {
            Err(PadError::Same)
        } else {
            Ok(Self { left, right })
        }
    }

    /// The pad the left output drives.
    #[must_use]
    pub const fn left(self) -> Pad {
        self.left
    }

    /// The pad the right output drives.
    #[must_use]
    pub const fn right(self) -> Pad {
        self.right
    }
}

/// The pads the `VisionFive` 2 schematic routes to its headphone jack: GPIO33 left and GPIO34
/// right.
pub const VISIONFIVE_2_JACK: StereoPads = StereoPads {
    left: Pad(33),
    right: Pad(34),
};

/// **A divider the control word can hold**: 1 to [`MAXIMUM_DIVIDER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Divider(u32);

impl Divider {
    /// The divider `divider`.
    ///
    /// ```
    /// use jh7110_audio_output::converter::{Divider, DividerError};
    ///
    /// assert_eq!(Divider::new(513), Err(DividerError::AboveMaximum));
    /// ```
    ///
    /// # Errors
    ///
    /// - [`DividerError::Zero`] for a divider of 0.
    /// - [`DividerError::AboveMaximum`] for a divider past [`MAXIMUM_DIVIDER`].
    pub const fn new(divider: u32) -> Result<Self, DividerError> {
        if divider == 0 {
            Err(DividerError::Zero)
        } else if divider > MAXIMUM_DIVIDER {
            Err(DividerError::AboveMaximum)
        } else {
            Ok(Self(divider))
        }
    }

    /// The divider's number, from 1 to [`MAXIMUM_DIVIDER`].
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// **The control word that runs the converter at `divider`**: enabled, 8-bit width, the pulse
/// placed by `duty`, the divider, the top bit inverted, no shift.
///
/// [`DutyCycle::Center`] gives the word Linux's driver writes.
///
/// ```
/// use jh7110_audio_output::converter::{control_word, Divider, DutyCycle};
///
/// assert_eq!(control_word(Divider::new(1).unwrap(), DutyCycle::Center), 0x4009);
/// ```
#[must_use]
pub const fn control_word(divider: Divider, duty: DutyCycle) -> u32 {
    CONTROL_ENABLE
        | (duty as u32) << CONTROL_DUTY_CYCLE_SHIFT
        | (divider.0 - 1) << CONTROL_DIVIDER_SHIFT
        | CONTROL_INVERT_MOST_SIGNIFICANT_BIT
}

/// **The sample rate `core_hertz` gives at `divider`**, rounded to the nearest hertz (halves
/// round up), which is the rate the driver reports to its client. It does not overflow for any
/// `core_hertz`.
///
/// ```
/// use jh7110_audio_output::converter::{sample_rate_hertz, Divider};
///
/// assert_eq!(sample_rate_hertz(12_288_000, Divider::new(1).unwrap()), 48_000);
/// ```
#[must_use]
pub const fn sample_rate_hertz(core_hertz: u64, divider: Divider) -> u64 {
    let clocks = PERIOD_CLOCKS * divider.0 as u64;
    let quotient = core_hertz / clocks;
    let remainder = core_hertz % clocks;
    // Rounding half up, without the sum that would overflow near `u64::MAX`.
    if remainder >= clocks - clocks / 2 {
        quotient + 1
    } else {
        quotient
    }
}

/// **The divider whose rate is nearest `wanted_hertz`**, from 1 to [`MAXIMUM_DIVIDER`]; the lower
/// divider on a tie. A driver asked for a rate the clocks cannot give sets this one.
///
/// ```
/// use jh7110_audio_output::converter::{
///     control_word, core_clock_hertz, nearest_divider, sample_rate_hertz, DividerError, DutyCycle,
/// };
///
/// # fn main() -> Result<(), DividerError> {
/// let core = core_clock_hertz(1_188_000_000, 8, 12)?;
/// let divider = nearest_divider(core, 48_000);
/// assert_eq!(sample_rate_hertz(core, divider), 48_340);
/// assert_eq!(control_word(divider, DutyCycle::Center), 0x4009);
/// # Ok(())
/// # }
/// ```
#[must_use]
pub const fn nearest_divider(core_hertz: u64, wanted_hertz: u64) -> Divider {
    let mut best = Divider(1);
    let mut best_error = u64::MAX;
    let mut divider = 1;
    while divider <= MAXIMUM_DIVIDER {
        let rate = sample_rate_hertz(core_hertz, Divider(divider));
        let error = rate.abs_diff(wanted_hertz);
        if error < best_error {
            best = Divider(divider);
            best_error = error;
        }
        divider += 1;
    }
    best
}

/// **The core clock's rate**, from the rate of phase-locked loop (PLL) 2 and the two dividers between it and the
/// converter: `clk_audio_root` (system clock word `0x40`, the manual's table 2-66, divider 2 to 8)
/// and `clk_u0_pwmdac_core` (word `0x278`, table 2-208, divider 12 to 256). Each divider is the
/// word's bits 23:0.
///
/// ```
/// use jh7110_audio_output::converter::core_clock_hertz;
///
/// assert_eq!(core_clock_hertz(1_188_000_000, 8, 12), Ok(12_375_000));
/// ```
///
/// # Errors
///
/// - [`DividerError::Zero`] for a divider of 0.
pub const fn core_clock_hertz(
    phase_locked_loop_2_hertz: u64,
    audio_root_divider: u32,
    core_divider: u32,
) -> Result<u64, DividerError> {
    if audio_root_divider == 0 || core_divider == 0 {
        return Err(DividerError::Zero);
    }
    Ok(phase_locked_loop_2_hertz / audio_root_divider as u64 / core_divider as u64)
}

/// **One stereo frame as the port takes it**: `left` in bits 15:0 and `right` in 31:16, which is
/// how two interleaved signed 16-bit little-endian samples read as one little-endian word. Which
/// half the converter plays on the left is a bench question.
///
/// ```
/// use jh7110_audio_output::converter::stereo_word;
///
/// assert_eq!(stereo_word(1, -1), 0xffff_0001);
/// ```
#[must_use]
pub const fn stereo_word(left: i16, right: i16) -> u32 {
    (left as u16 as u32) | (right as u16 as u32) << 16
}

/// The output signal index of `u0_pwmdac_pwmdac_left_output`, the manual's GPIO output list
/// (table 2-41, which lists output signals as well as enables).
pub const LEFT_OUTPUT_SIGNAL: u32 = 28;
/// The output signal index of `u0_pwmdac_pwmdac_right_output`.
pub const RIGHT_OUTPUT_SIGNAL: u32 = 29;

/// The system pin mux's base, `0x1304_0000`, the `System IOMUX` row of the manual's memory map.
pub const PIN_MULTIPLEXER_BASE_PHYSICAL_ADDRESS: u64 = 0x1304_0000;

/// The first output-enable word, `FMUX 0`: each word holds four pads, one byte each, a six-bit
/// enable-signal index in the low bits of its byte. The manual's table 2-587 (`FMUX 8`, offset
/// `0x20`, GPIO32 to GPIO35) shows the layout. Index 0 drives the pad always, as the manual's
/// "Configuring for Output" example writes it.
#[doc(alias = "sys_iomux_gpo_doen_cfg")]
pub const PIN_OUTPUT_ENABLE_REGISTER: u32 = 0x00;

/// The first output-select word, `FMUX 16`: four pads a word, one byte each, a seven-bit output
/// signal index in the low bits of its byte. The manual's table 2-603 (`FMUX 24`, offset `0x60`,
/// GPIO32 to GPIO35) shows the layout.
#[doc(alias = "sys_iomux_gpo_dout_cfg")]
pub const PIN_OUTPUT_SELECT_REGISTER: u32 = 0x40;

/// One read-modify-write of a 32-bit pin-mux word: the word at `offset` keeps every bit outside
/// `mask` and takes `value` inside it. The other pads of the word belong to other devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldStore {
    // Byte offset in the pin-mux window.
    offset: u32,
    // The field's bits.
    mask: u32,
    // The field's new value, already shifted into place.
    value: u32,
}

impl FieldStore {
    /// Byte offset in the pin-mux window.
    #[must_use]
    pub const fn offset(self) -> u32 {
        self.offset
    }

    /// The field's bits.
    #[must_use]
    pub const fn mask(self) -> u32 {
        self.mask
    }

    /// The field's new value, already shifted into place.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.value
    }

    /// The word `old` with this store applied.
    ///
    /// ```
    /// use jh7110_audio_output::converter::{pin_routing, VISIONFIVE_2_JACK};
    ///
    /// let [left, ..] = pin_routing(VISIONFIVE_2_JACK);
    /// assert_eq!(left.apply(0), 28 << 8);
    /// ```
    #[must_use]
    pub const fn apply(self, old: u32) -> u32 {
        (old & !self.mask) | (self.value & self.mask)
    }
}

/// The store that selects `signal` as `pad`'s output.
const fn select(pad: Pad, signal: u32) -> FieldStore {
    let shift = (pad.0 % 4) * 8;
    FieldStore {
        offset: PIN_OUTPUT_SELECT_REGISTER + 4 * (pad.0 / 4),
        mask: 0x7f << shift,
        value: signal << shift,
    }
}

/// The store that drives `pad` always.
const fn drive(pad: Pad) -> FieldStore {
    let shift = (pad.0 % 4) * 8;
    FieldStore {
        offset: PIN_OUTPUT_ENABLE_REGISTER + 4 * (pad.0 / 4),
        mask: 0x3f << shift,
        value: 0,
    }
}

/// **The four stores that route the converter's outputs to `pads`**: each output's signal selected
/// first, then each pad driven, so a pad never drives the signal it held before.
///
/// For the `VisionFive` 2's jack, pass [`VISIONFIVE_2_JACK`].
///
/// ```
/// use jh7110_audio_output::converter::{pin_routing, VISIONFIVE_2_JACK};
///
/// assert_eq!(pin_routing(VISIONFIVE_2_JACK)[0].offset(), 0x60);
/// ```
#[must_use]
pub const fn pin_routing(pads: StereoPads) -> [FieldStore; 4] {
    [
        select(pads.left, LEFT_OUTPUT_SIGNAL),
        select(pads.right, RIGHT_OUTPUT_SIGNAL),
        drive(pads.left),
        drive(pads.right),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PLL2's rate under Linux's only preset, 1,188 megahertz.
    const PHASE_LOCKED_LOOP_2_HERTZ: u64 = 1_188_000_000;

    /// The divider `number`, which the test knows to be in range.
    fn divider(number: u32) -> Divider {
        Divider::new(number).unwrap()
    }

    #[test]
    fn control_word_sets_each_field() {
        let word = control_word(divider(1), DutyCycle::Center);
        assert_eq!(word & CONTROL_ENABLE, CONTROL_ENABLE);
        assert_eq!(word & CONTROL_TEN_BIT_WIDTH, 0);
        assert_eq!((word >> CONTROL_DUTY_CYCLE_SHIFT) & 0b11, 2);
        assert_eq!((word >> CONTROL_DIVIDER_SHIFT) & 0x1ff, 0);
        assert_eq!(word & CONTROL_DATA_CHANGE, 0);
        assert_ne!(word & CONTROL_INVERT_MOST_SIGNIFICANT_BIT, 0);
        assert_eq!((word >> CONTROL_LEFT_SHIFT_SHIFT) & 0b111, 0);
        assert_eq!(word, 0x4009);
        assert_eq!(
            (control_word(divider(MAXIMUM_DIVIDER), DutyCycle::Center) >> CONTROL_DIVIDER_SHIFT)
                & 0x1ff,
            0x1ff
        );
    }

    #[test]
    fn a_divider_is_one_to_the_maximum() {
        assert_eq!(Divider::new(0), Err(DividerError::Zero));
        assert_eq!(Divider::new(1).map(Divider::get), Ok(1));
        assert_eq!(Divider::new(512).map(Divider::get), Ok(512));
        assert_eq!(Divider::new(513), Err(DividerError::AboveMaximum));
        assert_eq!(Divider::new(u32::MAX), Err(DividerError::AboveMaximum));
    }

    #[test]
    fn control_word_places_the_duty_cycle() {
        assert_eq!(control_word(divider(1), DutyCycle::Left), 0x4001);
        assert_eq!(control_word(divider(1), DutyCycle::Right), 0x4005);
        assert_eq!(control_word(divider(1), DutyCycle::Center), 0x4009);
    }

    #[test]
    fn sample_rate_does_not_overflow() {
        assert_eq!(sample_rate_hertz(12_288_000, divider(1)), 48_000);
        assert_eq!(sample_rate_hertz(12_288_000, divider(512)), 94);
        assert_eq!(sample_rate_hertz(u64::MAX, divider(1)), u64::MAX / 256 + 1);
        assert_eq!(
            sample_rate_hertz(u64::MAX, divider(512)),
            u64::MAX / (256 * 512) + 1
        );
    }

    #[test]
    fn sample_rate_rounds_half_up_like_the_sum_formula() {
        for core in [
            0,
            1,
            127,
            128,
            129,
            255,
            256,
            12_288_000,
            12_375_000,
            1_188_000_000,
        ] {
            for number in [1, 2, 3, 4, 7, 100, 512] {
                let clocks = PERIOD_CLOCKS * u64::from(number);
                assert_eq!(
                    sample_rate_hertz(core, divider(number)),
                    (core + clocks / 2) / clocks,
                    "core {core} divider {number}"
                );
            }
        }
    }

    #[test]
    fn divider_errors_read_plainly() {
        assert_eq!(DividerError::Zero.to_string(), "the divider is 0");
        assert_eq!(
            DividerError::AboveMaximum.to_string(),
            "the divider is above 512"
        );
    }

    #[test]
    fn the_control_flags_are_distinct_single_bits() {
        let flags = [
            CONTROL_ENABLE,
            CONTROL_TEN_BIT_WIDTH,
            CONTROL_DATA_CHANGE,
            CONTROL_INVERT_MOST_SIGNIFICANT_BIT,
        ];
        assert!(flags.iter().all(|flag| flag.is_power_of_two()));
        assert_eq!(flags.iter().fold(0, |all, flag| all | flag).count_ones(), 4);
    }

    #[test]
    fn the_recorded_clocks_give_48_340_hertz() {
        // PLL2 at 1,188 megahertz, divided by 8 and 12, is 12.375 MHz; over 256 that is 48,339.84 Hz.
        let core = core_clock_hertz(PHASE_LOCKED_LOOP_2_HERTZ, 8, 12).unwrap();
        assert_eq!(core, 12_375_000);
        assert_eq!(nearest_divider(core, 48_000), divider(1));
        assert_eq!(sample_rate_hertz(core, divider(1)), 48_340);
        // Within 1 percent of 48 kHz.
        assert!(sample_rate_hertz(core, divider(1)).abs_diff(48_000) * 100 < 48_000);
    }

    #[test]
    fn the_divider_absorbs_a_faster_core_clock() {
        // The same PLL2 with the audio root left at its manual default of 2: four times the core
        // rate, so a divider of 4 gives the same sample rate.
        let core = core_clock_hertz(PHASE_LOCKED_LOOP_2_HERTZ, 2, 12).unwrap();
        assert_eq!(nearest_divider(core, 48_000), divider(4));
        assert_eq!(sample_rate_hertz(core, divider(4)), 48_340);
    }

    #[test]
    fn nearest_divider_is_nearest() {
        for wanted in [8_000, 11_025, 22_050, 44_100, 48_000, 96_000, 192_000] {
            let core = 12_288_000;
            let chosen = nearest_divider(core, wanted);
            let error = sample_rate_hertz(core, chosen).abs_diff(wanted);
            for number in 1..=MAXIMUM_DIVIDER {
                assert!(sample_rate_hertz(core, divider(number)).abs_diff(wanted) >= error);
            }
        }
        assert_eq!(nearest_divider(12_288_000, 48_000), divider(1));
        // 36,255 Hz lies halfway between dividers 1 (48,340 Hz) and 2 (24,170 Hz): the lower wins.
        assert_eq!(nearest_divider(12_375_000, 36_255), divider(1));
    }

    #[test]
    fn a_clock_divider_of_zero_is_refused() {
        assert_eq!(core_clock_hertz(1, 0, 12), Err(DividerError::Zero));
        assert_eq!(core_clock_hertz(1, 8, 0), Err(DividerError::Zero));
        assert_eq!(
            core_clock_hertz(PHASE_LOCKED_LOOP_2_HERTZ, 8, 12),
            Ok(12_375_000)
        );
    }

    #[test]
    fn the_value_types_are_ordered_and_hash() {
        fn ordered_and_hash<T: Copy + Ord + core::hash::Hash>() {}
        fn hash<T: Copy + core::hash::Hash>() {}
        ordered_and_hash::<Divider>();
        ordered_and_hash::<DutyCycle>();
        ordered_and_hash::<Pad>();
        hash::<StereoPads>();
        hash::<FieldStore>();
    }

    #[test]
    fn stereo_word_puts_left_low() {
        assert_eq!(stereo_word(1, -1), 0xffff_0001);
        assert_eq!(stereo_word(0, 0), 0);
        assert_eq!(stereo_word(i16::MIN, i16::MAX), 0x7fff_8000);
    }

    #[test]
    fn the_jack_routing_touches_only_its_two_pads() {
        assert_eq!(VISIONFIVE_2_JACK.left().number(), 33);
        assert_eq!(VISIONFIVE_2_JACK.right().number(), 34);
        let [left, right, left_enable, right_enable] = pin_routing(VISIONFIVE_2_JACK);
        // The manual's table 2-603: GPIO33 is bits 14:8 and GPIO34 bits 22:16 of FMUX 24 at 0x60.
        assert_eq!(
            (left.offset(), left.mask(), left.value()),
            (0x60, 0x7f00, 28 << 8)
        );
        assert_eq!(
            (right.offset(), right.mask(), right.value()),
            (0x60, 0x7f_0000, 29 << 16)
        );
        // Table 2-587: bits 13:8 and 21:16 of FMUX 8 at 0x20.
        assert_eq!((left_enable.offset(), left_enable.mask()), (0x20, 0x3f00));
        assert_eq!(
            (right_enable.offset(), right_enable.mask()),
            (0x20, 0x3f_0000)
        );
        // The manual's reset value of FMUX 24 keeps its GPIO35 byte.
        let word = right.apply(left.apply(0x0d00_0000));
        assert_eq!(word, 0x0d1d_1c00);
        assert_eq!(right_enable.apply(left_enable.apply(u32::MAX)), 0xffc0_c0ff);
    }

    #[test]
    fn pad_refuses_a_number_past_the_last() {
        assert_eq!(Pad::new(0).map(Pad::number), Ok(0));
        assert_eq!(Pad::new(LAST_PAD).map(Pad::number), Ok(63));
        assert_eq!(Pad::new(LAST_PAD + 1), Err(PadError::PastLast));
        assert_eq!(Pad::new(u32::MAX), Err(PadError::PastLast));
        assert_eq!(PadError::PastLast.to_string(), "the pad is past GPIO63");
    }

    #[test]
    fn stereo_pads_refuse_one_pad_twice() {
        let p = Pad::new(33).unwrap();
        assert_eq!(StereoPads::new(p, p), Err(PadError::Same));
        assert_eq!(
            StereoPads::new(VISIONFIVE_2_JACK.left(), VISIONFIVE_2_JACK.right()),
            Ok(VISIONFIVE_2_JACK)
        );
        let swapped = StereoPads::new(VISIONFIVE_2_JACK.right(), VISIONFIVE_2_JACK.left()).unwrap();
        assert_eq!(swapped.left().number(), 34);
        assert_eq!(
            PadError::Same.to_string(),
            "the left and right pads are the same pad"
        );
    }

    #[test]
    fn routing_at_the_first_and_last_pads_stays_in_the_window() {
        let pads = StereoPads::new(Pad::new(0).unwrap(), Pad::new(LAST_PAD).unwrap()).unwrap();
        let stores = pin_routing(pads);
        let triples = stores.map(|store| (store.offset(), store.mask(), store.value()));
        assert_eq!(
            triples,
            [
                (0x40, 0x7f, 28),
                (0x7c, 0x7f00_0000, 29 << 24),
                (0x00, 0x3f, 0),
                (0x3c, 0x3f00_0000, 0),
            ]
        );
    }
}
