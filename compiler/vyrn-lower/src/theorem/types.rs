//! Types and declarations as inductive types of the logic.

use super::*;

impl<'a> Elab<'a> {
    /// The logic's type for `t`: a type parameter's local, or a std/logic
    /// type's inductive applied to its arguments.
    pub(super) fn ty(&mut self, t: &Type, scope: &Scope) -> Res<ExprId> {
        let (k, args): (&str, &[ast::Arg]) = match t {
            // A claim's type: the logic's sort of propositions.
            _ if *t == Type::PROP => return Ok(self.env.store.sort(self.env.store.zero())),
            Type::Bool => {
                let b = self.env.store.name(vyrn_logic::BOOL);
                return Ok(self.env.store.cnst(b, &[]));
            }
            // A run-time scalar is its own type, whose definition is its
            // model: an integer of any width an `Int`, a `String` a list.
            _ if t.is_string() || matches!(t, Type::Int | Type::IntN { .. }) => {
                let key = vyrn_frontend::types::built_in_key(t).ok_or("a scalar of no name")?;
                let n = self
                    .env
                    .store
                    .name(&format!("{}.{key}", vyrn_logic::BUILTINS));
                if self.env.get(n).is_none() {
                    let int = self.model(t)?;
                    let st = &mut self.env.store;
                    let one = st.succ(st.zero());
                    let ty = st.sort(one);
                    let decl = Decl::Def {
                        name: n,
                        params: Vec::new(),
                        ty,
                        value: int,
                        hint: Hint::Abbrev,
                    };
                    (self.env.add(decl))
                        .map_err(|e| format!("the logic kernel refuses `{key}`: {e:?}"))?;
                    self.types.insert(n, key.to_string());
                }
                return Ok(self.env.store.cnst(n, &[]));
            }
            Type::Named(k) | Type::Param(k) => (k, &[]),
            Type::App(ast::Head::Decl(k) | ast::Head::Param(k), args) => (k, args),
            Type::App(ast::Head::Intrinsic(ast::Intrinsic::Array), args) => {
                let [ast::Arg::Type(elem)] = &args[..] else {
                    return Err(format!("`{t}` has no meaning in the logic"));
                };
                let a = self.ty(elem, scope)?;
                let u = self.universe(a)?;
                let n = self.array_name(t)?;
                let c = self.env.store.cnst(n, &[u]);
                return Ok(self.env.store.app(c, a));
            }
            Type::Fn(params, ret) => {
                let mut xs = Vec::new();
                for t in params {
                    let t = self.ty(t, scope)?;
                    xs.push(self.local(t));
                }
                let ret = self.ty(ret, scope)?;
                return Ok(self.s().bind(true, &xs, ret));
            }
            Type::Enum(_) | Type::Record(_) => {
                let (d, args) = self.declared(t)?;
                let args: Vec<ast::Arg> = args.into_iter().map(ast::Arg::Type).collect();
                let named = Type::App(ast::Head::Decl(d.name.as_str().into()), args.into());
                return self.ty(&named, scope);
            }
            _ => return Err(format!("`{t}` has no meaning in the logic")),
        };
        if let Some((_, x)) = scope.types.iter().find(|(n, _)| n == k) {
            return Ok(*x);
        }
        if let Some((_, me)) = scope.declaring.iter().find(|(n, _)| n == k) {
            return Ok(*me);
        }
        let d = (self.named(k)).ok_or_else(|| format!("`{k}` names no declared type"))?;
        let n = self.declare(d)?;
        let mut targs = Vec::new();
        let mut levels = Vec::new();
        for a in args {
            let ast::Arg::Type(a) = a else {
                return Err(format!(
                    "`{t}` has an argument no type, which the logic has not"
                ));
            };
            let a = self.ty(a, scope)?;
            levels.push(self.universe(a)?);
            targs.push(a);
        }
        let c = self.env.store.cnst(n, &levels);
        Ok(self.env.store.apps(c, &targs))
    }

