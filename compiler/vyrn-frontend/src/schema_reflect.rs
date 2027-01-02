//! Module reflection for generator imports.
//!
//! `moduleInterface(path)` hands a generator the structured shape of a
//! module's exported surface, as `schemaOf` does for one type. The compiler
//! builds a record literal (an [`Expr`]) here, so the ordinary record, array
//! and coercion machinery evaluates it. The shapes are injected by the parser:
//! ```text
//! ModuleInterface { functions: Array<FnInfo>, types: Array<TypeInfo> }
//! FnInfo   { name: String, params: Array<ParamInfo>, ret: String, retSchema: Schema, retUncodable: String, mutates: Bool, origin: Origin }
//! ParamInfo{ name: String, spelling: String, schema: Schema, uncodable: String }
//! TypeInfo { name: String, source: String, module: String, schema: Schema, origin: Origin, shape: Array<TypeNode>, annotations: Array<AnnotationInfo> }
//! TypeNode { kind: String, name: String, spelling: String, args: Array<Int64>, members: Array<TypeMember>, predicate: String, rules: Array<TypeRule> }
//! TypeRule { rule: String, named: Bool, values: Array<RuleValue>, call: String, reads: Array<Int64>, traps: Bool, pattern: String }
//! Origin   { file: String, line: Int64, col: Int64, name: String }
//! AnnotationInfo { name: String, module: String, member: String, value: String, origin: Origin }
//! ```
//! `ret` and `spelling` are type spellings; `TypeInfo.source` is the canonical
//! `type` declaration text; `uncodable` and `retUncodable` are
//! [`crate::codec`]'s verdict on crossing a JSON wire; `mutates` is the
//! author's `mut fn` marker; `origin` is where the declaration is written;
//! `shape` is the declaration's base as a tree (`push_node`); `annotations` are
//! its annotations' constants (`annotation_lit`). `moduleCode(path)`
//! returns the same literal inside a `ModuleCode`, with each type a generator
//! writes, and each shape node, paired with itself as `Code` ([`Reflect::Code`]).
//!
//! `contractOf(Name)` reflects a `contract` declaration the same
//! way, so `std/generator/contract:checkContract` compares expectation against reality
//! in Vyrn:
//! ```text
//! MemberInfo   { name, kind, spelling, params: Array<String>, ret, optional, doc }
//! ContractInfo { name, module, doc, open, members: Array<MemberInfo> }
//! ```

use crate::hash::{QuickMap, QuickSet};

use crate::ast::*;
use crate::codec::Wire;
use crate::sums::none;

/// Name columns per module, for the `Origin` of every reflected declaration.
///
/// The AST carries only a line, so the column comes from the lexer, once per
/// module: the first identifier token spelled like the declaration, on its
/// line, is its name. Lexing, not a text search, keeps a comment or string
/// that contains the name from matching. Keys are the loader's module
/// attribution, `None` for the reflected module. An unplaced name gets column
/// 0, as in [`crate::symbols::Symbol`].
#[derive(Default)]
pub struct Origins {
    files: QuickMap<Option<Name>, String>,
    cols: QuickMap<Option<Name>, QuickMap<(usize, String), usize>>,
}

impl Origins {
    /// Indexes `sources`: module key (`None` for the root), file name and source
    /// text.
    pub fn new<'a>(sources: impl IntoIterator<Item = (Option<Name>, &'a str, &'a str)>) -> Self {
        let mut out = Origins::default();
        for (key, file, src) in sources {
            out.files.insert(key.clone(), file.to_string());
            let mut cols: QuickMap<(usize, String), usize> = QuickMap::default();
            if let Ok(tokens) = crate::lexer::lex(src) {
                for t in tokens {
                    if let crate::lexer::Tok::Ident(s) = &t.tok {
                        cols.entry((t.line, s.to_string())).or_insert(t.col);
                    }
                }
            }
            out.cols.insert(key, cols);
        }
        out
    }

    /// Returns the `Origin` literal for `name`, declared on `line` of `module`.
    fn lit(&self, module: &Option<Name>, name: &str, line: usize) -> Expr {
        let col = self
            .cols
            .get(module)
            .and_then(|m| m.get(&(line, name.to_string())))
            .copied()
            .unwrap_or(0);
        self.at(module, name, line, col)
    }

    /// Returns the `Origin` literal for `name`, written at `line` and `col` of
    /// `module`.
    fn at(&self, module: &Option<Name>, name: &str, line: usize, col: usize) -> Expr {
        let file = self
            .files
            .get(module)
            .cloned()
            .or_else(|| module.as_ref().map(Name::to_string))
            .unwrap_or_default();
        struct_lit(
            "Origin",
            vec![
                ("file", Expr::str(file)),
                ("line", Expr::int(line as i64)),
                ("col", Expr::int(col as i64)),
                ("name", Expr::str(name)),
            ],
        )
    }
}

/// Whether `f` is a root of a reflection: an exported function or intrinsic
/// of the reflected module. A body-less `extern` has no surface.
fn is_root_fn(f: &Function) -> bool {
    f.exported && !f.is_extern && f.module.is_none()
}

/// The type declarations a reflection of `program`'s root module lists: its
/// own exported types, and each foreign exported type its exported functions'
/// signatures reach. Injected (line 0) and synthetic (`Name.field`)
/// declarations are left out.
pub fn reflected_types(program: &Program) -> Vec<&TypeDecl> {
    let types: QuickMap<&str, &TypeDecl> = (program.type_decls.iter())
        .map(|t| (t.name.as_str(), t))
        .collect();
    // Seed the closure from the roots' signatures, then walk declarations.
    let mut reachable: QuickSet<String> = QuickSet::default();
    let mut work: Vec<String> = Vec::new();
    for f in program
        .functions
        .iter()
        .chain(program.intrinsics.iter().flatten())
    {
        if is_root_fn(f) {
            for p in &f.params {
                crate::loader::type_heads(&p.ty, &mut |n| work.push(n.to_string()));
            }
            crate::loader::type_heads(&f.ret, &mut |n| work.push(n.to_string()));
        }
    }
    while let Some(n) = work.pop() {
        if !reachable.insert(n.clone()) {
            continue;
        }
        if let Some(decl) = types.get(n.as_str()) {
            // A predicate references `value`, never a type, so only the base adds names.
            crate::loader::type_heads(&decl.base, &mut |n| work.push(n.to_string()));
        }
    }

    (program.type_decls.iter())
        .filter(|t| t.exported && t.line != 0 && !is_synthetic(&t.name))
        .filter(|t| t.module.is_none() || reachable.contains(&t.name))
        .collect()
}

