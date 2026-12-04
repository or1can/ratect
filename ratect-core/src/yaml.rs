// Copyright 2026 Orican Ltd.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Reading Batect-format YAML text — the one `noyalib` configuration every
//! read into the config model goes through (a config file, `project_name_of`'s
//! YAML branch, a config vars file, and the unit tests that parse one), so
//! none of them can drift from the others. A read into `noyalib::Value`s
//! goes through it too where its view has to match the config model's —
//! [`load_all`], which a config file's native-field scan reads — though
//! `plain_scalar_strings` changes nothing there: it only changes what a
//! string target receives, so a test reading a `Value` doesn't need it.
//!
//! **A string is the scalar as written.** Batect reads every text field
//! with kaml's `decodeString`, which returns a scalar's source text whatever
//! type it looks like, so `F: 12.6000` is `"12.6000"` and `V: 0x10` is
//! `"0x10"` (#378, #376, #324). `noyalib`'s `plain_scalar_strings` does the
//! same for any `String` target. A visitor that accepts the resolved number
//! and calls `to_string()` instead (as `deserialize_scalar_string_map` once
//! did) can't: the number has already lost its spelling.
//!
//! **Except a null, which is no string at all.** `plain_scalar_strings`
//! hands a plain null — an empty value, `~`, `null` — to a `String` target as
//! its text too, so on its own it would turn every `KEY:` with nothing after
//! it into `""` where kaml's non-null `decodeString` refuses it. [`from_str`]
//! therefore wraps the deserializer in [`Refusing`], which reads every
//! string as an `Option` first and refuses the `None` — *inside* the parse,
//! so `noyalib` still locates the error at its entry. An `Option<String>`
//! field is untouched: serde asks it for an option itself, and a null there
//! still means left out.
//!
//! **A refused null says it is null** (#542). `Refusing` reads a flag, a
//! number and an enum the same way as a string — without it `noyalib`
//! reports a null flag as a mismatch with `other`, and reads a null enum as
//! a variant named `~`. A visitor that doesn't read a null at all (a size, a
//! volume entry) is refused by serde's default as an `Option value`;
//! `Refusing` rewords exactly that default to `null`, and leaves a
//! visitor's own refusal as it wrote it. `noyalib` adds the location and
//! path, which name the field and what it belongs to. A struct is the
//! exception: `noyalib` reads a null one as an empty mapping, so it loads if
//! nothing in it is required and otherwise reports what is missing.
//!
//! What `Refusing` can't reach, none of it used by the config model today:
//! a mapping key, which `noyalib` reads with its own key deserializer, so
//! `~: a` is the key `"~"` (as it was before this module existed); a `char`,
//! which `noyalib` reads through its own string read internally; and
//! anything serde buffers before deserializing it — `#[serde(untagged)]`,
//! `#[serde(flatten)]`, an internally tagged enum — where a string target
//! gets the resolved value, so `1.50` is refused as a float, as without the
//! option. Adding one of those to the model loses the text as written.
//!
//! **A key given twice in one mapping is refused** (#372), at any depth,
//! as kaml refuses it — `noyalib`'s default keeps the last value, which
//! silently changed which task or container definition ran. The refusal
//! names the key, its path and its second occurrence's line. A key set
//! beside a merge key (`<<: *base`) overrides the merged one rather than
//! repeating it, also as in kaml, and the same key in two mappings is two
//! keys.
//!
//! **A byte order mark inside a line is text** (`noyalib`'s
//! `byte_order_marks_in_text`). kaml's snakeyaml-engine counts U+FEFF as
//! printable and skips one only where the stream opens, so Batect keeps one in
//! an unquoted key, value or comment; `noyalib`'s default refuses it there, as
//! YAML 1.2.2 does. Two edges still differ from Batect. One at the very start
//! of a line, other than the one that opens the stream, is refused, or skipped
//! where it opens a document prefix; Batect reads it as text, or refuses the
//! file. One in an anchor name is refused; Batect keeps it in the name. Every
//! non-printable character (a C0 control other than tab and the line breaks,
//! DEL, a C1 control other than NEL, U+FFFE and U+FFFF) is refused outside a
//! quoted scalar by both.
//!
//! **A field whose reading depends on the format.** Its reader asks
//! [`reading_batect_format`] — true only inside [`from_str`], so the YAML file
//! being read decides. `config::reading_batect_format`'s callers are the
//! fields that do.
//!
//! **An error is one line, escaped** (#770). `noyalib` quotes a key in the
//! path it reports and in its own messages (`unknown field: x`) as written, so
//! [`from_str`] escapes the whole message, which never has a line of its own:
//! a key or value with a line break in it can't add a line to the error. A
//! message that already quotes its value escaped is unchanged by it.
//!
//! **On `noyalib`'s AST path too.** A YAML tag (`!!int 7`, `!custom`)
//! anywhere in a document sends the whole document through `noyalib`'s AST
//! loader instead, which keeps a plain scalar's text the same way since
//! `noyalib` 0.0.59 (sebastienrousseau/noyalib#494); before that it
//! re-formatted the resolved value, `3.10` becoming `3.1`.

