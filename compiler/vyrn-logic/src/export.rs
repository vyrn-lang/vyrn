//! Reads Lean 4's NDJSON export format and adds each declaration to an `Env`.
//!
//! The format is the one `leanexport` writes: format version 3.1.0, exporter
//! `lean4export` 3.1.0, shipped with Lean 4.36.0 (`LeanExport/Basic.lean`).
//! Each line is one JSON object: a name (`in`), a level (`il`) or an
//! expression (`ie`) with its index, or a declaration (`axiom`, `def`,
//! `opaque`, `thm`, `quot`, `inductive`) that refers to earlier indices. An
//! inductive line carries Lean's recursors; the kernel derives its own and
//! the reader compares them, so a recursor is never taken from the file.

use crate::expr::{Expr, ExprId, Level, LevelId, Name};
use crate::{Decl, Env, Hint, IndType, Inductive, KernelError, Kind};
use num_bigint::BigUint;
use std::borrow::Cow;
use std::io::BufRead;

/// What `check` did with each declaration line, in file order.
#[derive(Default)]
pub struct Report {
    /// Constants added, counting each type, constructor and recursor.
    pub constants: usize,
    /// Declaration lines accepted.
    pub accepted: usize,
    /// Each refused declaration line: its first name and the reason.
    pub refused: Vec<(String, KernelError)>,
}

/// A JSON value, its strings borrowed from the line where they hold no escape.
enum J<'a> {
    Null,
    Bool(bool),
    Num(u64),
    Str(Cow<'a, str>),
    Arr(Vec<J<'a>>),
    Obj(Vec<(Cow<'a, str>, J<'a>)>),
}

impl<'a> J<'a> {
    fn get(&self, k: &str) -> Option<&J<'a>> {
        match self {
            J::Obj(fields) => fields.iter().find(|f| f.0 == k).map(|f| &f.1),
            _ => None,
        }
    }
    fn at(&self, k: &str) -> Result<&J<'a>, String> {
        self.get(k).ok_or_else(|| format!("missing field `{k}`"))
    }
    fn num(&self) -> Result<u64, String> {
        match self {
            J::Num(n) => Ok(*n),
            _ => Err("a number was expected".into()),
        }
    }
    fn str(&self) -> Result<&str, String> {
        match self {
            J::Str(s) => Ok(s),
            _ => Err("a string was expected".into()),
        }
    }
    fn arr(&self) -> Result<&[J<'a>], String> {
        match self {
            J::Arr(a) => Ok(a),
            _ => Err("an array was expected".into()),
        }
    }
    fn flag(&self) -> bool {
        matches!(self, J::Bool(true))
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.b.get(self.i) != Some(&c) {
            return Err(format!("`{}` expected at byte {}", c as char, self.i));
        }
        self.i += 1;
        Ok(())
    }
    fn value(&mut self) -> Result<J<'a>, String> {
        self.ws();
        match self.b.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut fields = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(J::Obj(fields));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    fields.push((k, self.value()?));
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(J::Obj(fields));
                        }
                        _ => return Err(format!("`,` or `}}` expected at byte {}", self.i)),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(J::Arr(items));
                }
                loop {
                    items.push(self.value()?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(J::Arr(items));
                        }
                        _ => return Err(format!("`,` or `]` expected at byte {}", self.i)),
                    }
                }
            }
            Some(b'"') => Ok(J::Str(self.string()?)),
            Some(b't') if self.b[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(J::Bool(true))
            }
            Some(b'f') if self.b[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(J::Bool(false))
            }
            Some(b'n') if self.b[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(J::Null)
            }
            Some(c) if c.is_ascii_digit() => {
                let mut n: u64 = 0;
                while let Some(&c) = self.b.get(self.i).filter(|c| c.is_ascii_digit()) {
                    n = n
                        .checked_mul(10)
                        .and_then(|n| n.checked_add(u64::from(c - b'0')))
                        .ok_or("a number above 2^64")?;
                    self.i += 1;
                }
                Ok(J::Num(n))
            }
            _ => Err(format!("a value expected at byte {}", self.i)),
        }
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.b.get(self.i..self.i + 4).ok_or("a short \\u escape")?;
        self.i += 4;
        u32::from_str_radix(std::str::from_utf8(h).map_err(|e| e.to_string())?, 16)
            .map_err(|e| e.to_string())
    }
    fn string(&mut self) -> Result<Cow<'a, str>, String> {
        self.eat(b'"')?;
        let start = self.i;
        let plain = self.b[start..]
            .iter()
            .position(|&c| c == b'"' || c == b'\\');
        if let Some(n) = plain.filter(|&n| self.b[start + n] == b'"') {
            self.i = start + n + 1;
            let s = std::str::from_utf8(&self.b[start..start + n]).map_err(|e| e.to_string())?;
            return Ok(Cow::Borrowed(s));
        }
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i).ok_or("an unterminated string")?;
            self.i += 1;
            match c {
                b'"' => {
                    return String::from_utf8(out)
                        .map(Cow::Owned)
                        .map_err(|e| e.to_string())
                }
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or("an unterminated escape")?;
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let mut u = self.hex4()?;
                            if (0xd800..0xdc00).contains(&u) && self.b[self.i..].starts_with(b"\\u")
                            {
                                self.i += 2;
                                let lo = self.hex4()?;
                                u = 0x10000 + ((u - 0xd800) << 10) + (lo - 0xdc00);
                            }
                            char::from_u32(u).ok_or("an escape that is no character")?
                        }
                        _ => return Err(format!("an unknown escape at byte {}", self.i)),
                    };
                    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                c => out.push(c),
            }
        }
    }
}

