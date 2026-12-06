use crate::{memory::Memory, utils::Bitable};
use crate::utils::{
    DataSize,
    io_registers::dma
};
use tracing::{
    error,
    warn,
    debug
};

const MAX_DMA_3_WORD_COUNT: u32 = 0x10000;
const MAX_DMA_WORD_COUNT: u32 = 0x4000;
const DMA_CNT_REGISTERS_L: [usize; 4] = [
    dma::DMA_0_CNT_L,
    dma::DMA_1_CNT_L,
    dma::DMA_2_CNT_L,
    dma::DMA_3_CNT_L,
];

const DMA_CNT_REGISTERS_H: [usize; 4] = [
    dma::DMA_0_CNT_H,
    dma::DMA_1_CNT_H,
    dma::DMA_2_CNT_H,
    dma::DMA_3_CNT_H,
];

const DMA_SOURCE_REGISTERS: [usize; 4] = [
    dma::DMA_0_SAD,
    dma::DMA_1_SAD,
    dma::DMA_2_SAD,
    dma::DMA_3_SAD,
];

const DMA_DEST_REGISTERS: [usize; 4] = [
    dma::DMA_0_DAD,
    dma::DMA_1_DAD,
    dma::DMA_2_DAD,
    dma::DMA_3_DAD,
];

#[derive(Debug, PartialEq)]
enum AddrControl {
    Inc,
    Dec,
    Fixed,
    IncRepeat
}

impl From<u32> for AddrControl {
    /// Assumes that the value is at the least significat bits already
    fn from(value: u32) -> Self {
        match value & 0b11 {
            0b00 => Self::Inc,
            0b01 => Self::Dec,
            0b10 => Self::Fixed,
            // This is prohibited in Source Addr
            0b11 => Self::IncRepeat,
            _ => unreachable!()
        }
    }
}

#[derive(Debug, PartialEq)]
enum DmaTiming {
    Immediately,
    Vblank,
    Hblank,
    Special,
}

impl From<u32> for DmaTiming {
     fn from(value: u32) -> Self {
        match value & 0b11 {
            0b00 => Self::Immediately,
            0b01 => Self::Vblank,
            0b10 => Self::Hblank,
            0b11 => Self::Special,
            _ => unreachable!()
        }
    }
}


#[derive(Debug, PartialEq)]
pub(super) struct DmaControl {
    destination_control: AddrControl,
    source_control: AddrControl,
    pub dma_repeat: bool,
    pub dma_tfx_type: DataSize,
    pub gma_pak_drq: bool,
    pub dma_start_timing: DmaTiming,
    pub irq: bool,
    pub dma_enabled: bool,
}

impl From<u32> for DmaControl {
    fn from(value: u32) -> Self {
        let destination_control = AddrControl::from(value >> 5);
        let source_control = AddrControl::from(value >> 7);
        if source_control == AddrControl::IncRepeat {
            error!("Dma Control's source_control field cannot be set to IncRepeat")
        }
        let dma_tfx_type = if value.bit_is_high(10) {
            DataSize::Word 
        } else {
            DataSize::Halfword
        };
        let dma_start_timing = DmaTiming::from(value >> 12);


        DmaControl {
            source_control,
            destination_control,
            dma_tfx_type,
            dma_start_timing,
            dma_repeat: value.bit_is_high(9),
            gma_pak_drq: value.bit_is_high(11),
            irq: value.bit_is_high(14),
            dma_enabled: value.bit_is_high(15),
        }
    }
}

#[derive(PartialEq, Debug)]
pub struct DmaTransfer {
    pub cnt: DmaControl,
    count: u32,
    src: u32,
    dst: u32,
}


impl Iterator for DmaTransfer {
    type Item = (usize, usize);

    /// ().0 is the source address, and ().1 is the destination address
    fn next(&mut self) -> Option<Self::Item> {
        if self.count == 0 {
            return None
        }
        // to be returned
        let src = self.src;
        let dst = self.dst;

        // updating for next step
        let size = self.cnt.dma_tfx_type.size();
        match self.cnt.source_control {
            AddrControl::Inc => self.src = self.src.saturating_add(size),
            AddrControl::Dec => self.src = self.src.saturating_sub(size),
            AddrControl::Fixed => (),
            AddrControl::IncRepeat => unreachable!()
        };
        match self.cnt.destination_control {
            AddrControl::Inc => self.dst = self.dst.saturating_add(size),
            AddrControl::Dec => self.dst = self.dst.saturating_sub(size),
            AddrControl::Fixed => (),
            AddrControl::IncRepeat => self.dst = self.dst.saturating_add(size),
        };
        self.count = self.count.saturating_sub(1);

        Some((src as usize, dst as usize))
    }
}

