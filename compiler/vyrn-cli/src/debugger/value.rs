//! Reads a value of a stopped program out of its memory, by the type's layout
//! ([`vyrn_frontend::layout`]), and writes it as Vyrn source spells it.

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;
use vyrn_frontend::ast::{positional, Head, Intrinsic, Spellings, Type, TypeDecl};
use vyrn_frontend::layout::{
    array_block, in_layout_order, payload_words, shape_of, Leaf, Shape, Width,
};
use vyrn_frontend::prelude::layouts::{array, bounded_array, map};
use vyrn_frontend::types::{represented, resolve, resolved};

/// Where a value's bytes are.
#[derive(Debug, Clone)]
pub enum Place {
    /// An address in the program's memory.
    Memory(u64),
    /// Bytes taken out of wasm locals, laid out as memory would hold them.
    Taken(Arc<[u8]>, u32),
}

impl Place {
    fn past(&self, by: u32) -> Place {
        match self {
            Place::Memory(at) => Place::Memory(at.wrapping_add(by.into())),
            Place::Taken(bytes, at) => Place::Taken(bytes.clone(), at + by),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Value {
    pub ty: Type,
    pub at: Place,
}

/// What a value is made of.
pub enum Parts {
    /// Nothing to open: a number, a string, a function.
    None,
    Named(Vec<(String, Value)>),
    /// `len` values of one type, `stride` bytes apart.
    Row {
        len: u64,
        first: Value,
        stride: u32,
    },
    /// A map's entries, by their positions in its columns.
    Entries {
        at: Vec<u64>,
        key: (Value, u32),
        value: (Value, u32),
    },
}

/// A scalar, for an expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    Int(i128),
    Float(f64),
    Bool(bool),
    Text(String),
}

/// The [`View::most`] of a debugger, whose values open into their parts.
pub const LINE: usize = 160;

/// The most bytes of a string its text shows.
const STRING: u64 = 1 << 16;

/// A stopped program's memory and its types.
pub struct View<'a> {
    pub memory: &'a [u8],
    /// The text of a value ends with `…` once it is this long.
    pub most: usize,
    pub types: &'a HashMap<String, TypeDecl>,
    pub spellings: &'a Spellings,
}

/// The case a sum holds, and its payloads.
struct Case {
    name: String,
    /// Whether the payloads are the fields of a declared record.
    record: bool,
    inner: Vec<(String, Value)>,
}

/// The value's bytes lie outside memory, or its type has no layout.
struct Unreadable;

type Read<T> = Result<T, Unreadable>;

impl View<'_> {
    fn bytes<'b>(&'b self, at: &'b Place, off: u32, n: usize) -> Read<&'b [u8]> {
        let (bytes, at) = match at {
            Place::Memory(at) => (self.memory, *at),
            Place::Taken(bytes, at) => (&bytes[..], u64::from(*at)),
        };
        (usize::try_from(at).ok())
            .and_then(|at| at.checked_add(off as usize))
            .and_then(|from| bytes.get(from..from.checked_add(n)?))
            .ok_or(Unreadable)
    }

    fn word(&self, at: &Place, off: u32) -> Read<u64> {
        let b = self.bytes(at, off, 8)?;
        Ok(u64::from_le_bytes(b.try_into().expect("eight bytes")))
    }

    fn address(&self, at: &Place, off: u32) -> Read<u64> {
        match Width::of(self.types) {
            Width::W32 => self.half(at, off).map(u64::from),
            Width::W64 => self.word(at, off),
        }
    }

    fn half(&self, at: &Place, off: u32) -> Read<u32> {
        let b = self.bytes(at, off, 4)?;
        Ok(u32::from_le_bytes(b.try_into().expect("four bytes")))
    }

    fn size(&self, ty: &Type) -> Read<u32> {
        let layout = shape_of(ty, self.types).layout();
        layout.map(|l| l.size).map_err(|_| Unreadable)
    }

    /// The type as its declaration's module wrote it.
    pub fn type_name(&self, ty: &Type) -> String {
        self.spellings.unlinked(ty.to_string())
    }

    /// Writes `v`, cut at [`View::most`].
    pub fn text(&self, v: &Value) -> String {
        let mut out = String::new();
        self.write(v, &mut out, 0);
        out
    }

    fn write(&self, v: &Value, out: &mut String, depth: usize) {
        if out.len() > self.most || depth > 8 {
            out.push('…');
        } else if self.write_whole(v, out, depth).is_err() {
            out.push_str("<unreadable>");
        }
    }

