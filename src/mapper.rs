use crate::cartridge::{Mirroring, Rom};
use std::cell::RefCell;
use std::rc::Rc;

pub type SharedMapper = Rc<RefCell<dyn Mapper>>;

pub trait Mapper {
    fn read_prg(&self, addr: u16) -> u8;
    fn write_prg(&mut self, addr: u16, value: u8);
    fn read_chr(&self, addr: u16) -> u8;
    fn write_chr(&mut self, addr: u16, value: u8);
    fn mirroring(&self) -> Mirroring;
}

pub fn create_mapper(rom: Rom) -> Result<SharedMapper, String> {
    match rom.mapper {
        0 => Ok(Rc::new(RefCell::new(Nrom::new(rom)))),
        1 => Ok(Rc::new(RefCell::new(Mmc1::new(rom)))),
        2 => Ok(Rc::new(RefCell::new(Uxrom::new(rom)))),
        id => Err(format!("Mapper {} is not supported", id)),
    }
}

struct Nrom {
    prg_rom: Vec<u8>,
    chr: Vec<u8>,
    chr_is_ram: bool,
    mirroring: Mirroring,
}

impl Nrom {
    fn new(rom: Rom) -> Self {
        Self {
            prg_rom: rom.prg_rom,
            chr: rom.chr_rom,
            chr_is_ram: rom.chr_is_ram,
            mirroring: rom.screen_mirroring,
        }
    }
}

impl Mapper for Nrom {
    fn read_prg(&self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let mut index = (addr - 0x8000) as usize;
        if self.prg_rom.len() == 0x4000 {
            index %= 0x4000;
        }
        self.prg_rom.get(index).copied().unwrap_or(0)
    }

    fn write_prg(&mut self, _addr: u16, _value: u8) {
        // NROM has no PRG banking registers.
    }

    fn read_chr(&self, addr: u16) -> u8 {
        self.chr.get(addr as usize % self.chr.len()).copied().unwrap_or(0)
    }

    fn write_chr(&mut self, addr: u16, value: u8) {
        if self.chr_is_ram {
            let len = self.chr.len();
            if len > 0 {
                let idx = addr as usize % len;
                self.chr[idx] = value;
            }
        }
    }

    fn mirroring(&self) -> Mirroring {
        self.mirroring.clone()
    }
}

struct Mmc1 {
    prg_rom: Vec<u8>,
    prg_ram: [u8; 0x2000],
    chr: Vec<u8>,
    chr_is_ram: bool,
    mirroring: Mirroring,
    shift_register: u8,
    control: u8,
    chr_bank_0: u8,
    chr_bank_1: u8,
    prg_bank: u8,
}

impl Mmc1 {
    fn new(rom: Rom) -> Self {
        Self {
            prg_rom: rom.prg_rom,
            prg_ram: [0; 0x2000],
            chr: rom.chr_rom,
            chr_is_ram: rom.chr_is_ram,
            mirroring: rom.screen_mirroring,
            shift_register: 0x10,
            control: 0x0c,
            chr_bank_0: 0,
            chr_bank_1: 0,
            prg_bank: 0,
        }
    }

    fn write_control(&mut self, value: u8) {
        self.control = value;
        self.mirroring = match value & 0b11 {
            0 => Mirroring::SingleScreenLower,
            1 => Mirroring::SingleScreenUpper,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }

    fn write_register(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0x9fff => self.write_control(value),
            0xa000..=0xbfff => self.chr_bank_0 = value,
            0xc000..=0xdfff => self.chr_bank_1 = value,
            0xe000..=0xffff => self.prg_bank = value & 0x0f,
            _ => {}
        }
    }

    fn prg_bank_offset(&self, addr: u16) -> usize {
        let bank_16kb_count = (self.prg_rom.len() / 0x4000).max(1);
        let last_bank = bank_16kb_count - 1;
        let mode = (self.control >> 2) & 0b11;
        let bank = match mode {
            0 | 1 => {
                let bank = ((self.prg_bank & 0x0e) as usize) % bank_16kb_count;
                if addr < 0xc000 { bank } else { (bank + 1) % bank_16kb_count }
            }
            2 => {
                if addr < 0xc000 {
                    0
                } else {
                    (self.prg_bank as usize) % bank_16kb_count
                }
            }
            _ => {
                if addr < 0xc000 {
                    (self.prg_bank as usize) % bank_16kb_count
                } else {
                    last_bank
                }
            }
        };
        let offset_in_bank = (addr as usize - 0x8000) % 0x4000;
        bank * 0x4000 + offset_in_bank
    }

