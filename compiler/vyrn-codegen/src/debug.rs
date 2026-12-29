//! What a debugger reads beside a module ([`crate::direct::compile_debug`]): the
//! source line of each piece of code, and where each variable is while it holds a
//! value. The module is the one a plain compile makes, with function names, and with two
//! differences: `print` writes at once, and no two variables share storage.

use vyrn_frontend::ast::Type;

/// Where a variable's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// A wasm local: the value, or the address of a type with a layout of its own.
    Local(u32),
    /// `offset` bytes past the frame base, which the local `base` holds.
    Slot { base: u32, offset: u32 },
    /// One part per local from this one, in the order of the type's layout.
    Words(u32),
    /// A fixed address: module state.
    Static(u32),
}

/// A variable, over one range of the code that may read it. A variable moved out
/// and stored again has a range for each value.
#[derive(Debug, Clone)]
pub struct Var {
    pub name: String,
    pub ty: Type,
    pub at: At,
    /// Offsets in the function's body: from here on, and up to here.
    pub from: usize,
    pub to: usize,
    /// Where its first range is among the function's, which are in this order: so a
    /// variable keeps its place in a list once it holds a value again.
    pub first: usize,
}

/// One function the module kept.
#[derive(Debug, Clone)]
pub struct Func {
    /// Its wasm function index.
    pub index: u32,
    pub name: String,
    /// The module file it came from; `None` for the root's.
    pub file: Option<String>,
    /// Where each statement's code begins: its offset in the body, and its line.
    pub lines: Vec<(usize, u32)>,
    /// In a function that may wait, and so runs on in another call than the one that began
    /// it: the local that is not 0 while that call walks to where the function left.
    pub resuming: Option<u32>,
    pub vars: Vec<Var>,
}

/// One variable of module state.
#[derive(Debug, Clone)]
pub struct State {
    pub name: String,
    pub file: Option<String>,
    pub ty: Type,
    pub at: At,
}

#[derive(Debug, Clone, Default)]
pub struct Info {
    pub funcs: Vec<Func>,
    pub state: Vec<State>,
}