    fn write_whole(&self, v: &Value, out: &mut String, depth: usize) -> Read<()> {
        if let Some(s) = self.scalar_of(v, STRING)? {
            match s {
                Scalar::Int(n) => _ = write!(out, "{n}"),
                Scalar::Float(x) => _ = write!(out, "{x:?}"),
                Scalar::Bool(b) => _ = write!(out, "{b}"),
                Scalar::Text(s) => {
                    out.push('"');
                    match s.char_indices().nth(self.most).filter(|_| depth > 0) {
                        Some((cut, _)) => {
                            vyrn_frontend::codec::escape_into(&s[..cut], out);
                            out.push('…');
                        }
                        None => vyrn_frontend::codec::escape_into(&s, out),
                    }
                    out.push('"');
                }
            }
            return Ok(());
        }
        let ty = resolve(&v.ty, self.types);
        if let Some(case) = self.case(v, &ty)? {
            out.push_str(&case.name);
            match (case.record, case.inner.is_empty()) {
                (_, true) => {}
                (true, _) => {
                    out.push(' ');
                    self.fields(out, &case.inner, true, "{ ", " }", depth);
                }
                (false, _) => self.fields(out, &case.inner, false, "(", ")", depth),
            }
            return Ok(());
        }
        match self.parts(v)? {
            Parts::Named(fields) => {
                if matches!(&ty, Type::Record(fs) if positional(fs)) {
                    self.fields(out, &fields, false, "(", ")", depth);
                    return Ok(());
                }
                if let Some(n) = vyrn_frontend::types::written_name(&v.ty, self.types) {
                    let _ = write!(out, "{n} ");
                }
                match fields.is_empty() {
                    true => out.push_str("{}"),
                    false => self.fields(out, &fields, true, "{ ", " }", depth),
                }
            }
            Parts::Row { len, first, stride } => self.list(out, "[", "]", len, |out, i| {
                self.write(&nth(&first, stride, i), out, depth + 1);
            }),
            Parts::Entries { at, .. } if at.is_empty() => out.push_str("[:]"),
            Parts::Entries { at, key, value } => {
                self.list(out, "[", "]", at.len() as u64, |out, i| {
                    let i = at[i as usize];
                    self.write(&nth(&key.0, key.1, i), out, depth + 1);
                    out.push_str(": ");
                    self.write(&nth(&value.0, value.1, i), out, depth + 1);
                })
            }
            Parts::None => match &ty {
                Type::Unit => out.push_str("()"),
                Type::Fn(..) | Type::Lazy(_) => out.push_str("<function>"),
                Type::App(Head::Intrinsic(Intrinsic::Task), _) => out.push_str("<task>"),
                Type::App(Head::Intrinsic(Intrinsic::Stream), _) => out.push_str("<stream>"),
                Type::Logger => out.push_str("<logger>"),
                _ => return Err(Unreadable),
            },
        }
        Ok(())
    }

    /// Writes `fields` in a list, with their names where `named`.
    fn fields(
        &self,
        out: &mut String,
        fields: &[(String, Value)],
        named: bool,
        open: &str,
        close: &str,
        depth: usize,
    ) {
        self.list(out, open, close, fields.len() as u64, |out, i| {
            let (name, field) = &fields[i as usize];
            if named {
                let _ = write!(out, "{name}: ");
            }
            self.write(field, out, depth + 1);
        });
    }

    fn list(
        &self,
        out: &mut String,
        open: &str,
        close: &str,
        len: u64,
        mut item: impl FnMut(&mut String, u64),
    ) {
        out.push_str(open);
        for i in 0..len {
            if i > 0 {
                out.push_str(", ");
            }
            if out.len() > self.most {
                out.push('…');
                break;
            }
            item(out, i);
        }
        out.push_str(close);
    }

    /// The value where it is a number, a `Bool` or a string.
    pub fn scalar(&self, v: &Value) -> Option<Scalar> {
        self.scalar_of(v, u64::MAX).ok().flatten()
    }

    /// The length in bytes of a string.
    pub fn byte_length(&self, v: &Value) -> Option<u64> {
        let string = resolved(&v.ty, self.types).is_string();
        string.then(|| self.block(v).ok()).flatten().map(|b| b.0)
    }

