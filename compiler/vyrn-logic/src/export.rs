//! Reads Lean 4's NDJSON export format and adds each declaration to an `Env`.
//!
//! The format is the one `leanexport` writes: format version 3.1.0, exporter
//! `lean4export` 3.1.0, shipped with Lean 4.36.0 (`LeanExport/Basic.lean`).
//! Each line is one JSON object: a name (`in`), a level (`il`) or an
//! expression (`ie`) with its index, or a declaration (`axiom`, `def`,
//! `opaque`, `thm`, `quot`, `inductive`) that refers to earlier indices. An
//! inductive line carries Lean's recursors; the kernel derives its own and
//! the reader compares them, so a recursor is never taken from the file.

use crate::expr::{Expr, ExprId, Level, LevelId, Name, NamePart};
use crate::{Const, Decl, Env, Hint, IndType, Inductive, KernelError, Kind, QuotKind};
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
    /// Each name as the export spells it, index for index with `names`.
    spelled: Vec<Name>,
    /// Each export name `check_linked` reads as a name `env` declares.
    links: std::collections::HashMap<Name, Name>,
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
    let links = (crate::LEAN_LINKS.iter())
        .map(|(from, to)| (env.store.name(from), env.store.name(to)))
        .collect();
    let mut r = Reader {
        env,
        names: vec![Name::ANON],
        levels: vec![zero],
        exprs: Vec::new(),
        report: Report::default(),
        quot_added: false,
        spelled: vec![Name::ANON],
        links,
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
            let o = j.get("str").map_or_else(|| j.at("num"), Ok)?;
            let at = o.at("pre")?.num()? as usize;
            let pre = (self.spelled.get(at).copied()).ok_or("a name before its prefix")?;
            let s = &mut self.env.store;
            let spelled = match j.get("str") {
                Some(_) => s.name_str(pre, o.at("str")?.str()?),
                None => s.name_num(pre, o.at("i")?.num()?),
            };
            let n = self.links.get(&spelled).copied().unwrap_or(spelled);
            Self::push(&mut self.spelled, idx, spelled)?;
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
        let r = match self.env.get(name) {
            Some(_) => self.same(&d),
            None => self.env.add(Decl::Inductive(d)),
        };
        let r = r.and_then(|()| self.compare(o));
        self.result(name, count, r);
        Ok(())
    }

    /// Whether the block `d` is the one `env` declares under its names:
    /// each type and constructor, in order, with its type, up to the names
    /// of the universe parameters.
    fn same(&mut self, d: &Inductive) -> Result<(), KernelError> {
        let differs = |env: &Env, n: Name| KernelError::Inductive {
            name: env.store.show_name(n),
            reason: "the export's type differs from the one declared",
        };
        for t in &d.types {
            let held = match self.env.get(t.name).map(|c| &c.kind) {
                Some(Kind::Inductive {
                    num_params, ctors, ..
                }) if *num_params == d.num_params => ctors.to_vec(),
                _ => return Err(differs(self.env, t.name)),
            };
            let names: Vec<Name> = t.ctors.iter().map(|c| c.0).collect();
            if held != names
                || !self.declared_as(t.name, &d.params, t.ty)
                || !(t.ctors.iter()).all(|&(c, ty)| self.declared_as(c, &d.params, ty))
            {
                return Err(differs(self.env, t.name));
            }
        }
        Ok(())
    }

    /// Whether `env` declares `n` with the type `ty` once its universe
    /// parameters are renamed to `params`.
    fn declared_as(&mut self, n: Name, params: &[Name], ty: ExprId) -> bool {
        let Some(c) = self.env.get(n) else {
            return false;
        };
        let (own, held) = (c.params.to_vec(), c.ty);
        own.len() == params.len() && self.renamed(held, &own, params) == ty
    }

    /// `e` with each universe parameter `own[i]` renamed `params[i]`.
    fn renamed(&mut self, e: ExprId, own: &[Name], params: &[Name]) -> ExprId {
        let st = &mut self.env.store;
        let ls: Vec<LevelId> = params.iter().map(|p| st.param(*p)).collect();
        st.inst_params(e, own, &ls)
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
            let held = match self.env.get(n) {
                Some(c) => match &c.kind {
                    Kind::Rec(x) => Some((
                        c.params.to_vec(),
                        c.ty,
                        x.k,
                        [x.num_params, x.num_indices, x.num_motives, x.num_minors].map(u64::from),
                        (x.rules.iter())
                            .map(|r| (r.ctor, u64::from(r.num_fields), r.rhs))
                            .collect::<Vec<_>>(),
                    )),
                    _ => None,
                },
                None => None,
            };
            let same = match held {
                Some((own, held_ty, held_k, held_counts, held_rules)) => {
                    own.len() == params.len()
                        && self.renamed(held_ty, &own, &params) == ty
                        && held_k == k
                        && counts == held_counts
                        && held_rules.len() == rules.len()
                        && held_rules.iter().zip(&rules).all(|(a, b)| {
                            a.0 == b.0 && a.1 == b.1 && self.renamed(a.2, &own, &params) == b.2
                        })
                }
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

/// What [`write`] wrote: declaration lines, and the constants they declare,
/// counting each type, constructor and recursor of an inductive block.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Written {
    pub decls: usize,
    pub constants: usize,
}

/// Writes the constants `roots` name and every constant they reach in the
/// format [`check`] reads, so a checker that shares no code with this
/// kernel can re-check them. Each declaration comes after what it names, in
/// the order `env` added them; an inductive block is one line with the
/// recursors the kernel derived. Binder names are not stored, so every
/// binder is anonymous and explicit, which no judgment reads.
///
/// std/logic's `+`, `*` and `==` on `Nat` are written under Lean's names
/// for them, with their own definitions, so a checker computes them on
/// literals at once, as this kernel does: unary, a literal such as 2^40
/// is past any checker. An export that reaches Lean's own keeps both apart.
///
/// # Errors
///
/// A root that names no constant, or the writer's error.
pub fn write(env: &Env, roots: &[Name], out: &mut impl std::io::Write) -> std::io::Result<Written> {
    let reached = Closure::of(env, roots)?;
    let k = &env.k;
    let lean_ops = [(0, 0), (1, 2), (2, 6)].map(|(own, lean)| (k.own_ops[own], k.nat_ops[lean]));
    let mut w = Writer {
        env,
        ops: (lean_ops.into_iter())
            .filter(|(_, lean)| !reached.has(*lean))
            .collect(),
        names: vec![Some(0)],
        levels: vec![None; env.store.levels.items.len()],
        exprs: vec![None; env.store.exprs.items.len()],
        counts: [1, 0, 0],
        buf: String::new(),
        lean: std::collections::HashMap::new(),
    };
    w.names.resize(env.store.names.items.len(), None);
    w.levels[0] = Some(0);
    w.counts[1] = 1;
    w.buf.push_str(concat!(
        r#"{"meta":{"exporter":{"name":"lean4export","version":"3.1.0"},"#,
        r#""format":{"version":"3.1.0"},"lean":{"githash":"611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9","#,
        r#""version":"4.36.0"}}}"#,
        "\n"
    ));
    let mut written = Written::default();
    for c in env.consts.iter().filter(|c| reached.has(c.name)) {
        let constants = match &c.kind {
            Kind::Inductive { all, .. } if all[0] == c.name => w.inductive(all),
            Kind::Inductive { .. } | Kind::Ctor { .. } | Kind::Rec(_) => continue,
            _ => w.plain(c),
        };
        written.decls += 1;
        written.constants += constants;
        out.write_all(w.buf.as_bytes())?;
        w.buf.clear();
    }
    Ok(written)
}

/// The constants a set of roots reaches, by name.
struct Closure(Vec<bool>);

impl Closure {
    fn has(&self, n: Name) -> bool {
        self.0.get(n.0 as usize).copied().unwrap_or(false)
    }

    fn of(env: &Env, roots: &[Name]) -> std::io::Result<Closure> {
        let s = &env.store;
        let mut named = Closure(vec![false; s.names.items.len()]);
        let mut walked = vec![false; s.exprs.items.len()];
        let mut todo: Vec<Name> = Vec::new();
        for &r in roots {
            if env.get(r).is_none() {
                return Err(std::io::Error::other(format!(
                    "`{}` names no constant",
                    s.show_name(r)
                )));
            }
            todo.push(r);
        }
        let k = &env.k;
        while let Some(n) = todo.pop() {
            let Some(c) = env.get(n).filter(|_| !named.has(n)) else {
                continue;
            };
            named.0[n.0 as usize] = true;
            let mut terms = vec![c.ty];
            match &c.kind {
                Kind::Axiom => {}
                Kind::Def { value, .. } | Kind::Theorem { value } | Kind::Opaque { value } => {
                    terms.push(*value)
                }
                Kind::Quot(_) => todo.extend(k.quot.iter().chain([&k.eq])),
                Kind::Inductive { all, ctors, .. } => todo.extend(all.iter().chain(ctors.iter())),
                Kind::Ctor { induct, .. } => todo.push(*induct),
                Kind::Rec(r) => todo.extend(r.all.iter()),
            }
            while let Some(x) = terms.pop() {
                if std::mem::replace(&mut walked[x.0 as usize], true) {
                    continue;
                }
                match s.node(x) {
                    Expr::Const(n, _) => todo.push(n),
                    Expr::App(a, b) | Expr::Lam(a, b) | Expr::Pi(a, b) => terms.extend([a, b]),
                    Expr::Let(a, b, v) => terms.extend([a, b, v]),
                    Expr::Proj(t, _, a) => {
                        todo.push(t);
                        terms.push(a);
                    }
                    Expr::Nat(_) => todo.push(k.nat),
                    Expr::Str(_) => todo.extend([
                        k.string,
                        k.string_of_list,
                        k.char_of_nat,
                        k.list_nil,
                        k.list_cons,
                    ]),
                    Expr::BVar(_) | Expr::FVar(_) | Expr::Sort(_) => {}
                }
            }
        }
        Ok(named)
    }
}

/// The export's index of each name, level and expression written so far.
struct Writer<'e> {
    env: &'e Env,
    /// Each operation of std/logic written under Lean's name for it.
    ops: Vec<(Name, Name)>,
    names: Vec<Option<u64>>,
    levels: Vec<Option<u64>>,
    exprs: Vec<Option<u64>>,
    /// The next index of names, levels and expressions.
    counts: [u64; 3],
    buf: String,
    /// Each Lean name written, by its spelling.
    lean: std::collections::HashMap<String, u64>,
}

