//! Fixed-size device records borrow the validated request until a mutation.
//! Keep the header with the payload so that the first copy is already the
//! complete ABI transition buffer, including for a header-only change.
use crate::INVALID;
use std::{
    borrow::Cow,
    marker::PhantomData,
    ops::{Deref, DerefMut},
};
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned};

pub struct Record<'a, T> {
    bytes: Cow<'a, [u8]>,
    device: PhantomData<T>,
}

impl<'a, T: Default + FromBytes + IntoBytes + Immutable + KnownLayout + Unaligned> Record<'a, T> {
    pub fn decode(bytes: &'a [u8], validate: fn(&T) -> Result<(), String>) -> Result<Self, String> {
        let bytes = if bytes.is_empty() {
            let mut initial = Vec::with_capacity(3 + size_of::<T>());
            initial.extend([1, 2, 0]);
            initial.extend_from_slice(T::default().as_bytes());
            Cow::Owned(initial)
        } else {
            Cow::Borrowed(bytes)
        };
        let payload = bytes.get(3..).ok_or(INVALID)?;
        validate(T::ref_from_bytes(payload).map_err(|_| INVALID)?)?;
        Ok(Self {
            bytes,
            device: PhantomData,
        })
    }

    pub fn encode(self, header: [u8; 3]) -> Vec<u8> {
        let mut bytes = self.bytes.into_owned();
        bytes[..3].copy_from_slice(&header);
        bytes
    }
}

// Construction checks the exact size. The payload is alignment-one and
// neither typed writes nor cloning the full record can change its length.
impl<T: FromBytes + Immutable + KnownLayout + Unaligned> Deref for Record<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        T::ref_from_bytes(&self.bytes[3..]).expect("validated device record")
    }
}

impl<T: FromBytes + IntoBytes + Immutable + KnownLayout + Unaligned> DerefMut for Record<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        T::mut_from_bytes(&mut self.bytes.to_mut()[3..]).expect("validated device record")
    }
}