/// The export's indices mapped to the store's ids.
struct Reader<'e> {
    env: &'e mut Env,
    names: Vec<Name>,
    levels: Vec<LevelId>,
    exprs: Vec<ExprId>,
    report: Report,
    quot_added: bool,
}

/// Reads an export from `input` and adds every declaration it holds to `env`.
/// A refused declaration is recorded and the read continues; a declaration
/// that names a refused one is then refused as unknown.
///
/// # Errors
///
/// A line that is not the export format, or an index used before its line.
pub fn check(env: &mut Env, input: impl BufRead) -> Result<Report, String> {
    let zero = env.store.zero();
    let mut r = Reader {
        env,
        names: vec![Name::ANON],
        levels: vec![zero],
        exprs: Vec::new(),
        report: Report::default(),
        quot_added: false,
    };
    let mut input = input;
    let mut line = String::new();
    for no in 0.. {
        line.clear();
        if input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let j = Parser {
            b: line.as_bytes(),
            i: 0,
        }
        .value()
        .map_err(|e| format!("line {}: {e}", no + 1))?;
        r.line(&j).map_err(|e| format!("line {}: {e}", no + 1))?;
    }
    Ok(r.report)
}

/// Reads an export that [`check`] accepted in a test, adding each
/// declaration without re-checking its type or value, as Lean trusts a
/// compiled `.olean`. Inductive declarations still derive their recursors.
///
/// # Errors
///
/// As [`check`].
pub fn admit(env: &mut Env, input: impl BufRead) -> Result<Report, String> {
    env.trusted = true;
    let report = check(env, input);
    env.trusted = false;
    report
}

