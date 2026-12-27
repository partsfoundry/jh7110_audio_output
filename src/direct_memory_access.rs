//! **The part of the DMA engine the driver uses**: one channel walking a looping chain of
//! descriptors, one per block of the ring, each moving the block's frames to the converter's
//! sample port one 32-bit frame at a time, paced by the converter's handshake.
//!
//! The engine is a Synopsys `DesignWare AXI DMA` controller (`snps,axi-dma-1.01a` in Linux's
//! `jh7110.dtsi`, which binds `starfive,jh7110-axi-dma`), at `0x1605_0000`. The manual names it
//! (`DW_DMAC`) and gives its clocks and resets but not its registers. The offsets, fields and
//! descriptor layout here follow Zephyr's `drivers/dma/dma_dw_axi.c` (Apache-2.0, commit
//! `ea54424bc5f4`), whose channel configuration word has the layout Linux calls `CFG2` and uses
//! for the JH7110 (`use_cfg2`), a fact read in Linux's `dw-axi-dmac-platform.c`. Zephyr defines no
//! address-increment bits; their positions are facts from Linux's `dw-axi-dmac.h`.

use crate::converter;

/// The engine's base, `0x1605_0000`: the `DW_DMAC` row of the manual's system memory map, 64 KiB.
pub const BASE_PHYSICAL_ADDRESS: u64 = 0x1605_0000;

/// The binding Linux's `jh7110.dtsi` gives the engine, next to `snps,axi-dma-1.01a`.
pub const COMPATIBLE: &[u8] = b"starfive,jh7110-axi-dma";

/// The engine's channel count, the `dma-channels` property of Linux's `jh7110.dtsi`.
pub const CHANNELS: u32 = 4;

/// One of the engine's channels: a number below [`CHANNELS`].
///
/// Every register offset and enable word is computed from one, so a number past the engine's
/// four channels cannot shift out of range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Channel(u32);