/// Builds the `ModuleInterface` literal for the reflected module's reachable
/// type closure.
///
/// `program` is linked and rooted at the reflected module, whose declarations
/// have `module == None`. `functions` holds the root's own exported functions;
/// `types` holds every named type reachable from their signatures through
/// fields, payloads, bases and generic arguments, whichever module declares
/// it, plus the root's own exported types. Own declarations come first in
/// source order, then foreign ones in linker order; `gen::linked_module_lit`
/// refuses two of one written name. `specifiers` maps a declaration's module to the import
/// specifier a generator uses to reach it; a missing entry gives `""`.
///
/// `Reflect::Code` wraps the same literal in a `ModuleCode`, which pairs each
/// parameter type, return type, type declaration and shape node with itself as
/// `Code`.
pub fn module_lit(
    program: &Program,
    specifiers: &QuickMap<Option<Name>, String>,
    origins: &Origins,
    kind: Reflect,
) -> Expr {
    let types: QuickMap<String, TypeDecl> = program
        .type_decls
        .iter()
        .map(|t| (t.name.clone(), t.clone()))
        .collect();

    let roots: Vec<&Function> = (program.functions.iter())
        .chain(program.intrinsics.iter().flatten())
        .filter(|f| is_root_fn(f))
        .collect();
    let params: Vec<Vec<Expr>> = roots
        .iter()
        .map(|f| f.params.iter().map(|p| param_info_lit(p, &types)).collect())
        .collect();

    let decls = reflected_types(program);
    let annotations = |module: &Option<Name>, anns: &[Annotation]| {
        let lit = |a: &Annotation| {
            let name = program.spellings.decls.get(a.name());
            let name = name.map_or(a.name(), |(written, _)| written);
            annotation_lit(
                module,
                a,
                types.get(a.name()),
                name,
                &types,
                specifiers,
                origins,
            )
        };
        anns.iter().map(lit).collect::<Vec<_>>()
    };
    let type_info = |t: &TypeDecl| {
        let spec = specifiers.get(&t.module).map(|s| s.as_str()).unwrap_or("");
        let shape = shape_nodes(t, &types);
        let anns = annotations(&t.module, &t.annotations);
        (type_info_lit(t, spec, &shape, anns, &types, origins), shape)
    };
    let iface = |fns: Vec<Expr>, tys: Vec<Expr>| {
        struct_lit(
            "ModuleInterface",
            vec![("functions", array_lit(fns)), ("types", array_lit(tys))],
        )
    };
    let fn_info = |f: &Function, ps: Vec<Expr>| {
        let anns = annotations(&f.module, &f.annotations);
        fn_info_lit(
            f,
            program.spellings.written(&f.name),
            ps,
            anns,
            &types,
            origins,
        )
    };
    match kind {
        Reflect::Interface => iface(
            roots
                .iter()
                .zip(params)
                .map(|(f, ps)| fn_info(f, ps))
                .collect(),
            decls.iter().map(|t| type_info(t).0).collect(),
        ),
        Reflect::Code => {
            let mut fn_infos = Vec::new();
            let mut fn_codes = Vec::new();
            for (f, ps) in roots.iter().zip(params) {
                let info = fn_info(f, ps.clone());
                let param_codes = f.params.iter().zip(ps).map(|(p, info)| {
                    struct_lit(
                        "ParamCode",
                        vec![("info", info), ("ty", type_code(p.ty.to_string()))],
                    )
                });
                let ret = match f.ret {
                    Type::Unit => none(),
                    ref ret => crate::sums::some(type_code(ret.to_string())),
                };
                fn_codes.push(struct_lit(
                    "FnCode",
                    vec![
                        ("info", info.clone()),
                        ("params", array_lit(param_codes.collect())),
                        ("ret", ret),
                    ],
                ));
                fn_infos.push(info);
            }
            let mut type_infos = Vec::new();
            let mut type_codes = Vec::new();
            for t in decls {
                let (info, shape) = type_info(t);
                let nodes = shape
                    .into_iter()
                    .map(|(n, spelling)| arg_node(n, spelling, Vec::new(), none()));
                type_codes.push(struct_lit(
                    "TypeCode",
                    vec![
                        ("info", info.clone()),
                        ("decl", type_code(render_type_decl(t, &types))),
                        ("nodes", array_lit(nodes.collect())),
                    ],
                ));
                type_infos.push(info);
            }
            struct_lit(
                "ModuleCode",
                vec![
                    ("iface", iface(fn_infos, type_infos)),
                    ("functions", array_lit(fn_codes)),
                    ("types", array_lit(type_codes)),
                ],
            )
        }
    }
}

/// Which literal [`module_lit`] builds, and the builtin that asks for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reflect {
    /// `moduleInterface(p) -> ModuleInterface`.
    Interface,
    /// `moduleCode(p) -> ModuleCode`, generation-only.
    Code,
}

impl Reflect {
    pub const ALL: [Reflect; 2] = [Reflect::Interface, Reflect::Code];

    /// The builtin's name, as its diagnostics spell it.
    pub fn builtin(self) -> &'static str {
        match self {
            Reflect::Interface => "moduleInterface",
            Reflect::Code => "moduleCode",
        }
    }
}

/// Builds the `ContractInfo` literal for a contract declaration.
///
/// This is all the compiler knows of contracts: which exports a contract
/// demands and how a mismatch is reported is `std/generator/contract:checkContract`'s
/// policy, in Vyrn, so a third-party generator can replace it. A default
/// expression is not reflected: a generator needs to know a default exists
/// (`optional`), not its value.
pub fn contract_info_lit(c: &ContractDecl) -> Expr {
    let members: Vec<Expr> = c
        .members
        .iter()
        .map(|m| {
            let (kind, params, ret, variadic) = match &m.kind {
                ContractMemberKind::Value { ty, .. } => ("let", Vec::new(), ty.to_string(), false),
                ContractMemberKind::Fn {
                    params,
                    ret,
                    variadic,
                    ..
                } => (
                    "fn",
                    params.iter().map(|p| p.to_string()).collect(),
                    // A `Unit` return spells as `""`, as in `FnInfo.ret`.
                    if *ret == Type::Unit {
                        String::new()
                    } else {
                        ret.to_string()
                    },
                    *variadic,
                ),
            };
            struct_lit(
                "MemberInfo",
                vec![
                    ("name", Expr::str(m.name.clone())),
                    ("kind", Expr::str(kind)),
                    ("spelling", Expr::str(m.spelling())),
                    (
                        "params",
                        array_lit(params.into_iter().map(Expr::str).collect()),
                    ),
                    ("ret", Expr::str(ret)),
                    ("optional", Expr::Bool(m.optional(), Id::NEW)),
                    ("variadic", Expr::Bool(variadic, Id::NEW)),
                    ("doc", opt_str(m.doc.as_deref())),
                ],
            )
        })
        .collect();
    struct_lit(
        "ContractInfo",
        vec![
            ("name", Expr::str(c.name.clone())),
            ("module", Expr::str(c.module.as_deref().unwrap_or_default())),
            ("doc", opt_str(c.doc.as_deref())),
            ("open", Expr::Bool(c.open_rule().is_some(), Id::NEW)),
            ("members", array_lit(members)),
        ],
    )
}

fn param_info_lit(p: &Param, types: &QuickMap<String, TypeDecl>) -> Expr {
    struct_lit(
        "ParamInfo",
        vec![
            ("name", Expr::str(p.name.clone())),
            ("spelling", Expr::str(p.ty.to_string())),
            ("schema", schema_lit_for_type(&p.ty, types)),
            ("uncodable", Expr::str(uncodable_of(&p.ty, types, true))),
        ],
    )
}

/// `written` is the function's name as its module writes it, `params` its `ParamInfo` literals and `annotations` its
/// `AnnotationInfo` literals, in order.
fn fn_info_lit(
    f: &Function,
    written: &str,
    params: Vec<Expr>,
    annotations: Vec<Expr>,
    types: &QuickMap<String, TypeDecl>,
    origins: &Origins,
) -> Expr {
    // A `Unit` return spells as `""`.
    let ret_spelling = if f.ret == Type::Unit {
        String::new()
    } else {
        f.ret.to_string()
    };
    struct_lit(
        "FnInfo",
        vec![
            ("name", Expr::str(written)),
            ("params", array_lit(params)),
            ("ret", Expr::str(ret_spelling)),
            ("retSchema", schema_lit_for_type(&f.ret, types)),
            (
                "retUncodable",
                Expr::str(uncodable_of(&f.ret, types, false)),
            ),
            ("mutates", Expr::Bool(f.is_mut, Id::NEW)),
            ("origin", origins.lit(&f.module, &f.name, f.line)),
            ("annotations", array_lit(annotations)),
        ],
    )
}

/// Returns the first part of `ty` that cannot cross the wire, or `""`:
/// [`crate::codec`]'s verdict, the rule `toJson` and `fromJson` use, so a
/// generator need not scan spellings for `fn(`.
///
/// `decode` picks the direction: a parameter is decoded, a return encoded, and
/// the two differ (a fixed `Array<T, N>` encodes but cannot be decoded).
fn uncodable_of(ty: &Type, types: &QuickMap<String, TypeDecl>, decode: bool) -> String {
    let r = if decode {
        crate::codec::decodable(ty, types)
    } else {
        crate::codec::encodable(ty, types)
    };
    r.err().unwrap_or_default()
}

fn type_info_lit(
    t: &TypeDecl,
    module_spec: &str,
    shape: &[(Expr, String)],
    annotations: Vec<Expr>,
    types: &QuickMap<String, TypeDecl>,
    origins: &Origins,
) -> Expr {
    struct_lit(
        "TypeInfo",
        vec![
            ("name", Expr::str(t.name.clone())),
            ("source", Expr::str(render_type_decl(t, types))),
            ("module", Expr::str(module_spec)),
            ("schema", crate::types::schema_struct_lit(t)),
            ("origin", origins.lit(&t.module, &t.name, t.line)),
            (
                "shape",
                array_lit(shape.iter().map(|(n, _)| n.clone()).collect()),
            ),
            ("annotations", array_lit(annotations)),
        ],
    )
}

