use crate::{memory::Memory, utils::Bitable};
use crate::utils::io_registers::dma;
use tracing::error;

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

pub(super) struct DmaControl {
    pub destination_control: u32,
    pub source_control: u32,
    pub dma_repeat: bool,
    pub dma_tfx_type: bool,
    pub gma_pak_drq: bool,
    pub dma_start_timing: u32,
    pub irq: bool,
    pub dma_enabled: bool,
}

impl From<u32> for DmaControl {
    fn from(value: u32) -> Self {
        let source_control = (value >> 7) & 0b11;
        if source_control >= 3 {
            unreachable!()
        }

        DmaControl {
            // 0 = Inc, 1 = Dec, 2 = Fixed, 3 = Impossible
            source_control,
            // 0 = Inc, 1 = Dec, 2 = Fixed, 3 = Inc/Reload
            destination_control: (value >> 5) & 0b11,
            dma_repeat: value.bit_is_high(9),
            dma_tfx_type: value.bit_is_high(10),
            gma_pak_drq: value.bit_is_high(11),
            dma_start_timing: (value >> 12) & 0b11,
            irq: value.bit_is_high(14),
            dma_enabled: value.bit_is_high(15),
        }
    }
}

#[derive(PartialEq, Debug)]
pub struct DmaTransfer {
    step: u32,
    src_direction: i32,
    dst_direction: i32,
    src: u32,
    dst: u32,
}


impl Iterator for DmaTransfer {
    type Item = (u32, u32, u32);

    /// ().0 is the source address, and ().1 is the destination address
    fn next(&mut self) -> Option<Self::Item> {
        todo!()
    }
}

impl DmaTransfer {
    fn create_dma_transfer(src: u32, dst: u32, word: u32, cnt: DmaControl, dma_priority: u32) -> Self {
        // need to check dma_priority
        // 0 = internal -> internal
        // 1 = internal -> any
        // 2 = internal -> any
        // 3 = any -> any
        let step = if cnt.dma_tfx_type { 4 } else { 2 };
        if dma_priority < 3 && word > 0x4000 {
            error!("Dma Priority cannot be: {} and have word count higher than 0x4000", dma_priority);
        }
        if dma_priority >= 3 && word > 0x10000 {
            error!("Dma Priority cannot be: 3 and have word count higher than 0x10000");
        }

        let src_direction = if cnt.source_control == 0 { 1 } else { -1 };
        let dst_direction = if cnt.destination_control == 0 || cnt.destination_control == 3 { 1 } else { -1 };
        DmaTransfer {
            step,
            src_direction,
            dst_direction,
            src,
            dst
        }
    }

    pub fn get_first_enabled_transfer(ram: &impl Memory) -> Option<DmaTransfer> {
        for i in 0..4 {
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

                return Some(DmaTransfer::create_dma_transfer(dma_src, dma_dest, cnt_low, dma_cnt, i as u32))
            }
        }
        None
    }
}
