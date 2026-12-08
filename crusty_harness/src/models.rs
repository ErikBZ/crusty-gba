use std::collections::HashMap;
use tracing::{debug, error, trace};

use crusty::{
    Cpu,
    memory::{Memory, MemoryError},
};
use serde::{Deserialize, Serialize};

use crate::report::TestError;

const WORD: u32 = 0xffffffff;
const HALFWORD: u32 = 0xffff;
const BYTE: u32 = 0xff;

#[derive(Debug, Deserialize)]
pub struct Test {
    initial: CpuState,
    #[serde(rename = "final")]
    end: CpuState,
    transactions: Vec<Transaction>,
    opcode: u32,
    base_addr: usize,
}

pub async fn run_test(t: Test, idx: usize, is_thumb: bool) -> Result<(), (usize, TestError)> {
    let mut initial_cpu = Cpu::from(t.initial);
    let mut final_cpu = Cpu::from(t.end);
    let mut mem = TestMemory::new(&t.transactions);
    trace!("{:x?}", mem);

    initial_cpu.update_thumb(is_thumb);
    trace!("Initial:\n{}", initial_cpu);

    initial_cpu.tick(&mut mem);
    // NOTE: Not checking cycles. Come back to this to actually check this properly
    final_cpu.cycles = initial_cpu.cycles;
    // NOTE: We only for our implementation of the CPU. Will probably be removed
    for (k, v) in initial_cpu.interrupt_entries.iter() {
        final_cpu.interrupt_entries.insert(*k, *v);
    }

    let mut final_mem = TestMemory::new(&t.transactions);
    final_mem.apply_write_transactions(&t.transactions);

    if initial_cpu == final_cpu && mem == final_mem {
        debug!("Test {} Passed!", idx);
        Ok(())
    } else {
        debug!("Test {} Failed!", idx);
        trace!("Expected: \n{}\nActual: \n{}", final_cpu, initial_cpu);
        let act_mem = mem.to_vec();
        let exp_mem = final_mem.to_vec();
        trace!("Expected: \n{:x?}\nActual: \n{:x?}", exp_mem, act_mem);
        let te = TestError::new(t.opcode);
        Err((
            idx,
            te.apply_differences(final_cpu, initial_cpu, final_mem, mem),
        ))
    }
}

#[derive(Debug, Deserialize)]
struct CpuState {
    #[serde(rename = "R")]
    registers: [u32; 16],
    #[serde(rename = "R_fiq")]
    r_fiq: [u32; 7],
    #[serde(rename = "R_svc")]
    r_svc: [u32; 2],
    #[serde(rename = "R_abt")]
    r_abt: [u32; 2],
    #[serde(rename = "R_irq")]
    r_irq: [u32; 2],
    #[serde(rename = "R_und")]
    r_und: [u32; 2],
    #[serde(rename = "CPSR")]
    cpsr: u32,
    #[serde(rename = "SPSR")]
    spsr: [u32; 5],
    pipeline: [u32; 2],
    access: u32,
}