/// Builds the `AnnotationInfo` literal for annotation `a` in `module`, which
/// `name` spells: the specifier of the module declaring its record type
/// `decl` or its `gen fn`, as `TypeInfo.module` spells one, and each field or
/// argument that is a constant, an argument named by its parameter.
fn annotation_lit(
    module: &Option<Name>,
    a: &Annotation,
    decl: Option<&TypeDecl>,
    name: &str,
    types: &QuickMap<String, TypeDecl>,
    specifiers: &QuickMap<Option<Name>, String>,
    origins: &Origins,
) -> Expr {
    let home = match &a.generator {
        Some(g) => Some(Some(g.module.as_str().into())),
        None => decl.map(|d| d.module.clone()),
    };
    let home = home.and_then(|m| specifiers.get(&m)).cloned();
    // `None` is no constant, which the checker or the loader refuses.
    let value = match &a.generator {
        None => decl.and_then(|d| crate::codec::constant(&a.expr, &d.base, types)),
        Some(g) => {
            let args = match &a.expr {
                Expr::Call { args, form, .. } => &args[usize::from(*form == CallForm::Method)..],
                _ => &[],
            };
            let pairs = g.params.iter().zip(args).map(|(p, e)| {
                let c = crate::consteval::eval(e, &QuickMap::default())?;
                let (key, value) = (
                    crate::consteval::ConstVal::Str(p.clone()),
                    crate::codec::scalar(&c)?,
                );
                Some(format!("{}:{value}", crate::codec::scalar(&key)?))
            });
            let pairs: Option<Vec<_>> = pairs.collect();
            pairs.map(|p| format!("{{{}}}", p.join(",")))
        }
    };
    struct_lit(
        "AnnotationInfo",
        vec![
            ("name", Expr::str(name)),
            ("module", Expr::str(home.unwrap_or_default())),
            ("member", Expr::str(a.member.clone().unwrap_or_default())),
            ("value", Expr::str(value.unwrap_or_default())),
            ("origin", origins.at(module, name, a.line, a.col)),
        ],
    )
}

/// Builds what a generator annotation on `t` runs on: `t`'s `TypeCode`, and a
/// `ModuleInterface` of no functions and the types `t`'s shape names,
/// transitively, as `types` declares them, in the order the walk reaches
/// them. A name `types` lacks is a `named` leaf with no `TypeInfo`.
pub fn annotated_lit(
    t: &TypeDecl,
    types: &QuickMap<String, TypeDecl>,
    specifiers: &QuickMap<Option<Name>, String>,
    origins: &Origins,
) -> (Expr, Expr) {
    let info = |d: &TypeDecl| {
        let spec = specifiers.get(&d.module).map_or("", String::as_str);
        let shape = shape_nodes(d, types);
        let anns = (d.annotations.iter())
            .map(|a| {
                let decl = types.get(a.name());
                let name = decl.map_or(a.name(), |d| d.name.as_str());
                annotation_lit(&d.module, a, decl, name, types, specifiers, origins)
            })
            .collect();
        (type_info_lit(d, spec, &shape, anns, types, origins), shape)
    };
    let mut seen: QuickSet<&str> = QuickSet::from_iter([t.name.as_str()]);
    let mut work: Vec<String> = Vec::new();
    crate::loader::type_heads(&t.base, &mut |n| work.push(n.to_string()));
    let mut closure = Vec::new();
    while let Some(n) = work.pop() {
        let Some((name, d)) = types.get_key_value(&n) else {
            continue;
        };
        if !seen.insert(name) {
            continue;
        }
        crate::loader::type_heads(&d.base, &mut |n| work.push(n.to_string()));
        if d.line != 0 && !is_synthetic(&d.name) {
            closure.push(info(d).0);
        }
    }
    let (own, shape) = info(t);
    let nodes = shape
        .into_iter()
        .map(|(n, spelling)| arg_node(n, spelling, Vec::new(), none()));
    let code = struct_lit(
        "TypeCode",
        vec![
            ("info", own),
            ("decl", type_code(render_type_decl(t, types))),
            ("nodes", array_lit(nodes.collect())),
        ],
    );
    let iface = struct_lit(
        "ModuleInterface",
        vec![
            ("functions", array_lit(Vec::new())),
            ("types", array_lit(closure)),
        ],
    );
    (code, iface)
}

/// Builds `TypeInfo.shape`: the declaration's base flattened into `TypeNode`s,
/// each with its spelling, parents before children, node 0 the root.
fn shape_nodes(t: &TypeDecl, types: &QuickMap<String, TypeDecl>) -> Vec<(Expr, String)> {
    let mut nodes = Vec::new();
    push_node(&t.base, Some(t), &t.member_docs, types, &mut nodes);
    nodes
}

/// A literal as JSON's reader gives it: a string without its quotes.
fn literal_text(l: &crate::ast::Literal) -> String {
    match l {
        crate::ast::Literal::Str(s) => s.clone(),
        l => l.to_string(),
    }
}

