// Written by prelude::tests::the_function_table_is_fresh from functions.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Declared, Ty};
use crate::ast::{Capability, Type};
use crate::effects::Effect;

/// The declaration of the function `name`.
pub(super) fn declared(name: &str) -> Option<&'static Declared> {
    FUNCTIONS.iter().find(|f| f.name == name)
}

#[rustfmt::skip]
static FUNCTIONS: &[Declared] = &[
    Declared { name: "bytes", type_params: &[], params: &[("s", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Of(Type::IntN { bits: 8, signed: false })), effect: None, doc: "The bytes of `s`, copied into a new array. `bytes(s, from, to)` copies only the bytes from `from` up to `to`, without `to`." },
    Declared { name: "blackBox", type_params: &["T"], params: &[("x", Capability::Read, Ty::Param("T"))], ret: Ty::Param("T"), effect: None, doc: "`x` itself. The optimizer cannot see through the call, so a benchmark keeps the work that makes `x`." },
    Declared { name: "toJson", type_params: &["T"], params: &[("x", Capability::Read, Ty::Param("T"))], ret: Ty::Named("String"), effect: None, doc: "`x` as JSON text, its fields in the order the type declares them." },
    Declared { name: "fromJson", type_params: &["T"], params: &[("s", Capability::Read, Ty::Named("String"))], ret: Ty::Declared { head: "Validation", args: &[Ty::Param("T")] }, effect: None, doc: "The value that the JSON text `s` holds, checked against every `where` of `T`, or a list of all problems with their paths." },
    Declared { name: "validate", type_params: &["T"], params: &[("v", Capability::Read, Ty::Param("T"))], ret: Ty::Declared { head: "Validation", args: &[Ty::Param("T")] }, effect: None, doc: "`v` as a `T`, checked against every `where` of `T`, or a list of all failed rules with their paths. `v` has the fields of `T` without their rules." },
    Declared { name: "checkRules", type_params: &["T"], params: &[("v", Capability::Read, Ty::Param("T"))], ret: Ty::Array(&Ty::Named("RuleCheck")), effect: None, doc: "Every rule of `T` with whether `v` keeps it, the kept ones included. `v` has the fields of `T` without their rules." },
    Declared { name: "rulesOf", type_params: &["T"], params: &[], ret: Ty::Array(&Ty::Named("RuleCheck")), effect: None, doc: "Every rule of the type `T`, none of them checked." },
    Declared { name: "jsonSchema", type_params: &["T"], params: &[], ret: Ty::Named("String"), effect: None, doc: "The JSON Schema document of the type `T`." },
    Declared { name: "schemaOf", type_params: &["T"], params: &[], ret: Ty::Named("Schema"), effect: None, doc: "What the declaration of the type `T` states: its name, its doc, its bounds and its pattern." },
    Declared { name: "appPath", type_params: &[], params: &[("p", Capability::Read, Ty::Named("String"))], ret: Ty::Named("String"), effect: Some(Effect::GenOnly), doc: "The path `p` of an input as seen from the project's directory, the same for every file that names it." },
    Declared { name: "moduleInterface", type_params: &[], params: &[("p", Capability::Read, Ty::Named("String"))], ret: Ty::Named("ModuleInterface"), effect: Some(Effect::GenOnly), doc: "The exported functions and types of the module at the path `p`." },
    Declared { name: "moduleCode", type_params: &[], params: &[("p", Capability::Read, Ty::Named("String"))], ret: Ty::Named("ModuleCode"), effect: Some(Effect::GenOnly), doc: "The exported functions and types of the module at the path `p`, with each type also as `Code`." },
    Declared { name: "contractOf", type_params: &[], params: &[("c", Capability::Read, Ty::Of(Type::Unit))], ret: Ty::Named("ContractInfo"), effect: Some(Effect::GenOnly), doc: "The exports the contract `c` asks for. `c` is the contract's name, not a value." },
    Declared { name: "lex", type_params: &[], params: &[("src", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Named("Token")), effect: Some(Effect::GenOnly), doc: "The tokens of `src`. A text that does not lex is one token of kind `error`." },
    Declared { name: "vyrnModule", type_params: &[], params: &[("src", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Named("VyrnNode")), effect: Some(Effect::GenOnly), doc: "The nodes of `src` read as a Vyrn module, each after its kids. A declaration that does not parse has no node." },
    Declared { name: "vyrnType", type_params: &[], params: &[("src", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Named("VyrnNode")), effect: Some(Effect::GenOnly), doc: "The nodes of `src` read as a Vyrn type, each after its kids." },
    Declared { name: "testImports", type_params: &[], params: &[("src", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Of(Type::Int)), effect: Some(Effect::GenOnly), doc: "The lines of the imports of `src` that only its tests and benchmarks use." },
    Declared { name: "codeRuns", type_params: &[], params: &[("src", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Named("CodeRun")), effect: Some(Effect::GenOnly), doc: "The coloured parts of the Vyrn text `src`, in order. A text that does not lex has none." },
    Declared { name: "valueChains", type_params: &[], params: &[("src", Capability::Read, Ty::Named("String"))], ret: Ty::Array(&Ty::Named("ValueChain")), effect: Some(Effect::GenOnly), doc: "The `if` chains of the Vyrn text `src` that compare one value with constants, in order. A text that does not parse has none." },
    Declared { name: "syntaxParser", type_params: &[], params: &[("path", Capability::Read, Ty::Named("String"))], ret: Ty::Named("Code"), effect: Some(Effect::GenOnly), doc: "The parser of the `.syntax` grammar at `path`, or a report of why the grammar has none." },
    Declared { name: "syntaxReporter", type_params: &[], params: &[("path", Capability::Read, Ty::Named("String"))], ret: Ty::Named("Code"), effect: Some(Effect::GenOnly), doc: "The messages for what the `.syntax` grammar at `path` refuses, as a module over its parser." },
    Declared { name: "render", type_params: &[], params: &[("c", Capability::Read, Ty::Named("Code"))], ret: Ty::Named("String"), effect: Some(Effect::GenOnly), doc: "The text of `c`, for a test." },
    Declared { name: "name", type_params: &[], params: &[("s", Capability::Read, Ty::Named("String"))], ret: Ty::Named("Name"), effect: Some(Effect::GenOnly), doc: "`s` as a `Name`, checked to be one identifier." },
    Declared { name: "diag", type_params: &[], params: &[("severity", Capability::Read, Ty::Named("String")), ("at", Capability::Read, Ty::Named("String")), ("message", Capability::Read, Ty::Named("String"))], ret: Ty::Named("Code"), effect: Some(Effect::GenOnly), doc: "A report of `severity`, `warning` or `error`, with the text `message`. `at` is where it shows, as `file:line:col`, or `-` for the generated line. `report` of std/generator/diagnostics writes it." },
    Declared { name: "codeAt", type_params: &[], params: &[("path", Capability::Read, Ty::Named("String")), ("line", Capability::Read, Ty::Of(Type::Int)), ("col", Capability::Read, Ty::Of(Type::Int)), ("text", Capability::Read, Ty::Named("String"))], ret: Ty::Named("Code"), effect: Some(Effect::GenOnly), doc: "`text`, copied from the input at `path` that the generator read. The build stops if the input holds another text at `line` and `col`." },
    Declared { name: "at", type_params: &[], params: &[("c", Capability::Read, Ty::Named("Code")), ("path", Capability::Read, Ty::Named("String")), ("line", Capability::Read, Ty::Of(Type::Int)), ("col", Capability::Read, Ty::Of(Type::Int))], ret: Ty::Named("Code"), effect: Some(Effect::GenOnly), doc: "`c`, with an error in it shown at `line` and `col` of `path`." },
];
