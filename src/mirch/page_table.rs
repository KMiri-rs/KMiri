use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::mirch::{paddr_to_mem, page_size};
use crate::*;

pub const NR_LEVELS: usize = 4;
// NOTE: asterinas has trait abstractions for PTE, but the size is actually 8,
// because asterinas only targets 64bit machines.
pub const PTE_SIZE: usize = 8;

/// The root of the page table that the first CPU starts with.
pub const BOOT_PT_PADDR: usize = 0x1000;
const BOOT_PT_LINEAR_PDPT_PADDR: usize = 0x2000;
const BOOT_PT_KERNEL_PDPT_PADDR: usize = 0x3000;

pub fn kernel_code_paddr_to_vaddr(paddr: usize) -> usize {
    paddr + super::kernel_code_base_vaddr()
}

#[expect(unused)]
pub fn kernel_code_vaddr_to_paddr(vaddr: usize) -> usize {
    vaddr - super::kernel_code_base_vaddr()
}

pub fn try_kernel_code_vaddr_to_paddr(vaddr: usize) -> Option<usize> {
    vaddr.checked_sub(super::kernel_code_base_vaddr())
}

pub fn try_boot_pt_vaddr_to_paddr(vaddr: usize) -> Option<usize> {
    vaddr.checked_sub(super::boot_pt_linear_mapping_base_vaddr())
}

/// Inits a boot page table to enable paging system at the pseudo physical memory.
///
/// Boot pagetable support up to 1GB of pseudo physical memory.
pub unsafe fn init_boot_pt() -> PageTable {
    let page_table = PageTable::new(BOOT_PT_PADDR);

    *(paddr_to_mem(BOOT_PT_PADDR) as *mut usize) = BOOT_PT_LINEAR_PDPT_PADDR;

    // linear mapping
    let pt_linear_offset_level_4 =
        PageTable::pte_index(mirch::boot_pt_linear_mapping_base_vaddr(), 4);
    let pt_linear_offset_level_3 =
        PageTable::pte_index(mirch::boot_pt_linear_mapping_base_vaddr(), 3);

    *(paddr_to_mem(BOOT_PT_PADDR) as *mut usize).add(pt_linear_offset_level_4) =
        BOOT_PT_LINEAR_PDPT_PADDR;
    *(paddr_to_mem(BOOT_PT_LINEAR_PDPT_PADDR) as *mut usize).add(pt_linear_offset_level_3) =
        PageTable::HUGE_BIT_MASK;

    // kernel code mapping
    let pt_kernel_offset_level_4 = PageTable::pte_index(mirch::kernel_code_base_vaddr(), 4);
    let pt_kernel_offset_level_3 = PageTable::pte_index(mirch::kernel_code_base_vaddr(), 3);

    *(paddr_to_mem(BOOT_PT_PADDR) as *mut usize).add(pt_kernel_offset_level_4) =
        BOOT_PT_KERNEL_PDPT_PADDR;
    *(paddr_to_mem(BOOT_PT_KERNEL_PDPT_PADDR) as *mut usize).add(pt_kernel_offset_level_3) =
        PageTable::HUGE_BIT_MASK;

    super::type_pages_at(BOOT_PT_PADDR, 3, mirch::TypedKind::PageTable).unwrap();

    page_table
}

/// Why an access through the page table faults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageFaultCause {
    /// An entry on the way is not present.
    NotPresent,
    /// The access writes, and an entry on the way is read-only.
    ReadOnly,
}

/// Page table abstraction supported by Mirch.
///
/// Mirch implements a classic 4-level page table structure with the following characteristics:
/// - 8-byte Page Table Entries (PTEs)
/// - Standard 4KB page size
/// - Supports 48-bit virtual addresses (256TB address space)
#[derive(Debug)]
pub struct PageTable {
    root_paddr: usize,
    typed_page_paddr_to_vaddr: RefCell<BTreeMap<usize, usize>>,
}

impl PageTable {
    const PTE_PER_PAGE: usize = page_size() / PTE_SIZE;
    const PTE_INDEX_BITS: usize = Self::PTE_PER_PAGE.ilog2() as usize;
    const LEVEL_MASK: usize = Self::PTE_PER_PAGE - 1;
    const HUGE_BIT_MASK: usize = 1 << 7;
    const PRESENT_BIT_MASK: usize = 0x1;