/// Appends the node for `ty` and its descendants to `nodes`, and returns its
/// index and its spelling. `of` is the declaration whose base `ty` is, and `docs` are
/// its members' `///` docs.
///
/// Recursion follows the written type expression, never a declaration, so it
/// ends: a declared name is a `named` leaf. The one declaration it enters is
/// the synthetic `Parent.field` of an inline field refinement, whose base is
/// part of the written expression. A record spells itself from its
/// members, so such a field spells as written, not as `Parent.field`.
fn push_node(
    ty: &Type,
    of: Option<&TypeDecl>,
    docs: &[MemberDoc],
    types: &QuickMap<String, TypeDecl>,
    nodes: &mut Vec<(Expr, String)>,
) -> (i64, String) {
    if let Some(d) = synthetic_decl(ty, |n| types.get(n)) {
        return push_node(&d.base, Some(d), docs, types, nodes);
    }
    let pred = of.and_then(|d| d.predicate.as_deref());
    let pred = pred.map(crate::checker::pred_summary);
    let literal = match ty {
        Type::Literal(l) => literal_text(l),
        _ => String::new(),
    };
    let tag = crate::types::written_cases(ty, types)
        .filter(|_| matches!(ty, Type::Union(_)))
        .and_then(|ms| crate::types::tag_field(&ms, types));
    let fields = |fs: &[Field]| {
        fs.iter()
            .map(|f| (f.name.clone(), vec![f.ty.clone()]))
            .collect()
    };
    let (kind, name, args, members): (&str, &str, Vec<Type>, Vec<(String, Vec<Type>)>) = match ty {
        Type::Int | Type::IntN { .. } | Type::Float | Type::Float32 | Type::Bool | Type::Unit => {
            ("", "", Vec::new(), Vec::new())
        }
        t if t.is_string() => ("", "", Vec::new(), Vec::new()),
        Type::Named(n) => ("named", n, Vec::new(), Vec::new()),
        Type::App(Head::Decl(n), ts) => {
            let ts = ts.iter().filter_map(Arg::ty).cloned().collect();
            ("named", n, ts, Vec::new())
        }
        Type::Param(n) => ("param", n, Vec::new(), Vec::new()),
        Type::Literal(_) => ("literal", &literal, Vec::new(), Vec::new()),
        Type::App(Head::Intrinsic(Intrinsic::Array), _)
        | Type::App(Head::Intrinsic(Intrinsic::ArrayN | Intrinsic::BoundedArray), _) => {
            ("array", "", ty.children().cloned().collect(), Vec::new())
        }
        ref map_ty if let Some((k, v)) = map_ty.map_of() => {
            ("map", "", vec![k.clone(), v.clone()], Vec::new())
        }
        Type::Record(fs) if positional(fs) => {
            let parts = fs.iter().map(|f| f.ty.clone()).collect();
            ("tuple", "", parts, Vec::new())
        }
        Type::Record(fs) => ("record", "", Vec::new(), fields(fs)),
        Type::Omit(..) | Type::Pick(..) | Type::Merge(..) | Type::Partial(..) => {
            let fs = crate::types::record_fields(ty, types).unwrap_or_default();
            ("record", "", Vec::new(), fields(&fs))
        }
        Type::Enum(_) => match (
            crate::types::option_payload(ty),
            crate::types::result_payloads(ty),
        ) {
            (Some(t), _) => ("option", "", vec![t.clone()], Vec::new()),
            (_, Some((ok, err))) => ("result", "", vec![ok.clone(), err.clone()], Vec::new()),
            _ => ("other", "", Vec::new(), Vec::new()),
        },
        // A member carries its record, and nothing where it has no field.
        Type::Union(_) if let Some(ms) = crate::types::written_cases(ty, types) => {
            let carried = |m: &Type| match crate::types::record_fields(m, types) {
                Some(fs) if fs.is_empty() => Vec::new(),
                _ => vec![m.clone()],
            };
            let name = |m: &Type| crate::types::decl_name(m).unwrap_or_default().to_string();
            let value = |m| crate::types::tag_value(m, tag.as_deref()?, types);
            let values = ms.iter().filter_map(value);
            let values = values.map(|l| Type::Literal(Box::new(l))).collect();
            let ms = ms.iter().map(|m| (name(m), carried(m)));
            ("union", tag.as_deref().unwrap_or(""), values, ms.collect())
        }
        _ => ("other", "", Vec::new(), Vec::new()),
    };
    let at = nodes.len();
    nodes.push((none(), String::new()));
    let mut kids = |ts: &[Type]| -> (Expr, Vec<String>) {
        let (ix, spelled): (Vec<Expr>, Vec<String>) = ts
            .iter()
            .map(|t| {
                let (i, s) = push_node(t, None, &[], types, nodes);
                (Expr::int(i), s)
            })
            .unzip();
        (array_lit(ix), spelled)
    };
    let (args, _) = kids(&args);
    let mut lits = Vec::new();
    let mut spelled = Vec::new();
    for (m, ts) in members {
        let (margs, s) = kids(&ts);
        let doc = doc_in(docs, &m);
        let default = of.zip(ts.first()).and_then(|(d, t)| {
            let mut e = (d.field_defaults.iter().find(|(f, _)| *f == m))?.1.clone();
            let given = |n: &str| types.get(n).map(|d| &*d.field_defaults);
            let ends =
                crate::ctor::complete(&mut e, &given, &mut vec![(d.name.clone(), m.clone())]);
            ends.then(|| crate::codec::constant(&e, t, types))?
        });
        lits.push(struct_lit(
            "TypeMember",
            vec![
                ("name", Expr::str(m.clone())),
                ("args", margs),
                ("doc", opt_str(doc)),
                ("default", opt_str(default.as_deref())),
            ],
        ));
        spelled.push(format!("{m}: {}", s.join("")));
    }
    let written = match kind {
        "record" => format!("{{ {} }}", spelled.join(", ")),
        _ => ty.to_string(),
    };
    let spelling = match &pred {
        Some(p) => format!("{written} where {p}"),
        None => written.clone(),
    };
    let rules = of.map_or_else(Vec::new, |d| rule_lits(d, |_| String::new()));
    let node = struct_lit(
        "TypeNode",
        vec![
            (
                "kind",
                Expr::str(if kind.is_empty() {
                    written
                } else {
                    kind.to_string()
                }),
            ),
            ("name", Expr::str(name)),
            ("spelling", Expr::str(spelling.clone())),
            ("args", args),
            ("members", array_lit(lits)),
            ("predicate", Expr::str(pred.unwrap_or_default())),
            ("rules", array_lit(rules)),
        ],
    );
    nodes[at] = (node, spelling.clone());
    (at as i64, spelling)
}

/// Builds the `TypeArg` literal for the types a derived-code generator's call
/// sites need, and returns it with the node of each root, `None` for a root
/// with no node.
///
/// A node is one checked type, identified by [`crate::types::struct_key`]; its
/// kind is [`crate::codec::wire`]'s verdict in the encode direction, the rule
/// `toJson` uses. A root whose walk reaches a type with no wire form or no
/// source spelling (an anonymous enum, a bare `lazy`) gets no node, and nothing
/// its walk added stays: the call site refuses it, and a program that never
/// reaches it must not fail.
///
/// The map gives each placeholder the generated code may write for a name it
/// cannot spell the name it stands for: a `where` type's predicate, by the name
/// of the type's node ([`RULE`]), and a variant's linked name ([`CTOR`]).
///
/// With `whole`, a tuple is a node of kind `tuple` with a member for each part, and each
/// member of a `union` node has the node of its type. A tuple has no wire form, so without
/// it a type that holds one gets no node.
pub fn type_arg_lit(
    roots: &[Type],
    types: &QuickMap<String, TypeDecl>,
    whole: bool,
) -> (Expr, Vec<Option<i64>>, QuickMap<String, String>) {
    let mut w = ArgWalk {
        types,
        folds: QuickMap::default(),
        nodes: Vec::new(),
        at: QuickMap::default(),
        whole,
    };
    let mut placed = Vec::new();
    for ty in roots {
        let (len, at) = (w.nodes.len(), w.at.clone());
        match w.node(ty) {
            Some(i) => placed.push(Some(i as i64)),
            None => {
                w.nodes.truncate(len);
                w.at = at;
                placed.push(None);
            }
        }
    }
    let mut rooted: Vec<i64> = Vec::new();
    for i in placed.iter().flatten() {
        if !rooted.contains(i) {
            rooted.push(*i);
        }
    }
    let rooted = rooted.into_iter().map(|i| Expr::int(i)).collect();
    let lit = struct_lit(
        "TypeArg",
        vec![("roots", array_lit(rooted)), ("nodes", array_lit(w.nodes))],
    );
    (lit, placed, w.folds)
}

/// The type `ty` as an array of `TypeNode`s, itself first, as [`type_arg_lit`] walks it, or
/// `None` if that places no node of it. A
/// tuple is a node too, of kind `tuple` with a member for each part.
pub fn type_nodes_lit(ty: &Type, types: &QuickMap<String, TypeDecl>) -> Option<Expr> {
    let mut w = ArgWalk {
        types,
        folds: QuickMap::default(),
        nodes: Vec::new(),
        at: QuickMap::default(),
        whole: true,
    };
    w.node(ty)?;
    let shape = |n| match n {
        Expr::StructLit { fields, .. } => {
            (fields.into_iter()).find_map(|(f, shape)| (f == "shape").then_some(shape))
        }
        _ => None,
    };
    Some(array_lit(w.nodes.into_iter().filter_map(shape).collect()))
}

/// The placeholder prefix a spelling writes for a name of `std/json`'s, which
/// source cannot spell.
const PH: &str = "VyrnRt_";

/// Each placeholder prefix generated source writes for a reserved name it
/// cannot spell, and the prefix [`crate::gen::derive`] folds it onto:
/// the names of `std/json`, `std/json/decoder`, `std/validation` and `std/test/values`. [`RULE`] is a `where` type's.
pub(crate) const PLACEHOLDERS: &[(&str, &str)] = &[
    (PH, crate::loader::RT_PREFIX),
    ("VyrnRd_", crate::loader::JSONDEC_PREFIX),
    ("VyrnVd_", crate::loader::VALIDATION_PREFIX),
    ("VyrnTv_", crate::loader::VALUES_PREFIX),
];

/// The placeholder prefix of a `where` type's predicate
/// ([`crate::ctor::pred_name`]), followed by the name of the type's node.
pub(crate) const RULE: &str = "VyrnWp_";

/// The placeholder prefix of the function of one rule ([`crate::ctor::rule_name`]), followed
/// by the rule's place, `_` and the name of the type's node.
const ONE_RULE: &str = "VyrnWr_";

/// The placeholder prefix of a variant whose linked name no source spells
/// ([`TypeDecl::written`]), followed by its union's node and its index.
const CTOR: &str = "VyrnVn_";

/// A reflected type or type declaration as `Code`: its text, which the
/// generator host turns into a span the call site wrote (`checker::GEN_CODE`),
/// because the type resolves in the importer's scope. Neither holds an import
/// or specifier, so its author cannot change a verdict.
fn type_code(spelling: String) -> Expr {
    Expr::call(crate::checker::GEN_CODE, vec![Expr::str(spelling)], 0)
}