impl Channel {
    /// The channel numbered `index`.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{Channel, ChannelError};
    ///
    /// assert_eq!(Channel::new(3).map(Channel::index), Ok(3));
    /// assert_eq!(Channel::new(4), Err(ChannelError::PastChannels));
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ChannelError::PastChannels`] for an `index` of [`CHANNELS`] or more.
    pub const fn new(index: u32) -> Result<Self, ChannelError> {
        if index < CHANNELS {
            Ok(Self(index))
        } else {
            Err(ChannelError::PastChannels)
        }
    }

    /// The channel's number, below [`CHANNELS`].
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0
    }
}

/// Why a number is not a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChannelError {
    /// The number is [`CHANNELS`] or more.
    PastChannels,
}

impl core::fmt::Display for ChannelError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::PastChannels => {
                write!(f, "the engine's channels are numbered below {CHANNELS}")
            }
        }
    }
}

impl core::error::Error for ChannelError {}

/// The channel a driver with the engine to itself can pass to [`LoopingChain::start`] and
/// [`LoopingChain::stop`]. Such a driver can use any channel; channel 0 is the one every source's
/// examples use.
pub const CHANNEL: Channel = Channel(0);

/// The most items one descriptor moves: the `snps,block-size` property of Linux's `jh7110.dtsi`,
/// tighter than the 22-bit field Zephyr's `BLOCK_TS_MASK` allows.
pub const MAXIMUM_BLOCK_ITEMS: u32 = 65_536;

/// **The global configuration register**, offset `0x10`, Zephyr's `DMA_DW_AXI_CFGREG`.
#[doc(alias = "DMA_DW_AXI_CFGREG")]
pub const CONFIGURATION_REGISTER: u32 = 0x10;
/// Bit 0 of [`CONFIGURATION_REGISTER`]: the engine runs. Zephyr's `DMA_DW_AXI_CFG_EN`.
#[doc(alias = "DMA_DW_AXI_CFG_EN")]
pub const CONFIGURATION_ENABLE: u64 = 1;
/// Bit 1 of [`CONFIGURATION_REGISTER`]: the engine raises interrupts. Zephyr's `DMA_DW_AXI_CFG_INT_EN`.
#[doc(alias = "DMA_DW_AXI_CFG_INT_EN")]
pub const CONFIGURATION_INTERRUPT_ENABLE: u64 = 1 << 1;

/// **The channel enable register**, offset `0x18`, Zephyr's `DMA_DW_AXI_CHENREG`. Bit `n` enables
/// channel `n`; a store changes bit `n` only if bit `8 + n`, its write enable, is set too.
#[doc(alias = "DMA_DW_AXI_CHENREG")]
pub const CHANNEL_ENABLE_REGISTER: u32 = 0x18;

/// **The engine's reset register**, offset `0x58`, Zephyr's `DMA_DW_AXI_RESETREG`.
#[doc(alias = "DMA_DW_AXI_RESETREG")]
pub const RESET_REGISTER: u32 = 0x58;

/// The value for [`CHANNEL_ENABLE_REGISTER`] that enables `channel`: its bit and its write-enable bit.
/// Zephyr's `CH_EN`.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_enable, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_enable(channel), 0x202);
/// ```
#[doc(alias = "CH_EN")]
#[must_use]
pub const fn channel_enable(channel: Channel) -> u64 {
    (1 << (8 + channel.0)) | (1 << channel.0)
}

/// The value for [`CHANNEL_ENABLE_REGISTER`] that disables `channel`: its write-enable bit alone.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_disable, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_disable(channel), 0x200);
/// ```
#[must_use]
pub const fn channel_disable(channel: Channel) -> u64 {
    1 << (8 + channel.0)
}

/// **Whether `channel` still runs**, from a read of [`CHANNEL_ENABLE_REGISTER`]: its enable bit, which the
/// engine clears once a disabled channel has finished its last burst and gone idle. Linux's
/// `dma_chan_terminate_all` polls the same bit (`BIT(chan->id) << DMAC_CHAN_EN_SHIFT`, shift 0)
/// after its disable store.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_is_enabled, Channel, CHANNEL};
///
/// let channel = Channel::new(1).unwrap();
/// assert!(channel_is_enabled(0x101, CHANNEL));
/// assert!(!channel_is_enabled(0x101, channel));
/// ```
#[must_use]
pub const fn channel_is_enabled(channel_enable_word: u64, channel: Channel) -> bool {
    channel_enable_word & (1 << channel.0) != 0
}

/// **How long a halt waits for the channel to go idle**, in microseconds: the 50,000 Linux's
/// `dma_chan_terminate_all` gives `readl_poll_timeout_atomic` before it warns that the channel
/// failed to stop.
pub const IDLE_WAIT_MICROSECONDS: u64 = 50_000;

/// The first channel's registers start at `0x100`, and each channel's at `0x100` past the one
/// before. Zephyr's `DMA_DW_AXI_CHAN_OFFSET`.
const fn channel_register(channel: Channel, offset: u32) -> u32 {
    0x100 + 0x100 * channel.0 + offset
}

/// **`channel`'s source address register**, Linux's `CH_SAR` at channel offset `0x000`: the
/// register's offset; the register holds the address the engine reads its next item from, which
/// moves through a block as the engine reads it.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_source_address_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_source_address_register(channel), 0x200);
/// ```
#[doc(alias = "CH_SAR")]
#[must_use]
pub const fn channel_source_address_register(channel: Channel) -> u32 {
    channel_register(channel, 0x000)
}

/// **`channel`'s configuration word**, Zephyr's `DMA_DW_AXI_CH_CFG`, 64 bits.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_configuration_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_configuration_register(channel), 0x220);
/// ```
#[doc(alias = "DMA_DW_AXI_CH_CFG")]
#[must_use]
pub const fn channel_configuration_register(channel: Channel) -> u32 {
    channel_register(channel, 0x20)
}

/// **`channel`'s link pointer**, Zephyr's `DMA_DW_AXI_CH_LLP`: where the engine fetches the next
/// descriptor from.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_link_pointer_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_link_pointer_register(channel), 0x228);
/// ```
#[doc(alias = "DMA_DW_AXI_CH_LLP")]
#[must_use]
pub const fn channel_link_pointer_register(channel: Channel) -> u32 {
    channel_register(channel, 0x28)
}

/// **`channel`'s interrupt status enable**, Zephyr's `DMA_DW_AXI_CH_INTSTATUS_ENABLEREG`: which
/// events the status register records.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_interrupt_status_enable_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_interrupt_status_enable_register(channel), 0x280);
/// ```
#[doc(alias = "DMA_DW_AXI_CH_INTSTATUS_ENABLEREG")]
#[must_use]
pub const fn channel_interrupt_status_enable_register(channel: Channel) -> u32 {
    channel_register(channel, 0x80)
}

/// **`channel`'s interrupt status**, Zephyr's `DMA_DW_AXI_CH_INTSTATUS`.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_interrupt_status_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_interrupt_status_register(channel), 0x288);
/// ```
#[doc(alias = "DMA_DW_AXI_CH_INTSTATUS")]
#[must_use]
pub const fn channel_interrupt_status_register(channel: Channel) -> u32 {
    channel_register(channel, 0x88)
}

/// **`channel`'s interrupt signal enable**, Zephyr's `DMA_DW_AXI_CH_INTSIGNAL_ENABLEREG`: which
/// recorded events raise the interrupt line.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_interrupt_signal_enable_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_interrupt_signal_enable_register(channel), 0x290);
/// ```
#[doc(alias = "DMA_DW_AXI_CH_INTSIGNAL_ENABLEREG")]
#[must_use]
pub const fn channel_interrupt_signal_enable_register(channel: Channel) -> u32 {
    channel_register(channel, 0x90)
}

/// **`channel`'s interrupt clear**, Zephyr's `DMA_DW_AXI_CH_INTCLEARREG`: a set bit clears that
/// status bit.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::{channel_interrupt_clear_register, Channel};
///
/// let channel = Channel::new(1).unwrap();
/// assert_eq!(channel_interrupt_clear_register(channel), 0x298);
/// ```
#[doc(alias = "DMA_DW_AXI_CH_INTCLEARREG")]
#[must_use]
pub const fn channel_interrupt_clear_register(channel: Channel) -> u32 {
    channel_register(channel, 0x98)
}

/// Interrupt bit 0: a block finished. Zephyr's `DMA_DW_AXI_IRQ_BLOCK_TFR`.
#[doc(alias = "DMA_DW_AXI_IRQ_BLOCK_TFR")]
pub const INTERRUPT_BLOCK_DONE: u64 = 1;

/// Every error interrupt bit, 14:5 and 21:16. Zephyr's `DMA_DW_AXI_IRQ_ALL_ERR`.
#[doc(alias = "DMA_DW_AXI_IRQ_ALL_ERR")]
pub const INTERRUPT_ERROR_MASK: u64 = (0x3ff << 5) | (0x3f << 16);

/// Bits 1:0 and 3:2 of the channel configuration word, source and destination multi-block type;
/// 3 is a linked list of descriptors. Zephyr's `MULTI_BLK_LLI`.
const CONFIGURATION_LINKED_LIST: u64 = 3 | 3 << 2;
/// Bits 16:11: the destination's handshake. Zephyr's `DMA_DW_AXI_CFG_DST_PER`.
const CONFIGURATION_DESTINATION_HANDSHAKE_SHIFT: u32 = 11;
/// Bits 34:32: transfer type and flow controller; 1 is memory to peripheral with the engine
/// counting. Zephyr's `M2P_DMAC`. Bit 36, the destination's handshake select, stays 0: hardware.
const CONFIGURATION_MEMORY_TO_PERIPHERAL: u64 = 1 << 32;

/// **The channel configuration word for playback**: a linked list of descriptors, memory to the
/// converter with the engine counting, the converter's hardware handshake, priority 0.
#[must_use]
pub const fn playback_configuration() -> u64 {
    CONFIGURATION_LINKED_LIST
        | (converter::DIRECT_MEMORY_ACCESS_HANDSHAKE as u64)
            << CONFIGURATION_DESTINATION_HANDSHAKE_SHIFT
        | CONFIGURATION_MEMORY_TO_PERIPHERAL
}

/// Descriptor control bit 6: the destination address stays fixed. Linux's `CH_CTL_L_DST_INC`
/// with its value `DWAXIDMAC_CH_CTL_L_NOINC`; bit 4, the source's, stays 0, which increments.
const CONTROL_DESTINATION_FIXED: u64 = 1 << 6;
/// Bits 10:8 and 13:11, source and destination item width; 2 is 32 bits.
const CONTROL_WIDTH_32_BITS: u64 = 2 << 8 | 2 << 11;
/// Bits 17:14 and 21:18, source and destination burst length; 3 is 16 items, the
/// `snps,axi-max-burst-len` of Linux's `jh7110.dtsi` and the `maxburst` Linux's converter driver
/// asks for. Zephyr's `DMA_DW_AXI_GET_MSIZE`.
const CONTROL_BURST_16_ITEMS: u64 = 3 << 14 | 3 << 18;
/// Bit 58: interrupt when this block finishes. Zephyr's `DMA_DW_AXI_CTL_IOC_BLK_TFR`.
const CONTROL_INTERRUPT_ON_BLOCK: u64 = 1 << 58;

/// Bit 63 of a descriptor's control word: the descriptor holds a block to move. The engine clears
/// it in memory when it finishes the block, and the driver sets it again before the chain comes
/// round. Zephyr's `DMA_DW_AXI_CTL_LLI_VALID`.
#[doc(alias = "DMA_DW_AXI_CTL_LLI_VALID")]
pub const CONTROL_DESCRIPTOR_VALID: u64 = 1 << 63;

/// The control word of every playback descriptor: 32-bit items from incrementing memory to the
/// fixed port, in bursts of 16, an interrupt per block, valid, and never last, since the chain
/// loops.
pub const PLAYBACK_CONTROL: u64 = CONTROL_DESTINATION_FIXED
    | CONTROL_WIDTH_32_BITS
    | CONTROL_BURST_16_ITEMS
    | CONTROL_INTERRUPT_ON_BLOCK
    | CONTROL_DESCRIPTOR_VALID;

/// A descriptor's size and alignment in bytes. Zephyr's `struct dma_lli`, `__aligned(64)`.
pub const DESCRIPTOR_BYTES: u64 = 64;

/// Offset in a descriptor of its control word, the word the driver rewrites to make a played
/// descriptor valid again.
pub const DESCRIPTOR_CONTROL_OFFSET_BYTES: u64 = 32;

/// **One descriptor, as eight little-endian 64-bit words**: source, destination, items minus one,
/// next descriptor, control, and three words the engine writes back. Zephyr's `struct dma_lli`.
///
/// Only [`LoopingChain::descriptor`] builds one, so its fields are those of a chain
/// [`LoopingChain::new`] accepted: items from 1 to [`MAXIMUM_BLOCK_ITEMS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Descriptor {
    // Physical address of the block's first frame.
    source: u64,
    // Physical address the frames go to.
    destination: u64,
    // Items in the block, from 1 to `MAXIMUM_BLOCK_ITEMS`.
    items: u32,
    // Physical address of the next descriptor.
    next: u64,
    // The control word.
    control: u64,
}

