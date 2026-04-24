use std::collections::HashMap;

use crate::lang::bytecode::CompareOp;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CountedLoopKey {
    compare: CompareOp,
    mul: i64,
    div: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CountedRandomLoopKey {
    compare: CompareOp,
}

pub type CountedLoopFn = unsafe extern "system" fn(*mut i64, i64, *mut i64);
pub type CountedRandomLoopFn =
    unsafe extern "system" fn(*mut i64, i64, *mut i64, *mut u64, i64, i64);

pub struct JitEngine {
    #[cfg(all(windows, target_arch = "x86_64"))]
    counted_loops: HashMap<CountedLoopKey, CountedLoopKernel>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    counted_random_loops: HashMap<CountedRandomLoopKey, CountedRandomLoopKernel>,
}

impl JitEngine {
    pub fn new() -> Self {
        Self {
            #[cfg(all(windows, target_arch = "x86_64"))]
            counted_loops: HashMap::new(),
            #[cfg(all(windows, target_arch = "x86_64"))]
            counted_random_loops: HashMap::new(),
        }
    }

    pub fn counted_loop(
        &mut self,
        compare: CompareOp,
        mul: i64,
        div: i64,
    ) -> Option<CountedLoopFn> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let key = CountedLoopKey { compare, mul, div };
            if !self.counted_loops.contains_key(&key) {
                let kernel = CountedLoopKernel::new(compare, mul, div)?;
                self.counted_loops.insert(key, kernel);
            }
            return self.counted_loops.get(&key).map(|kernel| kernel.func);
        }

        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            let _ = (compare, mul, div);
            None
        }
    }

    pub fn counted_random_loop(&mut self, compare: CompareOp) -> Option<CountedRandomLoopFn> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let key = CountedRandomLoopKey { compare };
            if !self.counted_random_loops.contains_key(&key) {
                let kernel = CountedRandomLoopKernel::new(compare)?;
                self.counted_random_loops.insert(key, kernel);
            }
            return self
                .counted_random_loops
                .get(&key)
                .map(|kernel| kernel.func);
        }

        #[cfg(not(all(windows, target_arch = "x86_64")))]
        {
            let _ = compare;
            None
        }
    }
}

impl Default for JitEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
struct CountedLoopKernel {
    _buffer: ExecutableBuffer,
    func: CountedLoopFn,
}