/// Spells a type as generated source, with `std/json`'s `$` names folded onto
/// [`PH`].
fn spell(ty: &Type) -> String {
    let text = ty.to_string();
    match text.contains(crate::loader::RT_PREFIX) {
        true => text.replace(crate::loader::RT_PREFIX, PH),
        false => text,
    }
}

/// Returns whether `ty`'s spelling holds a `lazy` the parser refuses: `lazy`
/// is legal only as a named record's field. A `Type::Named` spells as its name,
/// so the walk stops there.
fn unspellable_lazy(ty: &Type) -> bool {
    match ty {
        Type::Lazy(_) => true,
        Type::Record(fs) => fs.iter().any(|f| unspellable_lazy(&f.ty)),
        Type::App(Head::Intrinsic(Intrinsic::Array), _)
        | Type::App(Head::Intrinsic(Intrinsic::ArrayN), _) => ty.children().any(unspellable_lazy),
        ref map_ty if let Some((a, b)) = map_ty.map_of() => {
            unspellable_lazy(a) || unspellable_lazy(b)
        }
        Type::Enum(vs) => vs.iter().any(|v| v.payload.iter().any(unspellable_lazy)),
        _ => false,
    }
}

struct ArgWalk<'a> {
    types: &'a QuickMap<String, TypeDecl>,
    nodes: Vec<Expr>,
    /// Node index by `struct_key`, with the type: the key is 64 bits, and two
    /// types on one key reflect as neither. A type is entered before its
    /// children, so a recursive type finds its own node.
    at: QuickMap<String, (usize, Type)>,
    /// What each placeholder of [`type_arg_lit`]'s map stands for.
    folds: QuickMap<String, String>,
    /// Whether the walk takes what has no wire form of its own: a tuple is a node, of kind
    /// `tuple`, and a member of a union of validated types has its type's node.
    whole: bool,
}

impl ArgWalk<'_> {
    fn node(&mut self, ty: &Type) -> Option<usize> {
        if (matches!(ty, Type::Enum(_)) && !crate::types::is_sum_alias(ty)) || unspellable_lazy(ty)
        {
            return None;
        }
        let key = crate::types::struct_key(ty);
        if let Some((i, t)) = self.at.get(&key) {
            return (t == ty).then_some(*i);
        }
        let i = self.nodes.len();
        self.nodes.push(none());
        self.at.insert(key.clone(), (i, ty.clone()));
        if let Some(decl) = self.refined(ty) {
            let base = self.node(&crate::types::resolved(ty, self.types))?;
            // A union's value holds where one member's predicate does.
            if !decl.members.is_empty() {
                let mut ms = Vec::new();
                for m in &decl.members {
                    let n = node_name(&crate::types::struct_key(m));
                    self.rule(&n, &m.to_string());
                    let args = match self.whole {
                        true => vec![self.node(m)?],
                        false => Vec::new(),
                    };
                    ms.push(member(n, args));
                }
                self.nodes[i] = self.ruled("union", &key, ty, base, ms, &decl, Vec::new());
                return Some(i);
            }
            self.rule(&node_name(&key), &decl.name);
            if let Some(l) = crate::types::only_value(ty, self.types) {
                let ms = vec![member(literal_text(&l), Vec::new())];
                self.nodes[i] = self.ruled("literal", &key, ty, base, ms, &decl, Vec::new());
                return Some(i);
            }
            let binds = crate::types::predicate_binds(&decl)
                .into_iter()
                .filter(|(_, _, field)| field.is_some())
                .map(|(n, _, _)| member(n, Vec::new()))
                .collect();
            let node = node_name(&key);
            let mut calls = Vec::new();
            for (k, _) in decl.predicate.iter().flat_map(|r| r.each()).enumerate() {
                let call = format!("{ONE_RULE}{k}_{node}");
                let real = crate::ctor::rule_name(&decl.name, k);
                self.folds.insert(call.clone(), real);
                calls.push(call);
            }
            self.nodes[i] = self.ruled("where", &key, ty, base, binds, &decl, calls);
            return Some(i);
        }
        let scalar = |t: Type| (t.to_string(), Vec::new(), Vec::new());
        let mut tagged = String::new();
        let resolved = crate::types::resolved(ty, self.types);
        let tuple = matches!(&*resolved, Type::Record(fs) if crate::ast::positional(fs));
        let wire = match (&*resolved, tuple && self.whole) {
            (Type::Record(fs), true) => Wire::Record(fs.clone()),
            _ => crate::codec::wire(ty, self.types, false).ok()?,
        };
        let (kind, args, mut members): (String, Vec<usize>, Vec<(String, Vec<usize>)>) = match wire
        {
            Wire::Int => scalar(Type::Int),
            Wire::IntN { bits, signed } => scalar(Type::IntN { bits, signed }),
            Wire::Float => scalar(Type::Float),
            Wire::Float32 => scalar(Type::Float32),
            Wire::Bool => scalar(Type::Bool),
            Wire::Str => scalar(Type::string()),
            Wire::Option(t) => ("option".into(), vec![self.node(&t)?], Vec::new()),
            Wire::Array(t) => ("array".into(), vec![self.node(&t)?], Vec::new()),
            Wire::FixedArray(t, n) => (
                "array".into(),
                vec![self.node(&t)?],
                vec![(n.to_string(), Vec::new())],
            ),
            Wire::Map(k, v) => (
                "map".into(),
                vec![self.node(&k)?, self.node(&v)?],
                Vec::new(),
            ),
            Wire::Record(fs) => {
                let mut ms = Vec::new();
                for f in fs {
                    let n = self.node(&crate::types::forced(&f.ty))?;
                    ms.push((f.name, vec![n]));
                }
                let kind = if tuple { "tuple" } else { "record" };
                (kind.into(), Vec::new(), ms)
            }
            Wire::Result(ok, err) => {
                let sum = crate::sums::result();
                let mut ms = Vec::new();
                for (case, p) in [(sum.success(), ok), (sum.failure(), err)] {
                    ms.push((case.to_string(), vec![self.node(&p)?]));
                }
                ("result".into(), Vec::new(), ms)
            }
            Wire::Cases(cs, tag) => {
                let mut ms = Vec::new();
                for c in cs {
                    let name = crate::types::decl_name(&c)?.to_string();
                    ms.push((name, vec![self.node(&c)?]));
                }
                tagged = tag.unwrap_or_default();
                ("cases".into(), Vec::new(), ms)
            }
        };
        let mut ctors = Vec::new();
        if matches!(&*kind, "result" | "cases") {
            for (n, (linked, _)) in members.iter_mut().enumerate() {
                let written = self.types.get(linked).map_or(&**linked, |d| d.written());
                let mut spelled = linked.clone();
                if written != linked {
                    let written = written.to_string();
                    if linked.contains('$') {
                        spelled = format!("{CTOR}{}_{n}", node_name(&key));
                        self.folds.insert(spelled.clone(), linked.clone());
                    }
                    *linked = written;
                }
                ctors.push(type_code(spelled));
            }
        }
        let members = members.into_iter().map(|(n, ix)| member(n, ix)).collect();
        let shape = type_shape(&kind, &key, ty, args, members, tagged, Vec::new());
        self.nodes[i] = self.arg_node(shape, ty, ctors);
        Some(i)
    }

    /// The node of `ty`, which `decl` declares with a rule over `base`. `calls` name the
    /// function of each rule; with none, the clause is one rule that `kind` says how to ask.
    #[allow(clippy::too_many_arguments)]
    fn ruled(
        &self,
        kind: &str,
        key: &str,
        ty: &Type,
        base: usize,
        members: Vec<Expr>,
        decl: &TypeDecl,
        calls: Vec<String>,
    ) -> Expr {
        let name = decl.written().to_string();
        let rules = match calls.is_empty() {
            true => vec![rule_lit(
                name.clone(),
                false,
                Vec::new(),
                String::new(),
                Vec::new(),
                false,
                String::new(),
            )],
            false => rule_lits(decl, |k| calls[k].clone()),
        };
        let shape = type_shape(kind, key, ty, vec![base], members, name, rules);
        self.arg_node(shape, ty, Vec::new())
    }

    /// [`arg_node`] of the type `ty`.
    fn arg_node(&self, shape: Expr, ty: &Type, ctors: Vec<Expr>) -> Expr {
        let raw = match crate::types::unruled(ty, self.types) {
            Some(t) => crate::sums::some(type_code(spell(&t))),
            None => none(),
        };
        arg_node(shape, spell(ty), ctors, raw)
    }

    /// Lets the generated code call the predicate of the `where` type `ty`,
    /// whose node is `node`.
    fn rule(&mut self, node: &str, ty: &str) {
        let pred = crate::ctor::pred_name(ty);
        self.folds.insert(format!("{RULE}{node}"), pred);
    }

    /// The declaration of `ty` when it names a `where` type, which reflects as
    /// its own node over its base.
    fn refined(&self, ty: &Type) -> Option<TypeDecl> {
        let decl = crate::types::decl_name(ty).and_then(|n| self.types.get(n));
        decl.filter(|d| d.predicate.is_some()).cloned()
    }
}