impl Reader<'_> {
    fn name(&self, j: &J) -> Result<Name, String> {
        let i = j.num()? as usize;
        self.names
            .get(i)
            .copied()
            .ok_or_else(|| format!("name {i} used before its line"))
    }
    fn level(&self, j: &J) -> Result<LevelId, String> {
        let i = j.num()? as usize;
        self.levels
            .get(i)
            .copied()
            .ok_or_else(|| format!("level {i} used before its line"))
    }
    fn expr(&self, j: &J) -> Result<ExprId, String> {
        let i = j.num()? as usize;
        self.exprs
            .get(i)
            .copied()
            .ok_or_else(|| format!("expression {i} used before its line"))
    }
    fn names(&self, j: &J) -> Result<Vec<Name>, String> {
        j.arr()?.iter().map(|n| self.name(n)).collect()
    }
    fn push<T>(v: &mut Vec<T>, idx: &J, x: T) -> Result<(), String> {
        if idx.num()? as usize != v.len() {
            return Err(format!("index {} out of order", idx.num()?));
        }
        v.push(x);
        Ok(())
    }

    fn line(&mut self, j: &J) -> Result<(), String> {
        if let Some(idx) = j.get("in") {
            let s = &mut self.env.store;
            let n = if let Some(o) = j.get("str") {
                let pre = self
                    .names
                    .get(o.at("pre")?.num()? as usize)
                    .copied()
                    .ok_or("a name before its prefix")?;
                s.name_str(pre, o.at("str")?.str()?)
            } else {
                let o = j.at("num")?;
                let pre = self
                    .names
                    .get(o.at("pre")?.num()? as usize)
                    .copied()
                    .ok_or("a name before its prefix")?;
                s.name_num(pre, o.at("i")?.num()?)
            };
            return Self::push(&mut self.names, idx, n);
        }
        if let Some(idx) = j.get("il") {
            let l = if let Some(a) = j.get("succ") {
                Level::Succ(self.level(a)?)
            } else if let Some(a) = j.get("max") {
                Level::Max(self.level(&a.arr()?[0])?, self.level(&a.arr()?[1])?)
            } else if let Some(a) = j.get("imax") {
                Level::IMax(self.level(&a.arr()?[0])?, self.level(&a.arr()?[1])?)
            } else {
                Level::Param(self.name(j.at("param")?)?)
            };
            let l = self.env.store.level(l);
            return Self::push(&mut self.levels, idx, l);
        }
        if let Some(idx) = j.get("ie") {
            let e = self.expr_line(j)?;
            return Self::push(&mut self.exprs, idx, e);
        }
        if j.get("meta").is_some() {
            return Ok(());
        }
        self.decl(j)
    }

    fn expr_line(&mut self, j: &J) -> Result<ExprId, String> {
        let x = if let Some(i) = j.get("bvar") {
            Expr::BVar(u32::try_from(i.num()?).map_err(|e| e.to_string())?)
        } else if let Some(l) = j.get("sort") {
            Expr::Sort(self.level(l)?)
        } else if let Some(o) = j.get("const") {
            let ls: Vec<LevelId> = o
                .at("us")?
                .arr()?
                .iter()
                .map(|l| self.level(l))
                .collect::<Result<_, _>>()?;
            let n = self.name(o.at("name")?)?;
            return Ok(self.env.store.cnst(n, &ls));
        } else if let Some(o) = j.get("app") {
            Expr::App(self.expr(o.at("fn")?)?, self.expr(o.at("arg")?)?)
        } else if let Some(o) = j.get("lam") {
            Expr::Lam(self.expr(o.at("type")?)?, self.expr(o.at("body")?)?)
        } else if let Some(o) = j.get("forallE") {
            Expr::Pi(self.expr(o.at("type")?)?, self.expr(o.at("body")?)?)
        } else if let Some(o) = j.get("letE") {
            Expr::Let(
                self.expr(o.at("type")?)?,
                self.expr(o.at("value")?)?,
                self.expr(o.at("body")?)?,
            )
        } else if let Some(o) = j.get("proj") {
            let i = u32::try_from(o.at("idx")?.num()?).map_err(|e| e.to_string())?;
            Expr::Proj(
                self.name(o.at("typeName")?)?,
                i,
                self.expr(o.at("struct")?)?,
            )
        } else if let Some(v) = j.get("natVal") {
            let n: BigUint = v.str()?.parse().map_err(|_| "a natVal that is no number")?;
            return Ok(self.env.store.nat_lit(n));
        } else if let Some(v) = j.get("strVal") {
            return Ok(self.env.store.str_lit(v.str()?));
        } else if let Some(o) = j.get("mdata") {
            return self.expr(o.at("expr")?);
        } else {
            return Err("an unknown expression".into());
        };
        Ok(self.env.store.mk(x))
    }

    fn decl(&mut self, j: &J) -> Result<(), String> {
        let (kind, o) = match j {
            J::Obj(fields) if fields.len() == 1 => (&*fields[0].0, &fields[0].1),
            _ => return Err("an unknown line".into()),
        };
        let name = o.get("name").map(|n| self.name(n)).transpose()?;
        let params = o
            .get("levelParams")
            .map(|p| self.names(p))
            .transpose()?
            .unwrap_or_default();
        let ty = o.get("type").map(|t| self.expr(t)).transpose()?;
        let value = o.get("value").map(|v| self.expr(v)).transpose()?;
        let (Some(name), Some(ty)) = (name, ty) else {
            return if kind == "inductive" {
                self.inductive(o)
            } else {
                Err(format!("a `{kind}` line without name or type"))
            };
        };
        let missing = || format!("`{kind}` without a value");
        let d = match kind {
            "axiom" => Decl::Axiom { name, params, ty },
            "thm" => Decl::Theorem {
                name,
                params,
                ty,
                value: value.ok_or_else(missing)?,
            },
            "opaque" => Decl::Opaque {
                name,
                params,
                ty,
                value: value.ok_or_else(missing)?,
            },
            "def" => {
                let hint = match o.at("hints")? {
                    J::Str(s) if s == "abbrev" => Hint::Abbrev,
                    J::Str(s) if s == "opaque" => Hint::Opaque,
                    h => Hint::Regular(u32::try_from(h.at("regular")?.num()?).unwrap_or(u32::MAX)),
                };
                Decl::Def {
                    name,
                    params,
                    ty,
                    value: value.ok_or_else(missing)?,
                    hint,
                }
            }
            "quot" => return self.quot(name, &params, ty),
            _ => return Err(format!("an unknown declaration `{kind}`")),
        };
        let r = self.env.add(d);
        self.result(name, 1, r);
        Ok(())
    }

    fn result(&mut self, name: Name, constants: usize, r: Result<(), KernelError>) {
        match r {
            Ok(()) => {
                self.report.accepted += 1;
                self.report.constants += constants;
            }
            Err(e) => self
                .report
                .refused
                .push((self.env.store.show_name(name), e)),
        }
    }

    /// The four quotient lines: the kernel declares all four at the first,
    /// and each line's type must be the kernel's.
    fn quot(&mut self, name: Name, params: &[Name], ty: ExprId) -> Result<(), String> {
        if !self.quot_added {
            self.quot_added = true;
            if let Err(e) = self.env.add(Decl::Quot) {
                self.report.refused.push(("Quot".into(), e));
                return Ok(());
            }
        }
        let r = match self.env.get(name) {
            Some(c) if c.ty == ty && &c.params[..] == params => Ok(()),
            Some(_) => Err(KernelError::Quot(
                "the export's type differs from the kernel's",
            )),
            None => Err(KernelError::Unknown(self.env.store.show_name(name))),
        };
        self.result(name, 1, r);
        Ok(())
    }

    fn inductive(&mut self, o: &J) -> Result<(), String> {
        let types = o.at("types")?.arr()?;
        let ctors = o.at("ctors")?.arr()?;
        let first = types.first().ok_or("an inductive line without types")?;
        let mut d = Inductive {
            params: self.names(first.at("levelParams")?)?,
            num_params: u32::try_from(first.at("numParams")?.num()?).map_err(|e| e.to_string())?,
            types: Vec::new(),
        };
        for t in types {
            let mut cs = Vec::new();
            for c in t.at("ctors")?.arr()? {
                let cn = self.name(c)?;
                let mut found = None;
                for x in ctors {
                    if self.name(x.at("name")?)? == cn {
                        found = Some(self.expr(x.at("type")?)?);
                    }
                }
                cs.push((cn, found.ok_or("a constructor without its line")?));
            }
            d.types.push(IndType {
                name: self.name(t.at("name")?)?,
                ty: self.expr(t.at("type")?)?,
                ctors: cs,
            });
        }
        let name = d.types[0].name;
        let count = types.len() + ctors.len() + o.at("recs")?.arr()?.len();
        let r = self.env.add(Decl::Inductive(d));
        let r = r.and_then(|()| self.compare(o));
        self.result(name, count, r);
        Ok(())
    }

    /// Compares the export's derived facts with the kernel's.
    fn compare(&mut self, o: &J) -> Result<(), KernelError> {
        let malformed = |_: String| KernelError::Inductive {
            name: String::new(),
            reason: "a malformed inductive line",
        };
        let mismatch = |env: &Env, n: Name, what: &'static str| KernelError::Inductive {
            name: env.store.show_name(n),
            reason: what,
        };
        for t in o.at("types").and_then(J::arr).map_err(malformed)? {
            let n = t.at("name").and_then(|n| self.name(n)).map_err(malformed)?;
            let idx = t.at("numIndices").and_then(J::num).map_err(malformed)?;
            match self.env.get(n).map(|c| &c.kind) {
                Some(Kind::Inductive { num_indices, .. }) if u64::from(*num_indices) == idx => {}
                _ => {
                    return Err(mismatch(
                        self.env,
                        n,
                        "the export's index count differs from the kernel's",
                    ))
                }
            }
        }
        for c in o.at("ctors").and_then(J::arr).map_err(malformed)? {
            let n = c.at("name").and_then(|n| self.name(n)).map_err(malformed)?;
            let (ci, nf) = (
                c.at("cidx").and_then(J::num).map_err(malformed)?,
                c.at("numFields").and_then(J::num).map_err(malformed)?,
            );
            match self.env.get(n).map(|c| &c.kind) {
                Some(Kind::Ctor {
                    cidx, num_fields, ..
                }) if u64::from(*cidx) == ci && u64::from(*num_fields) == nf => {}
                _ => {
                    return Err(mismatch(
                        self.env,
                        n,
                        "the export's constructor differs from the kernel's",
                    ))
                }
            }
        }
        for r in o.at("recs").and_then(J::arr).map_err(malformed)? {
            let n = r.at("name").and_then(|n| self.name(n)).map_err(malformed)?;
            let ty = r.at("type").and_then(|t| self.expr(t)).map_err(malformed)?;
            let params = r
                .at("levelParams")
                .and_then(|p| self.names(p))
                .map_err(malformed)?;
            let rules: Vec<(Name, u64, ExprId)> = r
                .at("rules")
                .and_then(J::arr)
                .map_err(malformed)?
                .iter()
                .map(|x| {
                    Ok((
                        self.name(x.at("ctor")?)?,
                        x.at("nfields")?.num()?,
                        self.expr(x.at("rhs")?)?,
                    ))
                })
                .collect::<Result<_, String>>()
                .map_err(|_| mismatch(self.env, n, "a malformed recursor"))?;
            let k = r.get("k").is_some_and(J::flag);
            let counts: Vec<u64> = ["numParams", "numIndices", "numMotives", "numMinors"]
                .iter()
                .map(|f| r.at(f).and_then(J::num))
                .collect::<Result<_, _>>()
                .map_err(malformed)?;
            let same = match self.env.get(n) {
                Some(c) => match &c.kind {
                    Kind::Rec(x) => {
                        c.ty == ty
                            && c.params[..] == params[..]
                            && x.k == k
                            && counts
                                == [x.num_params, x.num_indices, x.num_motives, x.num_minors]
                                    .map(u64::from)
                            && x.rules.len() == rules.len()
                            && x.rules.iter().zip(&rules).all(|(a, b)| {
                                a.ctor == b.0 && u64::from(a.num_fields) == b.1 && a.rhs == b.2
                            })
                    }
                    _ => false,
                },
                None => false,
            };
            if !same {
                return Err(mismatch(
                    self.env,
                    n,
                    "the export's recursor differs from the kernel's",
                ));
            }
        }
        Ok(())
    }
}