impl From<CpuState> for Cpu {
    fn from(value: CpuState) -> Self {
        Cpu {
            registers: value.registers,
            fiq_banked_gen_regs: value.r_fiq,
            svc_banked_regs: value.r_svc,
            abt_banked_regs: value.r_abt,
            irq_banked_regs: value.r_irq,
            und_banked_regs: value.r_und,
            cpsr: value.cpsr,
            psr: value.spsr,
            decode: value.pipeline[0],
            fetch: value.pipeline[1],
            cycles: 0,
            ..Default::default()
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Transaction {
    kind: u32,
    size: u32,
    addr: usize,
    data: u32,
    cycle: u32,
    access: u32,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct TestMemory {
    pub memory: HashMap<usize, u32>,
}

impl TestMemory {
    pub fn new(transactions: &Vec<Transaction>) -> TestMemory {
        let mut x = Self {
            memory: HashMap::new(),
        };
        for t in transactions {
            if t.kind == 1 || t.kind == 0 {
                let addr_key = t.addr;
                if x.memory.contains_key(&addr_key) {
                    error!("Memory already has this item!")
                }

                trace!(
                    "Writing data: {:x} to addr: {:x}, size: {}",
                    t.data, t.addr, t.size
                );

                if t.size == 4 {
                    let _ = x.write_word(t.addr, t.data);
                } else if t.size == 2 {
                    let _ = x.write_halfword(t.addr, t.data);
                } else if t.size == 1 {
                    let _ = x.write_byte(t.addr, t.data);
                } else {
                    error!("Size was not 4, 2, or 1");
                };
            }
        }
        x
    }

    fn to_vec(&self) -> Vec<(usize, u32)> {
        let mut v = self
            .memory
            .clone()
            .into_iter()
            .map(|(k, v)| (k << 2, v))
            .collect::<Vec<(usize, u32)>>();
        v.sort();
        v
    }

    // NOTE: I don't actually know is this is how things are suppose to get checked
    pub fn apply_write_transactions(&mut self, transactions: &Vec<Transaction>) {
        for t in transactions {
            if t.kind == 2 {
                if t.size == 4 {
                    let _ = self.write_word(t.addr, t.data);
                } else if t.size == 2 {
                    let _ = self.write_halfword(t.addr, t.data);
                } else if t.size == 1 {
                    let _ = self.write_byte(t.addr, t.data);
                } else {
                    error!("Size was not 4, 2, or 1");
                };
            }
        }
    }

    fn write_with_mask(
        &mut self, address: usize, block: u32, mask: u32,
    ) -> Result<(), crusty::memory::MemoryError> {
        // NOTE: This already happens by default in system gba memory
        let address = address & WORD as usize;
        let i = address >> 2;
        let shift = (address & 0x3) * 8;
        let old_data = self.read_word(address)?;
        let new_data = (old_data & !(mask << shift)) | ((block & mask) << shift);

        self.memory
            .entry(i)
            .and_modify(|k| *k = new_data)
            .or_insert(new_data);
        Ok(())
    }
}

impl Memory for TestMemory {
    // Going to assume that we force align these, even when initting with the SST
    fn write_word(&mut self, address: usize, block: u32) -> Result<(), MemoryError> {
        let address = address & !3;
        self.write_with_mask(address, block, WORD)?;
        trace!("{:x?}", self.to_vec());
        Ok(())
    }

    fn write_halfword(&mut self, address: usize, block: u32) -> Result<(), MemoryError> {
        let address = address & !1;
        self.write_with_mask(address, block, HALFWORD)?;
        Ok(())
    }

    fn write_byte(&mut self, address: usize, block: u32) -> Result<(), MemoryError> {
        self.write_with_mask(address, block, BYTE)?;
        Ok(())
    }

    fn read_word(&self, address: usize) -> Result<u32, MemoryError> {
        // NOTE: This already happens by default in gba system
        let address = address & WORD as usize;
        let addr_key = address >> 2;
        let data = *self.memory.get(&addr_key).unwrap_or(&0);
        trace!("Reading data({:x}) from addr({:x})", data, address);
        Ok(data)
    }

    fn read_halfword(&self, address: usize) -> Result<u32, MemoryError> {
        let shift = address & 0b10;
        let data = self.read_word(address)?;
        let res = data >> (shift as u32 * 8);
        Ok(res & HALFWORD)
    }

    fn read_byte(&self, address: usize) -> Result<u32, MemoryError> {
        let shift = address & 0b11;
        trace!("Shift: {:x}", shift);
        let data = self.read_word(address)?;
        let res = data >> (shift as u32 * 8);
        Ok(res & BYTE)
    }

    fn read_byte_sign_ex(&self, address: usize) -> Result<u32, MemoryError> {
        let res = self.read_byte(address)? as i32;
        Ok(((res << 24) >> 24) as u32)
    }

    fn read_halfword_sign_ex(&self, address: usize) -> Result<u32, MemoryError> {
        let mut res = self.read_halfword(address)? as i32;
        res <<= 16;
        res = if !address.is_multiple_of(2) {
            res >> 24
        } else {
            res >> 16
        };
        Ok(res as u32)
    }

    fn is_dma_enabled(&self) -> bool {
        false
    }

    fn copy_halfword(&mut self, _source: usize, _dest: usize) -> Result<(), MemoryError> {
        todo!()
    }

    fn copy_word(&mut self, _source: usize, _dest: usize) -> Result<(), MemoryError> {
        todo!()
    }
}