    fn chr_addr(&self, addr: u16) -> usize {
        let addr = addr as usize & 0x1fff;
        let chr_4kb_count = (self.chr.len() / 0x1000).max(1);
        if self.control & 0b1_0000 != 0 {
            let bank = if addr < 0x1000 {
                self.chr_bank_0 as usize
            } else {
                self.chr_bank_1 as usize
            } % chr_4kb_count;
            bank * 0x1000 + (addr % 0x1000)
        } else {
            let bank = (self.chr_bank_0 as usize & !1) % chr_4kb_count.max(1);
            bank * 0x1000 + addr
        }
    }
}

impl Mapper for Mmc1 {
    fn read_prg(&self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7fff => self.prg_ram[(addr - 0x6000) as usize],
            0x8000..=0xffff => {
                let idx = self.prg_bank_offset(addr);
                self.prg_rom.get(idx).copied().unwrap_or(0)
            }
            _ => 0,
        }
    }

    fn write_prg(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7fff => {
                self.prg_ram[(addr - 0x6000) as usize] = value;
            }
            0x8000..=0xffff => {
                if value & 0x80 != 0 {
                    self.shift_register = 0x10;
                    self.write_control(self.control | 0x0c);
                    return;
                }
                let complete = self.shift_register & 1 == 1;
                self.shift_register >>= 1;
                self.shift_register |= (value & 1) << 4;
                if complete {
                    let reg_value = self.shift_register;
                    self.write_register(addr, reg_value);
                    self.shift_register = 0x10;
                }
            }
            _ => {}
        }
    }

    fn read_chr(&self, addr: u16) -> u8 {
        if self.chr.is_empty() {
            return 0;
        }
        let idx = self.chr_addr(addr) % self.chr.len();
        self.chr[idx]
    }

    fn write_chr(&mut self, addr: u16, value: u8) {
        if self.chr_is_ram && !self.chr.is_empty() {
            let idx = self.chr_addr(addr) % self.chr.len();
            self.chr[idx] = value;
        }
    }

    fn mirroring(&self) -> Mirroring {
        self.mirroring.clone()
    }
}

struct Uxrom {
    prg_rom: Vec<u8>,
    chr: Vec<u8>,
    chr_is_ram: bool,
    mirroring: Mirroring,
    prg_bank: u8,
}

impl Uxrom {
    fn new(rom: Rom) -> Self {
        Self {
            prg_rom: rom.prg_rom,
            chr: rom.chr_rom,
            chr_is_ram: rom.chr_is_ram,
            mirroring: rom.screen_mirroring,
            prg_bank: 0,
        }
    }
}

impl Mapper for Uxrom {
    fn read_prg(&self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let bank_count = (self.prg_rom.len() / 0x4000).max(1);
        let bank = if addr < 0xc000 {
            self.prg_bank as usize % bank_count
        } else {
            bank_count - 1
        };
        let offset = (addr as usize - 0x8000) % 0x4000;
        let idx = bank * 0x4000 + offset;
        self.prg_rom.get(idx).copied().unwrap_or(0)
    }

    fn write_prg(&mut self, addr: u16, value: u8) {
        if addr >= 0x8000 {
            self.prg_bank = value;
        }
    }

    fn read_chr(&self, addr: u16) -> u8 {
        if self.chr.is_empty() {
            return 0;
        }
        self.chr[addr as usize % self.chr.len()]
    }

    fn write_chr(&mut self, addr: u16, value: u8) {
        if self.chr_is_ram && !self.chr.is_empty() {
            let idx = addr as usize % self.chr.len();
            self.chr[idx] = value;
        }
    }

    fn mirroring(&self) -> Mirroring {
        self.mirroring.clone()
    }
}