impl Descriptor {
    /// The descriptor as the engine reads it. The engine counts items from 0, so the count word
    /// holds one less than the block's items.
    #[must_use]
    pub const fn words(&self) -> [u64; 8] {
        [
            self.source,
            self.destination,
            (self.items - 1) as u64,
            self.next,
            self.control,
            0,
            0,
            0,
        ]
    }
}

/// **Whether `length` bytes at `physical_address` lie wholly inside the region** of `size` bytes
/// at `base`: `base <= physical_address` and `physical_address + length <= base + size`. A range
/// or a region whose end wraps `u64` is refused, so a wrapping region can only over-refuse, the
/// safe direction. Total: it never panics. The `an_accepted_range_lies_inside_the_region` proof
/// covers every input.
pub(crate) const fn region_contains(
    base: u64,
    size: u64,
    physical_address: u64,
    length: u64,
) -> bool {
    match (physical_address.checked_add(length), base.checked_add(size)) {
        (Some(end), Some(limit)) => physical_address >= base && end <= limit,
        _ => false,
    }
}

/// Why a chain cannot be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChainError {
    /// Fewer than two blocks: the engine would replay the block the driver is refilling.
    TooFewBlocks,
    /// A block of no frames.
    ZeroBlockFrames,
    /// A block of more frames than [`MAXIMUM_BLOCK_ITEMS`].
    TooManyBlockFrames,
    /// The descriptors are not 64-byte aligned.
    DescriptorsNotAligned,
    /// The ring is not 4-byte aligned.
    RingNotAligned,
    /// The descriptors leave the DMA region.
    DescriptorsOutsideRegion,
    /// The ring leaves the DMA region.
    RingOutsideRegion,
    /// The descriptors and the ring overlap.
    Overlap,
    /// [`ChainLayout`]'s `region_base_physical_address` is unset.
    MissingRegionBase,
    /// [`ChainLayout`]'s `region_size_bytes` is unset.
    MissingRegionSize,
    /// [`ChainLayout`]'s `descriptors_physical_address` is unset.
    MissingDescriptors,
    /// [`ChainLayout`]'s `ring_physical_address` is unset.
    MissingRing,
    /// [`ChainLayout`]'s `block_frames` is unset.
    MissingBlockFrames,
    /// [`ChainLayout`]'s `blocks` is unset.
    MissingBlocks,
}

impl core::fmt::Display for ChainError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::TooFewBlocks => "a looping chain needs at least 2 blocks",
            Self::ZeroBlockFrames => "a block holds no frames",
            Self::TooManyBlockFrames => "a block holds more frames than one descriptor moves",
            Self::DescriptorsNotAligned => "the descriptors are not 64-byte aligned",
            Self::RingNotAligned => "the ring is not 4-byte aligned",
            Self::DescriptorsOutsideRegion => "the descriptors leave the region",
            Self::RingOutsideRegion => "the ring leaves the region",
            Self::Overlap => "the descriptors and the ring overlap",
            Self::MissingRegionBase => "the layout has no region base",
            Self::MissingRegionSize => "the layout has no region size",
            Self::MissingDescriptors => "the layout has no descriptor address",
            Self::MissingRing => "the layout has no ring address",
            Self::MissingBlockFrames => "the layout has no block length",
            Self::MissingBlocks => "the layout has no block count",
        })
    }
}

impl core::error::Error for ChainError {}

/// **Where a chain goes**: the DMA region, the descriptors and the ring inside it, and the ring's
/// shape. Each field starts unset, and [`LoopingChain::new`] refuses a layout with one unset.
///
/// ```
/// use jh7110_audio_output::direct_memory_access::ChainLayout;
///
/// let region = 0x8000_0000;
/// let layout = ChainLayout::new()
///     .with_region_base_physical_address(region)
///     .with_region_size_bytes(0x1_0000)
///     .with_descriptors_physical_address(region)
///     .with_ring_physical_address(region + 0x1000)
///     .with_block_frames(960)
///     .with_blocks(8);
/// assert_eq!(layout.blocks(), Some(8));
/// assert_eq!(ChainLayout::new().blocks(), None);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ChainLayout {
    region_base_physical_address: Option<u64>,
    region_size_bytes: Option<u64>,
    descriptors_physical_address: Option<u64>,
    ring_physical_address: Option<u64>,
    block_frames: Option<u32>,
    blocks: Option<u32>,
}