impl DmaTransfer {
    // NOTE: This create will front load the checks instead of returning a result with the matching
    // error
    fn create_dma_transfer(src: u32, dst: u32, word: u32, cnt: DmaControl, dma_priority: u32) -> Option<Self> {
        // need to check dma_priority
        // 0 = internal -> internal
        // 1 = internal -> any
        // 2 = internal -> any
        // 3 = any -> any
        if dma_priority < 3 && word > MAX_DMA_WORD_COUNT {
            error!("Dma Priority cannot be: {} and have word count higher than 0x4000", dma_priority);
            return None
        }
        if dma_priority >= 3 && word > MAX_DMA_3_WORD_COUNT {
            error!("Dma Priority cannot be: 3 and have word count higher than 0x10000");
            return None
        }

        let count = if word == 0 && dma_priority < 3 {
            MAX_DMA_WORD_COUNT
        } else if word == 0 && dma_priority >= 3 {
            MAX_DMA_3_WORD_COUNT
        } else {
            word
        };

        debug!("Created tfx with control: {}", dma_priority);
        Some(DmaTransfer {cnt, count, src, dst})
    }

    pub fn get_first_enabled_transfer(ram: &impl Memory) -> Option<DmaTransfer> {
        for i in 0..4 {
            // TODO: This can be reduced to 1 call
            let cnt_low = ram.read_halfword(DMA_CNT_REGISTERS_L[i]);
            let cnt_hi = ram.read_halfword(DMA_CNT_REGISTERS_H[i]);
            let dma_src = ram.read_word(DMA_SOURCE_REGISTERS[i]);
            let dma_dest = ram.read_word(DMA_DEST_REGISTERS[i]);
            if let Ok(cnt_low) = cnt_low &&
                let Ok(cnt_hi) = cnt_hi &&
                let Ok(dma_src) = dma_src && 
                let Ok(dma_dest) = dma_dest {
                let dma_cnt = DmaControl::from(cnt_hi);

                if !dma_cnt.dma_enabled {
                    continue;
                }

                return Self::create_dma_transfer(dma_src, dma_dest, cnt_low, dma_cnt, i as u32);
            }
        }
        warn!("Could not find any enabled Dma Control");
        None
    }
}

mod test {
    #![allow(unused)]
    use crate::gba::dma::{DmaControl, DmaTransfer, AddrControl, DmaTiming};
    use crate::utils::DataSize;

    #[test]
    fn create_dma_control_one() {
        let cnt = DmaControl::from(0x8600);
        assert_eq!(
            cnt,
            DmaControl {
                destination_control: AddrControl::Inc,
                source_control: AddrControl::Inc,
                dma_repeat: true,
                dma_tfx_type: DataSize::Word,
                gma_pak_drq: false,
                dma_start_timing: DmaTiming::Immediately,
                irq: false,
                dma_enabled: true
            }
        )
    }

    #[test]
    fn create_dma_control_src_dec_dst_dec() {
        let cnt = DmaControl::from(0x80a0);
        assert_eq!(
            cnt,
            DmaControl {
                destination_control: AddrControl::Dec,
                source_control: AddrControl::Dec,
                dma_repeat: false,
                dma_tfx_type: DataSize::Halfword,
                gma_pak_drq: false,
                dma_start_timing: DmaTiming::Immediately,
                irq: false,
                dma_enabled: true
            }
        )
    }

    #[test]
    fn create_dma_control_src_fixed_dst_fixed() {
        let cnt = DmaControl::from(0x1740);
        assert_eq!(
            cnt,
            DmaControl {
                destination_control: AddrControl::Fixed,
                source_control: AddrControl::Fixed,
                dma_repeat: true,
                dma_tfx_type: DataSize::Word,
                gma_pak_drq: false,
                dma_start_timing: DmaTiming::Vblank,
                irq: false,
                dma_enabled: false
            }
        )
    }