    /// [`View::scalar`], with the first `most` bytes of a string.
    fn scalar_of(&self, v: &Value, most: u64) -> Read<Option<Scalar>> {
        let ty = resolved(&v.ty, self.types);
        if ty.is_string() {
            let (len, first) = self.block(v)?;
            let bytes = self.bytes(&first, 0, len.min(most) as usize)?;
            return Ok(Some(Scalar::Text(String::from_utf8_lossy(bytes).into())));
        }
        let ty = represented(&ty, self.types);
        let int = |size: usize, signed: bool| -> Read<Scalar> {
            let mut wide = [0u8; 16];
            wide[..size].copy_from_slice(self.bytes(&v.at, 0, size)?);
            let n = i128::from_le_bytes(wide);
            let shift = 128 - 8 * size as u32;
            Ok(Scalar::Int(match signed {
                true => n << shift >> shift,
                false => n,
            }))
        };
        Ok(Some(match &*ty {
            Type::Int => int(8, true)?,
            Type::IntN { bits, signed } => int(usize::from(*bits / 8), *signed)?,
            Type::Bool => Scalar::Bool(self.bytes(&v.at, 0, 1)? != [0]),
            Type::Float => Scalar::Float(f64::from_bits(self.word(&v.at, 0)?)),
            Type::Float32 => {
                // Through its own text, so `0.1` does not show as the nearest `Float64`.
                let x = f32::from_bits(self.half(&v.at, 0)?);
                Scalar::Float(format!("{x:?}").parse().unwrap_or(f64::from(x)))
            }
            _ => return Ok(None),
        }))
    }

    /// The length and the first element's place of the heap block an array's word names.
    fn block(&self, v: &Value) -> Read<(u64, Place)> {
        let at = self.address(&v.at, 0)?;
        if at == 0 {
            return Ok((0, Place::Memory(0)));
        }
        let block = Place::Memory(at);
        let head = array_block();
        let len = self.word(&block, head.fields[array::LEN])?;
        Ok((len, block.past(head.size)))
    }

    /// Refuses a length whose elements would not fit in memory: the word is no length.
    fn row(&self, len: u64, first: Value) -> Read<Parts> {
        let stride = self.size(&first.ty)?;
        if len.saturating_mul(u64::from(stride)) > self.memory.len() as u64 {
            return Err(Unreadable);
        }
        Ok(Parts::Row { len, first, stride })
    }

    /// The case a sum holds.
    fn case(&self, v: &Value, ty: &Type) -> Read<Option<Case>> {
        let Type::Enum(cases) = ty else {
            return Ok(None);
        };
        let tag = self.word(&v.at, 0)? as usize;
        let case = cases.get(tag).ok_or(Unreadable)?;
        let mut slot = 1;
        let mut inner = Vec::new();
        for (i, ty) in case.payload.iter().enumerate() {
            let words = payload_words(ty, self.types);
            let at = v.at.past(8 * slot);
            slot += words as u32;
            // One word holds a scalar, or the address of anything wider.
            let boxed = words == 1
                && matches!(
                    shape_of(ty, self.types),
                    Shape::Struct(_) | Shape::Array(..) | Shape::Leaf(Leaf::V128)
                );
            let at = match boxed {
                true => Place::Memory(self.address(&at, 0)?),
                false => at,
            };
            let name = match case.payload.len() {
                1 => "value".to_string(),
                _ => i.to_string(),
            };
            let ty = ty.clone();
            inner.push((name, Value { ty, at }));
        }
        // A case that is a declared record holds its fields.
        let fields = match self.types.get(&case.name).map(|d| &d.base) {
            Some(Type::Record(fields)) if fields.len() == inner.len() => &fields[..],
            _ => &[],
        };
        for (f, (name, _)) in fields.iter().zip(&mut inner) {
            name.clone_from(&f.name);
        }
        Ok(Some(Case {
            name: self.spellings.written(&case.name).to_string(),
            record: !fields.is_empty(),
            inner,
        }))
    }

    /// What `v` is made of; nothing where it cannot be read.
    pub fn open(&self, v: &Value) -> Parts {
        self.parts(v).unwrap_or(Parts::None)
    }