    /// The index of a VA's PTE in a page table node at the given level.
    fn pte_index(va: usize, level: usize) -> usize {
        va >> (page_size().ilog2() as usize + Self::PTE_INDEX_BITS * (level - 1)) & Self::LEVEL_MASK
    }

    /// Creates a new `PageTable` where `root_paddr` is `paddr`.
    /// Used when OS invoking `kern_miri_set_root_page_table`.
    pub fn new(paddr: usize) -> Self {
        Self { root_paddr: paddr, typed_page_paddr_to_vaddr: RefCell::new(BTreeMap::new()) }
    }

    /// Gets the root paddr of this `PageTable`.
    /// For the boot information, and for a CPU that starts another one.
    pub fn root_paddr(&self) -> usize {
        self.root_paddr
    }

    /// Walks the page table to find the physical address corresponding to the given virtual address.
    pub fn page_walk(&self, vaddr: usize) -> Option<usize> {
        let mut current_paddr = self.root_paddr;
        let mut current_level = NR_LEVELS;

        // only log after kernel is initialized
        // let samples =
        //     [0xffffffff80ffff4busize, 0xffffffff80014858, 0xffff800002116f10, 0xffffffff821ffff0];
        // let should_log = current_paddr == 0x1208000 && samples.contains(&vaddr);
        let should_log = false;

        if should_log {
            log!("[page_walk] vaddr=0x{vaddr:x}");
        }

        while current_level >= 1 {
            let index = Self::pte_index(vaddr, current_level);

            let page_table_entry = unsafe {
                let pte_paddr = (current_paddr as *const usize).add(index) as usize;
                let mem_addr = super::paddr_to_mem(pte_paddr) as *const usize;
                if should_log {
                    log!(
                        "    current_level={current_level} pte_paddr=0x{pte_paddr:x} mem_addr={mem_addr:p} "
                    );
                }
                *mem_addr
            };

            const PTE_MASK: usize = 0xF_FFFF_FFFF_F000;
            current_paddr = page_table_entry & PTE_MASK;
            if should_log {
                log!(
                    "    current_paddr=0x{current_paddr:x} page_table_entry=0x{page_table_entry:x}"
                );
            }
            current_level -= 1;

            if page_table_entry & Self::PRESENT_BIT_MASK == 0 {
                // The PTE is not valid.
                // log!(
                //     "[page_walk ({})] current_paddr=0x{current_paddr:x} ({:?}) vaddr=0x{vaddr:x} (PTE=0x{page_table_entry:x}) doesn't have valid PRESENT_BIT_MASK",
                //     current_level + 1,
                //     CodeSection::paddr(current_level as u64)
                // );
                return None;
            }

            if page_table_entry & Self::HUGE_BIT_MASK > 0 {
                break;
            }
        }

        let page_offset =
            vaddr & ((super::page_size() << (current_level * Self::PTE_INDEX_BITS)) - 1);
        let paddr = current_paddr + page_offset;
        if should_log {
            log!("    page_offset=0x{page_offset:x} paddr=0x{paddr:x}");
        }
        Some(paddr)
    }

    /// Translates `vaddr` as an access from user mode does: every level must
    /// be present and allow user access, and for a write also writing.
    /// Otherwise the access faults: `Err(present)`, where `present` tells a
    /// protection fault from a missing page.
    pub fn user_walk(&self, vaddr: usize, write: bool) -> Result<usize, bool> {
        const WRITABLE_BIT_MASK: usize = 1 << 1;
        const USER_BIT_MASK: usize = 1 << 2;
        const PTE_MASK: usize = 0xF_FFFF_FFFF_F000;
        let mut table = self.root_paddr;
        let mut level = NR_LEVELS;
        loop {
            let index = Self::pte_index(vaddr, level);
            // SAFETY: page table nodes lie in the simulated physical memory.
            let pte = unsafe {
                *(super::paddr_to_mem(table + index * core::mem::size_of::<usize>()) as *const usize)
            };
            if pte & Self::PRESENT_BIT_MASK == 0 {
                return Err(false);
            }
            if pte & USER_BIT_MASK == 0 || (write && pte & WRITABLE_BIT_MASK == 0) {
                return Err(true);
            }
            let span = super::page_size() << ((level - 1) * Self::PTE_INDEX_BITS);
            if level == 1 || pte & Self::HUGE_BIT_MASK != 0 {
                return Ok((pte & PTE_MASK & !(span - 1)) + (vaddr & (span - 1)));
            }
            table = pte & PTE_MASK;
            level -= 1;
        }
    }

