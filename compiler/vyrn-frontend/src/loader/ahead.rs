//! Runs the generators a load will need, on every core, before it needs them.
//!
//! A load runs a generator where it meets the import, because what the
//! generator writes may import more. Each run is its own program, though, and
//! reads files alone, so [`run`] finds the imports first: it follows path
//! imports from the root as the load does, runs every generator import it met
//! on the threads of [`crate::par`], and goes on with the modules they wrote. A
//! run's output goes to the generator cache, where the load finds it.
//!
//! Nothing here decides anything of the program. An import it cannot read, and
//! a run that fails, are left to the load, which meets them in its own order
//! and says why.

use super::*;
use crate::consteval::ConstVal;

/// How many modules' generators a load finds missing before it runs the rest
/// ahead. A module's calls share one thread, and an edit leaves those of one or
/// two: a component's page and the site's list of components.
pub(super) const FEW: usize = 2;

/// One generator import: the call `name(consts)` in the module `importer`, of
/// the gen fn the module `target` exports.
pub(super) struct Call {
    importer: String,
    name: String,
    consts: Vec<ConstVal>,
    target: String,
}

impl Call {
    /// The call of the import `imp` of `program`, the module `importer`, whose
    /// imports reach `targets`. `None` where the import binds no such name
    /// itself or has an argument that is no constant.
    pub(super) fn of(
        imp: &ImportDecl,
        (importer, program): (&str, &Program),
        targets: &[Option<String>],
    ) -> Option<Call> {
        let ImportSource::Generator { name, args, .. } = &imp.source else {
            return None;
        };
        let bound = |n: &crate::ast::ImportName| n.local() == name && n.original == *name;
        if !program.imports.iter().any(|i| i.names.iter().any(bound)) {
            return None;
        }
        let empty = QuickMap::default();
        let consts = args.iter().map(|a| crate::consteval::eval(a, &empty));
        Some(Call {
            importer: importer.to_string(),
            name: name.clone(),
            consts: consts.collect::<Option<_>>()?,
            target: bound_target(program, targets, name)?.to_string(),
        })
    }

    /// The module whose generator this calls.
    pub(super) fn target(&self) -> &str {
        &self.target
    }

    /// Whether the generator cache holds what this call writes.
    pub(super) fn stored(
        &self,
        root_key: &str,
        opts: &LoadOptions,
        resolver: &dyn ModuleResolver,
        read: &mut QuickMap<String, Option<String>>,
    ) -> bool {
        let call = gen_call(&self.importer, &self.consts, root_key, opts);
        let keys = generator_cache_keys(&self.target, &self.name, &call, opts);
        cached(&keys, &self.target, opts, resolver, read).is_some()
    }

    /// What tells two calls apart: a module's calls in one directory name the
    /// same files.
    fn id(&self) -> [String; 4] {
        let from = generated_importer(&self.importer).unwrap_or(&self.importer);
        let args = args_repr(&self.consts);
        let (name, target) = (self.name.clone(), self.target.clone());
        [target, name, args, dir_of(from).to_string()]
    }
}

/// A module to follow, and its text where a generator wrote it.
type Next = (String, Option<String>);

/// What one module imports.
#[derive(Default)]
struct Imports {
    modules: Vec<String>,
    calls: Vec<Call>,
}

/// Runs each generator import the load of `root` will meet and the generator
/// cache does not hold.
pub(super) fn run(
    root: (&str, &str),
    opts: &LoadOptions,
    resolver: &(dyn ModuleResolver + Sync),
    engine: Option<&crate::gen::GenEngine>,
) {
    let (root_key, text) = root;
    let mut next: Vec<Next> = vec![(root_key.to_string(), Some(text.to_string()))];
    let (mut followed, mut ran) = (
        QuickSet::from_iter([root_key.to_string()]),
        QuickSet::default(),
    );
    // Measure: a key and a call are taken once, and the load's own cap on
    // generated modules in generated modules bounds both.
    while !next.is_empty() {
        let mut calls: BTreeMap<String, Vec<Call>> = BTreeMap::new();
        while !next.is_empty() {
            let found = crate::par::in_parallel(
                &next,
                |_| HEAVY,
                || (),
                |(), at| imports(at, root_key, opts, resolver),
            );
            next.clear();
            for of in found {
                for key in of.modules {
                    if followed.insert(key.clone()) {
                        next.push((key, None));
                    }
                }
                for call in of.calls {
                    if ran.insert(call.id()) {
                        calls.entry(call.target.clone()).or_default().push(call);
                    }
                }
            }
        }
        // One thread takes every call of a module, which it loads and checks once.
        let calls: Vec<Vec<Call>> = calls.into_values().collect();
        let host = crate::movecheck::host();
        let wrote = crate::par::in_parallel(
            &calls,
            |of| HEAVY * of.len(),
            || (),
            |(), of| {
                let mut held = (QuickMap::default(), CheckedGens::new());
                crate::movecheck::hosted(host, || {
                    let runs = of.iter();
                    runs.filter_map(|c| written(c, root_key, opts, resolver, engine, &mut held))
                        .collect::<Vec<Next>>()
                })
            },
        );
        next.extend(
            wrote
                .into_iter()
                .flatten()
                .filter(|(key, _)| followed.insert(key.clone())),
        );
    }
}

/// A weight past which [`crate::par`] starts a thread for one item.
const HEAVY: usize = 1000;

/// What the module `at` imports, nothing where it does not read or parse.
fn imports(
    (key, text): &Next,
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
) -> Imports {
    let mut out = Imports::default();
    if key.ends_with(".json") {
        return out;
    }
    let Some(text) = text.clone().or_else(|| resolver.read(key).ok()) else {
        return out;
    };
    let parsed = module_parse(key, &text, &text_hash(&text), root_key, opts);
    let Ok((program, parsed)) = parsed else {
        return out;
    };
    let targets: Vec<Option<String>> = (program.imports.iter())
        .map(|i| match &i.source {
            ImportSource::Path(p) => resolve_spec(p, key, opts).ok(),
            ImportSource::Generator { .. } => None,
        })
        .collect();
    let calls = program.imports.iter();
    out.calls = calls
        .filter_map(|i| Call::of(i, (key, &program), &targets))
        .collect();
    // The load leaves out a module imported for its generators alone, and with
    // it what that module imports.
    let hand = generated_importer(key).is_none();
    let (mut real, mut read) = (QuickMap::default(), QuickMap::default());
    for (imp, target) in program.imports.iter().zip(targets) {
        let Some(target) = target else { continue };
        let held = (key.as_str(), &*parsed, &program);
        let maps = (&mut real, &mut read);
        if unlinked_import(imp, &target, held, hand, root_key, opts, resolver, maps).is_none() {
            out.modules.push(target);
        }
    }
    out
}

/// The module `call` writes, `None` where its run fails.
fn written(
    call: &Call,
    root_key: &str,
    opts: &LoadOptions,
    resolver: &dyn ModuleResolver,
    engine: Option<&crate::gen::GenEngine>,
    (read, checked): &mut (QuickMap<String, Option<String>>, CheckedGens),
) -> Option<Next> {
    let made = run_resolved(
        &call.importer,
        &call.name,
        (&call.consts, &[]),
        &call.target,
        Site { line: 0, root_key },
        (true, false),
        opts,
        resolver,
        engine,
        (read, checked),
    );
    let banner = written_key(&call.name, &args_repr(&call.consts), &call.importer);
    Some((banner, Some(made.ok()?.written.source)))
}
