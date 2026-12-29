//! Pure U-mode ELF64 RISC-V loader.
//!
//! Parses standard ELF64 `PT_LOAD` program headers, enforces W^X per segment,
//! allocates zeroed physical frames through `SYS_FRAME_ALLOC`, copies file
//! bytes through `SYS_FRAME_WRITE`, leaves `.bss` (`p_memsz > p_filesz`)
//! zero-initialized, maps pages with exact segment permissions, and creates a
//! TCB at `e_entry`. The S-mode kernel never inspects or parses ELF binaries.

use aista_abi::*;

const EI_MAG: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const ELFDATA2LSB: u8 = 1;
const ET_EXEC: u16 = 2;
const EM_RISCV: u16 = 243;
const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;
const PAGE: usize = 4096;

#[inline]
fn rd_u16(buf: &[u8], off: usize) -> Option<u16> {
    let b = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}
#[inline]
fn rd_u32(buf: &[u8], off: usize) -> Option<u32> {
    let b = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
#[inline]
fn rd_u64(buf: &[u8], off: usize) -> Option<u64> {
    let b = buf.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ElfError {
    BadHeader,
    BadSegment,
    WxViolation,
    Syscall(isize),
}

/// Load a RISC-V ELF64 executable image into `as_h`, map a 4-page user stack,
/// and return the created TCB capability handle (unstarted).
pub fn load_elf64_into(
    auth: usize,
    as_h: usize,
    elf: &[u8],
    arg: usize,
    syscall: fn(usize, usize, usize, usize, usize) -> isize,
    syscall5: fn(usize, usize, usize, usize, usize, usize) -> isize,
) -> Result<usize, ElfError> {
    if elf.len() < 64 || elf[0..4] != EI_MAG {
        return Err(ElfError::BadHeader);
    }
    if elf[4] != ELFCLASS64 || elf[5] != ELFDATA2LSB {
        return Err(ElfError::BadHeader);
    }
    if rd_u16(elf, 16) != Some(ET_EXEC) || rd_u16(elf, 18) != Some(EM_RISCV) {
        return Err(ElfError::BadHeader);
    }
    let entry = rd_u64(elf, 24).ok_or(ElfError::BadHeader)? as usize;
    let phoff = rd_u64(elf, 32).ok_or(ElfError::BadHeader)? as usize;
    let phentsize = rd_u16(elf, 54).ok_or(ElfError::BadHeader)? as usize;
    let phnum = rd_u16(elf, 56).ok_or(ElfError::BadHeader)? as usize;
    if phentsize < 56 || phnum == 0 || phnum > 16 {
        return Err(ElfError::BadHeader);
    }
    let ph_end = phoff
        .checked_add(phentsize.checked_mul(phnum).ok_or(ElfError::BadHeader)?)
        .ok_or(ElfError::BadHeader)?;
    if ph_end > elf.len() {
        return Err(ElfError::BadHeader);
    }

    let mut loaded_any = false;
    for i in 0..phnum {
        let base = phoff + i * phentsize;
        let p_type = rd_u32(elf, base).ok_or(ElfError::BadSegment)?;
        if p_type != PT_LOAD {
            continue;
        }
        let p_flags = rd_u32(elf, base + 4).ok_or(ElfError::BadSegment)?;
        let p_offset = rd_u64(elf, base + 8).ok_or(ElfError::BadSegment)? as usize;
        let p_vaddr = rd_u64(elf, base + 16).ok_or(ElfError::BadSegment)? as usize;
        let p_filesz = rd_u64(elf, base + 32).ok_or(ElfError::BadSegment)? as usize;
        let p_memsz = rd_u64(elf, base + 40).ok_or(ElfError::BadSegment)? as usize;

        if p_memsz == 0 {
            continue;
        }
        if p_filesz > p_memsz {
            return Err(ElfError::BadSegment);
        }
        if p_offset
            .checked_add(p_filesz)
            .map_or(true, |end| end > elf.len())
        {
            return Err(ElfError::BadSegment);
        }
        if (p_flags & PF_W != 0) && (p_flags & PF_X != 0) {
            return Err(ElfError::WxViolation);
        }
        let mut prot = 0usize;
        if p_flags & PF_R != 0 {
            prot |= PROT_READ;
        }
        if p_flags & PF_W != 0 {
            prot |= PROT_WRITE;
        }
        if p_flags & PF_X != 0 {
            prot |= PROT_EXEC;
        }
        if prot == 0 {
            return Err(ElfError::BadSegment);
        }

        let seg_start_page = p_vaddr & !(PAGE - 1);
        let seg_end = p_vaddr
            .checked_add(p_memsz)
            .ok_or(ElfError::BadSegment)?;
        let file_end = p_vaddr
            .checked_add(p_filesz)
            .ok_or(ElfError::BadSegment)?;
        let mut page_va = seg_start_page;
        while page_va < seg_end {
            let frame_rc = syscall(SYS_FRAME_ALLOC, auth, 0, 0, 0);
            if frame_rc < 0 {
                return Err(ElfError::Syscall(frame_rc));
            }
            let frame = frame_rc as usize;
            let page_end = page_va + PAGE;
            // Compute intersection of this page with [p_vaddr, file_end).
            let copy_lo = if page_va > p_vaddr { page_va } else { p_vaddr };
            let copy_hi = if page_end < file_end { page_end } else { file_end };
            if copy_lo < copy_hi {
                let dst_off = copy_lo - page_va;
                let src_off = p_offset + (copy_lo - p_vaddr);
                let len = copy_hi - copy_lo;
                let wrc = syscall(
                    SYS_FRAME_WRITE,
                    frame,
                    elf.as_ptr() as usize + src_off,
                    len,
                    dst_off,
                );
                if wrc != 0 {
                    let _ = syscall(SYS_CAP_DELETE, frame, 0, 0, 0);
                    return Err(ElfError::Syscall(wrc));
                }
            }
            let mrc = syscall(SYS_MAP, as_h, frame, page_va, prot);
            let _ = syscall(SYS_CAP_DELETE, frame, 0, 0, 0);
            if mrc != 0 {
                return Err(ElfError::Syscall(mrc));
            }
            page_va = page_end;
        }
        loaded_any = true;
    }

    if !loaded_any {
        return Err(ElfError::BadHeader);
    }
    for i in 0..4usize {
        let frame_rc = syscall(SYS_FRAME_ALLOC, auth, 0, 0, 0);
        if frame_rc < 0 {
            return Err(ElfError::Syscall(frame_rc));
        }
        let frame = frame_rc as usize;
        let mrc = syscall(
            SYS_MAP,
            as_h,
            frame,
            STACK_TOP - (i + 1) * PAGE,
            PROT_READ | PROT_WRITE,
        );
        let _ = syscall(SYS_CAP_DELETE, frame, 0, 0, 0);
        if mrc != 0 {
            return Err(ElfError::Syscall(mrc));
        }
    }
    let tcb_rc = syscall5(SYS_TASK_CREATE, auth, as_h, entry, STACK_TOP, arg);
    if tcb_rc < 0 {
        return Err(ElfError::Syscall(tcb_rc));
    }
    Ok(tcb_rc as usize)
}
