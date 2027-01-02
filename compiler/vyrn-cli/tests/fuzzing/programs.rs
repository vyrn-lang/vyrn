//! Random programs that type-check, mostly: integers, floats, texts, arrays, maps, records,
//! unions and the statements over them. Each ends, since each loop has a bound and a function
//! calls only the ones above it. A run may still fail, with an index or an overflow.

use super::Random;

#[derive(Clone, PartialEq, Debug)]
enum Ty {
    Int(&'static str),
    /// `Float64` or `Float32`.
    Float(&'static str),
    Bool,
    Text,
    Array(Box<Ty>),
    Option(Box<Ty>),
    /// A map from keys of this type to `Int64`.
    Map(Box<Ty>),
    /// The record or the union at this index.
    Record(usize),
    Union(usize),
}

const WIDTHS: [&str; 12] = [
    "Int64", "Int64", "Int64", "Int64", "Int32", "Int32", "UInt8", "UInt64", "Int8", "Int16",
    "UInt16", "UInt32",
];
const FLOATS: [&str; 3] = ["Float64", "Float64", "Float32"];
/// Ends the line that lets a loop end.
pub const STEP: &str = "// the step";
/// The numbers at which an operation overflows, or a number stops fitting a smaller type or a
/// float.
const INT64_EDGES: [&str; 14] = [
    "9223372036854775807",
    "9223372036854775806",
    "-9223372036854775808",
    "-9223372036854775807",
    "4611686018427387904",
    "9007199254740993",
    "4294967295",
    "4294967296",
    "2147483647",
    "2147483648",
    "-2147483649",
    "65536",
    "256",
    "-129",
];

const FLOAT_EDGES: [&str; 13] = [
    "-0.0",
    "(0.0 / 0.0)",
    "(1.0 / 0.0)",
    "(-1.0 / 0.0)",
    "1.7976931348623157e308",
    "-1.7976931348623157e308",
    "5.0e-324",
    "2.2250738585072014e-308",
    "9007199254740993.0",
    "9223372036854775808.0",
    "-9223372036854775809.0",
    "4294967296.0",
    "3.4028234663852886e38",
];

const INT: Ty = Ty::Int("Int64");
const FLOAT: Ty = Ty::Float("Float64");

impl Ty {
    fn said(&self) -> String {
        match self {
            Ty::Int(w) | Ty::Float(w) => w.to_string(),
            Ty::Bool => "Bool".into(),
            Ty::Text => "String".into(),
            Ty::Array(t) => format!("Array<{}>", t.said()),
            Ty::Option(t) => format!("Option<{}>", t.said()),
            Ty::Map(k) => format!("Map<{}, Int64>", k.said()),
            Ty::Record(i) => format!("R{i}"),
            Ty::Union(i) => format!("U{i}"),
        }
    }

    fn plain(&self) -> bool {
        matches!(self, Ty::Int(_) | Ty::Float(_) | Ty::Bool)
    }
}

#[derive(Clone)]
struct Var {
    name: String,
    ty: Ty,
    mutable: bool,
    /// Whether the function owns the value, so that it may give it away.
    owned: bool,
    /// How many loops are around its declaration.
    loops: usize,
}

struct Function {
    name: String,
    params: Vec<(Ty, &'static str)>,
    ret: Ty,
}

pub struct Writer<'r> {
    random: &'r mut Random,
    out: String,
    records: Vec<Vec<Ty>>,
    /// The records each union joins.
    unions: Vec<Vec<usize>>,
    functions: Vec<Function>,
    scope: Vec<Var>,
    /// The variables whose values were given away.
    gone: Vec<String>,
    ret: Ty,
    in_main: bool,
    in_member: bool,
    /// Whether this is in a lambda, which holds no other.
    in_lambda: bool,
    loops: usize,
    indent: usize,
    names: usize,
    /// Functions that the ones above call, each called from one statement ([`Writer::read`]).
    helpers: String,
}

/// What a program prints when it finds a wrong result itself.
pub const WRONG: &str = "a lane is not what the numbers give";

/// A program of a few types and functions.
pub fn program(random: &mut Random) -> String {
    let mut w = Writer {
        random,
        out: "import { print } from \"std/io\"\nimport { Cpu, Kernels } from \"std/gpu/kernels\"\n"
            .into(),
        records: Vec::new(),
        unions: Vec::new(),
        functions: Vec::new(),
        scope: Vec::new(),
        gone: Vec::new(),
        ret: INT,
        in_main: false,
        in_member: false,
        in_lambda: false,
        loops: 0,
        indent: 0,
        names: 0,
        helpers: String::new(),
    };
    for i in 0..2 + w.random.below(3) {
        let mut fields: Vec<Ty> = vec![w.ty(2)];
        for _ in 0..w.random.below(3) {
            // Two parts of one type can go to one call.
            let ty = match w.random.below(2) {
                0 => fields[w.random.below(fields.len())].clone(),
                _ => w.ty(2),
            };
            fields.push(ty);
        }
        let said: String = (fields.iter().enumerate())
            .map(|(k, t)| format!("    f{k}: {},\n", t.said()))
            .collect();
        w.out += &format!("\ntype R{i} = {{\n{said}}}\n");
        w.records.push(fields);
    }
    for i in 0..w.random.below(3) {
        let first = w.random.below(w.records.len() - 1);
        let of: Vec<usize> = (first..w.records.len()).collect();
        let said: Vec<String> = of.iter().map(|r| format!("R{r}")).collect();
        w.out += &format!("\ntype U{i} = {}\n", said.join(" | "));
        w.unions.push(of);
    }
    w.out += SHARED;
    for i in 0..w.records.len() {
        w.impls(i);
    }
    for i in 0..1 + w.random.below(5) {
        w.function(i);
    }
    w.main();
    w.out += &w.helpers;
    w.out
}

/// A protocol that each record implements, functions over any type, and one that takes a
/// function.
const SHARED: &str = r#"
protocol Sized {
    fn size(self) -> Int64

    fn grow(modify self, by: Int64) -> Int64
}

fn pick<T: Copy>(c: Bool, a: T, b: T) -> T {
    return if c { a.copy() } else { b.copy() }
}

fn lastOr<T: Copy>(xs: Array<T>, other: T) -> T {
    return if xs.length > 0 { xs[xs.length - 1].copy() } else { other.copy() }
}

fn trade<T: Copy>(a: modify T, b: modify T) {
    let x = a.copy()
    a = b.copy()
    b = x
}

fn sizes<T: Sized>(xs: modify Array<T>, by: Int64) -> Int64 {
    let mut n = 0
    for i in 0..xs.length {
        n += xs[i].grow(by) + xs[i].size()
    }
    return n
}

fn twice(f: fn(Int64) -> Int64, n: Int64) -> Int64 {
    return f(f(n))
}
"#;

impl Writer<'_> {
    /// The record `i` as a [`SHARED`] `Sized`.
    fn impls(&mut self, i: usize) {
        self.out += &format!("\nimpl Sized for R{i} {{\n");
        self.indent = 2;
        self.in_member = true;
        for (head, mutable) in [
            ("fn size(self) -> Int64 {", false),
            ("\n    fn grow(modify self, by: Int64) -> Int64 {", true),
        ] {
            (self.scope, self.gone, self.ret) = (Vec::new(), Vec::new(), INT);
            self.out += &format!("    {}\n", head.trim_start_matches(' '))
                .replace("    \n    fn", "\n    fn");
            self.declare("self", Ty::Record(i), mutable, false);
            if mutable {
                self.declare("by", INT, false, true);
                for _ in 0..1 + self.random.below(3) {
                    self.store();
                }
            }
            let value = self.value(&INT, 2);
            self.line(&format!("return {value}"));
            self.out += "    }\n";
        }
        self.in_member = false;
        self.out += "}\n";
    }

    /// The places of the type `ty` that the function may write: a variable, or a part of one
    /// at any depth. Each array of one call is read at the same index, so that two places can
    /// go through one element.
    fn places(&mut self, ty: &Ty) -> Vec<String> {
        let at = self.random.below(2);
        let mut out = Vec::new();
        for v in self.of(|_| true).into_iter().filter(|v| v.mutable) {
            self.parts((v.name, v.ty), at, 3, ty, &mut out);
        }
        out
    }

    fn parts(&self, of: (String, Ty), at: usize, depth: usize, ty: &Ty, out: &mut Vec<String>) {
        let (place, its) = of;
        match &its {
            Ty::Record(r) if depth > 0 => {
                for (k, t) in self.records[*r].iter().enumerate() {
                    self.parts((format!("{place}.f{k}"), t.clone()), at, depth - 1, ty, out);
                }
            }
            Ty::Array(t) if depth > 0 => {
                self.parts(
                    (format!("{place}[{at}]"), (**t).clone()),
                    at,
                    depth - 1,
                    ty,
                    out,
                );
            }
            _ => {}
        }
        if its == *ty {
            out.push(place);
        }
    }

    /// `n` places of the type `ty` of which none is in another.
    fn apart(&mut self, ty: &Ty, n: usize, taken: &[String]) -> Option<Vec<String>> {
        let mut all = self.places(ty);
        let mut out: Vec<String> = Vec::new();
        while out.len() < n {
            let root = |p: &str| p.split(['.', '[']).next().map(str::to_string);
            // Half of the time a part of what an argument before it is a part of.
            let roots: Vec<_> = taken.iter().chain(&out).map(|p| root(p)).collect();
            let near: Vec<usize> = (0..all.len())
                .filter(|k| roots.contains(&root(&all[*k])))
                .collect();
            let k = match near.is_empty() || self.random.below(2) == 0 {
                true if all.is_empty() => return None,
                true => self.random.below(all.len()),
                false => *self.random.of(&near),
            };
            let place = all.remove(k);
            let clash = |p: &String| p.starts_with(&place) || place.starts_with(p.as_str());
            if !taken.iter().chain(&out).any(clash) {
                out.push(place);
            }
        }
        Some(out)
    }

    /// A call of one of the functions of [`SHARED`] that answers a number.
    fn shared(&mut self, d: usize) -> Option<String> {
        let record = Ty::Record(self.random.below(self.records.len()));
        // A member that calls a member may never end.
        match if self.in_member {
            3
        } else {
            self.random.below(4)
        } {
            0 => {
                let place = self.apart(&record, 1, &[])?.remove(0);
                Some(format!("{place}.grow({})", self.value(&INT, 0)))
            }
            1 => {
                let all = self.of(|t| *t == record);
                Some(format!("{}.size()", self.one(&all)?.name))
            }
            2 => {
                let list = Ty::Array(Box::new(record));
                let place = self.apart(&list, 1, &[])?.remove(0);
                Some(format!("sizes({place}, {})", self.value(&INT, 0)))
            }
            _ => {
                if self.in_lambda {
                    return None;
                }
                let lambda = self.lambda(d);
                Some(format!("twice({lambda}, {})", self.value(&INT, 0)))
            }
        }
    }

    /// A lambda from a number to a number.
    fn lambda(&mut self, depth: usize) -> String {
        let scope = self.scope.clone();
        let x = self.name("x");
        // It writes nothing that it captures, and gives nothing of it away, as the body of a
        // loop.
        self.scope.iter_mut().for_each(|v| v.mutable = false);
        (self.in_lambda, self.loops) = (true, self.loops + 1);
        self.declare(&x, INT, false, true);
        let body = self.value(&INT, depth);
        (self.in_lambda, self.loops) = (false, self.loops - 1);
        self.scope = scope;
        format!("{x} -> {body}")
    }

    fn ty(&mut self, depth: usize) -> Ty {
        match self.random.below(if depth == 0 { 7 } else { 14 }) {
            0..=2 => Ty::Int(self.random.of(&WIDTHS)),
            3 => Ty::Float(self.random.of(&FLOATS)),
            4 => Ty::Bool,
            5 | 6 => Ty::Text,
            7..=9 => Ty::Array(Box::new(self.ty(depth - 1))),
            10 => Ty::Option(Box::new(self.ty(depth - 1))),
            11 => Ty::Map(Box::new(match self.random.below(4) {
                0 => INT,
                1 => Ty::Int(self.random.of(&WIDTHS)),
                _ => Ty::Text,
            })),
            12 if !self.unions.is_empty() => Ty::Union(self.random.below(self.unions.len())),
            _ if !self.records.is_empty() => Ty::Record(self.random.below(self.records.len())),
            _ => INT,
        }
    }

    fn name(&mut self, of: &str) -> String {
        self.names += 1;
        format!("{of}{}", self.names)
    }

    fn line(&mut self, text: &str) {
        self.out += &"    ".repeat(self.indent);
        self.out += text;
        self.out.push('\n');
    }

    fn declare(&mut self, name: &str, ty: Ty, mutable: bool, owned: bool) {
        self.scope.push(Var {
            name: name.to_string(),
            ty,
            mutable,
            owned,
            loops: self.loops,
        });
    }

    fn function(&mut self, i: usize) {
        (self.scope, self.gone) = (Vec::new(), Vec::new());
        let mut params = Vec::new();
        let mut said = Vec::new();
        for k in 0..self.random.below(4) {
            // One type often, so that one value's parts fit.
            let ty = match (params.last(), self.random.below(3)) {
                (Some((t, _)), 0) => Ty::clone(t),
                (_, 1) => {
                    let of = self.random.below(self.records.len());
                    self.random.of(&self.records[of].clone()).clone()
                }
                _ => self.ty(2),
            };
            let how = match self.random.below(6) {
                0..=2 => "modify ",
                3 if !ty.plain() => "consume ",
                _ => "",
            };
            said.push(format!("p{k}: {how}{}", ty.said()));
            self.declare(
                &format!("p{k}"),
                ty.clone(),
                how == "modify ",
                how == "consume ",
            );
            params.push((ty, how));
        }
        self.ret = self.ty(2);
        let ret = self.ret.clone();
        // A rule the calls must keep, which the body may rely on.
        let rule = match params
            .iter()
            .position(|(t, how)| *t == INT && how.is_empty())
        {
            Some(k) if self.random.below(3) == 0 => {
                match params.iter().position(|(t, _)| matches!(t, Ty::Array(_))) {
                    Some(a) if self.random.below(2) == 0 => {
                        format!(" where p{k} >= 0 && p{k} < p{a}.length")
                    }
                    _ => format!(" where p{k} >= 0"),
                }
            }
            _ => String::new(),
        };
        self.out += &format!(
            "\nfn f{i}({}) -> {}{rule} {{\n",
            said.join(", "),
            ret.said()
        );
        self.indent = 1;
        let many = self.many();
        for _ in 0..1 + self.random.below(5) {
            self.statement(2);
        }
        for name in many {
            self.line(&format!("print({name})"));
        }
        let value = self.owned(&ret, 2);
        self.line(&format!("return {value}"));
        self.out += "}\n";
        self.functions.push(Function {
            name: format!("f{i}"),
            params,
            ret,
        });
    }

    fn main(&mut self) {
        (self.scope, self.gone, self.ret) = (Vec::new(), Vec::new(), INT);
        self.in_main = true;
        self.out += "\nfn main() -> Int64 {\n";
        self.indent = 1;
        for _ in 0..3 {
            self.binding();
        }
        self.many();
        // A list of records, whose elements have parts to give to one call.
        let list = Ty::Array(Box::new(Ty::Record(self.random.below(self.records.len()))));
        let value = self.literal(&list, 1);
        let name = self.name("v");
        self.line(&format!("let mut {name}: {} = {value}", list.said()));
        self.declare(&name, list, true, true);
        for _ in 0..4 + self.random.below(8) {
            self.statement(3);
        }
        for v in self.scope.clone() {
            if !self.gone.contains(&v.name) {
                self.line(&format!("print({})", v.name));
            }
        }
        self.line("return 0");
        self.out += "}\n";
    }

    /// Half of the time more numbers than there are registers, which the function needs until
    /// its end: most faults of a code generator are in where it keeps a value.
    fn many(&mut self) -> Vec<String> {
        let n = self.random.below(2) * (6 + self.random.below(20));
        (0..n)
            .map(|_| {
                let ty = match self.random.below(4) {
                    0 => Ty::Float(self.random.of(&FLOATS)),
                    _ => Ty::Int(self.random.of(&WIDTHS)),
                };
                let value = self.value(&ty, 1);
                let name = self.name("v");
                self.line(&format!("let mut {name}: {} = {value}", ty.said()));
                self.declare(&name, ty, true, true);
                name
            })
            .collect()
    }

    /// The statements of a block, in a scope of its own.
    fn block(&mut self, depth: usize) {
        let kept = self.scope.len();
        self.indent += 1;
        for _ in 0..1 + self.random.below(3) {
            self.statement(depth);
        }
        self.indent -= 1;
        self.scope.truncate(kept);
    }

    fn binding(&mut self) {
        let ty = self.ty(2);
        let value = match (&ty, self.random.below(6)) {
            (Ty::Array(_), 0) => "[]".to_string(),
            (Ty::Map(_), 0) => "[:]".to_string(),
            (Ty::Option(_), 0 | 1) => "None".to_string(),
            _ => self.owned(&ty, 3),
        };
        let mutable = self.random.below(3) > 0;
        let name = self.name("v");
        let word = if mutable { "let mut" } else { "let" };
        self.line(&format!("{word} {name}: {} = {value}", ty.said()));
        self.declare(&name, ty, mutable, true);
    }

    fn statement(&mut self, depth: usize) {
        match self.random.below(if depth == 0 { 9 } else { 30 }) {
            0 | 1 => self.binding(),
            2..=5 => self.store(),
            6 | 7 => {
                let ty = self.ty(1);
                let value = self.value(&ty, 2);
                match ty {
                    // The constant alone would be a map from texts.
                    Ty::Map(_) => {
                        let name = self.name("v");
                        self.line(&format!("let {name}: {} = {value}", ty.said()));
                        self.line(&format!("print({name})"));
                    }
                    _ => self.line(&format!("print({value})")),
                }
            }
            8 if self.loops > 0 => {
                let c = self.value(&Ty::Bool, 1);
                let word = *self.random.of(&["break", "continue"]);
                self.line(&format!("if {c} {{"));
                self.line(&format!("    {word}"));
                self.line("}");
            }
            8 => {
                let c = self.value(&Ty::Bool, 1);
                self.line(&format!("if {c} {{"));
                let ty = self.ret.clone();
                // What `main` returns is how the program ends.
                let value = match self.in_main {
                    true => self.random.below(2).to_string(),
                    false => self.owned(&ty, 1),
                };
                self.line(&format!("    return {value}"));
                self.line("}");
            }
            9 | 10 => {
                let c = self.value(&Ty::Bool, 2);
                self.line(&format!("if {c} {{"));
                self.block(depth - 1);
                if self.random.below(2) == 0 {
                    self.line("} else {");
                    self.block(depth - 1);
                }
                self.line("}");
            }
            11 | 12 => self.counted(depth),
            13 => self.walked(depth),
            14 => self.guarded(depth),
            15 => self.parallel(),
            16 => self.vectors(),
            17 | 18 => self.read(),
            19 if self.loops > 0 => self.arms(),
            20 => self.removal(),
            21 => self.stored(),
            22 => self.grid(),
            23 => self.spans(),
            24 => self.passed_on(),
            25 => self.deep(),
            26 | 27 => self.ruled(),
            28 => self.lanes(),
            _ => self.turned(depth),
        }
    }

    /// A `for` over a range, which often ends at a length.
    fn counted(&mut self, depth: usize) {
        let i = self.name("i");
        let from = *self.random.of(&["0", "0", "1", "-1", "2"]);
        let to = match self.array() {
            Some(a) => match self.random.below(4) {
                0 => format!("{a}.length - 1"),
                1 => format!("{a}.length + 1"),
                _ => format!("{a}.length"),
            },
            None => self.random.below(5).to_string(),
        };
        self.line(&format!("for {i} in {from}..{to} {{"));
        self.looped(depth, |w| w.declare(&i, INT, false, true));
    }

    fn looped(&mut self, depth: usize, names: impl FnOnce(&mut Self)) {
        let kept = self.scope.len();
        self.loops += 1;
        names(self);
        self.block(depth - 1);
        self.loops -= 1;
        self.scope.truncate(kept);
        self.line("}");
    }

    fn walked(&mut self, depth: usize) {
        let arrays = self.of(|t| matches!(t, Ty::Array(_)));
        let Some(v) = self.one(&arrays) else {
            return self.binding();
        };
        let Ty::Array(of) = v.ty else {
            unreachable!("an array was asked for")
        };
        let x = self.name("x");
        self.line(&format!("for {x} in {} {{", v.name));
        // The loop reads the array at each turn, so its body writes no part of it.
        let set = |w: &mut Self, mutable| {
            if let Some(it) = w.scope.iter_mut().find(|it| it.name == v.name) {
                it.mutable = mutable;
            }
        };
        set(self, false);
        self.looped(depth, |w| w.declare(&x, *of, false, false));
        set(self, v.mutable);
    }

    /// A `parallel` loop: each turn writes its own element and adds to a total.
    fn parallel(&mut self) {
        let arrays = self.of(|t| matches!(t, Ty::Array(of) if of.plain()));
        let arrays: Vec<Var> = arrays.into_iter().filter(|v| v.mutable).collect();
        let Some(v) = self.one(&arrays) else {
            return self.vectors();
        };
        let Ty::Array(of) = v.ty else {
            unreachable!("an array was asked for")
        };
        let (i, x, total) = (self.name("i"), self.name("x"), self.name("t"));
        self.line(&format!("let mut {total} = 0"));
        let n = self.random.of(&["", "", "", " - 1", " + 1"]).to_string();
        self.line(&format!(
            "parallel {i} in Cpu.threads().lanes({}.length{n}) {{",
            v.name
        ));
        // A turn writes nothing else from outside, reads no other element of the array, and
        // calls nothing that prints.
        let (scope, functions) = (self.scope.clone(), std::mem::take(&mut self.functions));
        self.scope.retain(|it| it.name != v.name);
        self.scope.iter_mut().for_each(|it| it.mutable = false);
        self.loops += 1;
        self.indent += 1;
        self.declare(&i, INT, false, true);
        self.line(&format!("let {x} = {}[{i}]", v.name));
        self.declare(&x, (*of).clone(), false, true);
        for _ in 0..self.random.below(3) {
            self.binding();
        }
        let value = self.value(&of, 2);
        self.line(&format!("{}[{i}] = {value}", v.name));
        let value = self.value(&INT, 2);
        self.line(&format!("{total} += {value}"));
        self.indent -= 1;
        self.loops -= 1;
        (self.scope, self.functions) = (scope, functions);
        self.line("}");
        self.line(&format!("print({total})"));
        self.declare(&total, INT, true, true);
    }

    /// Two vectors, and each lane of what an operator gives beside the same operator on two
    /// numbers.
    fn vectors(&mut self) {
        let (ty, size) = match self.random.below(8) {
            6 => (FLOAT, 8),
            7 => (Ty::Float("Float32"), 4),
            k => {
                let (name, size) = [
                    ("Int64", 8),
                    ("Int32", 4),
                    ("UInt8", 1),
                    ("Int8", 1),
                    ("Int16", 2),
                    ("UInt32", 4),
                ][k];
                (Ty::Int(name), size)
            }
        };
        let lanes = 16 / size * [1, 2, 4][self.random.below(3)];
        let vector = format!("Simd<{}, {lanes}>", ty.said());
        let (a, b, c) = (self.name("a"), self.name("b"), self.name("c"));
        for name in [&a, &b] {
            let value = match self.random.below(4) {
                0 => format!("{vector}.splat({})", self.value(&ty, 1)),
                _ => {
                    let items: Vec<_> = (0..lanes).map(|_| self.value(&ty, 0)).collect();
                    format!("{vector}.of([{}])", items.join(", "))
                }
            };
            self.line(&format!("let {name} = {value}"));
        }
        let op = match ty {
            Ty::Float(_) => *self.random.of(&["+", "-", "*", "/"]),
            _ => *self.random.of(&["+", "-", "*"]),
        };
        self.line(&format!("let {c} = {a} {op} {b}"));
        let k = self.name("k");
        self.line(&format!("for {k} in 0..{lanes} {{"));
        self.line(&format!("    let x = {c}.lane({k})"));
        self.line(&format!("    let y = {a}.lane({k}) {op} {b}.lane({k})"));
        self.line("    // Two NaNs are no difference.");
        self.line("    if x != y && (x == x || y == y) {");
        self.line(&format!("        print(\"{WRONG}\")"));
        self.line("    }");
        self.line("}");
        let k = self.random.below(lanes);
        self.line(&format!("print({c}.lane({k}))"));
    }

    /// Calls of a function that only reads, with writes between some of them. It may end the
    /// program, and nobody uses what some of the calls give.
    fn read(&mut self) {
        let all = self.of(|t| !t.plain());
        let (Some(v), ints) = (self.one(&all), self.of(|t| *t == INT)) else {
            return self.binding();
        };
        let k = self.one(&ints).map_or("1".to_string(), |k| k.name);
        let h = self.name("h");
        // Its body knows its parameters alone, and calls nothing that prints.
        let (scope, out) = (
            std::mem::take(&mut self.scope),
            std::mem::take(&mut self.out),
        );
        let (functions, indent) = (std::mem::take(&mut self.functions), self.indent);
        self.indent = 1;
        self.declare("r", v.ty.clone(), false, false);
        self.declare("k", INT, false, false);
        let ty = match self.random.below(3) {
            0 => Ty::Float(self.random.of(&FLOATS)),
            1 => Ty::Bool,
            _ => INT,
        };
        if self.random.below(2) == 0 {
            let c = self.value(&Ty::Bool, 2);
            let value = self.value(&ty, 2);
            self.line(&format!("if {c} {{"));
            self.line(&format!("    return {value}"));
            self.line("}");
        }
        let value = self.value(&ty, 3);
        self.line(&format!("return {value}"));
        let body = std::mem::replace(&mut self.out, out);
        (self.scope, self.functions, self.indent) = (scope, functions, indent);
        self.helpers += &format!(
            "\nfn {h}(r: {}, k: Int64) -> {} {{\n{body}}}\n",
            v.ty.said(),
            ty.said()
        );
        for _ in 0..1 + self.random.below(4) {
            let x = self.name("x");
            self.line(&format!("let {x} = {h}({}, {k})", v.name));
            if self.random.below(3) > 0 {
                self.line(&format!("print({x})"));
            }
            if self.random.below(2) == 0 {
                self.store();
            }
            if self.gone.contains(&v.name) {
                break;
            }
        }
    }

    /// Takes an item out of an array or a map, and prints what that gives.
    fn removal(&mut self) {
        let all = self.of(|t| matches!(t, Ty::Array(_) | Ty::Map(_)));
        let all: Vec<Var> = all.into_iter().filter(|v| v.mutable).collect();
        let Some(Var { name, ty, .. }) = self.one(&all) else {
            return self.store();
        };
        match &ty {
            Ty::Map(of) => {
                let key = self.key(of);
                self.line(&format!("print({name}.remove({key}))"));
                let k = self.name("k");
                self.line(&format!("for {k} in {name} {{"));
                self.line(&format!("    print({k})"));
                self.line("}");
            }
            _ if self.random.below(2) == 0 => self.line(&format!("print({name}.pop())")),
            _ => {
                self.line(&format!("if {name}.length > 1 {{"));
                let i = self
                    .random
                    .of(&["0", "1", "%"])
                    .replace('%', &format!("{name}.length - 1"));
                self.line(&format!("    print({name}.swapRemove({i}))"));
                self.line("}");
            }
        }
    }

    /// An array of functions that read what is around them, each called with what the one
    /// before gave.
    fn stored(&mut self) {
        let (fs, f, n) = (self.name("fs"), self.name("f"), self.name("t"));
        let many = 1 + self.random.below(3);
        // A stored function may outlive what it was made from, so it reads plain values alone.
        let scope = self.scope.clone();
        self.scope.retain(|v| v.ty.plain());
        let said: Vec<String> = (0..many).map(|_| self.lambda(2)).collect();
        self.scope = scope;
        self.line(&format!(
            "let {fs}: Array<fn(Int64) -> Int64> = [{}]",
            said.join(", ")
        ));
        let value = self.value(&INT, 1);
        self.line(&format!("let mut {n} = {value}"));
        self.line(&format!("for {f} in {fs} {{"));
        self.line(&format!("    {n} = {f}({n})"));
        self.line("}");
        self.line(&format!("print({n})"));
        self.declare(&n, INT, true, true);
    }

    /// Two loops, one in the other, over an array that holds rows of numbers: each item comes
    /// from the items beside it.
    fn grid(&mut self) {
        let ty = match self.random.below(4) {
            0 => Ty::Float(self.random.of(&FLOATS)),
            _ => Ty::Int(self.random.of(&WIDTHS)),
        };
        let (g, sum) = (self.name("g"), self.name("s"));
        let (y, x) = (self.name("y"), self.name("x"));
        let (rows, columns) = (2 + self.random.below(3), 2 + self.random.below(5));
        let items: Vec<_> = (0..rows * columns).map(|_| self.literal(&ty, 0)).collect();
        let t = ty.said();
        self.line(&format!("let mut {g}: Array<{t}> = [{}]", items.join(", ")));
        let first = self.value(&ty, 1);
        self.line(&format!("let mut {sum}: {t} = {first}"));
        let (from, to) = (self.random.below(2), self.random.below(2));
        self.line(&format!("for {y} in {from}..{} {{", rows - to));
        self.line(&format!("    for {x} in {from}..{} {{", columns - to));
        let at = |by: &str| format!("{g}[{y} * {columns} + {x}{by}]");
        let beside = at(self.random.of(&["", " - 1", " + 1", "", ""]));
        // Integers end the run where they overflow, so most of these keep the bits.
        let op = match ty {
            Ty::Int(_) => *self.random.of(&["^", "|", "&", "^", "+", "-"]),
            _ => *self.random.of(&["+", "-", "*"]),
        };
        self.line(&format!("        {sum} = {sum} {op} {beside}"));
        if self.random.below(2) == 0 {
            let back = *self.random.of(&["", "", " - 1"]);
            self.line(&format!("        {} = {} {op} {sum}", at(back), at("")));
        }
        self.line("    }");
        self.line("}");
        self.line(&format!("print({sum})"));
        self.line(&format!("print({g})"));
        self.declare(&g, Ty::Array(Box::new(ty)), true, true);
    }

    /// Vectors read from two arrays and written to a third, beside the same over single items.
    fn spans(&mut self) {
        let (ty, size) = [
            (INT, 8),
            (Ty::Int("Int32"), 4),
            (Ty::Int("Int16"), 2),
            (Ty::Int("UInt8"), 1),
            (FLOAT, 8),
            (Ty::Float("Float32"), 4),
        ][self.random.below(6)]
        .clone();
        let lanes = 16 / size * [1, 2][self.random.below(2)];
        let n = lanes * (1 + self.random.below(3)) + self.random.below(lanes);
        let t = ty.said();
        let (a, b, c, i) = (
            self.name("a"),
            self.name("b"),
            self.name("c"),
            self.name("i"),
        );
        for name in [&a, &b, &c] {
            let items: Vec<_> = (0..n).map(|_| self.literal(&ty, 0)).collect();
            self.line(&format!(
                "let mut {name}: Array<{t}> = [{}]",
                items.join(", ")
            ));
        }
        let op = match ty {
            Ty::Int(_) => *self.random.of(&["^", "|", "&", "+", "-"]),
            _ => *self.random.of(&["+", "-", "*", "/"]),
        };
        let v = format!("Simd<{t}, {lanes}>");
        self.line(&format!("let mut {i} = 0"));
        self.line(&format!("while {i} + {lanes} <= {a}.length {{"));
        self.line(&format!(
            "    {v}.store({c}, {i}, {v}.load({a}, {i}) {op} {v}.load({b}, {i}))"
        ));
        self.line(&format!("    {i} += {lanes} {STEP}"));
        self.line("}");
        let k = self.name("k");
        self.line(&format!("for {k} in 0..{i} {{"));
        self.line(&format!("    let y = {a}[{k}] {op} {b}[{k}]"));
        self.line("    // Two NaNs are no difference.");
        self.line(&format!(
            "    if {c}[{k}] != y && ({c}[{k}] == {c}[{k}] || y == y) {{"
        ));
        self.line(&format!("        print(\"{WRONG}\")"));
        self.line("    }");
        self.line("}");
        self.line(&format!("print({c})"));
        self.declare(&c, Ty::Array(Box::new(ty)), true, true);
    }

    /// A loop that only pushes to an array, and a loop that only reads it.
    fn passed_on(&mut self) {
        let arrays = self.of(|t| matches!(t, Ty::Array(of) if of.plain()));
        let Some(from) = self.one(&arrays) else {
            return self.grid();
        };
        let Ty::Array(of) = from.ty else {
            unreachable!("an array was asked for")
        };
        let to = match self.random.below(2) {
            0 => INT,
            _ => (*of).clone(),
        };
        if self.random.below(3) == 0 {
            return self.answered(&from.name, *of);
        }
        let (made, x, y, sum) = (
            self.name("m"),
            self.name("x"),
            self.name("y"),
            self.name("s"),
        );
        self.line(&format!("let mut {made}: Array<{}> = []", to.said()));
        self.line(&format!("for {x} in {} {{", from.name));
        let kept = self.scope.len();
        self.loops += 1;
        self.indent += 1;
        self.declare(&x, *of, false, false);
        if self.random.below(2) == 0 {
            let c = self.value(&Ty::Bool, 2);
            self.line(&format!("if {c} {{"));
            self.line("    continue");
            self.line("}");
        }
        let value = self.value(&to, 2);
        self.line(&format!("{made}.push({value})"));
        self.indent -= 1;
        self.scope.truncate(kept);
        self.line("}");
        self.line(&format!("let mut {sum} = 0"));
        self.line(&format!("for {y} in {made} {{"));
        self.indent += 1;
        self.declare(&y, to, false, false);
        if self.random.below(3) == 0 {
            let c = self.value(&Ty::Bool, 1);
            self.line(&format!("if {c} {{"));
            self.line("    break");
            self.line("}");
        }
        let value = self.value(&INT, 2);
        self.line(&format!("{sum} = {sum} ^ {value}"));
        self.indent -= 1;
        self.loops -= 1;
        self.scope.truncate(kept);
        self.line("}");
        self.line(&format!("print({sum})"));
        self.declare(&sum, INT, true, true);
    }

    /// A function whose answer is an array it fills, which one loop or only its length uses.
    fn answered(&mut self, from: &str, of: Ty) {
        let (h, y, sum) = (self.name("h"), self.name("y"), self.name("s"));
        let scope = std::mem::take(&mut self.scope);
        let functions = std::mem::take(&mut self.functions);
        self.declare("x", of.clone(), false, false);
        self.loops += 1;
        let (c, value) = (self.value(&Ty::Bool, 2), self.value(&INT, 2));
        self.loops -= 1;
        (self.scope, self.functions) = (scope, functions);
        self.helpers += &format!(
            "\nfn {h}(xs: Array<{}>) -> Array<Int64> {{
    let mut out: Array<Int64> = []
    for x in xs {{
        if {c} {{
            out.push({value})
        }}
    }}
    return out
}}\n",
            of.said()
        );
        if self.random.below(3) == 0 {
            self.line(&format!("let {sum} = {h}({from}).length"));
        } else {
            self.line(&format!("let mut {sum} = 0"));
            self.line(&format!("for {y} in {h}({from}) {{"));
            self.line(&format!("    {sum} = {sum} ^ {y}"));
            self.line("}");
        }
        self.line(&format!("print({sum})"));
        self.declare(&sum, INT, false, true);
    }

    /// A sum whose every part waits for the next one, so that more wait than there are
    /// registers.
    fn deep(&mut self) {
        let ty = match self.random.below(3) {
            0 => Ty::Float(self.random.of(&FLOATS)),
            _ => Ty::Int(self.random.of(&WIDTHS)),
        };
        let mut said = self.value(&ty, 0);
        for k in 0..8 + self.random.below(20) {
            let (op, part) = match ty {
                Ty::Int(w) => (
                    *self.random.of(&["^", "|", "^", "&", "+"]),
                    // Computed, each with another constant, so that it waits in a register of
                    // its own.
                    match self.random.below(5) {
                        0 => self.value(&ty, 1),
                        _ => format!("({} ^ {w}({}))", self.value(&ty, 0), 3 + k),
                    },
                ),
                Ty::Float(w) => (
                    *self.random.of(&["+", "-", "*"]),
                    format!("({} * {w}({k}.5))", self.value(&ty, 0)),
                ),
                _ => unreachable!("a number was asked for"),
            };
            said = format!("({part} {op} {said})");
        }
        let x = self.name("v");
        self.line(&format!("let mut {x}: {} = {said}", ty.said()));
        self.line(&format!("print({x})"));
        self.declare(&x, ty, true, true);
    }

    /// Code whose checks a rule makes needless, or nearly: each comparison and each bound may be
    /// one off. A check that goes although it can fail is the worst fault the compiler can have.
    fn ruled(&mut self) {
        let (f, t, x) = (self.name("h"), self.name("W"), self.name("x"));
        let list = Ty::Array(Box::new(INT));
        let (value, xs) = (self.value(&list, 1), self.name("r"));
        // A name, since a constant alone is an array of a fixed length.
        match value.starts_with('[') {
            true => self.line(&format!("let {xs}: Array<Int64> = {value}")),
            false => self.line(&format!("let {xs} = {value}.copy()")),
        }
        let small = self.random.below(3).to_string();
        let a = match self.random.below(3) {
            0 => self.value(&INT, 1),
            _ => small,
        };
        let b = match self.random.below(3) {
            0 => self.value(&INT, 1),
            1 => format!("{xs}.length - 1"),
            _ => format!("{xs}.length"),
        };
        let least = *self.random.of(&[">= 0", ">= 0", "> 0", ">= 1", ">= -1"]);
        let most = *self.random.of(&["<", "<", "<="]);
        let off = *self.random.of(&["", "", "", " - 1", " + 1"]);
        let step = 1 + self.random.below(2);
        let (helper, call) = match self.random.below(6) {
            // A record that says where its range is.
            0 => (
                format!(
                    "type {t} = {{ from: Int64, to: Int64, xs: Array<Int64> }}
where from {least} && from <= to && to {most} xs.length

fn {f}(w: {t}) -> Int64 {{
    let mut s = 0
    for i in w.from..w.to {{
        s = s ^ w.xs[i{off}]
    }}
    return s
}}"
                ),
                format!("{f}({t} {{ from: {a}, to: {b}, xs: {xs}.copy() }})"),
            ),
            // An answer that is an index.
            1 => (
                format!(
                    "fn {f}At(xs: Array<Int64>, k: Int64) -> Int64 where xs.length > 0 && value >= 0 && value < xs.length {{
    if k {least} && k {most} xs.length{off} {{
        return k
    }}
    return 0
}}

fn {f}(xs: Array<Int64>, k: Int64) -> Int64 {{
    if xs.length == 0 {{
        return -1
    }}
    let at = {f}At(xs, k)
    return xs[at] ^ (if at > 0 {{ xs[at - 1] }} else {{ at }})
}}"
                ),
                format!("{f}({xs}, {a})"),
            ),
            // A search that halves its range.
            2 => (
                format!(
                    "fn {f}(xs: Array<Int64>, k: Int64) -> Int64 {{
    let mut low = 0
    let mut high = xs.length{off}
    while low < high {{
        let middle = low + (high - low) / 2
        if xs[middle] < k {{
            low = middle + 1
        }} else {{
            high = middle
        }}
    }}
    return if low {most} xs.length {{ xs[low] }} else {{ low }}
}}"
                ),
                format!("{f}({xs}, {a})"),
            ),
            // Two arrays of one length, where one may grow.
            3 => (
                format!(
                    "fn {f}(xs: modify Array<Int64>, ys: Array<Int64>, k: Int64) -> Int64 where xs.length == ys.length {{
    let mut s = 0
    for i in 0..xs.length {{
        if ys[i] == k && xs.length < 12 {{
            xs.push(k)
        }}
        s = s ^ xs[i] ^ ys[i]
    }}
    for i in 0..xs.length{off} {{
        s = s ^ ys[i]
    }}
    return s
}}"
                ),
                {
                    let (p, q) = (self.name("p"), self.name("q"));
                    self.line(&format!("let mut {p}: Array<Int64> = {xs}.copy()"));
                    self.line(&format!("let {q} = {p}.copy()"));
                    format!("{f}({p}, {q}, {a})")
                },
            ),
            // An index that a `while` moves from either end.
            4 => (
                format!(
                    "fn {f}(xs: Array<Int64>) -> Int64 {{
    let mut i = 0
    let mut j = xs.length{off}
    let mut s = 0
    while i {most} j {{
        j -= {step}
        s = s ^ xs[i] ^ xs[j]
        i += {step}
    }}
    return s
}}"
                ),
                format!("{f}({xs})"),
            ),
            // An array that shrinks while indexes into it are held.
            _ => (
                format!(
                    "fn {f}(from: Array<Int64>, k: Int64) -> Int64 {{
    let mut xs = from.copy()
    let mut s = 0
    let mut i = 0
    while i < xs.length {{
        let last = xs.length - 1
        if xs[i] {most} k {{
            s = s ^ xs.swapRemove(i)
            s = s ^ (if last {most} xs.length{off} {{ xs[last{off}] }} else {{ 1 }})
        }} else {{
            s = s ^ xs[last]
            i += 1
        }}
    }}
    return s
}}"
                ),
                format!("{f}({xs}, {a})"),
            ),
        };
        self.helpers += &format!("\n{helper}\n");
        self.line(&format!("let {x} = {call}"));
        self.line(&format!("print({x})"));
        self.declare(&x, INT, false, true);
    }

    /// An operation over whole vectors beside what a comparison of single numbers gives.
    fn lanes(&mut self) {
        let (ty, size) = [
            (Ty::Int("Int32"), 4),
            (Ty::Int("UInt32"), 4),
            (Ty::Int("Int16"), 2),
            (Ty::Int("UInt16"), 2),
            (Ty::Int("Int8"), 1),
            (Ty::Int("UInt8"), 1),
            (INT, 8),
            (FLOAT, 8),
            (Ty::Float("Float32"), 4),
        ][self.random.below(9)]
        .clone();
        let count = 16 / size * [1, 2][self.random.below(2)];
        let v = format!("Simd<{}, {count}>", ty.said());
        let (a, b, c, k) = (
            self.name("a"),
            self.name("b"),
            self.name("c"),
            self.name("k"),
        );
        for name in [&a, &b] {
            let items: Vec<_> = (0..count).map(|_| self.value(&ty, 0)).collect();
            self.line(&format!("let {name} = {v}.of([{}])", items.join(", ")));
        }
        let op = *self.random.of(&["<", "<=", ">", ">=", "==", "!="]);
        let (x, y) = (format!("{a}.lane({k})"), format!("{b}.lane({k})"));
        let (whole, single) = match self.random.below(3) {
            0 if size < 8 && matches!(ty, Ty::Int(_)) => {
                let (name, op) = *self.random.of(&[("min", "<"), ("max", ">")]);
                (
                    format!("{v}.{name}({a}, {b})"),
                    format!("if {x} {op} {y} {{ {x} }} else {{ {y} }}"),
                )
            }
            0 if size == 8 => (format!("-{a}"), format!("-{x}")),
            1 if matches!(ty, Ty::Float(_)) => (format!("{v}.sqrt({a})"), format!("{x}.sqrt()")),
            1 => (format!("-{a}"), format!("-{x}")),
            _ => (
                format!("({a} {op} {b}).select({a}, {b})"),
                format!("if {x} {op} {y} {{ {x} }} else {{ {y} }}"),
            ),
        };
        self.line(&format!("let {c} = {whole}"));
        self.line(&format!("for {k} in 0..{count} {{"));
        self.line(&format!("    let y = {single}"));
        self.line("    // Two NaNs are no difference.");
        self.line(&format!(
            "    if {c}.lane({k}) != y && ({c}.lane({k}) == {c}.lane({k}) || y == y) {{"
        ));
        self.line(&format!("        print(\"{WRONG}\")"));
        self.line("    }");
        self.line("}");
        let all = self.random.of(&["anyTrue", "allTrue"]);
        self.line(&format!("print(({a} {op} {b}).{all}())"));
        let k = self.random.below(count);
        self.line(&format!("print({c}.lane({k}))"));
    }

    /// Nested arms of a loop that write and then end the turn, the loop or the function.
    fn arms(&mut self) {
        let ends = |w: &mut Self| {
            w.indent += 1;
            w.store();
            match w.random.below(5) {
                0 | 1 => w.line("continue"),
                2 | 3 => w.line("break"),
                _ if w.in_main => w.line("return 0"),
                _ => {
                    let ty = w.ret.clone();
                    let value = w.owned(&ty, 1);
                    w.line(&format!("return {value}"));
                }
            }
            w.indent -= 1;
        };
        let (c, d) = (self.value(&Ty::Bool, 2), self.value(&Ty::Bool, 1));
        let kept = self.scope.len();
        self.line(&format!("if {c} {{"));
        self.indent += 1;
        self.store();
        self.line(&format!("if {d} {{"));
        ends(self);
        if self.random.below(2) == 0 {
            self.line("} else {");
            ends(self);
        } else {
            self.line("}");
            self.store();
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
            self.store();
            self.indent -= 1;
            self.line("}");
            self.scope.truncate(kept);
            return;
        }
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.scope.truncate(kept);
    }

    /// A `while` with a counter, which its body reads before or after the step.
    fn turned(&mut self, depth: usize) {
        let i = self.name("i");
        let step = 1 + self.random.below(3);
        let end = self
            .array()
            .map_or("4".to_string(), |a| format!("{a}.length"));
        let from = self.random.below(3);
        self.line(&format!("let mut {i} = {from}"));
        self.declare(&i, INT, false, true);
        self.line(&format!("while {i} < {end} && {i} < 9 {{"));
        // First, so that no `continue` skips it.
        self.line(&format!("    {i} += {step} {STEP}"));
        self.looped(depth, |_| ());
    }

    /// An index under the condition that it is one, or nearly.
    fn guarded(&mut self, depth: usize) {
        let (Some(a), ints) = (self.array(), self.of(|t| *t == INT)) else {
            return self.binding();
        };
        let Some(i) = self.one(&ints) else {
            return self.binding();
        };
        let low = *self
            .random
            .of(&["i >= 0", "i > 0", "i >= 1", "i > -1", "i != -1"]);
        let high = *self.random.of(&[
            "i < n",
            "i <= n - 1",
            "i + 1 < n",
            "i <= n",
            "i < n - 1",
            "n > i",
        ]);
        let c = format!("{low} && {high}");
        let c = c.replace('i', &i.name).replace('n', &format!("{a}.length"));
        self.line(&format!("if {c} {{"));
        self.line(&format!("    print({a}[{}])", i.name));
        self.block(depth - 1);
        self.line("}");
    }

    /// A write of a variable, or of a part of one.
    fn store(&mut self) {
        if self.random.below(8) == 0 && !self.records.is_empty() {
            let of = self.random.below(self.records.len());
            let ty = self.random.of(&self.records[of].clone()).clone();
            if let Some(two) = self.apart(&ty, 2, &[]) {
                return self.line(&format!("trade({}, {})", two[0], two[1]));
            }
        }
        let all: Vec<Var> = self
            .of(|_| true)
            .into_iter()
            .filter(|v| v.mutable)
            .collect();
        let Some(v) = self.one(&all) else {
            return self.binding();
        };
        let (mut place, mut ty) = (v.name, v.ty);
        for _ in 0..2 {
            match &ty {
                Ty::Record(r) if self.random.below(4) > 0 => {
                    let k = self.random.below(self.records[*r].len());
                    (place, ty) = (format!("{place}.f{k}"), self.records[*r][k].clone());
                }
                Ty::Array(of) if self.random.below(2) == 0 => {
                    let of = (**of).clone();
                    let i = self.index(&place);
                    (place, ty) = (format!("{place}[{i}]"), of);
                }
                _ => break,
            }
        }
        match &ty {
            Ty::Array(of) if self.random.below(3) > 0 => {
                let value = self.owned(of, 2);
                self.bounded(
                    &format!("{place}.length"),
                    &format!("{place}.push({value})"),
                );
            }
            Ty::Map(of) if self.random.below(3) > 0 => {
                let (key, value) = (self.key(of), self.value(&INT, 1));
                self.line(&format!("{place}[{key}] = {value}"));
            }
            Ty::Int(_) | Ty::Float(_) if self.random.below(2) == 0 => {
                let op = *self.random.of(&["+=", "-=", "*="]);
                let value = self.value(&ty, 1);
                self.line(&format!("{place} {op} {value}"));
            }
            Ty::Text => {
                let value = self.owned(&ty, 2);
                self.bounded(
                    &format!("{place}.byteLength"),
                    &format!("{place} = {value}"),
                );
            }
            _ => {
                let value = self.owned(&ty, 2);
                self.line(&format!("{place} = {value}"));
            }
        }
    }

    /// A statement that may grow what `length` counts. Where it may run again it has a limit,
    /// since nested loops over what they grow run for hours.
    fn bounded(&mut self, length: &str, statement: &str) {
        if self.loops == 0 && self.in_main {
            return self.line(statement);
        }
        self.line(&format!("if {length} < 12 {{"));
        self.line(&format!("    {statement}"));
        self.line("}");
    }

    fn of(&self, want: impl Fn(&Ty) -> bool) -> Vec<Var> {
        (self.scope.iter())
            .filter(|v| want(&v.ty) && !self.gone.contains(&v.name))
            .cloned()
            .collect()
    }

    /// One of `vars`, more often a late one.
    fn one(&mut self, vars: &[Var]) -> Option<Var> {
        let n = vars.len();
        (n > 0).then(|| vars[self.random.below(n).max(self.random.below(n))].clone())
    }

    /// The name of an array in scope.
    fn array(&mut self) -> Option<String> {
        let all = self.of(|t| matches!(t, Ty::Array(_)));
        self.one(&all).map(|v| v.name)
    }

    fn key(&mut self, of: &Ty) -> String {
        if *of != Ty::Text {
            return self.value(of, 1);
        }
        match self.random.below(4) {
            0 => self.value(&Ty::Text, 1),
            _ => format!("\"{}\"", self.random.of(&["a", "b", "c", "é"])),
        }
    }

    /// An index of `a`, which mostly exists.
    fn index(&mut self, a: &str) -> String {
        let ints = self.of(|t| *t == INT);
        let i = self.one(&ints).map(|v| v.name);
        match (self.random.below(7), i) {
            (0 | 1, Some(i)) => i,
            (2, Some(i)) => format!("{i} - 1"),
            (3, Some(i)) => format!("{i} + 1"),
            (4, Some(i)) => format!("({i} & 1)"),
            (5, _) => format!("{a}.length - 1"),
            _ => self.random.below(2).to_string(),
        }
    }

    /// An expression whose value the place it stands in takes.
    fn owned(&mut self, ty: &Ty, depth: usize) -> String {
        if ty.plain() {
            return self.value(ty, depth);
        }
        let all = self.of(|t| t == ty);
        if let (Some(v), 0..=3) = (self.one(&all), self.random.below(8)) {
            if v.owned && v.loops == self.loops && self.random.below(2) == 0 {
                self.gone.push(v.name.clone());
                return v.name;
            }
            return format!("{}.copy()", v.name);
        }
        self.made(ty, depth)
    }

    /// An expression whose value is only read.
    fn value(&mut self, ty: &Ty, depth: usize) -> String {
        let all = self.of(|t| t == ty);
        if let (Some(v), 0..=4) = (self.one(&all), self.random.below(8)) {
            return v.name;
        }
        self.made(ty, depth)
    }

    /// An expression that makes a new value.
    fn made(&mut self, ty: &Ty, depth: usize) -> String {
        if depth == 0 {
            return self.literal(ty, 0);
        }
        let d = depth - 1;
        // The branches of an `if` or a `match` must be of one type, which these are alone.
        let alone = ty.plain() || matches!(ty, Ty::Text | Ty::Record(_));
        match self.random.below(12) {
            0 | 1 => {
                let n = self.functions.len();
                let first = self.random.below(n);
                let found = (0..n)
                    .map(|k| (first + k) % n)
                    .find(|k| self.functions[*k].ret == *ty);
                if let Some(call) = found.and_then(|k| self.call(k, d)) {
                    return call;
                }
            }
            2 if alone => {
                let (c, a, b) = (self.value(&Ty::Bool, d), self.made(ty, d), self.made(ty, d));
                return format!("if {c} {{ {a} }} else {{ {b} }}");
            }
            3 if ty.plain() => {
                // A part of a record, or an item of an array.
                let arrays = self.of(|t| matches!(t, Ty::Array(of) if **of == *ty));
                if let Some(a) = self.one(&arrays) {
                    let i = self.index(&a.name);
                    return format!("{}[{i}]", a.name);
                }
            }
            4 if ty.plain() => {
                let records = self.records.clone();
                let has = |t: &Ty| match t {
                    Ty::Record(r) => records[*r].iter().position(|f| f == ty),
                    _ => None,
                };
                let found = self.of(|t| has(t).is_some());
                if let Some(v) = self.one(&found) {
                    let k = has(&v.ty).expect("the record was asked for the field");
                    return format!("{}.f{k}", v.name);
                }
            }
            5 | 6 if alone => {
                if let Some(m) = self.matched(ty, d) {
                    return m;
                }
            }
            7 if *ty == INT => {
                if let Some(call) = self.shared(d) {
                    return call;
                }
            }
            8 if alone => {
                let arrays = self.of(|t| matches!(t, Ty::Array(of) if **of == *ty));
                if let Some(a) = self.one(&arrays) {
                    return format!("lastOr({}, {})", a.name, self.value(ty, d));
                }
                let (c, a, b) = (
                    self.value(&Ty::Bool, d),
                    self.value(ty, d),
                    self.value(ty, d),
                );
                return format!("pick({c}, {a}, {b})");
            }
            _ => {}
        }
        match ty {
            Ty::Int(w) => match self.random.below(10) {
                0 if *w == "Int64" => match self.array() {
                    Some(a) => format!("{a}.length"),
                    None => self.literal(ty, d),
                },
                1 => {
                    let from = match self.random.below(4) {
                        0 => Ty::Float(self.random.of(&FLOATS)),
                        _ => Ty::Int(self.random.of(&WIDTHS)),
                    };
                    format!("{w}({})", self.value(&from, d))
                }
                2 if *w == "Int64" => format!("{}.byteLength", self.text()),
                3..=7 => {
                    let op = *self
                        .random
                        .of(&["+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", "+", "-"]);
                    // A shift by more than the bits of the type ends the run.
                    let (a, b) = match op {
                        "<<" | ">>" => (
                            self.value(ty, d),
                            format!("{w}({})", self.random.of(&[0, 1, 7, 7, 8])),
                        ),
                        _ => (self.value(ty, d), self.value(ty, d)),
                    };
                    format!("({a} {op} {b})")
                }
                8 => {
                    let of = *self.random.of(&["clz", "ctz", "popcount"]);
                    format!("({}).{of}()", self.value(ty, d))
                }
                _ => self.literal(ty, d),
            },
            Ty::Float(w) if self.random.below(4) == 0 => match self.random.below(3) {
                0 => {
                    let from = self
                        .random
                        .of(&[FLOAT, Ty::Float("Float32"), INT, Ty::Int("UInt64")])
                        .clone();
                    format!("{w}({})", self.value(&from, d))
                }
                1 => format!("({}).sqrt()", self.value(ty, d)),
                _ => format!("(-{})", self.value(ty, d)),
            },
            Ty::Float(_) if self.random.below(3) > 0 => {
                let op = *self.random.of(&["+", "-", "*", "/"]);
                format!("({} {op} {})", self.value(ty, d), self.value(ty, d))
            }
            Ty::Bool => match self.random.below(6) {
                0 => format!("!{}", self.value(ty, 0)),
                1 | 2 => {
                    let op = *self.random.of(&["&&", "||"]);
                    format!("({} {op} {})", self.value(ty, d), self.value(ty, d))
                }
                _ => {
                    let t = self.ty(1);
                    let all = self.of(|x| *x == t);
                    let (t, a) = match self.one(&all) {
                        Some(v) => (t, v.name),
                        None => (INT, self.value(&INT, d)),
                    };
                    let op = match t {
                        Ty::Int(_) | Ty::Float(_) | Ty::Text => {
                            *self.random.of(&["<", "<=", ">", ">=", "==", "!="])
                        }
                        _ => *self.random.of(&["==", "!="]),
                    };
                    let b = match t.plain() || t == Ty::Text {
                        true => self.value(&t, 0),
                        false => self.one(&all).expect("one is there").name,
                    };
                    format!("({a} {op} {b})")
                }
            },
            Ty::Text if self.random.below(3) > 0 => match self.random.below(3) {
                0 => {
                    let t = self.ty(1);
                    let all = self.of(|x| *x == t);
                    match self.one(&all) {
                        Some(v) => format!("\"<\\{{{}}}>\"", v.name),
                        None => self.literal(ty, d),
                    }
                }
                _ => format!("({} + {})", self.value(ty, d), self.value(ty, d)),
            },
            _ => self.literal(ty, d),
        }
    }

    fn text(&mut self) -> String {
        let all = self.of(|t| *t == Ty::Text);
        self.one(&all).map_or("\"four\"".to_string(), |v| v.name)
    }

    fn call(&mut self, k: usize, depth: usize) -> Option<String> {
        let name = self.functions[k].name.clone();
        let mut args: Vec<String> = Vec::new();
        for (ty, how) in self.functions[k].params.clone() {
            args.push(match how {
                "modify " => self.apart(&ty, 1, &args)?.remove(0),
                "consume " => self.owned(&ty, depth),
                _ => self.value(&ty, depth),
            });
        }
        Some(format!("{name}({})", args.join(", ")))
    }

    /// A `match` of a union or an `Option` in scope.
    fn matched(&mut self, ty: &Ty, depth: usize) -> Option<String> {
        let all = self.of(|t| matches!(t, Ty::Union(_) | Ty::Option(_)));
        let v = self.one(&all)?;
        let kept = self.scope.len();
        let mut arms = Vec::new();
        match &v.ty {
            Ty::Option(of) => {
                let x = self.name("x");
                self.declare(&x, (**of).clone(), false, false);
                let some = self.made(ty, depth);
                self.scope.truncate(kept);
                arms.push(format!("Some({x}) => {some}"));
                arms.push(format!("None => {}", self.made(ty, depth)));
            }
            Ty::Union(u) => {
                for r in self.unions[*u].clone() {
                    let mut names = Vec::new();
                    for t in self.records[r].clone() {
                        let x = self.name("x");
                        self.declare(&x, t, false, false);
                        names.push(x);
                    }
                    let value = self.made(ty, depth);
                    self.scope.truncate(kept);
                    arms.push(format!("R{r}({}) => {value}", names.join(", ")));
                }
            }
            _ => unreachable!("a union or an option was asked for"),
        }
        Some(format!("match {} {{ {} }}", v.name, arms.join(", ")))
    }

    /// The constants of `ty`, and its constructors over them. Numbers other than `Int64` name
    /// their type, and no list is empty, since not each place says what it takes.
    fn literal(&mut self, ty: &Ty, depth: usize) -> String {
        let n = self.random.below(4);
        match ty {
            Ty::Int(w) => {
                let edges: &[&str] = match *w {
                    "Int64" => &INT64_EDGES,
                    "Int32" => &["2147483647", "-2147483648", "65535", "65536", "-32769"],
                    "UInt8" => &["255", "254", "128", "127"],
                    "Int8" => &["127", "-128", "-127", "126"],
                    "Int16" => &["32767", "-32768", "255", "256"],
                    "UInt16" => &["65535", "32768", "32767", "256"],
                    "UInt32" => &["4294967295", "2147483648", "2147483647", "65536"],
                    // No literal is above the greatest `Int64`, and a conversion keeps the bits.
                    _ => &[
                        "-1",
                        "-2",
                        "9223372036854775807",
                        "-9223372036854775808",
                        "4294967296",
                    ],
                };
                let value = match self.random.below(8) {
                    0 | 1 => self.random.of(edges).to_string(),
                    2 if !["UInt8", "UInt16", "UInt32"].contains(w) => format!("-{}", n + 1),
                    _ => n.to_string(),
                };
                match *w {
                    "Int64" => value,
                    _ => format!("{w}({value})"),
                }
            }
            Ty::Float(w) => {
                let value = match self.random.below(3) {
                    0 => *self.random.of(&FLOAT_EDGES),
                    _ => *self.random.of(&["0.0", "1.5", "-2.25", "1000000.0", "0.1"]),
                };
                match *w {
                    "Float64" => value.to_string(),
                    _ => format!("{w}({value})"),
                }
            }
            Ty::Bool => self.random.of(&["true", "false"]).to_string(),
            Ty::Text => self
                .random
                .of(&[
                    "\"\"",
                    "\"a\"",
                    "\"é\"",
                    "\"a longer text\"",
                    "\"\\u{0}\"",
                    "\"\\u{7ff}\\u{800}\\u{ffff}\"",
                    "\"\\u{10ffff}b\"",
                ])
                .to_string(),
            Ty::Array(of) => {
                let items: Vec<String> = (0..n.max(1))
                    .map(|_| self.owned(of, depth.min(1)))
                    .collect();
                format!("[{}]", items.join(", "))
            }
            Ty::Option(of) => format!("Some({})", self.owned(of, depth.min(1))),
            Ty::Map(of) => {
                let keys: Vec<String> = match &**of {
                    Ty::Int("Int64") => ["1", "2", "-3"].map(String::from).into(),
                    Ty::Int(w) => ["1", "2", "3"].map(|k| format!("{w}({k})")).into(),
                    _ => ["\"a\"", "\"b\"", "\"c\""].map(String::from).into(),
                };
                let items: Vec<String> = (keys.iter().take(n.max(1)))
                    .map(|k| format!("{k}: {}", self.value(&INT, 0)))
                    .collect();
                format!("[{}]", items.join(", "))
            }
            Ty::Record(r) => {
                let fields: Vec<String> = (self.records[*r].clone().iter().enumerate())
                    .map(|(k, t)| format!("f{k}: {}", self.owned(t, depth.min(1))))
                    .collect();
                format!("R{r} {{ {} }}", fields.join(", "))
            }
            Ty::Union(u) => {
                let r = *self.random.of(&self.unions[*u].clone());
                self.literal(&Ty::Record(r), depth)
            }
        }
    }
}
