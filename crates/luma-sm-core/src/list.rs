// SPDX-License-Identifier: MIT
/// An ordered list of slot numbers. The order is the order of the handles that are waited for.
pub(crate) struct List<const N: usize> {
    items: [u8; N],
    len: usize,
}

impl<const N: usize> List<N> {
    pub const fn new() -> Self {
        Self {
            items: [0; N],
            len: 0,
        }
    }

    pub fn items(&self) -> &[u8] {
        &self.items[..self.len]
    }

    pub fn push_back(&mut self, item: u8) {
        self.items[self.len] = item;
        self.len += 1;
    }

    pub fn push_front(&mut self, item: u8) {
        self.items.copy_within(..self.len, 1);
        self.items[0] = item;
        self.len += 1;
    }

    pub fn remove(&mut self, item: u8) {
        if let Some(at) = self.items().iter().position(|&other| other == item) {
            self.items.copy_within(at + 1..self.len, at);
            self.len -= 1;
        }
    }
}