    /// The definition of the array type `t`'s constructor: at each element
    /// type, the `List` of the elements in order.
    fn array_name(&mut self, t: &Type) -> Res<Name> {
        let key = vyrn_frontend::types::built_in_key(t).ok_or("an array of no name")?;
        let own = format!("{}.{key}", vyrn_logic::BUILTINS);
        let n = self.env.store.name(&own);
        if self.env.get(n).is_none() {
            let d = self.list(key)?;
            let list = self.declare(d)?;
            let st = &mut self.env.store;
            let u = st.name("u");
            let level = st.param(u);
            let up = st.succ(level);
            let sort = st.sort(up);
            let decl = Decl::Def {
                name: n,
                params: vec![u],
                ty: st.pi(sort, sort),
                value: st.cnst(list, &[level]),
                hint: Hint::Abbrev,
            };
            (self.env.add(decl)).map_err(|e| format!("the logic kernel refuses `{key}`: {e:?}"))?;
            self.types.insert(n, key.to_string());
        }
        Ok(n)
    }

    /// std/logic's `List`, the model of the run-time type keyed `of`.
    fn list(&self, of: &str) -> Res<&'a ast::TypeDecl> {
        (self.decls())
            .find(|d| self.kernel_name(d) == vyrn_logic::LIST)
            .ok_or_else(|| {
                let logic = vyrn_frontend::loader::LOGIC_SPEC;
                format!("a value of `{of}` is a list of the logic where {logic} is imported")
            })
    }

    /// Every type the program declares. An ambient sum, `Option` or
    /// `Result`, whose home's copy the link drops, is reached only by its
    /// name ([`Elab::named`]), a variant ([`Elab::with_variant`]) or its
    /// shape, so a compile parses its home only when a theorem reads it.
    pub(super) fn decls(&self) -> impl Iterator<Item = &'a ast::TypeDecl> {
        self.decls.iter().map(|d| &**d)
    }

    /// The kernel name of the program's declaration `d`: its module's path
    /// and its written name.
    fn kernel_name(&self, d: &ast::TypeDecl) -> String {
        let path = self.module_path(&d.module);
        format!("{path}.{}", self.program.spellings.written(&d.name))
    }

    /// std/logic's `Int`, the model of a run-time integer.
    /// The logic type the run-time scalar type `t` stands for: an integer
    /// of any width is an `Int`, and a `String` the `List` of its bytes.
    fn model(&mut self, t: &Type) -> Res<ExprId> {
        if !t.is_string() {
            return self.int();
        }
        let d = self.list(ast::STRING)?;
        let byte = Type::IntN {
            bits: 8,
            signed: false,
        };
        let list = Type::App(
            ast::Head::Decl(d.name.as_str().into()),
            [ast::Arg::Type(byte)].into(),
        );
        self.ty(&list, &Scope::default())
    }

    fn int(&mut self) -> Res<ExprId> {
        let int = vyrn_logic::INT[0];
        let d = (self.decls())
            .find(|d| self.kernel_name(d) == int)
            .ok_or_else(|| {
                let logic = vyrn_frontend::loader::LOGIC_SPEC;
                format!("a run-time integer is an integer of the logic where {logic} is imported")
            })?;
        let n = self.declare(d)?;
        Ok(self.env.store.cnst(n, &[]))
    }

    /// The declaration named `key`: the program's, else an ambient sum's.
    pub(super) fn named(&self, key: &str) -> Option<&'a ast::TypeDecl> {
        let sums = vyrn_frontend::sums::all().iter();
        (self.decls().find(|d| d.name == key))
            .or_else(|| sums.filter(|s| s.name == key).map(|s| s.decl()).next())
    }

    /// The sum with a case `name`: the program's, else an ambient sum's.
    pub(super) fn with_variant(&self, name: &str) -> Option<&'a ast::TypeDecl> {
        let sums = vyrn_frontend::sums::all().iter();
        (self.decls())
            .filter(|d| declares_cases(d))
            .find(|d| matches!(&d.base, Type::Enum(vs) if vs.iter().any(|v| v.name == name)))
            .or_else(|| {
                sums.filter(|s| s.variants.iter().any(|v| v.0 == name))
                    .map(|s| s.decl())
                    .next()
            })
    }

    /// The kernel's name for the case `linked`: as its module wrote it, unless
    /// another case of a union that holds it is written alike.
    pub(super) fn case_name(&self, linked: &str) -> String {
        let written = self.program.spellings.written(linked);
        let alike = |d: &ast::TypeDecl| match &d.base {
            Type::Enum(vs) => {
                vs.iter().any(|v| v.name == linked)
                    && (vs.iter()).any(|v| {
                        v.name != linked && self.program.spellings.written(&v.name) == written
                    })
            }
            _ => false,
        };
        match written != linked && self.decls().any(alike) {
            true => linked.to_string(),
            false => written.to_string(),
        }
    }

    /// The declaration a resolved enum or record `t` instantiates, and its
    /// type arguments: the checker writes `Option<Nat>` as its variants. A
    /// shape two declarations instantiate names neither.
    fn declared(&self, t: &Type) -> Res<(&'a ast::TypeDecl, Vec<Type>)> {
        let mut found = Vec::new();
        let sums = (vyrn_frontend::sums::all().iter())
            .filter(|s| matches!(t, Type::Enum(vs) if s.is(vs)))
            .map(|s| s.decl());
        for d in self.decls().chain(sums) {
            let ps: Vec<&str> = d.type_params.iter().map(|p| p.name.as_str()).collect();
            let mut args = vec![None; ps.len()];
            let shaped = match (&d.base, t) {
                (Type::Enum(_), Type::Enum(_)) => declares_cases(d),
                (Type::Record(_), Type::Record(_)) => true,
                _ => false,
            };
            if shaped && d.predicate.is_none() && unify(&ordered(&d.base, t), t, &ps, &mut args) {
                if let Some(args) = args.into_iter().collect::<Option<Vec<Type>>>() {
                    found.push((d, args));
                }
            }
        }
        match found.len() {
            1 => Ok(found.pop().expect("one")),
            0 => Err(format!("`{t}` has no meaning in the logic")),
            _ => Err(format!("`{t}` is the shape of more than one declared type")),
        }
    }

    /// The kernel name of the program's type `d`: its module's path, then
    /// its written name, so a program's own `Nat` is never std/logic's.
    fn type_name(&self, d: &ast::TypeDecl) -> String {
        let home = vyrn_frontend::sums::all().iter().find(|s| s.name == d.name);
        let path = match home {
            Some(s) => s.home.replace('/', "."),
            None => self.module_path(&d.module).to_string(),
        };
        format!("{path}.{}", self.program.spellings.written(&d.name))
    }

    /// The kernel path of the module `module`: `std.logic` for std/logic,
    /// `root` for the root file, computed once per module.
    pub(super) fn module_path(&self, module: &Option<ast::Name>) -> std::rc::Rc<str> {
        if let Some(p) = self.paths.borrow().get(module) {
            return p.clone();
        }
        let path: std::rc::Rc<str> = match module {
            None => self.root.clone(),
            Some(key) => {
                let spec =
                    vyrn_frontend::loader::import_specifier("", key.as_str(), self.std.as_deref());
                let path = spec.trim_start_matches("./").replace('/', ".");
                // A local module's specifier is relative.
                match spec.starts_with('.') {
                    true => format!("{LOCAL}.{path}").into(),
                    false => path.into(),
                }
            }
        };
        self.paths.borrow_mut().insert(module.clone(), path.clone());
        path
    }

    /// The kernel name of the theorem `t`: its module's path and
    /// its written name, as every declaration's.
    pub(super) fn theorem_name(&mut self, t: &ast::Theorem) -> Name {
        let pre = match (&t.module, self.root_name) {
            (Some(_), _) => {
                let path = self.module_path(&t.module);
                self.env.store.name(&path)
            }
            (None, Some(n)) => n,
            (None, None) => {
                let path = self.root.clone();
                *self.root_name.insert(self.env.store.name(&path))
            }
        };
        // An impl's theorem is `Nat.assoc`: its type's part, then its own.
        (t.name.as_str().split('.')).fold(pre, |of, part| self.env.store.name_str(of, part))
    }

    /// The inductive of the program's enum or record `d`, declared from its
    /// Vyrn source: a universe parameter per type parameter, and a
    /// constructor per variant, or one taking a record's fields in order.
    /// Where the logic already holds an inductive of its name, each
    /// constructor must have the type the source gives it, in order.
    fn declare(&mut self, d: &ast::TypeDecl) -> Res<Name> {
        if let Some(&n) = self.declared.get(&std::ptr::from_ref(d)) {
            return Ok(n);
        }
        if self.declaring.contains(&std::ptr::from_ref(d)) {
            return Err(held_through_another(d));
        }
        self.declaring.push(d);
        let n = self.declare_new(d);
        self.declaring.pop();
        self.declared.insert(std::ptr::from_ref(d), n.clone()?);
        n
    }

    fn declare_new(&mut self, d: &ast::TypeDecl) -> Res<Name> {
        let name = self.type_name(d);
        let n = self.env.store.name(&name);
        if self.types.contains_key(&n) {
            return Ok(n);
        }
        let variants: Vec<(&str, Vec<&Type>)> = match &d.base {
            Type::Enum(vs) if declares_cases(d) && d.predicate.is_none() => (vs.iter())
                .map(|v| (v.name.as_str(), v.payload.iter().collect()))
                .collect(),
            Type::Record(fs) if d.predicate.is_none() => {
                vec![("mk", fs.iter().map(|f| &f.ty).collect())]
            }
            _ => return Err(format!("`{}` is no type of the logic", d.name)),
        };
        let mut scope = Scope::default();
        let Opened { levels, xs: ps, .. } =
            self.open_types(&d.type_params, &ast::Bounds::default(), false, &mut scope)?;
        let st = &mut self.env.store;
        let ls: Vec<LevelId> = levels.iter().map(|u| st.param(*u)).collect();
        let top = (ls.iter().copied())
            .reduce(|m, l| st.level(Level::Max(m, l)))
            .unwrap_or(st.zero());
        let top = st.succ(top);
        let sort = st.sort(top);
        let me = st.cnst(n, &ls);
        let me = st.apps(me, &ps);
        scope.declaring.push((d.name.clone(), me));
        let mut ctors = Vec::new();
        for (ctor, fields) in variants {
            let ctor = self.case_name(ctor);
            let mut xs = Vec::new();
            for t in fields {
                if inside_another(t, &d.name) {
                    return Err(held_through_another(d));
                }
                let t = self.ty(t, &scope)?;
                xs.push(self.local(t));
            }
            let mut s = self.s();
            let ty = s.bind(true, &xs, me);
            let ty = s.bind(true, &ps, ty);
            ctors.push((self.env.store.name_str(n, &ctor), ty));
        }
        let held = match self.env.get(n).map(|c| &c.kind) {
            Some(Kind::Inductive { ctors, .. }) => Some(ctors.to_vec()),
            Some(_) => return Err(format!("the logic's `{name}` is no inductive")),
            None => None,
        };
        match held {
            Some(held) => {
                let same = held.len() == ctors.len()
                    && held.iter().zip(&ctors).all(|(&k, &(_, ty))| {
                        let c = self.env.get(k).expect("a constructor of the logic");
                        let (own, known) = (c.params.to_vec(), c.ty);
                        let known = self.env.store.inst_params(known, &own, &ls);
                        own.len() == ls.len() && self.s().is_def_eq(known, ty).unwrap_or(false)
                    });
                if !same {
                    return Err(format!("`{}` is not the logic's `{name}`", d.name));
                }
            }
            None => {
                let ty = self.s().bind(true, &ps, sort);
                let decl = Decl::Inductive(vyrn_logic::Inductive {
                    params: levels,
                    num_params: ps.len() as u32,
                    types: vec![vyrn_logic::IndType { name: n, ty, ctors }],
                });
                (self.env.add(decl))
                    .map_err(|e| format!("the logic kernel refuses `{}`: {e:?}", d.name))?;
            }
        }
        self.types.insert(n, d.name.clone());
        Ok(n)
    }

    /// The declaration of the logic type `ind`, where the program has one.
    pub(super) fn declared_of(&self, ind: Name) -> Option<&'a ast::TypeDecl> {
        let key = self.types.get(&ind)?;
        self.named(key)
    }

    /// The constructors of the inductive `ind`, each by the name of the
    /// variant it is, in order: a record's one constructor is `mk`.
    pub(super) fn variants(&self, ind: Name) -> Res<Vec<(Name, String)>> {
        let Some(Kind::Inductive { ctors, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Err("a type of the logic that is no inductive".into());
        };
        let ctors = ctors.to_vec();
        let key = self
            .types
            .get(&ind)
            .ok_or("a type the logic did not declare")?;
        let d = self.named(key).ok_or("a type no program declares")?;
        let names: Vec<String> = match &d.base {
            Type::Enum(vs) => vs.iter().map(|v| v.name.clone()).collect(),
            _ => vec!["mk".into()],
        };
        Ok(ctors.iter().copied().zip(names).collect())
    }

    /// The constructors of an inductive no Vyrn source declares, such as `Bool`,
    /// each by the last part of its own name.
    pub(super) fn own_ctors(&self, ind: Name) -> Vec<(Name, String)> {
        let Some(Kind::Inductive { ctors, .. }) = self.env.get(ind).map(|c| &c.kind) else {
            return Vec::new();
        };
        let short = |c: &Name| {
            let name = self.env.store.show_name(*c);
            (*c, name.rsplit('.').next().unwrap_or(&name).to_string())
        };
        ctors.iter().map(short).collect()
    }

    /// The level `u` of the type `ty : Type u`.
    pub(super) fn universe(&mut self, ty: ExprId) -> Res<LevelId> {
        let l = self.sort_level(ty)?;
        (self.env.store.level_below(l))
            .ok_or_else(|| "a type argument that is a proposition".into())
    }

    /// The binder of the function type `ty`: its domain and body.
    pub(super) fn pi(&mut self, ty: ExprId, name: &str) -> Res<(ExprId, ExprId)> {
        let whnf = self.s().whnf(ty).map_err(|e| format!("{e:?}"))?;
        match self.env.store.node(whnf) {
            vyrn_logic::Expr::Pi(d, b) => Ok((d, b)),
            _ => Err(format!("`{name}` takes fewer arguments")),
        }
    }

    /// The constructor `name`: a variant, or the one of the record `name`, at
    /// its own universe parameters, and how many parameters of its type it takes first.
    pub(super) fn ctor(&mut self, name: &str) -> Res<(ExprId, usize)> {
        let record = |d: &&ast::TypeDecl| d.name == name && matches!(d.base, Type::Record(_));
        let d = (self.with_variant(name))
            .or_else(|| self.decls().find(record))
            .ok_or_else(|| format!("`{name}` names no logic function or constructor"))?;
        let ind = self.declare(d)?;
        let n = (self.variants(ind)?.into_iter())
            .find(|(_, v)| !declares_cases(d) || v == name)
            .map(|p| p.0)
            .ok_or_else(|| format!("`{name}` is no variant of `{}`", d.name))?;
        let k = self.env.store.show_name(n);
        let (params, kind) = match self.env.get(n) {
            Some(c) => (c.params.to_vec(), &c.kind),
            None => return Err(format!("the logic's export has no constructor `{k}`")),
        };
        let &Kind::Ctor { num_params, .. } = kind else {
            return Err(format!("the logic's export has no constructor `{k}`"));
        };
        let st = &mut self.env.store;
        let levels: Vec<LevelId> = params.iter().map(|u| st.param(*u)).collect();
        Ok((st.cnst(n, &levels), num_params as usize))
    }

    /// The type of `e`, unfolded to one the program names: `UInt8` stays
    /// `UInt8`, whose sum is not the sum of the `Int` it unfolds to.
    pub(super) fn type_of(&mut self, e: ExprId) -> Res<ExprId> {
        let t = self.s().infer(e).map_err(|e| format!("{e:?}"))?;
        match self.env.store.head_const(t) {
            Some((n, _)) if self.types.contains_key(&n) => Ok(t),
            _ => self.s().whnf(t).map_err(|e| format!("{e:?}")),
        }
    }

    /// The built-in type `t` is, whose values are only some of its model's.
    pub(super) fn narrowed(&mut self, t: ExprId) -> Option<String> {
        let (n, _) = self.env.store.head_const(t)?;
        let key = self.types.get(&n)?;
        let own = format!("{}.{key}", vyrn_logic::BUILTINS);
        (self.env.store.name(&own) == n).then(|| key.clone())
    }
}