    fn parts(&self, v: &Value) -> Read<Parts> {
        if self.scalar_of(v, 0)?.is_some() {
            return Ok(Parts::None);
        }
        let ty = represented(&v.ty, self.types);
        let part = |ty: &Type, at: Place| Value { ty: ty.clone(), at };
        if let Some(Case { record, inner, .. }) = self.case(v, &ty)? {
            // One payload opens as what it holds, so no level says only `value`.
            return Ok(match inner.as_slice() {
                [] => Parts::None,
                [(_, only)] if !record => match self.parts(only)? {
                    Parts::None => Parts::Named(inner),
                    opened => opened,
                },
                _ => Parts::Named(inner),
            });
        }
        if let Some(elem) = ty.array_of() {
            let (len, first) = self.block(v)?;
            return self.row(len, part(elem, first));
        }
        let layout = shape_of(&ty, self.types).layout();
        let layout = layout.map_err(|_| Unreadable)?;
        if let Some((k, val)) = ty.map_of() {
            let used = self.half(&v.at, layout.fields[map::USED])?;
            // A position whose hash is zero is a hole; the hashes follow the buckets, eight
            // bytes a position of the capacity.
            let buckets = 8 * u64::from(self.half(&v.at, layout.fields[map::CAP])?);
            let hashes = self.address(&v.at, layout.fields[map::IDX])?;
            let hashes = Place::Memory(hashes.checked_add(buckets).ok_or(Unreadable)?);
            let hashes = self.bytes(&hashes, 0, used as usize * 4)?;
            let live = hashes.chunks(4).zip(0..).filter(|(h, _)| *h != [0; 4]);
            let at = live.map(|(_, i)| i).collect();
            let column = |ty: &Type, field: usize| -> Read<(Value, u32)> {
                let first = Place::Memory(self.address(&v.at, layout.fields[field])?);
                let Parts::Row { first, stride, .. } = self.row(used.into(), part(ty, first))?
                else {
                    return Err(Unreadable);
                };
                Ok((first, stride))
            };
            return Ok(Parts::Entries {
                at,
                key: column(k, map::KEYS)?,
                value: column(val, map::VALS)?,
            });
        }
        if let Some((lanes, elem)) = ty.lanes() {
            return self.row(u64::from(lanes), part(&elem, v.at.clone()));
        }
        Ok(match (ty.as_inline(), &*ty) {
            (Some((Intrinsic::ArrayN, elem, n)), _) => {
                self.row(n as u64, part(elem, v.at.clone()))?
            }
            (Some((Intrinsic::BoundedArray, elem, _)), _) => {
                let len = self.word(&v.at, layout.fields[bounded_array::LEN])?;
                let first = v.at.past(layout.fields[bounded_array::INLINE]);
                self.row(len, part(elem, first))?
            }
            (_, Type::Record(fields)) => {
                let placed = in_layout_order(fields, self.types);
                // As declared, not as laid out.
                let field = |f: &vyrn_frontend::ast::Field| {
                    let i = placed.iter().position(|(g, _)| g.name == f.name)?;
                    Some((f.name.clone(), part(&f.ty, v.at.past(layout.fields[i]))))
                };
                Parts::Named(fields.iter().filter_map(field).collect())
            }
            _ => Parts::None,
        })
    }

    /// Lays the scalars `words` out as `ty`'s layout holds them: how a value in wasm
    /// locals is read as one in memory.
    pub fn taken(&self, ty: &Type, words: &mut dyn Iterator<Item = u128>) -> Option<Value> {
        let shape = shape_of(ty, self.types);
        let mut bytes = vec![0; shape.layout().ok()?.size as usize];
        fill(&shape, 0, &mut bytes, words)?;
        Some(Value {
            ty: ty.clone(),
            at: Place::Taken(bytes.into(), 0),
        })
    }

    /// Whether a value of `ty` is one wasm value, and not an address of its layout.
    pub fn is_leaf(&self, ty: &Type) -> bool {
        matches!(shape_of(ty, self.types), Shape::Leaf(_))
    }
}

/// The value `i` places after `first`.
pub fn nth(first: &Value, stride: u32, i: u64) -> Value {
    Value {
        ty: first.ty.clone(),
        at: first.at.past(stride.wrapping_mul(i as u32)),
    }
}

fn fill(
    shape: &Shape,
    at: u32,
    bytes: &mut [u8],
    words: &mut dyn Iterator<Item = u128>,
) -> Option<()> {
    match shape {
        Shape::Void => {}
        Shape::Leaf(l) => {
            let (at, n) = (at as usize, l.size() as usize);
            bytes[at..at + n].copy_from_slice(&words.next()?.to_le_bytes()[..n]);
        }
        Shape::Struct(members) => {
            for (m, off) in members.iter().zip(shape.layout().ok()?.fields) {
                fill(m, at + off, bytes, words)?;
            }
        }
        Shape::Array(n, elem) => {
            let stride = elem.layout().ok()?.size;
            for i in 0..*n as u32 {
                fill(elem, at + i * stride, bytes, words)?;
            }
        }
    }
    Some(())
}