impl ChainLayout {
    /// A layout with every field unset.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            region_base_physical_address: None,
            region_size_bytes: None,
            descriptors_physical_address: None,
            ring_physical_address: None,
            block_frames: None,
            blocks: None,
        }
    }

    /// The layout with `region_base_physical_address` set.
    #[must_use]
    pub const fn with_region_base_physical_address(
        mut self,
        region_base_physical_address: u64,
    ) -> Self {
        self.region_base_physical_address = Some(region_base_physical_address);
        self
    }

    /// The layout with `region_size_bytes` set.
    #[must_use]
    pub const fn with_region_size_bytes(mut self, region_size_bytes: u64) -> Self {
        self.region_size_bytes = Some(region_size_bytes);
        self
    }

    /// The layout with `descriptors_physical_address` set.
    #[must_use]
    pub const fn with_descriptors_physical_address(
        mut self,
        descriptors_physical_address: u64,
    ) -> Self {
        self.descriptors_physical_address = Some(descriptors_physical_address);
        self
    }

    /// The layout with `ring_physical_address` set.
    #[must_use]
    pub const fn with_ring_physical_address(mut self, ring_physical_address: u64) -> Self {
        self.ring_physical_address = Some(ring_physical_address);
        self
    }

    /// The layout with `block_frames` set.
    #[must_use]
    pub const fn with_block_frames(mut self, block_frames: u32) -> Self {
        self.block_frames = Some(block_frames);
        self
    }

    /// The layout with `blocks` set.
    #[must_use]
    pub const fn with_blocks(mut self, blocks: u32) -> Self {
        self.blocks = Some(blocks);
        self
    }

    /// The physical address where the DMA region starts; `None` while it is unset.
    #[must_use]
    pub const fn region_base_physical_address(&self) -> Option<u64> {
        self.region_base_physical_address
    }

    /// The DMA region's size in bytes; `None` while it is unset.
    #[must_use]
    pub const fn region_size_bytes(&self) -> Option<u64> {
        self.region_size_bytes
    }

    /// The physical address of the first descriptor; `None` while it is unset.
    #[must_use]
    pub const fn descriptors_physical_address(&self) -> Option<u64> {
        self.descriptors_physical_address
    }

    /// The physical address of the ring's first frame; `None` while it is unset.
    #[must_use]
    pub const fn ring_physical_address(&self) -> Option<u64> {
        self.ring_physical_address
    }

    /// The 32-bit frames in each block; `None` while it is unset.
    #[must_use]
    pub const fn block_frames(&self) -> Option<u32> {
        self.block_frames
    }

    /// The blocks in the ring; `None` while it is unset.
    #[must_use]
    pub const fn blocks(&self) -> Option<u32> {
        self.blocks
    }
}

/// **The looping chain**: `blocks` descriptors at `descriptors_physical_address`, descriptor `i`
/// moving block `i` of the ring at `ring_physical_address` to the converter's sample port and
/// linking to descriptor `i + 1`, the last linking to the first. Every source and descriptor address it hands the engine lies in the
/// DMA region it was built for, which is how the driver keeps its DMA reads inside its own region;
/// the one destination is the converter's sample port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LoopingChain {
    descriptors: u64,
    ring: u64,
    block_frames: u32,
    blocks: u32,
}

impl LoopingChain {
    /// The chain over the ring `layout` describes, with its descriptors, both in its DMA region.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{ChainError, ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// assert!(LoopingChain::new(layout).is_ok());
    /// assert_eq!(
    ///     LoopingChain::new(ChainLayout::new()),
    ///     Err(ChainError::MissingRegionBase),
    /// );
    /// ```
    ///
    /// # Errors
    ///
    /// [`ChainError`] names the first rule the layout breaks, the six unset fields first, in the
    /// order of their variants:
    ///
    /// - [`ChainError::MissingRegionBase`] for a layout with no `region_base_physical_address`.
    /// - [`ChainError::MissingRegionSize`] for a layout with no `region_size_bytes`.
    /// - [`ChainError::MissingDescriptors`] for a layout with no `descriptors_physical_address`.
    /// - [`ChainError::MissingRing`] for a layout with no `ring_physical_address`.
    /// - [`ChainError::MissingBlockFrames`] for a layout with no `block_frames`.
    /// - [`ChainError::MissingBlocks`] for a layout with no `blocks`.
    /// - [`ChainError::TooFewBlocks`] for fewer than two blocks.
    /// - [`ChainError::ZeroBlockFrames`] for a block of no frames.
    /// - [`ChainError::TooManyBlockFrames`] for a block past [`MAXIMUM_BLOCK_ITEMS`].
    /// - [`ChainError::DescriptorsNotAligned`] for descriptors off a 64-byte boundary.
    /// - [`ChainError::RingNotAligned`] for a ring off a 4-byte boundary.
    /// - [`ChainError::DescriptorsOutsideRegion`] for descriptors that leave the region.
    /// - [`ChainError::RingOutsideRegion`] for a ring that leaves the region.
    /// - [`ChainError::Overlap`] for descriptors and a ring that overlap.
    pub fn new(layout: ChainLayout) -> Result<Self, ChainError> {
        let Some(region_base) = layout.region_base_physical_address else {
            return Err(ChainError::MissingRegionBase);
        };
        let Some(region_size) = layout.region_size_bytes else {
            return Err(ChainError::MissingRegionSize);
        };
        let Some(descriptors) = layout.descriptors_physical_address else {
            return Err(ChainError::MissingDescriptors);
        };
        let Some(ring) = layout.ring_physical_address else {
            return Err(ChainError::MissingRing);
        };
        let Some(block_frames) = layout.block_frames else {
            return Err(ChainError::MissingBlockFrames);
        };
        let Some(blocks) = layout.blocks else {
            return Err(ChainError::MissingBlocks);
        };
        if blocks < 2 {
            return Err(ChainError::TooFewBlocks);
        }
        if block_frames == 0 {
            return Err(ChainError::ZeroBlockFrames);
        }
        if block_frames > MAXIMUM_BLOCK_ITEMS {
            return Err(ChainError::TooManyBlockFrames);
        }
        if !descriptors.is_multiple_of(DESCRIPTOR_BYTES) {
            return Err(ChainError::DescriptorsNotAligned);
        }
        if !ring.is_multiple_of(4) {
            return Err(ChainError::RingNotAligned);
        }
        let descriptor_bytes = u64::from(blocks) * DESCRIPTOR_BYTES;
        let ring_bytes = u64::from(blocks) * u64::from(block_frames) * 4;
        let apart = descriptors
            .checked_add(descriptor_bytes)
            .is_some_and(|end| end <= ring)
            || ring
                .checked_add(ring_bytes)
                .is_some_and(|end| end <= descriptors);
        if !region_contains(region_base, region_size, descriptors, descriptor_bytes) {
            return Err(ChainError::DescriptorsOutsideRegion);
        }
        if !region_contains(region_base, region_size, ring, ring_bytes) {
            return Err(ChainError::RingOutsideRegion);
        }
        if !apart {
            return Err(ChainError::Overlap);
        }
        Ok(Self {
            descriptors,
            ring,
            block_frames,
            blocks,
        })
    }

