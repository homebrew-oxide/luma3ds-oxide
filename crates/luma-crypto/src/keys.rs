// SPDX-License-Identifier: GPL-3.0-or-later

use core::fmt;

/// The build had no value for a key that the console needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MissingKey(pub &'static str);

impl fmt::Display for MissingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "This build of Luma3DS has no key\n{}.", self.0)
    }
}

impl core::error::Error for MissingKey {}

/// A key and its name in the key file.
#[derive(Clone, Copy)]
pub struct Key<const SIZE: usize> {
    pub name: &'static str,
    pub value: Option<[u8; SIZE]>,
}

impl<const SIZE: usize> Key<SIZE> {
    pub const fn get(&self) -> Result<&[u8; SIZE], MissingKey> {
        match &self.value {
            Some(value) => Ok(value),
            None => Err(MissingKey(self.name)),
        }
    }
}

#[allow(non_upper_case_globals)]
mod values {
    include!(concat!(env!("OUT_DIR"), "/key_values.rs"));
}

macro_rules! keys {
    ($($(#[$attribute:meta])* $name:ident: $size:literal,)*) => {
        /// Keys that the boot ROM does not leave behind.
        ///
        /// Consoles for developers use the ones with `dev`, all others those with `retail`.
        #[derive(Clone, Copy)]
        pub struct Keys {
            $($(#[$attribute])* pub $name: Key<$size>,)*
        }

        impl Keys {
            /// The keys that were known when the program was built.
            pub const BUILT_IN: Self = Self {
                $($name: Key { name: stringify!($name), value: values::$name },)*
            };

            pub const NONE: Self = Self {
                $($name: Key { name: stringify!($name), value: None },)*
            };
        }
    };
}
include!("key_list.rs");