/// `s` as a JSON string.
fn quoted(s: &str) -> String {
    let mut q = String::with_capacity(s.len() + 2);
    q.push('"');
    for ch in s.chars() {
        match ch {
            '"' => q.push_str("\\\""),
            '\\' => q.push_str("\\\\"),
            c if u32::from(c) < 0x20 => q.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => q.push(c),
        }
    }
    q.push('"');
    q
}

impl Writer<'_> {
    fn next(&mut self, k: usize) -> u64 {
        self.counts[k] += 1;
        self.counts[k] - 1
    }

    /// `n`'s index, a linked std/logic name spelled as Lean spells it.
    fn name(&mut self, n: Name) -> u64 {
        if let Some(&(_, lean)) = self.ops.iter().find(|o| o.0 == n) {
            return self.spelled(&self.env.store.show_name(lean));
        }
        let last = match self.env.store.name_part(n) {
            NamePart::Str(_, s) => &**s,
            _ => "",
        };
        let maybe = !last.is_empty() && crate::LEAN_LINKS.iter().any(|l| l.1.ends_with(last));
        let linked = maybe
            .then(|| self.env.store.show_name(n))
            .and_then(|shown| crate::LEAN_LINKS.iter().find(|l| l.1 == shown));
        match linked {
            Some(&(lean, _)) => self.spelled(lean),
            None => self.own(n),
        }
    }

    /// The index of the dotted name `s`.
    fn spelled(&mut self, s: &str) -> u64 {
        if let Some(&i) = self.lean.get(s) {
            return i;
        }
        let (p, part) = match s.rsplit_once('.') {
            Some((pre, part)) => (self.spelled(pre), part),
            None => (0, s),
        };
        let i = self.next(0);
        let part = quoted(part);
        self.buf.push_str(&format!(
            "{{\"in\":{i},\"str\":{{\"pre\":{p},\"str\":{part}}}}}\n"
        ));
        self.lean.insert(s.to_owned(), i);
        i
    }

    /// `n`'s index, as the store spells it. A spelling a linked name
    /// already wrote keeps its index: an export names each name once.
    fn own(&mut self, n: Name) -> u64 {
        if let Some(i) = self.names[n.0 as usize] {
            return i;
        }
        if self.linked(n) {
            if let Some(&i) = self.lean.get(&self.env.store.show_name(n)) {
                self.names[n.0 as usize] = Some(i);
                return i;
            }
        }
        let line = match self.env.store.name_part(n) {
            NamePart::Anon => unreachable!("the anonymous name is index 0"),
            NamePart::Str(pre, s) => {
                let (pre, s) = (*pre, quoted(s));
                let p = self.own(pre);
                format!(r#""str":{{"pre":{p},"str":{s}}}"#)
            }
            NamePart::Num(pre, i) => {
                let (pre, i) = (*pre, *i);
                let p = self.own(pre);
                format!(r#""num":{{"i":{i},"pre":{p}}}"#)
            }
        };
        let i = self.next(0);
        self.buf.push_str(&format!("{{\"in\":{i},{line}}}\n"));
        self.names[n.0 as usize] = Some(i);
        if self.linked(n) {
            self.lean.insert(self.env.store.show_name(n), i);
        }
        i
    }

    /// Whether `n` is spelled as a Lean name some link writes: the store's
    /// `Nat` is Lean's `Nat` that `std.logic.Nat` is written as.
    fn linked(&self, n: Name) -> bool {
        let last = match self.env.store.name_part(n) {
            NamePart::Str(_, s) => &**s,
            _ => return false,
        };
        (crate::LEAN_LINKS.iter()).any(|l| l.0.ends_with(last))
            && (crate::LEAN_LINKS.iter()).any(|l| l.0 == self.env.store.show_name(n))
    }

    fn names(&mut self, ns: &[Name]) -> String {
        let is: Vec<String> = ns.iter().map(|&n| self.name(n).to_string()).collect();
        format!("[{}]", is.join(","))
    }

    fn level(&mut self, l: LevelId) -> u64 {
        if let Some(i) = self.levels[l.0 as usize] {
            return i;
        }
        let line = match self.env.store.level_node(l) {
            Level::Zero => unreachable!("level zero is index 0"),
            Level::Succ(a) => format!(r#""succ":{}"#, self.level(a)),
            Level::Max(a, b) => format!(r#""max":[{},{}]"#, self.level(a), self.level(b)),
            Level::IMax(a, b) => format!(r#""imax":[{},{}]"#, self.level(a), self.level(b)),
            Level::Param(n) => format!(r#""param":{}"#, self.name(n)),
        };
        let i = self.next(1);
        self.buf.push_str(&format!("{{\"il\":{i},{line}}}\n"));
        self.levels[l.0 as usize] = Some(i);
        i
    }

    fn expr(&mut self, e: ExprId) -> u64 {
        if let Some(i) = self.exprs[e.0 as usize] {
            return i;
        }
        let s = &self.env.store;
        let line = match s.node(e) {
            Expr::BVar(i) => format!(r#""bvar":{i}"#),
            Expr::FVar(_) => unreachable!("a stored term is closed"),
            Expr::Sort(l) => format!(r#""sort":{}"#, self.level(l)),
            Expr::Const(n, ls) => {
                let ls: Vec<String> = s
                    .levels(ls)
                    .to_vec()
                    .into_iter()
                    .map(|l| self.level(l).to_string())
                    .collect();
                let n = self.name(n);
                format!(r#""const":{{"name":{n},"us":[{}]}}"#, ls.join(","))
            }
            Expr::App(f, a) => {
                let (f, a) = (self.expr(f), self.expr(a));
                format!(r#""app":{{"arg":{a},"fn":{f}}}"#)
            }
            Expr::Lam(t, b) | Expr::Pi(t, b) => {
                let key = if matches!(s.node(e), Expr::Lam(..)) {
                    "lam"
                } else {
                    "forallE"
                };
                let (t, b) = (self.expr(t), self.expr(b));
                format!(r#""{key}":{{"binderInfo":"default","body":{b},"name":0,"type":{t}}}"#)
            }
            Expr::Let(t, v, b) => {
                let (t, v, b) = (self.expr(t), self.expr(v), self.expr(b));
                format!(r#""letE":{{"body":{b},"name":0,"nondep":false,"type":{t},"value":{v}}}"#)
            }
            Expr::Nat(i) => format!(r#""natVal":"{}""#, s.nat_value(i)),
            Expr::Str(i) => format!(r#""strVal":{}"#, quoted(s.str_value(i))),
            Expr::Proj(t, i, x) => {
                let (t, x) = (self.name(t), self.expr(x));
                format!(r#""proj":{{"idx":{i},"struct":{x},"typeName":{t}}}"#)
            }
        };
        let i = self.next(2);
        self.buf.push_str(&format!("{{\"ie\":{i},{line}}}\n"));
        self.exprs[e.0 as usize] = Some(i);
        i
    }

    /// The line of a constant declared alone; answers 1, its constants.
    fn plain(&mut self, c: &Const) -> usize {
        let (name, ty) = (self.name(c.name), self.expr(c.ty));
        let params = self.names(&c.params);
        let head = format!(r#""levelParams":{params},"name":{name},"type":{ty}"#);
        let (kind, line) = match &c.kind {
            Kind::Axiom => ("axiom", format!(r#""isUnsafe":false,{head}"#)),
            Kind::Def { value, height } => {
                let hints = match *height {
                    0 => r#""opaque""#.to_string(),
                    u32::MAX => r#""abbrev""#.to_string(),
                    h => format!(r#"{{"regular":{}}}"#, h - 1),
                };
                let v = self.expr(*value);
                let line =
                    format!(r#""all":[{name}],"hints":{hints},{head},"safety":"safe","value":{v}"#);
                ("def", line)
            }
            Kind::Theorem { value } => {
                let v = self.expr(*value);
                ("thm", format!(r#""all":[{name}],{head},"value":{v}"#))
            }
            Kind::Opaque { value } => {
                let v = self.expr(*value);
                (
                    "opaque",
                    format!(r#""all":[{name}],"isUnsafe":false,{head},"value":{v}"#),
                )
            }
            Kind::Quot(q) => {
                let q = match q {
                    QuotKind::Type => "type",
                    QuotKind::Mk => "ctor",
                    QuotKind::Lift => "lift",
                    QuotKind::Ind => "ind",
                };
                ("quot", format!(r#""kind":"{q}",{head}"#))
            }
            Kind::Inductive { .. } | Kind::Ctor { .. } | Kind::Rec(_) => {
                unreachable!("an inductive block is written by `inductive`")
            }
        };
        self.buf.push_str(&format!("{{\"{kind}\":{{{line}}}}}\n"));
        1
    }

    /// The one line of the block whose types are `all`, with every
    /// constructor and every recursor the kernel derived for it: one per
    /// type, then one per nested occurrence. Answers how many constants the
    /// line declares.
    fn inductive(&mut self, all: &[Name]) -> usize {
        let env = self.env;
        let recs: Vec<&Const> = (env.consts.iter())
            .filter(|c| matches!(&c.kind, Kind::Rec(r) if r.all[..] == all[..]))
            .collect();
        let num_nested = recs.len() - all.len();
        let block = self.names(all);
        let (mut types, mut ctor_lines) = (Vec::new(), Vec::new());
        let mut reflexive = false;
        for &t in all {
            let c = env.get(t).expect("a block's type is declared");
            let Kind::Inductive {
                num_params,
                num_indices,
                ctors,
                is_rec,
                ..
            } = &c.kind
            else {
                unreachable!("a block's type is an inductive")
            };
            for &k in ctors.iter() {
                let x = env.get(k).expect("a block's constructor is declared");
                let Kind::Ctor {
                    cidx, num_fields, ..
                } = x.kind
                else {
                    unreachable!("a constructor is a `Ctor`")
                };
                reflexive |= self.reflexive(x.ty, *num_params, all);
                let (n, ty, ind) = (self.name(k), self.expr(x.ty), self.name(t));
                let params = self.names(&x.params);
                ctor_lines.push(format!(
                    r#"{{"cidx":{cidx},"induct":{ind},"isUnsafe":false,"levelParams":{params},"name":{n},"numFields":{num_fields},"numParams":{num_params},"type":{ty}}}"#
                ));
            }
            let (n, ty) = (self.name(t), self.expr(c.ty));
            let params = self.names(&c.params);
            let cs = self.names(ctors);
            types.push((
                format!(
                    r#""all":{block},"ctors":{cs},"isRec":{is_rec},"isReflexive":"#
                ),
                format!(
                    r#","isUnsafe":false,"levelParams":{params},"name":{n},"numIndices":{num_indices},"numNested":{num_nested},"numParams":{num_params},"type":{ty}"#
                ),
            ));
        }
        let mut rec_lines = Vec::new();
        for r in recs {
            let Kind::Rec(x) = &r.kind else {
                unreachable!("filtered to recursors")
            };
            let rules: Vec<String> = (x.rules.iter())
                .map(|u| {
                    let (c, rhs) = (self.name(u.ctor), self.expr(u.rhs));
                    format!(r#"{{"ctor":{c},"nfields":{},"rhs":{rhs}}}"#, u.num_fields)
                })
                .collect();
            let (n, ty) = (self.name(r.name), self.expr(r.ty));
            let params = self.names(&r.params);
            rec_lines.push(format!(
                r#"{{"all":{block},"isUnsafe":false,"k":{},"levelParams":{params},"name":{n},"numIndices":{},"numMinors":{},"numMotives":{},"numParams":{},"rules":[{}],"type":{ty}}}"#,
                x.k, x.num_indices, x.num_minors, x.num_motives, x.num_params, rules.join(",")
            ));
        }
        let types: Vec<String> = (types.into_iter())
            .map(|(a, b)| format!("{{{a}{reflexive}{b}}}"))
            .collect();
        self.buf.push_str(&format!(
            "{{\"inductive\":{{\"ctors\":[{}],\"recs\":[{}],\"types\":[{}]}}}}\n",
            ctor_lines.join(","),
            rec_lines.join(","),
            types.join(",")
        ));
        all.len() + ctor_lines.len() + rec_lines.len()
    }

    /// Whether a field of the constructor type `ty`, after its `params`
    /// parameters, is a function into a type of the block `all`.
    fn reflexive(&self, ty: ExprId, params: u32, all: &[Name]) -> bool {
        let s = &self.env.store;
        let (mut t, mut i) = (ty, 0);
        while let Expr::Pi(d, b) = s.node(t) {
            if i >= params && matches!(s.node(d), Expr::Pi(..)) {
                let mut r = d;
                while let Expr::Pi(_, b) = s.node(r) {
                    r = b;
                }
                if s.head_const(r).is_some_and(|(n, _)| all.contains(&n)) {
                    return true;
                }
            }
            (t, i) = (b, i + 1);
        }
        false
    }
}
