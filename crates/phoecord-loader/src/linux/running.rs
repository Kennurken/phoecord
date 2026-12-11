//! The client as it runs on Linux: its executable, where it is loaded and its code in memory
//! (task 3.4.3). The Linux side of `GetModuleHandleW(NULL)` and the PE headers.
//!
//! The executable comes from `/proc/self/exe`, its mapping from `/proc/self/maps`, and its program
//! headers are read out of that mapping through [`ProcessMemory`] (a wrong guess is a failed read,
//! not a fault). A located target's link address plus [`Running::bias`] is where it runs.

use super::{elf, maps, memory};
use memory::ProcessMemory;
use std::path::PathBuf;

/// What the loader knows about the image it runs in.
pub struct Running {
    /// The executable, as `/proc/self/exe` names it.
    pub exe: PathBuf,
    /// Running address less link address.
    pub bias: usize,
    pub programs: Vec<elf::Program>,
    pub maps: Vec<maps::Mapping>,
}

impl Running {
    /// Reads this process's executable image; an error is one line for the log.
    pub fn read() -> Result<Running, String> {
        let exe = std::fs::read_link("/proc/self/exe")
            .map_err(|e| format!("cannot read /proc/self/exe: {e}"))?;
        let exe_name = exe.to_str().ok_or("the executable's path is not UTF-8")?;
        let maps = memory::self_maps().map_err(|e| format!("cannot read /proc/self/maps: {e}"))?;
        let mapped =
            maps::image_base(&maps, exe_name).ok_or("the executable is not in /proc/self/maps")?;
        let mut head = [0u8; 64];
        if !ProcessMemory.read(mapped, &mut head) {
            return Err(format!("cannot read the ELF header at {mapped:#x}"));
        }
        let h = elf::header(&head).map_err(|e| e.to_string())?;
        let end = h.programs_end().ok_or("the program headers overflow")?;
        if end > 0x10000 {
            return Err("the program headers are not in the first pages".into());
        }
        let mut headers = vec![0u8; end];
        if !ProcessMemory.read(mapped, &mut headers) {
            return Err("cannot read the program headers".into());
        }
        let programs = elf::programs(&h, &headers).map_err(|e| e.to_string())?;
        let bias = elf::load_bias(&h, &programs, mapped).ok_or("no PT_LOAD below the mapping")?;
        Ok(Running {
            exe,
            bias,
            programs,
            maps,
        })
    }

    /// The build, from the install folder (`phoenix-2.0.101321`).
    pub fn build(&self) -> Option<String> {
        elf::build_from_path(&self.exe)
    }

    /// The code segment in memory: its link address and its bytes, for the AOB scan
    /// (`crate::found::Scan`). Checked against `/proc/self/maps` before the slice is made.
    pub fn code(&self) -> Result<(u32, &'static [u8]), String> {
        let (vaddr, size) = elf::code(&self.programs).ok_or("no executable segment")?;
        let rva = u32::try_from(vaddr).map_err(|_| "the code is above 4 GB")?;
        let len = usize::try_from(size).map_err(|_| "the code is too large")?;
        let start = self
            .bias
            .checked_add(rva as usize)
            .ok_or("the code's address overflows")?;
        if !maps::readable(&self.maps, start..start + len) {
            return Err(format!("the code at {start:#x} is not all mapped readable"));
        }
        // SAFETY: `start..start + len` is the executable's code segment, which `/proc/self/maps`
        // lists as readable without a gap; the executable stays mapped for the life of the
        // process, so the slice stays valid. It is only read.
        Ok((rva, unsafe {
            std::slice::from_raw_parts(start as *const u8, len)
        }))
    }

    /// One past the highest link address of any `PT_LOAD`: no located target lies beyond.
    pub fn image_len(&self) -> u32 {
        elf::loads(&self.programs)
            .map(|p| p.vaddr.saturating_add(p.memsz))
            .max()
            .and_then(|end| u32::try_from(end).ok())
            .unwrap_or(0)
    }

    /// Where the target at link address `rva` runs.
    pub fn address(&self, rva: u32) -> usize {
        self.bias + rva as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test binary itself is a running ELF: its code is found and its first bytes read.
    #[test]
    fn the_test_binary_reads_as_a_running_image() {
        let r = Running::read().unwrap();
        let (rva, code) = r.code().unwrap();
        assert!(!code.is_empty());
        assert!(r.image_len() > rva);
        let probe = r.address(rva);
        assert_eq!(probe, code.as_ptr() as usize);
        // The address of a function of this binary lies in its code.
        let f = Running::read as fn() -> Result<Running, String> as usize;
        assert!((probe..probe + code.len()).contains(&f));
    }
}