use serde::de::{self, DeserializeOwned, DeserializeSeed, Deserializer, Visitor};
use std::cell::Cell;
use std::fmt;

use crate::ui::printable;

thread_local! {
    /// Whether a [`from_str`] is in progress on this thread.
    static READING: Cell<bool> = const { Cell::new(false) };
}

/// Deserializes `text` as Batect-format YAML — see the module notes.
pub(crate) fn from_str<T: DeserializeOwned + 'static>(text: &str) -> noyalib::Result<T> {
    let _reading = Reading::start();
    let Document(value) = noyalib::from_str_with_config(text, &parser_config())
        .map_err(|error| noyalib::Error::Custom(printable(&error.to_string())))?;
    Ok(value)
}

/// Every document in `text`, read as [`noyalib::Value`]s under the same
/// configuration as [`from_str`], so a key given twice is refused here too
/// rather than read as its last value.
pub(crate) fn load_all(text: &str) -> noyalib::Result<Vec<noyalib::Value>> {
    noyalib::load_all_with_config(text, &parser_config())
        .and_then(|documents| documents.collect())
        .map_err(|error| noyalib::Error::Custom(printable(&error.to_string())))
}

/// The one `noyalib` configuration — see the module notes.
fn parser_config() -> noyalib::ParserConfig {
    let mut config = noyalib::ParserConfig::new()
        .plain_scalar_strings(true)
        .duplicate_key_policy(noyalib::DuplicateKeyPolicy::Error);
    config.byte_order_marks_in_text = true;
    config
}

/// Whether the text being read is Batect-format YAML. See the module notes.
pub(crate) fn reading_batect_format() -> bool {
    READING.with(Cell::get)
}

/// Marks a [`from_str`] in progress until dropped, restoring what it found
/// even if the read panics.
struct Reading(bool);

impl Reading {
    fn start() -> Self {
        Reading(READING.with(|reading| reading.replace(true)))
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READING.with(|reading| reading.set(self.0));
    }
}

/// A whole document, read through [`Refusing`].
struct Document<T>(T);

impl<'de, T: de::Deserialize<'de>> de::Deserialize<'de> for Document<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(Refusing(deserializer)).map(Document)
    }
}

/// Wraps a deserializer — and every deserializer, visitor, seed and access
/// reached through it — so that a [`NonNullRead`] target refuses a null,
/// and a visitor's default refusal of one says it is null. Everything else
/// is passed through untouched.
struct Refusing<X>(X);

/// A value no null can stand for: a string, a scalar, or an enum.
#[derive(Clone, Copy)]
enum NonNullRead {
    Str,
    Bool,
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
    F32,
    F64,
    Enum(&'static str, &'static [&'static str]),
}

/// The visitor a [`NonNullRead`] target is read through: a `None` is
/// refused, and anything else is read as what was asked for.
struct NonNull<V>(NonNullRead, V);

impl<'de, V: Visitor<'de>> Visitor<'de> for NonNull<V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        self.1.expecting(formatter)
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Err(E::invalid_type(de::Unexpected::Other("null"), &self))
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        let visitor = Refusing(self.1);
        match self.0 {
            NonNullRead::Str => deserializer.deserialize_str(visitor),
            NonNullRead::Bool => deserializer.deserialize_bool(visitor),
            NonNullRead::I8 => deserializer.deserialize_i8(visitor),
            NonNullRead::I16 => deserializer.deserialize_i16(visitor),
            NonNullRead::I32 => deserializer.deserialize_i32(visitor),
            NonNullRead::I64 => deserializer.deserialize_i64(visitor),
            NonNullRead::I128 => deserializer.deserialize_i128(visitor),
            NonNullRead::U8 => deserializer.deserialize_u8(visitor),
            NonNullRead::U16 => deserializer.deserialize_u16(visitor),
            NonNullRead::U32 => deserializer.deserialize_u32(visitor),
            NonNullRead::U64 => deserializer.deserialize_u64(visitor),
            NonNullRead::U128 => deserializer.deserialize_u128(visitor),
            NonNullRead::F32 => deserializer.deserialize_f32(visitor),
            NonNullRead::F64 => deserializer.deserialize_f64(visitor),
            NonNullRead::Enum(name, variants) => {
                deserializer.deserialize_enum(name, variants, visitor)
            }
        }
    }
}

macro_rules! non_null_deserialize {
    ($($method:ident => $read:ident),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
            self.0.deserialize_option(NonNull(NonNullRead::$read, visitor))
        }
    )*};
}