fn ints(ix: Vec<usize>) -> Expr {
    array_lit(ix.into_iter().map(|i| Expr::int(i as i64)).collect())
}

fn member(name: String, args: Vec<usize>) -> Expr {
    struct_lit(
        "TypeMember",
        vec![
            ("name", Expr::str(name)),
            ("args", ints(args)),
            ("doc", none()),
            ("default", none()),
        ],
    )
}

/// The name of the node of a type whose [`crate::types::struct_key`] is `key`:
/// an identifier, whatever the type's spelling.
fn node_name(key: &str) -> String {
    format!("t{key}")
}

/// A `TypeRule` for each rule of `decl`'s `where`, in order. `call` names its function.
fn rule_lits(decl: &TypeDecl, call: impl Fn(usize) -> String) -> Vec<Expr> {
    let rules = decl.predicate.iter().flat_map(|r| r.each()).enumerate();
    let lit = |(k, r): (usize, WhereRule<'_>)| {
        let whole = decl.written();
        let name = r.name.map_or(whole.to_string(), |n| format!("{whole}.{n}"));
        let reads = match &decl.base {
            Type::Record(_) => crate::ctor::rule_reads(decl, r.holds),
            _ => Vec::new(),
        };
        let values = crate::types::rule_values(r.holds);
        let traps = crate::ctor::rule_traps(r.holds);
        let pattern = crate::types::predicate_pattern(r.holds).unwrap_or_default();
        rule_lit(
            name,
            r.name.is_some(),
            values,
            call(k),
            reads,
            traps,
            pattern,
        )
    };
    rules.map(lit).collect()
}

fn rule_lit(
    rule: String,
    named: bool,
    values: Vec<(&'static str, i64)>,
    call: String,
    reads: Vec<usize>,
    traps: bool,
    pattern: String,
) -> Expr {
    let value = |(name, n): (&str, i64)| {
        let fields = vec![("name", Expr::str(name)), ("value", Expr::int(n))];
        struct_lit("RuleValue", fields)
    };
    struct_lit(
        "TypeRule",
        vec![
            ("rule", Expr::str(rule)),
            ("named", Expr::Bool(named, Id::NEW)),
            ("values", array_lit(values.into_iter().map(value).collect())),
            ("call", Expr::str(call)),
            ("reads", ints(reads)),
            ("traps", Expr::Bool(traps, Id::NEW)),
            ("pattern", Expr::str(pattern)),
        ],
    )
}

fn type_shape(
    kind: &str,
    key: &str,
    ty: &Type,
    args: Vec<usize>,
    members: Vec<Expr>,
    predicate: String,
    rules: Vec<Expr>,
) -> Expr {
    struct_lit(
        "TypeNode",
        vec![
            ("kind", Expr::str(kind)),
            ("name", Expr::str(node_name(key))),
            ("spelling", Expr::str(spell(ty))),
            ("args", ints(args)),
            ("members", array_lit(members)),
            ("predicate", Expr::str(predicate)),
            ("rules", array_lit(rules)),
        ],
    )
}

/// A `TypeArgNode`: `shape`, paired with `spelling` as `Code`, with the constructor of each
/// case of a sum, and with the type without its rules.
fn arg_node(shape: Expr, spelling: String, ctors: Vec<Expr>, raw: Expr) -> Expr {
    struct_lit(
        "TypeArgNode",
        vec![
            ("shape", shape),
            ("code", type_code(spelling)),
            ("ctors", array_lit(ctors)),
            ("raw", raw),
        ],
    )
}

/// Returns a `Schema` literal for any type: a declared type reflects through
/// [`crate::types::schema_struct_lit`], any other gets its spelling alone.
fn schema_lit_for_type(ty: &Type, types: &QuickMap<String, TypeDecl>) -> Expr {
    if let Type::Named(n) = ty {
        if let Some(decl) = types.get(n.as_str()) {
            return crate::types::schema_struct_lit(decl);
        }
    }
    let spelling = ty.to_string();
    struct_lit(
        "Schema",
        vec![
            ("name", Expr::str(spelling.clone())),
            ("base", Expr::str(spelling)),
            ("doc", none()),
            ("min", none()),
            ("max", none()),
            ("multipleOf", none()),
            ("minLength", none()),
            ("maxLength", none()),
            ("pattern", none()),
        ],
    )
}

/// Renders a type declaration as canonical Vyrn source, so a generator can
/// re-emit it. Synthetic `Parent.field` refinements fold back into the record.
fn render_type_decl(t: &TypeDecl, types: &QuickMap<String, TypeDecl>) -> String {
    let mut out = String::new();
    if t.exported {
        out.push_str("export ");
    }
    out.push_str("type ");
    out.push_str(&t.name);
    if !t.type_params.is_empty() {
        out.push('<');
        let tps: Vec<String> = t.type_params.iter().map(|tp| tp.to_string()).collect();
        out.push_str(&tps.join(", "));
        out.push('>');
    }
    out.push_str(" = ");
    match &t.base {
        Type::Record(fields) if !positional(fields) => {
            out.push_str("{ ");
            for (i, fld) in fields.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&member_text(t, fld, |n| types.get(n), &|t| t.to_string()));
            }
            out.push_str(" }");
        }
        base => out.push_str(&base.to_string()),
    }
    // A cross-field `where` stays on the declaration, and so does a limit of its
    // parameters: dropping one would lose it on re-emission.
    if let Some(limit) = &t.limit {
        out.push_str(" where ");
        out.push_str(&crate::checker::pred_summary(limit));
    }
    out.extend(t.predicate.iter().map(crate::checker::rules_summary));
    out
}

/// The synthetic refinement declaration (`User.age`) that `ty` names, if it
/// is one (see `is_synthetic`). `decl` looks a declaration up by name.
pub(crate) fn synthetic_decl<'a>(
    ty: &Type,
    decl: impl Fn(&str) -> Option<&'a TypeDecl>,
) -> Option<&'a TypeDecl> {
    match ty {
        Type::Named(n) if is_synthetic(n) => decl(n),
        _ => None,
    }
}

/// [`field_text`] of a field of `of`, with its default.
pub(crate) fn member_text<'a>(
    of: &TypeDecl,
    f: &Field,
    decl: impl Fn(&str) -> Option<&'a TypeDecl>,
    spell: &dyn Fn(&Type) -> String,
) -> String {
    let text = field_text(f, decl, spell);
    match of.field_defaults.iter().find(|(n, _)| *n == f.name) {
        // The summary of a clause writes a member with no fields by its name alone.
        Some((_, Expr::StructLit { name, fields, .. })) if fields.is_empty() => {
            format!("{text} = {name} {{}}")
        }
        Some((_, value)) => format!("{text} = {}", crate::checker::pred_summary(value)),
        None => text,
    }
}

/// A record field as the author wrote it: `name: Type`, or `name: Base where
/// pred` when its type is a synthetic refinement. `spell` renders a type.
fn field_text<'a>(
    f: &Field,
    decl: impl Fn(&str) -> Option<&'a TypeDecl>,
    spell: &dyn Fn(&Type) -> String,
) -> String {
    match synthetic_decl(&f.ty, decl) {
        Some(TypeDecl {
            proved: false,
            written: None,
            sum: None,
            limit: None,
            field_defaults: _,
            released: false,
            library: None,
            base,
            predicate: Some(p),
            ..
        }) => format!(
            "{}: {}{}",
            f.name,
            spell(base),
            crate::checker::rules_summary(p)
        ),
        _ => format!("{}: {}", f.name, spell(&f.ty)),
    }
}