    /// The physical address of descriptor `index`, which the driver also stores in the
    /// channel's link pointer to start at block 0; `None` for an index past the ring, as
    /// `slice::get` refuses one.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// assert_eq!(chain.descriptor_physical_address(1), Some(region + 64));
    /// assert_eq!(chain.descriptor_physical_address(8), None);
    /// ```
    #[must_use]
    pub const fn descriptor_physical_address(&self, index: u32) -> Option<u64> {
        if index < self.blocks {
            Some(self.descriptor_physical_address_at(index))
        } else {
            None
        }
    }

    /// The physical address of block `index`'s first frame; `None` for an index past the ring.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// assert_eq!(chain.block_physical_address(1), Some(region + 0x1000 + 960 * 4));
    /// assert_eq!(chain.block_physical_address(8), None);
    /// ```
    #[must_use]
    pub const fn block_physical_address(&self, index: u32) -> Option<u64> {
        if index < self.blocks {
            Some(self.block_physical_address_at(index))
        } else {
            None
        }
    }

    /// The address of descriptor `index`, already below `blocks`.
    const fn descriptor_physical_address_at(&self, index: u32) -> u64 {
        self.descriptors + index as u64 * DESCRIPTOR_BYTES
    }

    /// The address of block `index`'s first frame, already below `blocks`.
    const fn block_physical_address_at(&self, index: u32) -> u64 {
        self.ring + index as u64 * self.block_frames as u64 * 4
    }

    /// Descriptor `index`, valid, as the driver writes it before starting; `None` for an index
    /// past the ring. Descriptor `blocks - 1` links to descriptor 0.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// // The last descriptor links to the first.
    /// assert_eq!(chain.descriptor(7).unwrap().words()[3], region);
    /// ```
    #[must_use]
    pub const fn descriptor(&self, index: u32) -> Option<Descriptor> {
        if index >= self.blocks {
            return None;
        }
        let next = if index + 1 == self.blocks {
            0
        } else {
            index + 1
        };
        Some(Descriptor {
            source: self.block_physical_address_at(index),
            destination: converter::BASE_PHYSICAL_ADDRESS + converter::SAMPLE_PORT_REGISTER as u64,
            items: self.block_frames,
            next: self.descriptor_physical_address_at(next),
            control: PLAYBACK_CONTROL,
        })
    }

    /// **The block whose descriptor sits at `link_pointer`**, the value of the channel's link
    /// pointer, with its six low bits (the master select) ignored; `None` for an address outside
    /// the chain. Linux reads this register only with the channel stopped, at a block's interrupt,
    /// and takes it as the next descriptor's address, so mid-chain it may name the block after the
    /// one playing. A driver should not count from it; logged beside
    /// [`LoopingChain::block_in_flight`]'s reading, it lets a board run tell which reading holds.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// assert_eq!(chain.block_at(region), Some(0));
    /// assert_eq!(chain.block_at(region + 8 * 64), None);
    /// ```
    #[must_use]
    pub const fn block_at(&self, link_pointer: u64) -> Option<u32> {
        let physical_address = link_pointer & !(DESCRIPTOR_BYTES - 1);
        if physical_address < self.descriptors {
            return None;
        }
        let index = (physical_address - self.descriptors) / DESCRIPTOR_BYTES;
        if index < self.blocks as u64 {
            Some(index as u32)
        } else {
            None
        }
    }

    /// **The block the engine is reading**, from `source_physical_address`, the value of the
    /// channel's source address ([`channel_source_address_register`]); `None` for an address
    /// outside the ring.
    ///
    /// An address inside block `i` past its first frame is block `i`. An address on the boundary
    /// between two blocks is the earlier of them: the engine may have read the last frame of the
    /// earlier block without yet writing back its descriptor and fetching the next, so that block
    /// counts as finished only once the engine has read past the boundary. The ring's start is
    /// block 0, since the engine has fetched descriptor 0 and read nothing of it, and so the last
    /// block has finished, its descriptor written back before the fetch. The ring's end is the last
    /// block. A block's finish is so seen up to one poll late and never early.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// let ring = region + 0x1000;
    /// assert_eq!(chain.block_in_flight(ring + 4), Some(0));
    /// ```
    #[must_use]
    pub const fn block_in_flight(&self, source_physical_address: u64) -> Option<u32> {
        let block_bytes = self.block_frames as u64 * 4;
        let ring_bytes = self.blocks as u64 * block_bytes;
        if source_physical_address < self.ring || source_physical_address > self.ring + ring_bytes {
            return None;
        }
        let offset = source_physical_address - self.ring;
        if offset == 0 {
            return Some(0);
        }
        Some(((offset - 1) / block_bytes) as u32)
    }

    /// The stores that start the engine at block 0 on `channel`, in order: the engine on, the
    /// channel's configuration, its link pointer, the block and error interrupts recorded and
    /// signaled, then the channel enabled. Each is a byte offset from [`BASE_PHYSICAL_ADDRESS`]
    /// and a 64-bit value. The descriptors must already be in memory.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{CHANNEL, CHANNEL_ENABLE_REGISTER, ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// assert_eq!(chain.start(CHANNEL)[5], (CHANNEL_ENABLE_REGISTER, 0x101));
    /// ```
    #[must_use]
    pub const fn start(&self, channel: Channel) -> [(u32, u64); 6] {
        let interrupts = INTERRUPT_BLOCK_DONE | INTERRUPT_ERROR_MASK;
        [
            (
                CONFIGURATION_REGISTER,
                CONFIGURATION_ENABLE | CONFIGURATION_INTERRUPT_ENABLE,
            ),
            (
                channel_configuration_register(channel),
                playback_configuration(),
            ),
            (
                channel_link_pointer_register(channel),
                self.descriptor_physical_address_at(0),
            ),
            (
                channel_interrupt_status_enable_register(channel),
                interrupts,
            ),
            (
                channel_interrupt_signal_enable_register(channel),
                interrupts,
            ),
            (CHANNEL_ENABLE_REGISTER, channel_enable(channel)),
        ]
    }