    #[test]
    fn create_dma_control_src_fixed_dst_inc_repeat() {
        let cnt = DmaControl::from(0xf760);
        assert_eq!(
            cnt,
            DmaControl {
                destination_control: AddrControl::IncRepeat,
                source_control: AddrControl::Fixed,
                dma_repeat: true,
                dma_tfx_type: DataSize::Word,
                gma_pak_drq: false,
                dma_start_timing: DmaTiming::Special,
                irq: true,
                dma_enabled: true
            }
        )
    }


    #[test]
    fn test_create_dma_transfer_good_0() {
        let cnt = DmaControl::from(0x8600);
        let tfx = DmaTransfer::create_dma_transfer(
            0x4000000,
            0x8000000,
            0x1000,
            cnt,
            0
        );
        assert_eq!(
            tfx,
            Some(DmaTransfer {
                cnt: DmaControl {
                    destination_control: AddrControl::Inc,
                    source_control: AddrControl::Inc,
                    dma_repeat: true,
                    dma_tfx_type: DataSize::Word,
                    gma_pak_drq: false,
                    dma_start_timing: DmaTiming::Immediately,
                    irq: false,
                    dma_enabled: true
                },
                count: 0x1000,
                src: 0x4000000,
                dst: 0x8000000,
            })
        )
    }

    // Source Control = Inc
    // Destination Control = Inc
    #[test]
    fn test_dma_transfer_iterate_inc_inc() {
        let cnt = DmaControl::from(0x8600);
        println!("{:?}", cnt);
        let tfx = DmaTransfer::create_dma_transfer(
            0x4000000,
            0x8000000,
            0x2,
            cnt,
            0
        );
        assert!(tfx.is_some());
        let mut tfx = tfx.unwrap();

        assert_eq!(tfx.next(), Some((0x4000000, 0x8000000)));
        assert_eq!(tfx.next(), Some((0x4000004, 0x8000004)));
        assert_eq!(tfx.next(), None);
    }

    // Source Control = Dec
    // Destination Control = Dec
    #[test]
    fn test_dma_transfer_iterate_dec_dec() {
        let cnt = DmaControl::from(0x86a0);
        println!("{:?}", cnt);
        let tfx = DmaTransfer::create_dma_transfer(
            0x4000008,
            0x8000008,
            0x3,
            cnt,
            0
        );
        assert!(tfx.is_some());
        let mut tfx = tfx.unwrap();

        assert_eq!(tfx.next(), Some((0x4000008, 0x8000008)));
        assert_eq!(tfx.next(), Some((0x4000004, 0x8000004)));
        assert_eq!(tfx.next(), Some((0x4000000, 0x8000000)));
        assert_eq!(tfx.next(), None);
    }

    // Source Control = Fixed
    // Destination Control = Fixed
    #[test]
    fn test_dma_transfer_iterate_fixed_fixed() {
        let cnt = DmaControl::from(0x8740);
        println!("{:?}", cnt);
        let tfx = DmaTransfer::create_dma_transfer(
            0x4000000,
            0x8000008,
            0x3,
            cnt,
            0
        );
        assert!(tfx.is_some());
        let mut tfx = tfx.unwrap();

        assert_eq!(tfx.next(), Some((0x4000000, 0x8000008)));
        assert_eq!(tfx.next(), Some((0x4000000, 0x8000008)));
        assert_eq!(tfx.next(), Some((0x4000000, 0x8000008)));
        assert_eq!(tfx.next(), None);
    }

    // Source Control = Inc
    // Destination Control = Inc/Repeat
    #[test]
    fn test_dma_transfer_iterate_inc_inc_repeat() {
        let cnt = DmaControl::from(0x8660);
        println!("{:?}", cnt);
        let tfx = DmaTransfer::create_dma_transfer(
            0x4000000,
            0x8000008,
            0x3,
            cnt,
            0
        );
        assert!(tfx.is_some());
        let mut tfx = tfx.unwrap();

        assert_eq!(tfx.next(), Some((0x4000000, 0x8000008)));
        assert_eq!(tfx.next(), Some((0x4000004, 0x800000c)));
        assert_eq!(tfx.next(), Some((0x4000008, 0x8000010)));
        assert_eq!(tfx.next(), None);
    }

}