    /// Translates `vaddr` for an access by the kernel, as the CPU does: every
    /// level's entry must be present, and for a write also writable (x86-64
    /// with `CR0.WP` set, which makes the kernel obey read-only mappings too).
    /// A present level-3 or level-2 entry with the page-size bit maps a huge
    /// page; at level 1 that bit is the PAT bit. Returns the physical address,
    /// or why the access faults.
    ///
    /// Unlike [`Self::page_walk`], which keeps its looser rules for the
    /// accesses that have always used it, this is the translation of the
    /// accesses that may fault (see `mirch::first_page_fault`).
    pub fn translate(&self, vaddr: usize, write: bool) -> Result<usize, PageFaultCause> {
        const WRITABLE_BIT_MASK: usize = 1 << 1;
        const PTE_MASK: usize = 0xF_FFFF_FFFF_F000;
        let mut table = self.root_paddr;
        let mut level = NR_LEVELS;
        loop {
            let pte_paddr = table + Self::pte_index(vaddr, level) * PTE_SIZE;
            let pte = unsafe { *(super::paddr_to_mem(pte_paddr) as *const usize) };
            if pte & Self::PRESENT_BIT_MASK == 0 {
                return Err(PageFaultCause::NotPresent);
            }
            if write && pte & WRITABLE_BIT_MASK == 0 {
                return Err(PageFaultCause::ReadOnly);
            }
            let leaf = level == 1 || (level <= 3 && pte & Self::HUGE_BIT_MASK != 0);
            if leaf {
                let page_mask = (super::page_size() << ((level - 1) * Self::PTE_INDEX_BITS)) - 1;
                return Ok((pte & PTE_MASK & !page_mask) + (vaddr & page_mask));
            }
            table = pte & PTE_MASK;
            level -= 1;
        }
    }

    /// The leaf entry that maps `vaddr`, by the rules of [`Self::translate`]:
    /// what a CPU caches in its TLB once it has translated the address.
    pub fn leaf(&self, vaddr: usize) -> Option<super::Leaf> {
        const WRITABLE_BIT_MASK: usize = 1 << 1;
        const GLOBAL_BIT_MASK: usize = 1 << 8;
        const PTE_MASK: usize = 0xF_FFFF_FFFF_F000;
        let mut table = self.root_paddr;
        let mut level = NR_LEVELS;
        let mut writable = true;
        loop {
            let pte_paddr = table + Self::pte_index(vaddr, level) * PTE_SIZE;
            // An entry that is not a valid one may point outside the memory.
            if pte_paddr + PTE_SIZE > super::total_mem_size() {
                return None;
            }
            let pte = unsafe { *(super::paddr_to_mem(pte_paddr) as *const usize) };
            if pte & Self::PRESENT_BIT_MASK == 0 {
                return None;
            }
            writable &= pte & WRITABLE_BIT_MASK != 0;
            if level == 1 || (level <= 3 && pte & Self::HUGE_BIT_MASK != 0) {
                let size = super::page_size() << ((level - 1) * Self::PTE_INDEX_BITS);
                return Some(super::Leaf {
                    vbase: vaddr & !(size - 1),
                    pbase: pte & PTE_MASK & !(size - 1),
                    size,
                    writable,
                    global: pte & GLOBAL_BIT_MASK != 0,
                });
            }
            table = pte & PTE_MASK;
            level -= 1;
        }
    }

    /// Converts a physical address to a virtual address.
    ///
    /// TODO: This function is not used in the current implementation.
    /// It needs to work with a mechanism that adds a reverse mapping.
    #[expect(unused)]
    pub fn paddr_to_vaddr(&self, paddr: usize) -> Option<usize> {
        let map = self.typed_page_paddr_to_vaddr.borrow();
        map.get(&paddr).copied()
    }
}