    /// The store that halts `channel`. The driver makes it once a block has finished since the
    /// client asked to stop, and then waits for [`channel_is_enabled`] to read
    /// false before it touches the ring or the descriptors.
    ///
    /// ```
    /// use jh7110_audio_output::direct_memory_access::{CHANNEL, CHANNEL_ENABLE_REGISTER, ChainLayout, LoopingChain};
    ///
    /// let region = 0x8000_0000;
    /// let layout = ChainLayout::new()
    ///     .with_region_base_physical_address(region)
    ///     .with_region_size_bytes(0x1_0000)
    ///     .with_descriptors_physical_address(region)
    ///     .with_ring_physical_address(region + 0x1000)
    ///     .with_block_frames(960)
    ///     .with_blocks(8);
    /// let chain = LoopingChain::new(layout).unwrap();
    /// assert_eq!(chain.stop(CHANNEL), (CHANNEL_ENABLE_REGISTER, 0x100));
    /// ```
    #[must_use]
    pub const fn stop(&self, channel: Channel) -> (u32, u64) {
        (CHANNEL_ENABLE_REGISTER, channel_disable(channel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGION: u64 = 0x8000_0000;
    const REGION_BYTES: u64 = 0x2_0000;

    fn layout(descriptors: u64, ring: u64, block_frames: u32, blocks: u32) -> ChainLayout {
        ChainLayout::new()
            .with_region_base_physical_address(REGION)
            .with_region_size_bytes(REGION_BYTES)
            .with_descriptors_physical_address(descriptors)
            .with_ring_physical_address(ring)
            .with_block_frames(block_frames)
            .with_blocks(blocks)
    }

    fn chain() -> LoopingChain {
        // Eight blocks of 960 frames: 20 milliseconds each at 48 kilohertz.
        LoopingChain::new(layout(REGION, REGION + 0x1000, 960, 8)).unwrap()
    }

    #[test]
    fn register_offsets_follow_zephyr() {
        let channel = |index| Channel::new(index).unwrap();
        assert_eq!(channel_configuration_register(channel(0)), 0x120);
        assert_eq!(channel_link_pointer_register(channel(0)), 0x128);
        assert_eq!(channel_interrupt_status_enable_register(channel(0)), 0x180);
        assert_eq!(channel_interrupt_status_register(channel(0)), 0x188);
        assert_eq!(channel_interrupt_signal_enable_register(channel(0)), 0x190);
        assert_eq!(channel_interrupt_clear_register(channel(0)), 0x198);
        assert_eq!(channel_configuration_register(channel(3)), 0x420);
        assert_eq!(channel_enable(channel(0)), 0x101);
        assert_eq!(channel_enable(channel(3)), 0x808);
        assert_eq!(channel_disable(channel(2)), 0x400);
        assert_eq!(INTERRUPT_ERROR_MASK, 0x003f_7fe0);
        assert_eq!(CONFIGURATION_ENABLE | CONFIGURATION_INTERRUPT_ENABLE, 0b11);
    }

    #[test]
    fn a_channel_is_below_the_engines_count() {
        assert_eq!(Channel::new(CHANNELS), Err(ChannelError::PastChannels));
        assert_eq!(Channel::new(u32::MAX), Err(ChannelError::PastChannels));
        assert_eq!(
            ChannelError::PastChannels.to_string(),
            "the engine's channels are numbered below 4"
        );
        assert_eq!(Channel::new(CHANNELS - 1).unwrap().index(), CHANNELS - 1);
        assert_eq!(CHANNEL.index(), 0);
    }

    #[test]
    fn the_start_stores_enable_the_engine_and_every_interrupt() {
        let stores = chain().start(CHANNEL);
        assert_eq!(stores[0], (CONFIGURATION_REGISTER, 0b11));
        assert_eq!(
            stores[3],
            (
                channel_interrupt_status_enable_register(CHANNEL),
                0x003f_7fe1
            )
        );
        assert_eq!(
            stores[4],
            (
                channel_interrupt_signal_enable_register(CHANNEL),
                0x003f_7fe1
            )
        );
        assert_eq!(stores[5], (CHANNEL_ENABLE_REGISTER, 0x101));
    }

    #[test]
    fn the_stores_name_the_channel_they_are_given() {
        let channel = Channel::new(3).unwrap();
        let stores = chain().start(channel);
        assert_eq!(
            stores.map(|(offset, _)| offset),
            [0x10, 0x420, 0x428, 0x480, 0x490, 0x18]
        );
        assert_eq!(stores[5].1, 0x808);
        assert_eq!(chain().stop(channel), (0x18, 0x800));
    }

    #[test]
    fn the_value_types_are_ordered_and_hash() {
        fn ordered_and_hash<T: Copy + Ord + core::hash::Hash>() {}
        fn hash<T: Copy + core::hash::Hash>() {}
        ordered_and_hash::<Channel>();
        hash::<Descriptor>();
        hash::<LoopingChain>();
        hash::<ChainLayout>();
    }

    #[test]
    fn configuration_word_fields() {
        let word = playback_configuration();
        assert_eq!(word & 0b11, 3);
        assert_eq!((word >> 2) & 0b11, 3);
        assert_eq!((word >> 4) & 0x3f, 0);
        assert_eq!((word >> 11) & 0x3f, 22);
        assert_eq!((word >> 32) & 0b111, 1);
        assert_eq!((word >> 36) & 1, 0);
        assert_eq!((word >> 47) & 0x1f, 0);
    }

    #[test]
    fn control_word_fields() {
        let word = PLAYBACK_CONTROL;
        assert_eq!((word >> 4) & 1, 0);
        assert_eq!((word >> 6) & 1, 1);
        assert_eq!((word >> 8) & 0b111, 2);
        assert_eq!((word >> 11) & 0b111, 2);
        assert_eq!((word >> 14) & 0xf, 3);
        assert_eq!((word >> 18) & 0xf, 3);
        assert_eq!((word >> 58) & 1, 1);
        assert_eq!((word >> 62) & 1, 0);
        assert_eq!((word >> 63) & 1, 1);
    }

    #[test]
    fn descriptors_loop_over_the_ring() {
        let chain = chain();
        let first = chain.descriptor(0).unwrap().words();
        assert_eq!(first[0], REGION + 0x1000);
        assert_eq!(first[1], 0x100b_0000);
        assert_eq!(first[3], REGION + 64);
        assert_eq!(first[2], 959);
        assert_eq!(first[4], PLAYBACK_CONTROL);
        let last = chain.descriptor(7).unwrap().words();
        assert_eq!(last[0], REGION + 0x1000 + 7 * 960 * 4);
        assert_eq!(last[3], REGION);
        for index in 0..8 {
            let physical_address = chain.descriptor_physical_address(index).unwrap();
            assert_eq!(chain.block_at(physical_address), Some(index));
            assert_eq!(chain.block_at(physical_address | 0x3f), Some(index));
        }
        assert_eq!(chain.block_at(REGION + 8 * 64), None);
        assert_eq!(chain.block_at(REGION - 64), None);
        let start = chain.start(CHANNEL);
        assert_eq!(start[2], (0x128, REGION));
        assert_eq!(start[5], (0x18, 0x101));
        assert_eq!(chain.stop(CHANNEL), (0x18, 0x100));
    }

    #[test]
    fn the_last_descriptor_links_back_to_the_first() {
        let chain = LoopingChain::new(layout(REGION, REGION + 0x1000, 960, 3)).unwrap();
        let ring = REGION + 0x1000;
        let block = 960 * 4;
        for (index, next) in [(0_u32, 1_u32), (1, 2), (2, 0)] {
            let words = chain.descriptor(index).unwrap().words();
            assert_eq!(words[0], ring + u64::from(index) * block);
            assert_eq!(words[3], REGION + u64::from(next) * 64);
        }
    }

    #[test]
    fn an_index_past_the_ring_is_refused() {
        let chain = chain();
        assert_eq!(chain.descriptor(8), None);
        assert_eq!(chain.descriptor(u32::MAX), None);
        assert_eq!(chain.block_physical_address(8), None);
        assert_eq!(chain.descriptor_physical_address(8), None);
        assert_eq!(chain.block_physical_address(u32::MAX), None);
        assert_eq!(chain.descriptor_physical_address(u32::MAX), None);
        assert_eq!(
            chain.block_physical_address(7),
            Some(REGION + 0x1000 + 7 * 960 * 4)
        );
        assert_eq!(chain.descriptor_physical_address(7), Some(REGION + 7 * 64));
    }

    #[test]
    fn chain_errors_read_plainly() {
        assert_eq!(
            ChainError::TooFewBlocks.to_string(),
            "a looping chain needs at least 2 blocks"
        );
        assert_eq!(
            ChainError::ZeroBlockFrames.to_string(),
            "a block holds no frames"
        );
        assert_eq!(
            ChainError::TooManyBlockFrames.to_string(),
            "a block holds more frames than one descriptor moves"
        );
        assert_eq!(
            ChainError::DescriptorsNotAligned.to_string(),
            "the descriptors are not 64-byte aligned"
        );
        assert_eq!(
            ChainError::RingNotAligned.to_string(),
            "the ring is not 4-byte aligned"
        );
        assert_eq!(
            ChainError::DescriptorsOutsideRegion.to_string(),
            "the descriptors leave the region"
        );
        assert_eq!(
            ChainError::RingOutsideRegion.to_string(),
            "the ring leaves the region"
        );
        assert_eq!(
            ChainError::Overlap.to_string(),
            "the descriptors and the ring overlap"
        );
        assert_eq!(
            ChainError::MissingRegionBase.to_string(),
            "the layout has no region base"
        );
        assert_eq!(
            ChainError::MissingRegionSize.to_string(),
            "the layout has no region size"
        );
        assert_eq!(
            ChainError::MissingDescriptors.to_string(),
            "the layout has no descriptor address"
        );
        assert_eq!(
            ChainError::MissingRing.to_string(),
            "the layout has no ring address"
        );
        assert_eq!(
            ChainError::MissingBlockFrames.to_string(),
            "the layout has no block length"
        );
        assert_eq!(
            ChainError::MissingBlocks.to_string(),
            "the layout has no block count"
        );
    }

    #[test]
    fn an_unset_field_is_refused_by_name() {
        let mut layout = ChainLayout::new();
        let refusal = |layout| LoopingChain::new(layout).unwrap_err();
        assert_eq!(refusal(layout), ChainError::MissingRegionBase);
        layout = layout.with_region_base_physical_address(0);
        assert_eq!(refusal(layout), ChainError::MissingRegionSize);
        layout = layout.with_region_size_bytes(0);
        assert_eq!(refusal(layout), ChainError::MissingDescriptors);
        layout = layout.with_descriptors_physical_address(0);
        assert_eq!(refusal(layout), ChainError::MissingRing);
        layout = layout.with_ring_physical_address(0);
        assert_eq!(refusal(layout), ChainError::MissingBlockFrames);
        layout = layout.with_block_frames(0);
        assert_eq!(refusal(layout), ChainError::MissingBlocks);
        layout = layout.with_blocks(0);
        assert_eq!(refusal(layout), ChainError::TooFewBlocks);
    }

    #[test]
    fn a_layout_answers_what_it_was_given() {
        let unset = ChainLayout::new();
        assert_eq!(unset.region_base_physical_address(), None);
        assert_eq!(unset.region_size_bytes(), None);
        assert_eq!(unset.descriptors_physical_address(), None);
        assert_eq!(unset.ring_physical_address(), None);
        assert_eq!(unset.block_frames(), None);
        assert_eq!(unset.blocks(), None);
        assert_eq!(ChainLayout::default(), unset);
        let set = unset
            .with_region_base_physical_address(1)
            .with_region_size_bytes(2)
            .with_descriptors_physical_address(3)
            .with_ring_physical_address(4)
            .with_block_frames(5)
            .with_blocks(6);
        assert_eq!(set.region_base_physical_address(), Some(1));
        assert_eq!(set.region_size_bytes(), Some(2));
        assert_eq!(set.descriptors_physical_address(), Some(3));
        assert_eq!(set.ring_physical_address(), Some(4));
        assert_eq!(set.block_frames(), Some(5));
        assert_eq!(set.blocks(), Some(6));
    }

    #[test]
    fn the_source_physical_address_names_the_block_being_read() {
        let chain = chain();
        let ring = REGION + 0x1000;
        let block = 960 * 4;
        // Nothing read of descriptor 0 yet: block 0, so the last block has finished.
        assert_eq!(chain.block_in_flight(ring), Some(0));
        assert_eq!(chain.block_in_flight(ring + 4), Some(0));
        assert_eq!(chain.block_in_flight(ring + block - 4), Some(0));
        // On the boundary, the earlier block: its descriptor may not be written back yet.
        assert_eq!(chain.block_in_flight(ring + block), Some(0));
        assert_eq!(chain.block_in_flight(ring + block + 4), Some(1));
        assert_eq!(chain.block_in_flight(ring + 7 * block + 4), Some(7));
        // The ring's end is the last block, never a wrap to block 0.
        assert_eq!(chain.block_in_flight(ring + 8 * block), Some(7));
        assert_eq!(chain.block_in_flight(ring + 8 * block + 4), None);
        assert_eq!(chain.block_in_flight(ring - 4), None);
        assert_eq!(channel_source_address_register(CHANNEL), 0x100);
    }

    #[test]
    fn the_enable_word_says_which_channels_run() {
        let channel = |index| Channel::new(index).unwrap();
        assert!(channel_is_enabled(0x101, channel(0)));
        assert!(!channel_is_enabled(0x100, channel(0)));
        assert!(!channel_is_enabled(0x0e, channel(0)));
        assert!(channel_is_enabled(0x0e, channel(3)));
    }

    #[test]
    fn every_engine_physical_address_stays_in_the_region() {
        let chain = chain();
        for index in 0..8 {
            let words = chain.descriptor(index).unwrap().words();
            assert!(region_contains(REGION, REGION_BYTES, words[0], 960 * 4));
            assert!(region_contains(
                REGION,
                REGION_BYTES,
                words[3],
                DESCRIPTOR_BYTES
            ));
        }
    }

    #[test]
    fn every_descriptor_of_an_accepted_chain_lies_inside_the_region() {
        let ring = REGION + 0x1000;
        // Chains of 2, 3 and 64 blocks, and one whose region ends at the ring's last byte.
        for (blocks, frames, size) in [
            (2_u32, 960_u32, REGION_BYTES),
            (3, 960, REGION_BYTES),
            (64, 100, REGION_BYTES),
            (8, 960, 0x1000 + 8 * 960 * 4),
        ] {
            let layout = layout(REGION, ring, frames, blocks).with_region_size_bytes(size);
            let chain = LoopingChain::new(layout).unwrap();
            let block_bytes = u64::from(frames) * 4;
            let ring_end = ring + u64::from(blocks) * block_bytes;
            for index in 0..blocks {
                let words = chain.descriptor(index).unwrap().words();
                let own = chain.descriptor_physical_address(index).unwrap();
                // The descriptor itself and its 64 bytes lie in the region.
                assert!(region_contains(REGION, size, own, DESCRIPTOR_BYTES));
                // The block lies inside the ring, and so inside the region.
                assert!(words[0] >= ring && words[0] + block_bytes <= ring_end);
                assert!(region_contains(REGION, size, words[0], block_bytes));
                // The link is the next descriptor, the last wrapping to the first.
                let next = if index + 1 == blocks { 0 } else { index + 1 };
                assert_eq!(words[3], REGION + u64::from(next) * DESCRIPTOR_BYTES);
                assert!(region_contains(REGION, size, words[3], DESCRIPTOR_BYTES));
                // The engine's count word holds items minus one, from 1 to the maximum items.
                let items = words[2] + 1;
                assert_eq!(items, u64::from(frames));
                assert!((1..=u64::from(MAXIMUM_BLOCK_ITEMS)).contains(&items));
            }
            assert_eq!(chain.descriptor(blocks), None);
        }
    }

    #[test]
    fn a_range_is_in_the_region_exactly_when_it_fits() {
        // Exactly the region, and an empty range at its last byte.
        assert!(region_contains(0x1000, 0x100, 0x1000, 0x100));
        assert!(region_contains(0x1000, 0x100, 0x1100, 0));
        // One byte below the base, and one byte past the end.
        assert!(!region_contains(0x1000, 0x100, 0x0fff, 1));
        assert!(!region_contains(0x1000, 0x100, 0x10ff, 2));
        // A range whose end wraps, which would otherwise compare as small.
        assert!(!region_contains(0x1000, 0x100, 0x1001, u64::MAX));
        // A region whose end wraps, even to exactly 2^64, refuses every range, even one inside
        // it; a region ending at the last address accepts.
        assert!(!region_contains(u64::MAX - 0xff, 0x200, u64::MAX - 0xff, 1));
        assert!(!region_contains(u64::MAX - 0xff, 0x100, u64::MAX - 0xff, 1));
        assert!(region_contains(
            u64::MAX - 0x100,
            0x100,
            u64::MAX - 0x100,
            0x100
        ));
    }

    #[test]
    fn bad_chains_are_refused() {
        let new = |descriptors, ring, frames, blocks| {
            LoopingChain::new(layout(descriptors, ring, frames, blocks))
        };
        assert_eq!(
            new(REGION, REGION + 0x1000, 960, 1),
            Err(ChainError::TooFewBlocks)
        );
        assert_eq!(
            new(REGION, REGION + 0x1000, 0, 2),
            Err(ChainError::ZeroBlockFrames)
        );
        assert_eq!(
            new(REGION, REGION + 0x1000, 65_537, 2),
            Err(ChainError::TooManyBlockFrames)
        );
        // The most frames one descriptor moves is not too many: the ring is too long for this
        // region.
        assert_eq!(
            new(REGION, REGION + 0x1000, 65_536, 2),
            Err(ChainError::RingOutsideRegion)
        );
        assert_eq!(
            new(REGION + 8, REGION + 0x1000, 960, 2),
            Err(ChainError::DescriptorsNotAligned)
        );
        assert_eq!(
            new(REGION, REGION + 0x1002, 960, 2),
            Err(ChainError::RingNotAligned)
        );
        // Both misaligned: the descriptors are named first.
        assert_eq!(
            new(REGION + 8, REGION + 0x1002, 960, 2),
            Err(ChainError::DescriptorsNotAligned)
        );
        // Overlapping: the ring starts inside the descriptors.
        assert_eq!(new(REGION, REGION + 64, 960, 2), Err(ChainError::Overlap));
        // Outside the region and overlapping: the range fault comes first.
        assert_eq!(
            new(REGION + REGION_BYTES, REGION + REGION_BYTES + 64, 960, 2),
            Err(ChainError::DescriptorsOutsideRegion)
        );
        // The ring runs past the region's end.
        assert_eq!(
            new(REGION, REGION + REGION_BYTES - 4, 960, 2),
            Err(ChainError::RingOutsideRegion)
        );
        // Before the region.
        assert_eq!(
            new(REGION - 0x1000, REGION, 960, 2),
            Err(ChainError::DescriptorsOutsideRegion)
        );
        // The ring first, then the descriptors, is fine.
        assert!(new(REGION + 0x1_0000, REGION, 960, 8).is_ok());
    }
}
