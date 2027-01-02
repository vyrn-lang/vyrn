//! The finished module as the generator reads it.

use crate::inline::{self, Given, Small};
use wasmparser::{
    CompositeInnerType, ConstExpr, DataKind, ExternalKind, FuncType, FunctionBody, Operator,
    Parser, Payload, TypeRef, ValType,
};

/// A function the host gives.
pub struct Import<'a> {
    pub space: &'a str,
    pub name: &'a str,
    pub ty: u32,
}

/// A global: a word of the instance, which starts at `init`.
pub struct Global {
    pub ty: ValType,
    pub init: i64,
}

pub struct Module<'a> {
    pub types: Vec<FuncType>,
    pub imports: Vec<Import<'a>>,
    /// The types of the module's own functions, whose indices follow the imports'.
    pub funcs: Vec<u32>,
    pub bodies: Vec<FunctionBody<'a>>,
    /// The functions after those of the file: each is one of them with some of its arguments
    /// known. By that function and the arguments, its place.
    pub given: Given,
    /// Whether each only reads ([`Module::reads`]).
    pub readers: Vec<bool>,
    /// Each of them that may stand in its callers.
    pub small: Vec<Option<Small<'a>>>,
    pub globals: Vec<Global>,
    /// Whether an address has 64 bits.
    pub wide: bool,
    /// The memory's first and largest size, in pages.
    pub pages: (u64, Option<u64>),
    pub exports: Vec<(&'a str, ExternalKind, u32)>,
    pub data: Vec<(u64, &'a [u8])>,
}

impl<'a> Module<'a> {
    /// Reads `wasm`, or says what in it the generator does not take.
    pub fn read(wasm: &'a [u8]) -> Result<Module<'a>, String> {
        let mut m = Module {
            types: Vec::new(),
            imports: Vec::new(),
            funcs: Vec::new(),
            bodies: Vec::new(),
            given: Given::default(),
            readers: Vec::new(),
            small: Vec::new(),
            globals: Vec::new(),
            wide: false,
            pages: (0, None),
            exports: Vec::new(),
            data: Vec::new(),
        };
        let bad = |e: wasmparser::BinaryReaderError| e.to_string();
        for part in Parser::new(0).parse_all(wasm) {
            match part.map_err(bad)? {
                Payload::TypeSection(s) => {
                    for group in s {
                        for t in group.map_err(bad)?.into_types() {
                            match t.composite_type.inner {
                                CompositeInnerType::Func(f) => m.types.push(f),
                                _ => return Err("a type that is no function's".into()),
                            }
                        }
                    }
                }
                Payload::ImportSection(s) => {
                    for i in s.into_imports() {
                        let i = i.map_err(bad)?;
                        let TypeRef::Func(ty) = i.ty else {
                            return Err(format!("the import `{}.{}`", i.module, i.name));
                        };
                        m.imports.push(Import {
                            space: i.module,
                            name: i.name,
                            ty,
                        });
                    }
                }
                Payload::FunctionSection(s) => {
                    m.funcs = s.into_iter().collect::<Result<_, _>>().map_err(bad)?;
                }
                Payload::MemorySection(s) => {
                    for t in s {
                        let t = t.map_err(bad)?;
                        m.wide = t.memory64;
                        m.pages = (t.initial, t.maximum);
                    }
                }
                Payload::GlobalSection(s) => {
                    for g in s {
                        let g = g.map_err(bad)?;
                        m.globals.push(Global {
                            ty: g.ty.content_type,
                            init: constant(&g.init_expr)?,
                        });
                    }
                }
                Payload::ExportSection(s) => {
                    for e in s {
                        let e = e.map_err(bad)?;
                        m.exports.push((e.name, e.kind, e.index));
                    }
                }
                Payload::DataSection(s) => {
                    for d in s {
                        let d = d.map_err(bad)?;
                        let DataKind::Active { offset_expr, .. } = d.kind else {
                            return Err("data with no address".into());
                        };
                        m.data.push((constant(&offset_expr)? as u64, d.data));
                    }
                }
                Payload::CodeSectionEntry(b) => m.bodies.push(b),
                Payload::TableSection(_) => return Err("a table".into()),
                Payload::TagSection(_) => return Err("an exception".into()),
                Payload::ElementSection(_) => return Err("the elements of a table".into()),
                Payload::StartSection { .. } => return Err("a start function".into()),
                _ => {}
            }
        }
        m.readers = inline::readers(&m)?;
        m.small = inline::called_once(&m)?
            .into_iter()
            .enumerate()
            .map(|(k, only)| Small::of(&m, k, only))
            .collect::<Result<_, _>>()?;
        inline::specialize(&mut m)?;
        Ok(m)
    }

    /// How many arguments the function `index` takes and what it gives, if it only reads: it
    /// gives the same for the same arguments until the memory changes.
    pub fn reads(&self, index: u32) -> Option<(usize, ValType)> {
        let k = (index as usize).checked_sub(self.imports.len())?;
        let ty = self.func_type(index);
        (self.readers.get(k)?).then(|| (ty.params().len(), ty.results()[0]))
    }

    /// The type of the function `index`, an import or the module's own.
    pub fn func_type(&self, index: u32) -> &FuncType {
        let k = index as usize;
        let ty = match self.imports.get(k) {
            Some(i) => i.ty,
            None => self.funcs[k - self.imports.len()],
        };
        &self.types[ty as usize]
    }
}

/// The value of an initializer: one constant. 32 bits are held without a sign.
fn constant(e: &ConstExpr) -> Result<i64, String> {
    match e.get_operators_reader().read() {
        Ok(Operator::I32Const { value }) => Ok(i64::from(value as u32)),
        Ok(Operator::I64Const { value }) => Ok(value),
        _ => Err("an initializer that is no whole number".into()),
    }
}
