//! Packed CBOR uses field ordinals, including slots skipped by Serde.
use super::{CodecError as Error, CodecResult as Result, invalid, limits::Output};
use serde::{Serialize, Serializer, ser};
use std::fmt;

impl ser::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Box::new(crate::Error(msg.to_string()))
    }
}

pub(super) struct Encoder<'a>(pub(super) &'a mut Output);

impl Encoder<'_> {
    #[inline]
    fn head(&mut self, major: u8, n: u64) -> Result<()> {
        let prefix = major << 5;
        if n <= 23 {
            return self.0.append(&[prefix | n as u8]);
        }
        self.wide(prefix, n)
    }

    #[inline]
    fn wide(&mut self, prefix: u8, n: u64) -> Result<()> {
        let [a, b, c, d, e, f, g, h] = n.to_be_bytes();
        match n {
            0..=0xff => self.0.append(&[prefix | 24, h]),
            0x100..=0xffff => self.0.append(&[prefix | 25, g, h]),
            0x1_0000..=0xffff_ffff => self.0.append(&[prefix | 26, e, f, g, h]),
            _ => self.0.append(&[prefix | 27, a, b, c, d, e, f, g, h]),
        }
    }

    fn container(&mut self, major: u8, len: Option<usize>) -> Result<()> {
        let len = len.ok_or_else(|| invalid("CBOR requires a definite length"))?;
        self.head(major, len as u64)
    }

    // Only newtype and tuple variants use the (possibly renamed) text key.
    fn named_variant(&mut self, name: &str) -> Result<()> {
        self.0.append(&[0xa1])?;
        Encoder(self.0).serialize_str(name)
    }
}

impl<'a> Serializer for Encoder<'a> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Fields<'a>;
    type SerializeStructVariant = Fields<'a>;

    fn is_human_readable(&self) -> bool {
        false
    }
    fn serialize_bool(self, v: bool) -> Result<()> {
        self.0.append(&[0xf4 | u8::from(v)])
    }
    fn serialize_i8(self, v: i8) -> Result<()> {
        self.serialize_i64(v.into())
    }
    fn serialize_i16(self, v: i16) -> Result<()> {
        self.serialize_i64(v.into())
    }
    fn serialize_i32(self, v: i32) -> Result<()> {
        self.serialize_i64(v.into())
    }
    fn serialize_i64(mut self, v: i64) -> Result<()> {
        if v < 0 {
            self.head(1, !(v as u64))
        } else {
            self.head(0, v as u64)
        }
    }
    fn serialize_u8(self, v: u8) -> Result<()> {
        self.serialize_u64(v.into())
    }
    fn serialize_u16(self, v: u16) -> Result<()> {
        self.serialize_u64(v.into())
    }
    #[inline]
    fn serialize_u32(self, v: u32) -> Result<()> {
        self.serialize_u64(v.into())
    }
    #[inline]
    fn serialize_u64(mut self, v: u64) -> Result<()> {
        self.head(0, v)
    }
    fn serialize_f32(self, _: f32) -> Result<()> {
        Err(invalid("CBOR floats are unsupported"))
    }
    fn serialize_f64(self, _: f64) -> Result<()> {
        Err(invalid("CBOR floats are unsupported"))
    }
    fn serialize_char(self, v: char) -> Result<()> {
        self.serialize_str(v.encode_utf8(&mut [0; 4]))
    }
    fn serialize_str(mut self, v: &str) -> Result<()> {
        self.head(3, v.len() as u64)?;
        self.0.append(v.as_bytes())
    }
    fn serialize_bytes(mut self, bytes: &[u8]) -> Result<()> {
        if !self.0.bundle {
            return Err(invalid(
                "CBOR byte strings are unsupported in native projects",
            ));
        }
        self.head(2, bytes.len() as u64)?;
        self.0.append(bytes)
    }
    fn serialize_none(self) -> Result<()> {
        self.serialize_unit()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<()> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<()> {
        self.0.append(&[0xf6])
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<()> {
        self.serialize_unit()
    }
    fn serialize_unit_variant(self, _: &'static str, idx: u32, _: &'static str) -> Result<()> {
        self.serialize_u32(idx)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<()> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<()> {
        self.named_variant(variant)?;
        value.serialize(self)
    }
    fn serialize_seq(mut self, len: Option<usize>) -> Result<Self> {
        self.container(4, len)?;
        Ok(self)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, _: &'static str, len: usize) -> Result<Self> {
        self.serialize_tuple(len)
    }
    fn serialize_tuple_variant(
        mut self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self> {
        self.named_variant(variant)?;
        self.serialize_tuple(len)
    }
    fn serialize_map(mut self, len: Option<usize>) -> Result<Self> {
        self.container(5, len)?;
        Ok(self)
    }
    fn serialize_struct(mut self, _: &'static str, len: usize) -> Result<Fields<'a>> {
        self.head(5, len as u64)?;
        Ok(Fields {
            enc: self,
            index: 0,
        })
    }
    fn serialize_struct_variant(
        mut self,
        _: &'static str,
        idx: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Fields<'a>> {
        self.0.append(&[0xa1])?;
        self.head(0, idx.into())?;
        self.serialize_struct(variant, len)
    }
}

macro_rules! container {
    ($trait:ident, $($method:ident),+) => {
        impl ser::$trait for Encoder<'_> {
            type Ok = ();
            type Error = Error;

            $(fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<()> {
                value.serialize(Encoder(self.0))
            })+

            fn end(self) -> Result<()> {
                Ok(())
            }
        }
    };
}
container!(SerializeSeq, serialize_element);
container!(SerializeTuple, serialize_element);
container!(SerializeTupleStruct, serialize_field);
container!(SerializeTupleVariant, serialize_field);
container!(SerializeMap, serialize_key, serialize_value);

pub(super) struct Fields<'a> {
    enc: Encoder<'a>,
    index: u64,
}

impl ser::SerializeStruct for Fields<'_> {
    type Ok = ();
    type Error = Error;

    #[inline]
    fn serialize_field<T: ?Sized + Serialize>(&mut self, _: &'static str, value: &T) -> Result<()> {
        self.enc.head(0, self.index)?;
        self.index += 1;
        value.serialize(Encoder(self.enc.0))
    }
    fn skip_field(&mut self, _: &'static str) -> Result<()> {
        self.index += 1;
        Ok(())
    }
    fn end(self) -> Result<()> {
        Ok(())
    }
}

impl ser::SerializeStructVariant for Fields<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<()> {
        ser::SerializeStruct::serialize_field(self, key, value)
    }
    fn skip_field(&mut self, key: &'static str) -> Result<()> {
        ser::SerializeStruct::skip_field(self, key)
    }
    fn end(self) -> Result<()> {
        Ok(())
    }
}