/// The enum `base` with its variants in the order of `t`'s, where both have the
/// same names: a resolved union lists its members by name, its declaration as
/// they are written.
fn ordered<'t>(base: &'t Type, t: &Type) -> Cow<'t, Type> {
    let (Type::Enum(vs), Type::Enum(of)) = (base, t) else {
        return Cow::Borrowed(base);
    };
    if vs.len() != of.len() || vs.iter().zip(of).all(|(v, o)| v.name == o.name) {
        return Cow::Borrowed(base);
    }
    let found = of
        .iter()
        .map(|o| vs.iter().find(|v| v.name == o.name).cloned());
    match found.collect() {
        Some(vs) => Cow::Owned(Type::Enum(vs)),
        None => Cow::Borrowed(base),
    }
}

/// Whether `t` is `pattern` with each of `params` replaced by a type,
/// recording each replacement in `args`.
fn unify(pattern: &Type, t: &Type, params: &[&str], args: &mut [Option<Type>]) -> bool {
    match (pattern, t) {
        (Type::Param(p) | Type::Named(p), _) if params.contains(&p.as_str()) => {
            let i = params
                .iter()
                .position(|q| *q == p.as_str())
                .expect("a parameter");
            match &args[i] {
                Some(a) => a == t,
                None => {
                    args[i] = Some(t.clone());
                    true
                }
            }
        }
        (Type::Enum(xs), Type::Enum(ys)) => {
            xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| {
                    x.name == y.name
                        && x.payload.len() == y.payload.len()
                        && (x.payload.iter().zip(&y.payload))
                            .all(|(a, b)| unify(a, b, params, args))
                })
        }
        (Type::Record(xs), Type::Record(ys)) => {
            xs.len() == ys.len()
                && (xs.iter().zip(ys))
                    .all(|(x, y)| x.name == y.name && unify(&x.ty, &y.ty, params, args))
        }
        (Type::App(h, xs), Type::App(g, ys)) => {
            h == g
                && xs.len() == ys.len()
                && xs.iter().zip(ys).all(|(x, y)| match (x, y) {
                    (ast::Arg::Type(a), ast::Arg::Type(b)) => unify(a, b, params, args),
                    _ => x == y,
                })
        }
        _ => pattern == t,
    }
}

fn held_through_another(d: &ast::TypeDecl) -> String {
    let name = &d.name;
    format!("`{name}` holds itself through another type, which has no meaning in the logic")
}

/// Whether the type `name` stands inside another type that `t` holds: a field of
/// the type itself, or of a function that takes or answers it, is not.
fn inside_another(t: &Type, name: &str) -> bool {
    let inner = |t: &Type| t.children().into_iter().any(|c| names(c, name));
    match t {
        Type::Fn(ps, ret) => ps.iter().chain([&**ret]).any(|t| inside_another(t, name)),
        t if vyrn_frontend::types::decl_name(t) == Some(name) => inner(t),
        t => names(t, name),
    }
}

/// Whether `t` names the type `name`.
fn names(t: &Type, name: &str) -> bool {
    let mut hit = false;
    vyrn_frontend::types::walk_type(t, &mut |t| {
        hit |= vyrn_frontend::types::decl_name(t) == Some(name)
    });
    hit
}