fn struct_lit(name: &str, fields: Vec<(&str, Expr)>) -> Expr {
    Expr::StructLit {
        id: Id::NEW,
        alias: None,
        name: name.to_string(),
        fields: fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        line: 0,
    }
}

fn array_lit(elems: Vec<Expr>) -> Expr {
    Expr::ArrayLit {
        id: Id::NEW,
        elems,
        line: 0,
    }
}

fn opt_str(s: Option<&str>) -> Expr {
    match s {
        Some(v) => crate::sums::some(Expr::str(v)),
        None => crate::sums::none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types_of(src: &str) -> QuickMap<String, TypeDecl> {
        let (p, _) = crate::parser::parse_accum(crate::lexer::lex(src).unwrap());
        p.type_decls
            .into_iter()
            .map(|t| (t.name.clone(), t))
            .collect()
    }
    fn decl(src: &str, name: &str) -> (TypeDecl, QuickMap<String, TypeDecl>) {
        let types = types_of(src);
        (types[name].clone(), types)
    }

    #[test]
    fn renders_validated_scalar_with_predicate() {
        let (d, t) = decl("export type Id = Int64 where value >= 1\n", "Id");
        assert_eq!(
            render_type_decl(&d, &t),
            "export type Id = Int64 where value >= 1"
        );
    }

    #[test]
    fn renders_record_folding_inline_refinements() {
        let (d, t) = decl(
            "export type User = { name: String where value.byteLength >= 3, age: Int64 }\n",
            "User",
        );
        assert_eq!(
            render_type_decl(&d, &t),
            "export type User = { name: String where value.byteLength >= 3, age: Int64 }"
        );
    }

    /// The loader renames a record's parent (`Foo__from0`) but not its
    /// synthetic refinement (`Foo.x`), so the fold must not rebuild the name from
    /// the parent.
    #[test]
    fn renders_a_renamed_record_folding_its_refinements() {
        let (mut d, mut t) = decl(
            "export type Foo = { x: Int64 where value > 0 }
",
            "Foo",
        );
        d.name = "Foo__from0".to_string();
        t.insert(d.name.clone(), d.clone());
        assert_eq!(
            render_type_decl(&d, &t),
            "export type Foo__from0 = { x: Int64 where value > 0 }"
        );
    }

    /// A cross-field `where` survives rendering.
    #[test]
    fn renders_record_cross_field_where() {
        let (d, t) = decl(
            "export type R = { lo: Int64, hi: Int64 } where value.lo < value.hi\n",
            "R",
        );
        assert_eq!(
            render_type_decl(&d, &t),
            "export type R = { lo: Int64, hi: Int64 } where value.lo < value.hi"
        );
    }

    #[test]
    fn renders_union() {
        let (d, t) = decl("export type Circle = { export value: Int64 } export type Dot = {} export type Shape = Circle | Dot\n", "Shape");
        assert_eq!(render_type_decl(&d, &t), "export type Shape = Circle | Dot");
    }

    fn field<'a>(e: &'a Expr, name: &str) -> &'a Expr {
        match e {
            Expr::StructLit { fields, .. } => {
                &fields.iter().find(|(k, _)| k == name).expect("field").1
            }
            other => panic!("expected a struct literal, got {other:?}"),
        }
    }
    fn str_of(e: &Expr) -> &str {
        match e {
            Expr::Str(s, _) => s,
            other => panic!("expected a string, got {other:?}"),
        }
    }
    fn elems(e: &Expr) -> &[Expr] {
        match e {
            Expr::ArrayLit { elems, .. } => elems,
            other => panic!("expected an array literal, got {other:?}"),
        }
    }

    fn shape_lit(d: &TypeDecl, t: &QuickMap<String, TypeDecl>) -> Expr {
        array_lit(shape_nodes(d, t).into_iter().map(|(n, _)| n).collect())
    }

    /// One row per node: kind, name, spelling, args, and the members' names.
    fn shape_rows(e: &Expr) -> Vec<String> {
        let ints = |e: &Expr| -> Vec<i64> {
            elems(e)
                .iter()
                .map(|x| match x {
                    Expr::Int(n, _) => *n,
                    other => panic!("expected an int, got {other:?}"),
                })
                .collect()
        };
        elems(e)
            .iter()
            .map(|n| {
                let ms: Vec<String> = elems(field(n, "members"))
                    .iter()
                    .map(|m| format!("{}{:?}", str_of(field(m, "name")), ints(field(m, "args"))))
                    .collect();
                format!(
                    "{} {} `{}` {:?} {}",
                    str_of(field(n, "kind")),
                    str_of(field(n, "name")),
                    str_of(field(n, "spelling")),
                    ints(field(n, "args")),
                    ms.join(" ")
                )
            })
            .collect()
    }

    #[test]
    fn shape_flattens_the_written_type_and_stops_at_names() {
        let (d, t) = decl(
            "type Id = Int64\n\
             type R = { a: Array<Option<Id>>, b: Int64 where value > 0, \
             c: Map<String, Result<Bool, String>> }\n",
            "R",
        );
        assert_eq!(
            shape_rows(&shape_lit(&d, &t)),
            [
                "record  `{ a: Array<Option<Id>>, b: Int64 where value > 0, c: Map<String, Result<Bool, String>> }` [] a[1] b[4] c[5]",
                "array  `Array<Option<Id>>` [2] ",
                "option  `Option<Id>` [3] ",
                "named Id `Id` [] ",
                "Int64  `Int64 where value > 0` [] ",
                "map  `Map<String, Result<Bool, String>>` [6, 7] ",
                "String  `String` [] ",
                "result  `Result<Bool, String>` [8, 9] ",
                "Bool  `Bool` [] ",
                "String  `String` [] ",
            ]
        );
        let (d, t) = decl(
            "type Id = Int64\ntype X = {} type Y = { first: Id, second: UInt8 } type E = X | Y\n",
            "E",
        );
        assert_eq!(
            shape_rows(&shape_lit(&d, &t)),
            ["union  `X | Y` [] X[] Y[1]", "named Y `Y` [] ",]
        );
    }

    #[test]
    fn type_arg_is_one_graph_over_the_roots() {
        let t = types_of("type Node = { v: Int64, kids: Array<Node> }\n");
        let node = Type::Named("Node".into());
        let unencodable = Type::Fn(Vec::new(), Box::new(Type::Int));
        let (lit, placed, _) = type_arg_lit(
            &[
                node.clone(),
                Type::option(Type::string()),
                unencodable,
                node,
            ],
            &t,
            false,
        );
        assert_eq!(placed, [Some(0), Some(3), None, Some(0)]);
        let ints: Vec<String> = elems(field(&lit, "roots"))
            .iter()
            .map(|e| format!("{e:?}"))
            .collect();
        assert_eq!(ints, ["Int(0, _)", "Int(3, _)"]);
        let nodes = elems(field(&lit, "nodes"));
        let shapes = array_lit(nodes.iter().map(|n| field(n, "shape").clone()).collect());
        let rows: Vec<String> = shape_rows(&shapes)
            .into_iter()
            .map(|r| {
                let (kind, rest) = r.split_once(' ').unwrap();
                let (_key, rest) = rest.split_once(' ').unwrap();
                format!("{kind} {rest}")
            })
            .collect();
        assert_eq!(
            rows,
            [
                "record `Node` [] v[1] kids[2]",
                "Int64 `Int64` [] ",
                "array `Array<Node>` [0] ",
                "option `Option<String>` [4] ",
                "String `String` [] ",
            ]
        );
    }

    #[test]
    fn module_interface_captures_exported_surface() {
        let src = "export type Id = Int64 where value >= 1 \
                   export fn ping(id: Id, times: Int64) -> String { return \"pong\" } \
                   fn hidden() -> Int64 { return 0 }";
        let (program, _) = crate::parser::parse_accum(crate::lexer::lex(src).unwrap());
        let origins = Origins::new([(None, "m.vyrn", src)]);
        let iface = module_lit(&program, &QuickMap::default(), &origins, Reflect::Interface);

        let fns = elems(field(&iface, "functions"));
        assert_eq!(fns.len(), 1);
        assert_eq!(str_of(field(&fns[0], "name")), "ping");
        assert_eq!(str_of(field(&fns[0], "ret")), "String");
        let params = elems(field(&fns[0], "params"));
        assert_eq!(params.len(), 2);
        assert_eq!(str_of(field(&params[0], "name")), "id");
        assert_eq!(str_of(field(&params[0], "spelling")), "Id");
        let sch = field(&params[0], "schema");
        assert_eq!(str_of(field(sch, "name")), "Id");

        let tys = elems(field(&iface, "types"));
        assert_eq!(tys.len(), 1);
        assert_eq!(str_of(field(&tys[0], "name")), "Id");
        assert_eq!(
            str_of(field(&tys[0], "source")),
            "export type Id = Int64 where value >= 1"
        );
    }

    /// Checks an origin by reading the source at it: `file:line:col` must be where
    /// its name is written.
    fn assert_points_at(src: &str, origin: &Expr) {
        let line: usize = match field(origin, "line") {
            Expr::Int(n, _) => *n as usize,
            other => panic!("line is not an int: {other:?}"),
        };
        let col: usize = match field(origin, "col") {
            Expr::Int(n, _) => *n as usize,
            other => panic!("col is not an int: {other:?}"),
        };
        let name = str_of(field(origin, "name"));
        let text = src.lines().nth(line - 1).expect("line in range");
        let at: String = text
            .chars()
            .skip(col - 1)
            .take(name.chars().count())
            .collect();
        assert_eq!(at, name, "origin {line}:{col} does not point at `{name}`");
    }

    #[test]
    fn origins_point_at_the_declarations_they_name() {
        // A comment mentioning `ping` defeats a substring search, a doc comment moves
        // the declaration line, and a type follows the function.
        let src = "// ping is declared below, not here\n\
                   \n\
                   /// Pong.\n\
                   export fn ping(id: Id) -> String { return \"pong\" }\n\
                   export type Id = Int64 where value >= 1\n";
        let (program, _) = crate::parser::parse_accum(crate::lexer::lex(src).unwrap());
        let origins = Origins::new([(None, "m.vyrn", src)]);
        let iface = module_lit(&program, &QuickMap::default(), &origins, Reflect::Interface);

        let f = &elems(field(&iface, "functions"))[0];
        let o = field(f, "origin");
        assert_eq!(str_of(field(o, "file")), "m.vyrn");
        assert_points_at(src, o);

        let t = &elems(field(&iface, "types"))[0];
        assert_points_at(src, field(t, "origin"));
    }

    #[test]
    fn a_renamed_declaration_moves_its_origin() {
        let one = "export fn ping() -> String { return \"\" }\n";
        let two = "\n\nexport fn pong() -> String { return \"\" }\n";
        let origin_of = |src: &str| {
            let (p, _) = crate::parser::parse_accum(crate::lexer::lex(src).unwrap());
            let iface = module_lit(
                &p,
                &QuickMap::default(),
                &Origins::new([(None, "m.vyrn", src)]),
                Reflect::Interface,
            );
            field(&elems(field(&iface, "functions"))[0], "origin").clone()
        };
        let a = origin_of(one);
        let b = origin_of(two);
        assert_points_at(one, &a);
        assert_points_at(two, &b);
        assert_ne!(str_of(field(&a, "name")), str_of(field(&b, "name")));
        assert_ne!(field(&a, "line"), field(&b, "line"));
    }

    /// Links `files` (keyed by module path) and reflects `root`.
    fn reflect_linked(files: &[(&str, &str)], root: &str) -> Expr {
        let map: crate::hash::QuickMap<String, String> = files
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let resolver = crate::loader::MapResolver(map.clone());
        let program = crate::loader::load(&map[root], root, &Default::default(), &resolver, None)
            .expect("link");
        let mut specs: QuickMap<Option<Name>, String> = QuickMap::default();
        specs.insert(None, format!("./{root}"));
        for t in &program.type_decls {
            if let Some(k) = &t.module {
                specs
                    .entry(Some(k.clone()))
                    .or_insert_with(|| format!("./{}", k.strip_suffix(".vyrn").unwrap_or(k)));
            }
        }
        let mut srcs: Vec<(Option<Name>, &str, &str)> = Vec::new();
        for (k, v) in files {
            let key = if *k == root {
                None
            } else {
                Some(Name::from(*k))
            };
            srcs.push((key, k, v));
        }
        let origins = Origins::new(srcs);
        module_lit(&program, &specs, &origins, Reflect::Interface)
    }

    fn type_names_of(iface: &Expr) -> Vec<String> {
        elems(field(iface, "types"))
            .iter()
            .map(|t| str_of(field(t, "name")).to_string())
            .collect()
    }

    #[test]
    fn closure_walks_records_enums_aliases_and_generics_across_modules() {
        // Signatures name only `Req` and `Wrap`; the walk must reach `Book` (field),
        // `Id` (a field's base), `Shape` (payload) and `Inner` (generic argument).
        let wire = "\
            export type Id = Int64 where value >= 1\n\
            export type Inner = { n: Int64 }\n\
            export type Circle = { export value: Id } export type Dot = {} export type Shape = Circle | Dot\n\
            export type Book = { id: Id, shape: Shape }\n\
            export type Req = { book: Book }\n\
            export type Wrap = Array<Inner>\n\
            export type Unused = { x: Int64 }\n";
        let contract = "\
            import { Req, Wrap } from \"./wire\"\n\
            export fn make(r: Req) -> Wrap { return [] }\n";
        let iface = reflect_linked(
            &[("wire.vyrn", wire), ("contract.vyrn", contract)],
            "contract.vyrn",
        );
        let names = type_names_of(&iface);
        for want in ["Req", "Wrap", "Book", "Id", "Shape", "Inner"] {
            assert!(
                names.contains(&want.to_string()),
                "closure missing {want}: {names:?}"
            );
        }
        assert!(
            !names.contains(&"Unused".to_string()),
            "dragged in Unused: {names:?}"
        );
    }

    #[test]
    fn own_decls_come_first_then_foreign_in_source_order() {
        // Own `Local` is unreferenced but leads; foreign `A` and `B` follow in wire
        // order.
        let wire = "export type A = { x: Int64 }\nexport type B = { y: Int64 }\n";
        let contract = "\
            import { A, B } from \"./wire\"\n\
            export type Local = { z: Int64 }\n\
            export fn f(a: A) -> B { return B { y: 0 } }\n";
        let iface = reflect_linked(
            &[("wire.vyrn", wire), ("contract.vyrn", contract)],
            "contract.vyrn",
        );
        assert_eq!(type_names_of(&iface), vec!["Local", "A", "B"]);
    }

    #[test]
    fn foreign_types_carry_their_declaring_module_specifier() {
        let wire = "export type A = { x: Int64 }\n";
        let contract = "\
            import { A } from \"./wire\"\n\
            export type Own = { z: Int64 }\n\
            export fn f(a: A) -> Own { return Own { z: 0 } }\n";
        let iface = reflect_linked(
            &[("wire.vyrn", wire), ("contract.vyrn", contract)],
            "contract.vyrn",
        );
        let tys = elems(field(&iface, "types"));
        let own = tys
            .iter()
            .find(|t| str_of(field(t, "name")) == "Own")
            .unwrap();
        assert_eq!(str_of(field(own, "module")), "./contract.vyrn");
        let a = tys
            .iter()
            .find(|t| str_of(field(t, "name")) == "A")
            .unwrap();
        assert_eq!(str_of(field(a, "module")), "./wire");
    }

    #[test]
    fn only_the_reflected_modules_functions_are_reflected() {
        let wire = "\
            export type A = { x: Int64 }\n\
            export fn helper() -> A { return A { x: 0 } }\n";
        let contract = "\
            import { A } from \"./wire\"\n\
            export fn f(a: A) -> A { return a }\n";
        let iface = reflect_linked(
            &[("wire.vyrn", wire), ("contract.vyrn", contract)],
            "contract.vyrn",
        );
        let fns = elems(field(&iface, "functions"));
        let fn_names: Vec<&str> = fns.iter().map(|f| str_of(field(f, "name"))).collect();
        assert_eq!(fn_names, vec!["f"]);
    }
}
