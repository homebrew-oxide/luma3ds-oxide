// SPDX-License-Identifier: GPL-3.0-or-later
//! Hardware registers at fixed addresses.
#![no_std]

use core::marker::PhantomData;
use core::ptr;

mod sealed {
    pub trait Width: Copy {}
    impl Width for u8 {}
    impl Width for u16 {}
    impl Width for u32 {}
    impl Width for u64 {}
}

/// Widths that a register can have.
pub trait Width: sealed::Width {}
impl<T: sealed::Width> Width for T {}

/// One hardware register.
///
/// Registers whose value can break memory safety, such as the addresses of a DMA unit, have to stay
/// private in their driver, or be written through [`Self::as_ptr`].
#[derive(Clone, Copy, Debug)]
pub struct Reg<T> {
    address: usize,
    width: PhantomData<fn() -> T>,
}

impl<T: Width> Reg<T> {
    /// # Safety
    ///
    /// `address` must belong to a register of this width that the running processor can access for
    /// as long as the program runs. No value that [`Self::write`] stores there and no read may break
    /// memory safety.
    pub const unsafe fn new(address: usize) -> Self {
        Self {
            address,
            width: PhantomData,
        }
    }

    pub const fn as_ptr(self) -> *mut T {
        ptr::with_exposed_provenance_mut(self.address)
    }

    #[inline(always)]
    pub fn read(self) -> T {
        // SAFETY: `new` requires a register that can be read.
        unsafe { self.as_ptr().read_volatile() }
    }

    #[inline(always)]
    pub fn write(self, value: T) {
        // SAFETY: `new` requires a register that takes any value.
        unsafe { self.as_ptr().write_volatile(value) }
    }

    /// Writes what `change` makes of the current value.
    #[inline(always)]
    pub fn update(self, change: impl FnOnce(T) -> T) {
        self.write(change(self.read()));
    }
}

/// `N` equal registers, `STRIDE` bytes apart.
#[derive(Clone, Copy, Debug)]
pub struct Regs<T, const N: usize, const STRIDE: usize> {
    first: Reg<T>,
}

impl<T: Width, const N: usize, const STRIDE: usize> Regs<T, N, STRIDE> {
    /// # Safety
    ///
    /// The rules of [`Reg::new`] count for all registers from `address` on.
    pub const unsafe fn new(address: usize) -> Self {
        // SAFETY: forwarded to the caller.
        let first = unsafe { Reg::new(address) };
        Self { first }
    }

    /// # Panics
    ///
    /// If there is no register `index`.
    #[inline(always)]
    pub const fn at(self, index: usize) -> Reg<T> {
        assert!(index < N);
        // SAFETY: `new` covers every register below `N`.
        unsafe { Reg::new(self.first.address + index * STRIDE) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaches_its_register() {
        let mut memory = [0u32; 8];
        let base = memory.as_mut_ptr().expose_provenance();
        // SAFETY: the address belongs to the array, which outlives the registers.
        let (one, many) = unsafe { (Reg::<u32>::new(base + 4), Regs::<u16, 4, 8>::new(base)) };
        one.write(5);
        one.update(|value| value | 0x10);
        many.at(3).write(0xBEEF);
        assert_eq!(one.read(), 0x15);
        assert_eq!(many.at(3).read(), 0xBEEF);
        assert_eq!(memory, [0, 0x15, 0, 0, 0, 0, 0xBEEF, 0]);
    }

    #[test]
    #[should_panic]
    fn refuses_registers_behind_the_last() {
        // SAFETY: never accessed.
        unsafe { Regs::<u8, 2, 1>::new(0x1000) }.at(2);
    }
}