#[cfg(all(windows, target_arch = "x86_64"))]
struct CountedRandomLoopKernel {
    _buffer: ExecutableBuffer,
    func: CountedRandomLoopFn,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl CountedLoopKernel {
    fn new(compare: CompareOp, mul: i64, div: i64) -> Option<Self> {
        if div == 0 {
            return None;
        }
        if !matches!(compare, CompareOp::Lt | CompareOp::Lte) {
            return None;
        }
        if i32::try_from(mul).is_err() || i32::try_from(div).is_err() {
            return None;
        }

        let mut asm = MachineCode::default();
        asm.push(&[0x41, 0x54]); // push r12
        asm.push(&[0x4D, 0x89, 0xC4]); // mov r12, r8
        asm.push(&[0x48, 0x8B, 0x01]); // mov rax, [rcx]
        asm.push(&[0x4D, 0x8B, 0x14, 0x24]); // mov r10, [r12]
        asm.push(&[0x49, 0x89, 0xD1]); // mov r9, rdx

        let loop_start = asm.pos();
        asm.push(&[0x4C, 0x39, 0xC8]); // cmp rax, r9
        let body_jump = asm.jump(match compare {
            CompareOp::Lt => &[0x0F, 0x8C],  // jl
            CompareOp::Lte => &[0x0F, 0x8E], // jle
            _ => unreachable!(),
        });
        let exit_jump = asm.jump(&[0xE9]);

        let body = asm.pos();
        if div == 1 {
            if mul == 1 {
                asm.push(&[0x49, 0x01, 0xC2]); // add r10, rax
            } else {
                asm.push(&[0x49, 0x89, 0xC3]); // mov r11, rax
                asm.push(&[0x4D, 0x69, 0xDB]); // imul r11, r11, imm32
                asm.push_i32(mul as i32);
                asm.push(&[0x4D, 0x01, 0xDA]); // add r10, r11
            }
        } else {
            asm.push(&[0x49, 0x89, 0xC0]); // mov r8, rax
            if mul != 1 {
                asm.push(&[0x49, 0x89, 0xC3]); // mov r11, rax
                asm.push(&[0x4D, 0x69, 0xDB]); // imul r11, r11, imm32
                asm.push_i32(mul as i32);
                asm.push(&[0x4C, 0x89, 0xD8]); // mov rax, r11
            }
            asm.push(&[0x48, 0x99]); // cqo
            asm.push(&[0x49, 0xC7, 0xC3]); // mov r11, imm32
            asm.push_i32(div as i32);
            asm.push(&[0x49, 0xF7, 0xFB]); // idiv r11
            asm.push(&[0x49, 0x01, 0xC2]); // add r10, rax
            asm.push(&[0x4C, 0x89, 0xC0]); // mov rax, r8
        }
        asm.push(&[0x48, 0xFF, 0xC0]); // inc rax
        let loop_jump = asm.jump(&[0xE9]);

        let exit = asm.pos();
        asm.push(&[0x48, 0x89, 0x01]); // mov [rcx], rax
        asm.push(&[0x4D, 0x89, 0x14, 0x24]); // mov [r12], r10
        asm.push(&[0x41, 0x5C]); // pop r12
        asm.push(&[0xC3]); // ret

        asm.patch(body_jump, body);
        asm.patch(exit_jump, exit);
        asm.patch(loop_jump, loop_start);

        let buffer = ExecutableBuffer::new(asm.bytes)?;
        let func = unsafe { std::mem::transmute::<*const u8, CountedLoopFn>(buffer.ptr) };
        Some(Self {
            _buffer: buffer,
            func,
        })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl CountedRandomLoopKernel {
    fn new(compare: CompareOp) -> Option<Self> {
        if !matches!(compare, CompareOp::Lt | CompareOp::Lte) {
            return None;
        }

        let mut asm = MachineCode::default();
        asm.push(&[0x41, 0x54]); // push r12
        asm.push(&[0x41, 0x55]); // push r13
        asm.push(&[0x41, 0x56]); // push r14
        asm.push(&[0x41, 0x57]); // push r15

        asm.push(&[0x4D, 0x89, 0xC4]); // mov r12, r8 (target ptr)
        asm.push(&[0x4D, 0x89, 0xCD]); // mov r13, r9 (seed ptr)
        asm.push(&[0x49, 0x89, 0xD1]); // mov r9, rdx (limit)
        asm.push(&[0x4C, 0x8B, 0x11]); // mov r10, [rcx] (index)
        asm.push(&[0x4D, 0x8B, 0x1C, 0x24]); // mov r11, [r12] (target)
        asm.push(&[0x4C, 0x8B, 0x74, 0x24, 0x48]); // mov r14, [rsp+72] (min)
        asm.push(&[0x4C, 0x8B, 0x7C, 0x24, 0x50]); // mov r15, [rsp+80] (max)
        asm.push(&[0x4D, 0x29, 0xF7]); // sub r15, r14
        asm.push(&[0x49, 0xFF, 0xC7]); // inc r15 (span)

        let loop_start = asm.pos();
        asm.push(&[0x4D, 0x39, 0xCA]); // cmp r10, r9
        let body_jump = asm.jump(match compare {
            CompareOp::Lt => &[0x0F, 0x8C],  // jl
            CompareOp::Lte => &[0x0F, 0x8E], // jle
            _ => unreachable!(),
        });
        let exit_jump = asm.jump(&[0xE9]);

        let body = asm.pos();
        asm.push(&[0x49, 0x8B, 0x45, 0x00]); // mov rax, [r13]
        asm.push(&[0x49, 0xB8]); // mov r8, imm64
        asm.push_i64(6364136223846793005u64 as i64);
        asm.push(&[0x49, 0xF7, 0xE0]); // mul r8
        asm.push(&[0x48, 0x83, 0xC0, 0x01]); // add rax, 1
        asm.push(&[0x49, 0x89, 0x45, 0x00]); // mov [r13], rax
        asm.push(&[0x48, 0x31, 0xD2]); // xor rdx, rdx
        asm.push(&[0x49, 0xF7, 0xF7]); // div r15
        asm.push(&[0x4C, 0x01, 0xF2]); // add rdx, r14
        asm.push(&[0x49, 0x01, 0xD3]); // add r11, rdx
        asm.push(&[0x49, 0xFF, 0xC2]); // inc r10
        let loop_jump = asm.jump(&[0xE9]);

        let exit = asm.pos();
        asm.push(&[0x4C, 0x89, 0x11]); // mov [rcx], r10
        asm.push(&[0x4D, 0x89, 0x1C, 0x24]); // mov [r12], r11
        asm.push(&[0x41, 0x5F]); // pop r15
        asm.push(&[0x41, 0x5E]); // pop r14
        asm.push(&[0x41, 0x5D]); // pop r13
        asm.push(&[0x41, 0x5C]); // pop r12
        asm.push(&[0xC3]); // ret

        asm.patch(body_jump, body);
        asm.patch(exit_jump, exit);
        asm.patch(loop_jump, loop_start);

        let buffer = ExecutableBuffer::new(asm.bytes)?;
        let func = unsafe { std::mem::transmute::<*const u8, CountedRandomLoopFn>(buffer.ptr) };
        Some(Self {
            _buffer: buffer,
            func,
        })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Default)]
struct MachineCode {
    bytes: Vec<u8>,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl MachineCode {
    fn pos(&self) -> usize {
        self.bytes.len()
    }

    fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn push_i32(&mut self, value: i32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn push_i64(&mut self, value: i64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn jump(&mut self, opcode: &[u8]) -> usize {
        self.push(opcode);
        let disp_pos = self.pos();
        self.push_i32(0);
        disp_pos
    }

    fn patch(&mut self, disp_pos: usize, target: usize) {
        let next = disp_pos + 4;
        let rel = target as isize - next as isize;
        let rel = i32::try_from(rel).expect("relative jump out of range");
        self.bytes[disp_pos..disp_pos + 4].copy_from_slice(&rel.to_le_bytes());
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
struct ExecutableBuffer {
    ptr: *mut u8,
    _size: usize,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl ExecutableBuffer {
    fn new(bytes: Vec<u8>) -> Option<Self> {
        let size = bytes.len();
        if size == 0 {
            return None;
        }
        let ptr = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                size,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            ) as *mut u8
        };
        if ptr.is_null() {
            return None;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, size);
        }
        Some(Self { ptr, _size: size })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl Drop for ExecutableBuffer {
    fn drop(&mut self) {
        unsafe {
            let _ = VirtualFree(self.ptr.cast(), 0, MEM_RELEASE);
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
const MEM_COMMIT: u32 = 0x1000;
#[cfg(all(windows, target_arch = "x86_64"))]
const MEM_RESERVE: u32 = 0x2000;
#[cfg(all(windows, target_arch = "x86_64"))]
const MEM_RELEASE: u32 = 0x8000;
#[cfg(all(windows, target_arch = "x86_64"))]
const PAGE_EXECUTE_READWRITE: u32 = 0x40;

#[cfg(all(windows, target_arch = "x86_64"))]
unsafe extern "system" {
    fn VirtualAlloc(
        address: *const std::ffi::c_void,
        size: usize,
        allocation_type: u32,
        protect: u32,
    ) -> *mut std::ffi::c_void;

    fn VirtualFree(address: *mut std::ffi::c_void, size: usize, free_type: u32) -> i32;
}