macro_rules! forward_deserialize {
    ($($method:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, $($arg: $ty,)* visitor: V) -> Result<V::Value, D::Error> {
            self.0.$method($($arg,)* Refusing(visitor))
        }
    )*};
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Refusing<D> {
    type Error = D::Error;

    non_null_deserialize! {
        deserialize_str => Str, deserialize_string => Str, deserialize_bool => Bool,
        deserialize_i8 => I8, deserialize_i16 => I16, deserialize_i32 => I32,
        deserialize_i64 => I64, deserialize_i128 => I128, deserialize_u8 => U8,
        deserialize_u16 => U16, deserialize_u32 => U32, deserialize_u64 => U64,
        deserialize_u128 => U128, deserialize_f32 => F32, deserialize_f64 => F64,
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.0
            .deserialize_option(NonNull(NonNullRead::Enum(name, variants), visitor))
    }

    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }

    forward_deserialize! {
        deserialize_any(), deserialize_char(), deserialize_bytes(),
        deserialize_byte_buf(), deserialize_option(), deserialize_unit(),
        deserialize_unit_struct(name: &'static str),
        deserialize_newtype_struct(name: &'static str), deserialize_seq(),
        deserialize_tuple(len: usize),
        deserialize_tuple_struct(name: &'static str, len: usize), deserialize_map(),
        deserialize_struct(name: &'static str, fields: &'static [&'static str]),
        deserialize_identifier(), deserialize_ignored_any(),
    }
}

macro_rules! forward_visit {
    ($($method:ident($ty:ty)),* $(,)?) => {$(
        fn $method<E: de::Error>(self, v: $ty) -> Result<Self::Value, E> {
            self.0.$method(v)
        }
    )*};
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Refusing<V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        self.0.expecting(formatter)
    }

    forward_visit! {
        visit_bool(bool), visit_i8(i8), visit_i16(i16), visit_i32(i32), visit_i64(i64),
        visit_i128(i128), visit_u8(u8), visit_u16(u16), visit_u32(u32), visit_u64(u64),
        visit_u128(u128), visit_f32(f32), visit_f64(f64), visit_char(char),
        visit_str(&str), visit_borrowed_str(&'de str), visit_string(String),
        visit_bytes(&[u8]), visit_borrowed_bytes(&'de [u8]), visit_byte_buf(Vec<u8>),
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        let refusal = DefaultRefusal::new(de::Unexpected::Option, &self);
        refusal.reworded(self.0.visit_none())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        let refusal = DefaultRefusal::new(de::Unexpected::Unit, &self);
        refusal.reworded(self.0.visit_unit())
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        self.0.visit_some(Refusing(deserializer))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        self.0.visit_newtype_struct(Refusing(deserializer))
    }

    fn visit_seq<A: de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        self.0.visit_seq(Refusing(seq))
    }

    fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        self.0.visit_map(Refusing(map))
    }

    fn visit_enum<A: de::EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
        self.0.visit_enum(Refusing(data))
    }
}

/// A visitor that doesn't read a null refuses it as serde's default does,
/// calling it an `Option value` or a `unit value`. That refusal — and only
/// that one, so a visitor's own message stands — is reworded to say it was
/// a null.
struct DefaultRefusal<E> {
    default: String,
    null: E,
}

impl<E: de::Error> DefaultRefusal<E> {
    fn new(unexpected: de::Unexpected, expected: &dyn de::Expected) -> Self {
        DefaultRefusal {
            default: E::invalid_type(unexpected, expected).to_string(),
            null: E::invalid_type(de::Unexpected::Other("null"), expected),
        }
    }

    fn reworded<T>(self, result: Result<T, E>) -> Result<T, E> {
        result.map_err(|e| {
            if e.to_string() == self.default {
                self.null
            } else {
                e
            }
        })
    }
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Refusing<S> {
    type Value = S::Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<S::Value, D::Error> {
        self.0.deserialize(Refusing(deserializer))
    }
}

impl<'de, A: de::SeqAccess<'de>> de::SeqAccess<'de> for Refusing<A> {
    type Error = A::Error;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, A::Error> {
        self.0.next_element_seed(Refusing(seed))
    }

    fn size_hint(&self) -> Option<usize> {
        self.0.size_hint()
    }
}

impl<'de, A: de::MapAccess<'de>> de::MapAccess<'de> for Refusing<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        // `noyalib` reads a key — and locates an unknown one — through its
        // own key deserializer, which must see the seed unwrapped. A null
        // key is therefore its text, not refused (see the module notes).
        self.0.next_key_seed(seed)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, A::Error> {
        self.0.next_value_seed(Refusing(seed))
    }

    fn size_hint(&self) -> Option<usize> {
        self.0.size_hint()
    }
}

impl<'de, A: de::EnumAccess<'de>> de::EnumAccess<'de> for Refusing<A> {
    type Error = A::Error;
    type Variant = Refusing<A::Variant>;

    fn variant_seed<S: DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, Self::Variant), A::Error> {
        self.0
            .variant_seed(Refusing(seed))
            .map(|(value, variant)| (value, Refusing(variant)))
    }
}

impl<'de, A: de::VariantAccess<'de>> de::VariantAccess<'de> for Refusing<A> {
    type Error = A::Error;

    fn unit_variant(self) -> Result<(), A::Error> {
        self.0.unit_variant()
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, A::Error> {
        self.0.newtype_variant_seed(Refusing(seed))
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, A::Error> {
        self.0.tuple_variant(len, Refusing(visitor))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, A::Error> {
        self.0.struct_variant(fields, Refusing(visitor))
    }
}

#[cfg(test)]
#[path = "yaml_tests.rs"]
mod tests;
