# Proofs at the level of Lean 4

Design for the user's decision of 2026-12-11: a Vyrn proof is as strong as a Lean 4 proof. This document changes no code. Each claim is marked [verified] (run or read on 2026-12-11, main at 6138efb9e unless named) or [judgement].

The Lean column of every benchmark is checked: `C:/vyrnrun/design-proofs-bench.lean` (scratch copy `C:/t/proofdesign/Bench.lean`) passes `lean` 4.36.0 with no `sorry` and no warning, in 1.9 s [verified]. This document spells Lean's Unicode notation in ASCII (`forall`, `/\`, `<=`, `!=`, `in`, `<|`, `{| P |} prog {| Q |}` for the Std.Do triple); the `.lean` file holds the checked spelling.

## Today a clause is proved by a linear search or checked at run time

The prover is a decidable linear search over one body's names, and what it cannot show becomes a trap. Five probes show where it stops [verified, scratch files in `C:/t/proofdesign/`]:

- `sumodd.vyrn`, result clause `value == n * n`: refused at the declaration, "a `where` clause multiplies `n` by `n`, and only a literal factor keeps the comparison linear".
- `countup.vyrn`, result clause `value == 2 * n`, a loop adding 2: accepted. `vyrn why --cost` keeps the result check ("it needs `s <= 2 * n`"), and `countUp` is not trap-free.
- `countbad.vyrn`, the same loop adding 3: `vyrn check` says ok, `vyrn run` fails "validation failed for the result of `countUp`".
- `countinv.vyrn`, the correct loop with the written invariant `s == 2 * i && i <= n`: refused, "may not hold after a turn that ends on line 8: it needs the value of line 7 <= 2 * the value of line 8". The invariant is linear and true; the search cannot relate a name's value before and after the turn.
- `bad.vyrn` (the coordinator's program, on the hkt-std build `N:/wt-h12`): `let i: Index<seen> = 2` with `seen` of length 2 passes `vyrn check` and traps at run: "validation failed for the `where` clause of `i`". `vyrn why --cost` says the check stays because `stamp`'s signature does not state the length.

What is trusted today [verified, read]: `facts::Cert::verify` (`vyrn-lower/src/facts.rs`) re-checks the last step of each proved check row (`goal = sum(k * use) + slack`), but each `use` is a premise of the walk's `State`, and the joins, Houdini rounds, record facts and summaries that built that state are trusted. So the trusted base of an elided check is `elide.rs` (8,188 lines) plus `facts.rs` (1,959). `fact_flow.rs` (2,072) decides the opaque atoms and `sorted` with no certificate at all. Decision 48 in `docs/decisions.md` ("Full dependent types would turn the compiler into a proof assistant") and the decision of 2026-11-25 (no `prove` block, no ghost `let`, no clause function) are what this design reverses.

## 1. The logic is Lean 4's type theory

### The data model

A proposition is a type of sort `Prop`; a proof is a term of that type. The logic is the calculus of inductive constructions as Lean 4's kernel implements it, with the same rules, so that every Vyrn theorem is a Lean theorem term for term:

- universes `Sort u`, with `Prop = Sort 0` impredicative and `Type u = Sort (u+1)`; level expressions `zero`, `succ`, `max`, `imax`, parameters;
- dependent functions (Pi), lambda, let, application, de Bruijn bound variables;
- inductive types and inductive families, mutual, with recursors the kernel generates; structures with projections and structure eta;
- definitional proof irrelevance in `Prop`, and the subsingleton-elimination restriction on large elimination;
- propositional equality `Eq` as an inductive family; quotients (`Quot`, `Quot.sound`), from which function extensionality follows;
- the axioms `propext` and `Classical.choice`, as in Lean, and nothing else;
- natural number and string literals, with kernel arithmetic on `Nat` literals (Lean's GMP acceleration), so `decide` and proof by reflection run in time linear in the digits.

```rust
// crate vyrn-logic: no dependency on any other vyrn crate.
pub struct Sym(u32);                    // interned name
pub struct LevelId(u32);                // index into Env::levels, hash-consed
pub struct ExprId(u32);                 // index into Env::exprs, hash-consed

pub enum Level { Zero, Succ(LevelId), Max(LevelId, LevelId), IMax(LevelId, LevelId), Param(Sym) }

pub enum Expr {
    BVar(u32),
    FVar(u32),                          // a local of the checker's context
    Sort(LevelId),
    Const(Sym, Box<[LevelId]>),
    App(ExprId, ExprId),
    Lam(Sym, ExprId, ExprId),           // binder name, type, body
    Pi(Sym, ExprId, ExprId),
    Let(Sym, ExprId, ExprId, ExprId),
    Lit(Lit),
    Proj(Sym, u32, ExprId),             // structure name, field index, value
}
pub enum Lit { Nat(BigUint), Str(Box<str>) }

pub enum Decl {
    Axiom { name: Sym, levels: Box<[Sym]>, ty: ExprId },
    Def { name: Sym, levels: Box<[Sym]>, ty: ExprId, value: ExprId },
    Theorem { name: Sym, levels: Box<[Sym]>, ty: ExprId, proof: ExprId },
    Inductive(InductiveDecl),           // mutual block; recursors are derived, never supplied
    Quot,
}

pub struct Env { /* arenas in insertion order, declarations by Sym */ }

impl Env {
    /// Adds `d` after checking it: its type is a type, its value has its type,
    /// an inductive block is strictly positive and its universes fit.
    pub fn add(&mut self, d: Decl) -> Result<(), KernelError>;
}

pub enum KernelError {
    Unknown(Sym), AlreadyDeclared(Sym), NotAType(ExprId), Mismatch { expected: ExprId, found: ExprId },
    NotPositive { inductive: Sym, ctor: Sym }, Universe { decl: Sym }, Axiom(Sym), FreeVariable,
}
```

The arenas are vectors in insertion order and the interner is the only hash map; no output is ordered by it [judgement, the AGENTS.md placement rule]. `BigUint` comes from `num-bigint`, which is pure Rust and builds for `wasm32-unknown-unknown`, so the playground checks proofs too [judgement].

### Why Lean's own theory, and not HOL or a call to Lean

- The same theory makes "same level" a fact rather than a claim: the kernel can write every declaration in Lean's export format, and an independent checker re-checks it (stage 8). Lean 4.36 ships `LeanExport` and `LeanChecker` (1,184 lines together) in its toolchain [verified]; nanoda_lib (Rust) and Lean4Lean (Lean) are independent re-implementations of the Lean 4 kernel [judgement, from their published descriptions].
- HOL (Isabelle/HOL, HOL Light) has a smaller kernel and the same practical strength for program proofs, but no dependent types: a value type `Index<xs>` would be a predicate everywhere instead of a type, and a theorem could not be ported from Lean as written. Vyrn already has value types (decision 49), so the dependent theory fits what the language says [judgement].
- Calling the Lean toolchain from the compiler would put a 200 MB C++ and Lean system in every build and break the playground. The export is a gate, not the checker [judgement].

### What "same level" means: seven benchmarks

Each benchmark checks in Vyrn's logic kernel, with the Vyrn proof shown, by the end of the stage named. The Vyrn column is a proposal: no elaborator exists, so none of it is checked [judgement]. The Lean column is checked [verified].

#### B1: the sum of the first n odd numbers is n squared (stage 3, loop form stage 4)

Induction and non-linear arithmetic. The logic form:

```vyrn
fn oddSum(n: Nat) -> Nat {
    return match n {
        Zero => 0,
        Succ(k) => oddSum(k) + 2 * k + 1,
    }
}

theorem oddSumSquare(n: Nat) where oddSum(n) == n * n {
    induction n {
        Zero => simp [oddSum],
        Succ(k), ih => simp [oddSum, ih]; ring,
    }
}
```

```lean
def oddSum : Nat -> Nat
  | 0 => 0
  | k + 1 => oddSum k + 2 * k + 1

theorem oddSum_sq (n : Nat) : oddSum n = n * n := by
  induction n with
  | zero => rfl
  | succ k ih => simp only [oddSum, ih]; grind
```

The loop form, the program a Vyrn developer writes. `Int64` wraps, so the proof has an overflow side goal that Lean's `Nat` version does not: `s + 2 * i + 1` stays below 2^63 because `i < 1000`.

```vyrn
fn sumOdd(n: Int64 where value >= 0 && value < 1000) -> Int64 where value == n * n {
    let mut s = 0
    let mut i = 0
    while i < n where 0 <= i && i <= n && s == i * i && decreases(n - i) {
        s = s + 2 * i + 1
        i = i + 1
    }
    return s
} proof {
    case loop.keeps => bounds; ring
}
```

```lean
def sumOddLoop (n : Nat) : Id Nat := do
  let mut s := 0
  let mut i := 0
  for _ in [0:n] do
    s := s + 2 * i + 1
    i := i + 1
  return s

theorem sumOddLoop_spec (n : Nat) : {| True |} sumOddLoop n {| s => s = n * n |} := by
  mvcgen [sumOddLoop] invariants
  . fun (xs, s, i) => i = xs.prefix.length /\ s = i * i
  all_goals simp_all
  all_goals grind
```

#### B2: reverse of reverse is the identity on lists (stage 3)

```vyrn
type Nil = {}
type Cons<T> = { head: T, tail: List<T> }
type List<T> = Nil | Cons<T>

fn append<T: Copy>(xs: List<T>, ys: List<T>) -> List<T> {
    return match xs {
        Nil => ys.copy(),
        Cons(h, t) => Cons(h.copy(), append(t, ys)),
    }
}

fn rev<T: Copy>(xs: List<T>) -> List<T> {
    return match xs {
        Nil => Nil,
        Cons(h, t) => append(rev(t), Cons(h.copy(), Nil)),
    }
}

theorem appendNil<T: Copy>(xs: List<T>) where append(xs, Nil) == xs {
    induction xs { Nil => simp [append], Cons(h, t), ih => simp [append, ih] }
}

theorem appendAssoc<T: Copy>(xs: List<T>, ys: List<T>, zs: List<T>) where append(append(xs, ys), zs) == append(xs, append(ys, zs)) {
    induction xs { Nil => simp [append], Cons(h, t), ih => simp [append, ih] }
}

theorem revAppend<T: Copy>(xs: List<T>, ys: List<T>) where rev(append(xs, ys)) == append(rev(ys), rev(xs)) {
    induction xs {
        Nil => simp [append, rev, appendNil],
        Cons(h, t), ih => simp [append, rev, ih, appendAssoc],
    }
}

theorem revRev<T: Copy>(xs: List<T>) where rev(rev(xs)) == xs {
    induction xs {
        Nil => simp [rev],
        Cons(h, t), ih => simp [rev, revAppend, ih, append],
    }
}
```

```lean
def rev {a : Type} : List a -> List a
  | [] => []
  | x :: xs => rev xs ++ [x]

theorem rev_append {a : Type} (xs ys : List a) : rev (xs ++ ys) = rev ys ++ rev xs := by
  induction xs with
  | nil => simp [rev]
  | cons x xs ih => simp [rev, ih]

theorem rev_rev {a : Type} (xs : List a) : rev (rev xs) = xs := by
  induction xs with
  | nil => rfl
  | cons x xs ih => simp [rev, rev_append, ih]
```

`==` in a clause over a type that is no integer is `Eq`, never a run-time comparison. `.copy()` is the identity in the logic, which is the postulate `Copy` already states (`value == self`, decision 583) [verified, read]. Lean's core library proves `appendNil` and `appendAssoc` for `++`; Vyrn's `std/logic` would too, and the example states them only because it declares its own `List`.

#### B3: insertion sort returns a sorted permutation of its input (stage 5)

In place, over an array, with a `modify` parameter:

```vyrn
import { sorted, Asc } from "std/sorting"
import { perm, sortedRange, all } from "std/logic"

fn insertionSort(xs: modify Array<Int64>) -> Unit where sorted<Asc<Int64>>(xs) && perm(xs, old(xs)) {
    let mut i = 0
    while i < xs.length where i <= xs.length && sortedRange(xs, 0, i) && perm(xs, old(xs)) && decreases(xs.length - i) {
        let mut j = i
        while j > 0 && xs[j - 1] > xs[j] where 0 <= j && j <= i && i < xs.length && perm(xs, old(xs)) && sortedRange(xs, 0, j) && sortedRange(xs, j, i + 1) && all(a in 0..j, all(b in j + 1..i + 1, xs[a] <= xs[b])) && decreases(j) {
            let t = xs[j]
            xs[j] = xs[j - 1]
            xs[j - 1] = t
            j = j - 1
        }
        i = i + 1
    }
}
```

`std/logic` proves `perm` under a swap, and the extension lemmas of `sortedRange` and `all`, once; `auto` closes every obligation with them in its simp set [judgement]. The Lean column states the same theorem for the functional form, over lists; the imperative Lean form would be the B5 pattern with two `mvcgen` invariants.

```lean
def ins (x : Int) : List Int -> List Int
  | [] => [x]
  | y :: ys => if x <= y then x :: y :: ys else y :: ins x ys

def isort : List Int -> List Int
  | [] => []
  | x :: xs => ins x (isort xs)

theorem insert_perm (x : Int) (l : List Int) : (ins x l).Perm (x :: l) := ...
theorem insert_sorted (x : Int) (l : List Int) (h : l.Pairwise (fun a b => a <= b)) :
    (ins x l).Pairwise (fun a b => a <= b) := ...
theorem isort_correct (l : List Int) :
    (isort l).Pairwise (fun a b => a <= b) /\ (isort l).Perm l := by
  induction l with
  | nil => simp [isort]
  | cons x xs ih => exact <insert_sorted x _ ih.1, (insert_perm x _).trans (List.Perm.cons x ih.2)>
```

The two elided proofs are 8 and 22 lines in the `.lean` file.

#### B4: binary search returns an index holding the target, or none exists (stage 4)

```vyrn
fn bsearch(xs: Array<Int64> where sorted<Asc<Int64>>(value), t: Int64) -> Option<Int64> where (isSome(value) ==> payload(value) >= 0 && payload(value) < xs.length && xs[payload(value)] == t) && (isNone(value) ==> all(k in 0..xs.length, xs[k] != t)) {
    let mut lo = 0
    let mut hi = xs.length
    while lo < hi where 0 <= lo && lo <= hi && hi <= xs.length && all(k in 0..lo, xs[k] < t) && all(k in hi..xs.length, xs[k] > t) && decreases(hi - lo) {
        let m = lo + (hi - lo) / 2
        if xs[m] < t {
            lo = m + 1
        } else if xs[m] == t {
            return Some(m)
        } else {
            hi = m
        }
    }
    return None
} proof {
    case loop.keeps => auto [sortedAt]
}
```

```lean
def Sorted (a : Array Int) : Prop := forall i j, i <= j -> j < a.size -> a[i]! <= a[j]!

def search (a : Array Int) (t : Int) (lo hi : Nat) : Option Nat :=
  if lo < hi /\ hi <= a.size then
    let m := lo + (hi - lo) / 2
    if a[m]! < t then search a t (m + 1) hi
    else if a[m]! = t then some m
    else search a t lo m
  else none
termination_by hi - lo

theorem bsearch_spec (a : Array Int) (t : Int) (hs : Sorted a) :
    (forall i, search a t 0 a.size = some i -> i < a.size /\ a[i]! = t) /\
    (search a t 0 a.size = none -> forall k, k < a.size -> a[k]! != t) := ...
```

The Lean proof is a `fun_induction` over four cases, 20 lines with its helper.

#### B5: a loop invariant over an array (stage 4)

```vyrn
fn maxOf(xs: Array<Int64> where value.length >= 1) -> Int64 where all(k in 0..xs.length, xs[k] <= value) && any(k in 0..xs.length, xs[k] == value) {
    let mut m = xs[0]
    let mut i = 1
    while i < xs.length where 1 <= i && i <= xs.length && all(k in 0..i, xs[k] <= m) && any(k in 0..i, xs[k] == m) {
        if m < xs[i] {
            m = xs[i]
        }
        i = i + 1
    }
    return m
}
```

No `proof` block: `auto` must close every obligation. This is the automation's acceptance test.

```lean
def maxOf (a : Array Int) : Id Int := do
  let mut m := a[0]!
  for x in a do
    if m < x then m := x
  return m

theorem maxOf_spec (a : Array Int) (h : 0 < a.size) :
    {| True |} maxOf a {| m => (forall x in a, x <= m) /\ m in a.toList |} := by
  mvcgen [maxOf] invariants
  . fun (xs, m) => (forall x in xs.prefix, x <= m) /\ m in a.toList
  all_goals (simp_all; try grind)
```

#### B6: a generic call's result carries its instance's clause (stage 4)

The coordinator's program, `C:/t/proofdesign/directory.vyrn` [verified on `N:/wt-h12`: `= 1` runs, `= 2` passes `vyrn check` and traps]:

```vyrn
type Index<xs: Array<T>> = Int64 where value >= 0 && value < xs.length

fn redact<F<_>: Mappable>(users: consume F<User>) -> F<Public> {
    return users.map(hide)
}

fn stamp<F<_>: Mappable>(rows: consume F<Public>, by: Int64) -> F<Seen> {
    return rows.map(p -> Seen { id: p.id, age: p.age, seenBy: by })
}

fn main() -> Int64 {
    let users: Array<User> = [
        User { id: 1, age: 31, password: 1111 },
        User { id: 2, age: 45, password: 2222 },
    ]
    let seen = stamp(redact(users), 7)
    let i: Index<seen> = 1
    ...
}
```

The required verdicts: `= 1` is proved and emits no check; `= 2` is refused at compile time, "the value type of `i` needs `2 < seen.length`, and `seen.length == 2`". `Array<_>`'s `map` in `std/arrays` states `where value.length == self.length` [verified, read]; the protocol `Mappable`'s `map` states nothing, and neither do `redact` and `stamp`.

```lean
def redact {F : Type -> Type} [Functor F] (us : F User) : F Public := hide <$> us
def stamp {F : Type -> Type} [Functor F] (rs : F Public) (b : Int) : F Seen :=
  (fun p => <p.id, p.age, b>) <$> rs
def users : Array User := #[<1, 31, 1111>, <2, 45, 2222>]
def seen : Array Seen := stamp (redact users) 7

def i : Fin seen.size := <1, by simp [seen, stamp, redact, users, Functor.map]>
theorem no_index_two : Not (2 < seen.size) := by simp [seen, stamp, redact, users, Functor.map]
```

How the clause crosses the generic calls, in the design:

- A protocol is a structure in the logic and an impl is a value of it, as a Lean class and instance. The lowering already picks one `Instance` per instantiation (`vyrn_lower::lower`), so the model of `main` calls `stamp Array instMappableArray (redact Array instMappableArray users) 7`, not a generic symbol [judgement].
- A function in the logic fragment (section 3) is a definition, and a definition of the same module is transparent: `auto` unfolds a non-recursive one, as Lean's `simp [stamp, redact]` does. `instMappableArray.map` unfolds to `Array.map`, whose result clause is a theorem of `std/arrays` with the `simp` attribute. The goal becomes `2 < users.length`, with `users.length == 2` from the literal, and the kernel checks the refutation [judgement].
- Across a module boundary a function is opaque except for its clauses. That keeps decision 598's rule (an exported function's contract is its clauses, held by `laws.lock`): a caller in another module never depends on a body. A generic exported function that wants its callers to know a length states it, and a protocol may state a law that every impl proves (Lean's `LawfulFunctor`); that is a later step, after stage 5 [judgement].
- A `let` of a value type is a proof obligation, never a silent check. The checked spelling is the constructor, `Index<seen>(n)` or `Index<seen>?(n)`, which today is refused ("`Index` depends on a value and has no constructor") [verified]; stage 4 gives value types the constructor every other refinement type has (decision 41).

#### B7: a key proven present in a map (stage 5)

The coordinator's program, `C:/t/proofdesign/dir2.vyrn`, reads a map through `Option` because no type can say a key is present. Both spellings of such a type are refused today [verified on `N:/wt-h12`]: `type Key<m: Map<K, V>> = K where m.has(value)` gives "unknown type `K`", and with `K` fixed to `Int64` it gives "refinement predicate for `Key` may call only a `-> Bool` function of its own module, passing its binds". `Map.has` is a bodiless `intrinsic fn` in `std/map` with no clause, and `Map`'s `Mappable` impl in `std/arrays` states no clause [verified, read].

The design's program:

```vyrn
type Key<m: Map<K, V>> = K where m.has(value)

fn ageOf(rows: Map<Int64, Seen>, k: Key<rows>) -> Int64 {
    return rows.get(k).age
}

fn main() -> Int64 {
    let users: Map<Int64, User> = [
        17: User { name: "ada", age: 31, password: "x1" },
        42: User { name: "bob", age: 45, password: "x2" },
    ]
    let seen = stamp(redact(users), 7)
    print(ageOf(seen, 42))
    if seen.has(99) {
        print(ageOf(seen, 99))
    }
    let mut more = seen.copy()
    more[5] = Seen { name: "cy", age: 22, seenBy: 7 }
    print(ageOf(more, 5))
    return 0
}
```

Required verdicts: each `ageOf` call proves its key and emits no check; `print(ageOf(seen, 99))` outside the `if` is refused, "the value type of `k` needs `seen.has(99)`, and the keys of `seen` are 17 and 42". What each part needs:

- A value type's base may be a type parameter its argument fixes: `K` and `V` in `Key<m: Map<K, V>>` are fixed by the argument's type, as `T` already is in `Index<xs: Array<T>>`.
- A value type's rule may call a logic-fragment predicate of any module. The rule is a proposition, never run: a value type is a proof obligation (B6). The rule "may call only a `-> Bool` function of its own module" stays for a checked refinement type, whose predicate runs.
- `std/logic` models `Map<K, V>` as a list of key and value pairs with distinct keys, in insertion order, and `has`, `get`, the store `m[k] = v` and `remove` as definitions over it. The `has` postulate becomes a definition the model gate holds the emitter to.
- `rows.get(k)` with `k: Key<self>` answers `V`, no `Option`. It is a new `std/map` function whose parameter is the value type; `rows[k]` keeps its `Option`.
- Membership comes from three places, each a theorem the simp set holds: the `true` side of a branch on `m.has(k)` (the vcgen adds the guard as a hypothesis); a store, `hasStore: (m[k] = v).has(k)`; and a map over values, which keeps the key set. That last one is a result clause the `Map` impl of `Mappable` must state and prove over its loop: `fn map<A, B>(self: Map<K, A>, f: fn(A) -> B) -> Map<K, B> where sameKeys(value, self)`, with `sameKeys(a, b)` defined as `forall k: K, a.has(k) == b.has(k)`. Through `redact` and `stamp` the clause reaches `main` by unfolding, as B6's length does.

```lean
def ageOf (rows : HashMap Int Seen) (k : Int) (h : k in rows) : Int := rows[k].age

def stampMap (rows : HashMap Int Pub) (b : Int) : HashMap Int Seen :=
  rows.map (fun _ p => <p.name, p.age, b>)

def ageOrZero (rows : HashMap Int Seen) (k : Int) : Int :=        -- from a branch
  if h : k in rows then ageOf rows k h else 0

def afterInsert (rows : HashMap Int Seen) (k : Int) (s : Seen) : Int :=   -- from an insert
  ageOf (rows.insert k s) k HashMap.mem_insert_self

def throughMap (rows : HashMap Int Pub) (k : Int) (h : k in rows) : Int := -- through a map
  ageOf (stampMap rows 7) k (by simpa [stampMap] using h)

def users : HashMap Int Pub := (empty.insert 17 <"ada", 31>).insert 42 <"bob", 45>
def bobAge : Int := ageOf (stampMap users 7) 42 (by simp [stampMap, users])
```

This passes `lean` 4.36.0 [verified, `C:/vyrnrun/design-proofs-key.lean`]. Lean's `Std.HashMap` states the key-set lemma for `map` in its library (`simp` found it); Vyrn states it as the impl's clause. The Lean column uses `HashMap.map` directly: `HashMap` is no `Functor`, because its `map` passes the key.

## 2. The logic kernel re-checks every proof

### What it trusts

The trusted base is four things, and the design keeps each small and in one home [judgement]:

1. `vyrn-logic`, the logic kernel: type inference, definitional equality (beta, delta, zeta, iota, projection, eta, structure eta, proof irrelevance, `Nat` literal arithmetic), inductive declarations and their recursors, quotients. Target: at most 5,000 lines of Rust, pinned by a census in `compiler/vyrn-cli/tests/`. Lean's own Lean-side elaborator is far larger (`Lean/Elab` 77,465 lines and `Lean/Meta` 103,555 lines in 4.36 [verified, counted]); that code is untrusted in Lean too.
2. The model: `vyrn-lower/src/model.rs`, one function per `core::St` variant (`Let`, `Store`, `Drop`, `Row`, `If`, `Loop`, `Block`, `Break`, `Continue`, `Return`, `Switch`, `Do`, `Trap`, `Check`) that writes the body's meaning as a logic term (section 3). Target: at most 1,500 lines.
3. `std/logic`'s definitions of the run-time types and operations (`Int64` and its wrapping operations, `Array`, `String` as bytes, the traps). Their theorems are checked; their definitions are trusted to match what the emitter emits.
4. The axioms: `propext`, `Quot.sound`, `Classical.choice`, and each bodiless `intrinsic fn` whose clause is a postulate. `vyrn why --postulates` and `tests/pins/postulates.tsv` already list and count the latter [verified, read decision 563]; the pin keeps shrinking as `std/logic` gives a builtin a definition (for example `push` as `List.concat`), which turns its clause into a theorem.

The emitter is outside the base: the model is the specification the emitter must meet, witnessed by the model gate (stage 2), as the check oracle witnesses elision today. A verified emitter (CakeML, CompCert) is out of scope (section 7).

### The existing kernel is a precondition, not a part

"The kernel" in `docs/compiler.md` (the linear, effect and typed judgments, `vyrn-lower/src/kernel.rs`, `effects.rs`, `typed.rs`) keeps its name and its job. The new crate is "the logic kernel" everywhere, to keep one word for one thing. The ownership kernel is what makes the model small: it refuses a write under an alias, an escaping borrow and a second consume (`docs/memory.md`, "What the compiler refuses") [verified, read], so a core body never observes aliasing, and a value-passing model is faithful without separation logic. The effect judgment decides which bodies enter the logic fragment.

### The existing provers become automation

Every existing prover becomes an untrusted search whose output the logic kernel checks. None of them stays trusted [judgement]:

- The linear search (`facts::Prover`, `elide::Walk`) keeps finding certificates. A `facts::Cert` becomes a term by reflection: `std/logic` defines `Lin`, `Cert` and `Cert.check : Cert -> Goal -> Bool` in Vyrn, and proves once `check_sound : check c g = true -> eval g`. A proved row's proof is `check_sound c g rfl`; the kernel evaluates `check` on literals. This is how Lean's `bv_decide` checks LRAT certificates and how `decide` works. It replaces `facts::Cert::verify` (about 80 lines of Rust) with a checked function. Lean's `omega` is the model for the search's place: 3,405 lines of Lean that produce proof terms [verified, counted].
- The premises the walk derived (joins, Houdini's loop-head facts, record facts, `fits`) become candidate invariants. The vcgen states each as a loop invariant and proves it inductive, so a wrong Houdini round is a rejected proof, not an unsound elision.
- `fact_flow` (opaque atoms, `==>`, `sorted`, `strict`, `payload`, `prefix`, `update`) is replaced at stage 5: `sorted` and `perm` get their Vyrn bodies as logic definitions, `order::Known`'s three rules become three theorems of `std/sorting`, and the clause-only intrinsics of `std/option` become definitions. `fact_flow.rs` (2,072 lines) and the special cases in `vyrn-frontend/src/order.rs` (406 lines) leave [verified line counts; the deletion is a judgement].
- `canon` (2,108 lines) decides relation identity, not proofs. It stays, and may serve `decide` on Boolean structure.

## 3. Run-time values are modeled; specifications read mathematical integers

### Two layers

- The logic fragment: a function whose effect set holds at most `alloc` and `trap`, with no loop, and whose recursion is structural on a union or states a measure (`decreases` on a `fn`, stage 3), is a logic definition. Its body translates directly: `match` is the recursor, a record is a structure, `.copy()` is the identity, ownership modes vanish. `rev`, `append`, `oddSum`, `sorted` and `redact` are of this kind. This is Liquid Haskell's reflection, F*'s total functions, Verus's `spec fn` and Dafny's `function`, decided by the effect judgment instead of a keyword.
- The program layer: every other body has a model in a monad, and a theorem about it is a Hoare triple.

### The model is a functional translation, and the vcgen is a tactic

Choice: translate each core body into a pure functional term in a state-and-failure monad, as Aeneas does for safe Rust, and prove triples over it with a weakest-precondition tactic, as Lean's Std.Do `mvcgen` does. Not a trusted VC generator as in Dafny and Verus [judgement]. The reasons:

- Ownership already gives the no-aliasing guarantee Aeneas needs for a functional translation, so the model has no heap and no separation logic.
- A `modify` parameter is an in-out value: the model of `fn f(xs: modify Array<T>) -> R` is `Array T -> Run (R x Array T)`. `old(e)` in a result clause is the input component, so the existing clause grammar maps to the triple's postcondition unchanged.
- A promise (`let` clause, `core::check::Promise`) is an invariant on the binding; re-proving it at each write (decision 52) is the obligation the vcgen emits after each `Store`. A loop clause (`check::Invariant`) and `decreases` (`Raises::Measure`) are the triple's invariant and variant. A parameter clause is the precondition, a result clause (`check::Ensures`) the postcondition. Every existing clause has a home; no new clause form is needed for programs.
- A tactic vcgen is untrusted: a bug in it fails to prove, never proves wrongly. A trusted VC generator would add its own thousands of lines to the base. Std.Do's Lean sources are 5,925 lines plus 5,084 of tactic elaboration [verified, counted], all outside Lean's kernel.

```text
inductive Outcome (a : Type) | ok : a -> Outcome a | trap : Trap -> Outcome a | out : Outcome a
def Run (a : Type) := State -> Nat -> Outcome (a x State)      -- the Nat is fuel
def Run.loop (guard : Run Bool) (body : Run Unit) : Run Unit    -- by recursion on fuel
def Triple (pre : State -> Prop) (r : Run a) (post : a -> State -> Prop) : Prop :=
  forall s fuel, pre s -> match r s fuel with
    | ok (v, s') => post v s' | trap _ => False | out => True    -- partial correctness
```

`State` holds the body's locals as a record (only the names the body writes). A total-correctness triple adds the existence of enough fuel, which a `decreases` measure proves. Fuel keeps the logic free of a fixpoint axiom; `out` never reaches the emitter, because it is a proof device only [judgement].

### Integers

- `Int64` in the logic is a structure over `Int` with the range `-2^63 <= v < 2^63`, and `+`, `-`, `*` wrap by `Int.emod`, as the language states ("Integer arithmetic wraps at the type's width") [verified, read `docs/language.md`, Numbers]. `/` and `%` by zero, an index out of range, `panic` and a kept `Check` row are `trap`.
- A clause reads integers as `Int`, as it already does ("A clause states a fact of mathematical integers", `docs/language.md`) [verified, read]. Each `Int64` name in a clause is coerced by `toInt`. The lemma `toInt (a + b) = toInt a + toInt b` holds under `fits(a + b)`, so overflow appears as a side goal exactly where a proof reads a sum, as `elide::Walk::fits` does today. The `bounds` tactic (interval arithmetic over the hypotheses) closes the usual side goal, as in B1.
- `Nat` and `Int` are logic-only types in `std/logic`. "There is no unsized `Int`" stays true of run-time code: a run-time body that holds a `Nat` or `Int` value is refused (section 5).
- A clause with a product of two values (`value == n * n`) is accepted. Proved, it costs nothing. Kept as a check outside a `proved` module, it computes the product exactly and fails where a side leaves `Int64`, as `direct::clause_sum` does for sums [judgement].

### Ghost code

Lean has no ghost code; it has proofs and definitions that the compiler erases. Vyrn follows: a theorem, a `proof` block and a logic-only function are the only ghost code. No ghost `let` and no ghost field: a loop invariant that needs a past value names it with `old(e)` or a `let` before the loop. This keeps the 2026-11-25 decision's intent (no second sublanguage) while reversing its letter on the `proof` block [judgement].

## 4. A developer writes theorems, clauses and proof blocks

### Syntax

- `theorem name<T>(params) where P { tactics }`: a statement and its proof. It extends today's lemma (`-> Unit where P`, `docs/language.md`, Proofs), and a lemma stays the spelling for a statement proved by `auto`.
- A clause is a proposition: comparisons, `&&`, `||`, `!`, `==>`, calls of logic-fragment functions, `old(e)`, `==` as `Eq` on non-integers, and the bounded quantifiers `all(k in a..b, P)` and `any(k in a..b, P)`, plus `forall x: T, P` and `exists x: T, P` in a theorem.
- `fn ... { body } proof { case name => tactics }`: closes the obligations `auto` left, by name. The names are stable and in source order: `pre(callee)`, `loop.entry`, `loop.keeps`, `loop.ends`, `result`, `index`, `fits`, `promise(x)`; a second loop is `loop2`.
- Tactics: `intro`, `exact e`, `apply`, `rw [h]`, `simp [lemmas]`, `induction x { Variant(..), ih => .. }`, `cases`, `omega` (the linear search with a certificate), `ring` (commutative ring normalization by reflection), `bounds`, `decide`, `calc { a == b by t; _ <= c by t }`, `vcgen`, `auto [lemmas]` (vcgen, simp, omega, bounds), and `all_goals`. Tactics are written in Rust; user-defined tactics are out of scope (section 7).

### A failed proof

- A goal no tactic closes is a diagnostic at the clause or the `case`, with the goal printed in Vyrn syntax: hypotheses, then the target, as Lean's infoview shows it. Example for `countbad.vyrn` under stage 4: "the result clause of `countUp`, `value == 2 * n`, is false: at the return s == 3 * n and n may be 1", with the counterexample from the linear search's dead-end state.
- In a module the manifest names in `proved`, an unclosed obligation is a refusal. Elsewhere, until the decision below, it is a run-time check as today, and `vyrn why --cost` lists it.

### The editor and `vyrn why`

- `vyrn-lsp` adds the request `vyrn/goals` (document, position) answering the goals before and after the tactic under the cursor, the counterpart of Lean's `$/lean/plainGoal`. The server already has custom requests (`vyrn/costRows`, `vyrn/costLenses`) [verified, read `vyrn-lsp/src/main.rs`], so this is one more handler. `editor/vscode` shows them in a side panel, and hover on a `case` shows its goal.
- `vyrn why --goals` prints each function's obligations with their names and status (closed by `auto`, by a proof, kept as a check, refused). `vyrn why --axioms <name>` prints what a theorem rests on, as Lean's `#print axioms`, and extends `--postulates`. `--proofs` keeps its traced walk and gains the term size.
- The judgment memo (`movecheck::Judgments`) keys a body's proof by the body, its clauses and the clauses of what it unfolds, so a keystroke re-checks one body.

## 5. Proofs and logic-only code emit no wasm

- Erasure by type, as Lean's compiler erases `Prop` and types, and as Idris 2's quantity 0 does. A theorem, a `proof` block, a term of sort `Prop` and a value of a logic-only type (`Nat`, `Int`, a structure in `std/logic`) are erased. The loader keeps them in the `Program`; the lowering's worklist never reaches them, because no run-time body calls them.
- The typed judgment refuses a run-time body that reads an erased value: "`k` is a `Nat`, which exists only in proofs". This is the QTT check, stated once in `typed.rs`.
- A logic-fragment function that a run-time body also calls (`rev`) is compiled as today; its logic definition is a second reading of the same core body, not a second body.
- The licence: for every program with no proof, `VYRN_WASM_MANIFEST=check` stays green at every stage, and the corpus diff is empty. For every root under a new `tests/proofs/`, an erasure pin holds the wasm hash equal to the same root with its theorems and `proof` blocks deleted, except where a proof removed a check row, which the pin names.

## 6. Eight stages, smallest first

### The hard part

The model: a translation of the named core into logic terms that is small enough to trust, faithful to what the emitter emits (wrapping, traps, the order of evaluation, `modify` write-back, `Switch` over unions, `Break` and `Continue`), and shaped so that `auto` closes the goals the linear search closes today. The kernel and the elaborator are known engineering with Lean as the reference; the model is the part only Vyrn has [judgement].

The toy: `Int64` and `Bool` locals, `Let`, `Store` to a name, `If`, `Loop` with `Break`, `Return`, `Check`, and the four wrapping operations. Solved when `countUp` with the invariant `s == 2 * i && i <= n` (refused today, `countinv.vyrn`) is proved through the logic kernel, and `countbad.vyrn` is refused with its counterexample.

### The stages

Sizes are lines added or deleted; times are one Opus track working alone [judgement].

| Stage | What lands | Deletes or replaces | Licence | Size | Time |
|---|---|---|---|---|---|
| 1. Logic kernel | crate `vyrn-logic`: `Env::add`, inductive families, `Quot`, `Nat` literals; a reader of Lean's export format | nothing | a kernel suite: Lean's `Init` exported by `LeanExport` is accepted whole, and a refusal corpus of ill-typed terms (one per `KernelError` row) is rejected; no compiler output moves (wasm manifest, corpus diff) | +4,500 Rust | 2 weeks |
| 2. Model toy | `model.rs` for the toy fragment; `std/logic` with `Int64`, `Run`, `Triple`; reflected `Cert.check` and `check_sound` | `facts::Cert::verify` becomes a kernel check for rows in the toy fragment | check oracle (`scripts/check-elision.sh`) unchanged; the model gate: each toy function evaluated in the kernel equals its wasm run on sampled inputs; `check-speed.sh` with the kernel's cost stated | +1,500 Rust, +800 Vyrn, -80 | 2 weeks |
| 3. Theorems | grammar: `theorem`, `proof`, tactic blocks; elaborator with metavariables and unification; tactics `intro exact apply rw simp induction cases omega decide`; logic fragment of pure functions; `Nat`, `Int`, `List` in `std/logic` | lifts the 2026-11-25 rule; decision 48 rewritten | `syntaxgate` re-pinned with each moved row named; diagnostics pin; LSP suite; B1 (logic form) and B2 check; wasm manifest unchanged | +6,000 Rust, +2,000 Vyrn | 4 weeks, 3 PRs |
| 4. Programs | the whole core in the model; `vcgen`, `ring`, `bounds`, `calc`, `auto`; quantifiers in clauses; products in clauses; obligation names; value-type constructors | the "only a literal factor" refusal; Houdini's facts become checked candidates | refusal corpus: each moved sentence listed; `fnverdicts`, `whyproofs`, `verdicts`, `given` green or each `KNOWN` named; B1 loop form, B4, B5, B6 check; `countbad.vyrn` refused | +3,500 Rust, +2,000 Vyrn | 4 weeks, 2 PRs |
| 5. Facts as theorems | `sorted`, `strict`, `perm` as definitions; `order::Known` rules as theorems; `std/option` clause intrinsics as definitions; the `Map` model, `Map.get` over `Key<m>`, the `sameKeys` clause on `Map`'s `Mappable` impl | `fact_flow.rs` and the order special cases | the refusal corpus: every refused program stays refused, same line, each moved sentence named; `given`; `postulates.tsv` shrinks; B3 checks | -2,500 Rust, +1,500 Vyrn | 3 weeks |
| 6. Editor | `vyrn/goals`, the goal panel, `vyrn why --goals` and `--axioms` | nothing | LSP suite; `node --test` for `editor/vscode`; site tests for diagnostic positions | +800 | 1 week |
| 7. Elision through the logic | every proved check row in every body carries a kernel-checked term; the walk is search only; `verdict::trap_free` is a theorem | the walk and `facts` leave the trusted base | check oracle; wasm manifest unchanged (no verdict moves; a row the kernel rejects is a prover defect, counted, fixed before merge); `check-speed.sh` and `compiler_scaling` with the kernel's cost and an `Allocs-Budget` line if it needs one | +1,000 | 3 weeks |
| 8. Export gate | write every theorem of `std/` and `tests/proofs/` in Lean's export format; CI re-checks it with an independent checker | nothing | the new CI job is green | +500 | 1 week |

Total: about 17,000 lines of Rust and 6,000 of Vyrn added, 2,600 deleted, about five months of track time. The program grows, which AGENTS.md asks a change to justify: the user's decision adds a capability no deletion provides, and stages 5 and 7 take the existing provers out of the trusted base [judgement].

### What the run-time check becomes

Two spellings stay, and each says what it is:

- A `where` clause is a proof obligation. In a module named in `proved`, an obligation that nothing closes is refused. Outside `proved`, it stays a run-time check through stage 7, as today, and `vyrn why --goals` lists it.
- A constructor call is the checked cut: `Port(n)` traps, `Port?(n)` answers `None`. Stage 4 gives value types such as `Index<seen>` the same constructors. So a program that wants a check spells it at the value, not at the clause.

The end state, after stage 7 and once `auto` closes the corpus, is the coordinator's rule: a clause is proved or refused everywhere, the constructor is the only check, and the `proved` key is deleted. That is decision 3 below.

## 7. Out of scope relative to Lean 4

- A library of Mathlib's size. `std/logic` holds what programs need: `Nat`, `Int`, `List`, `Option`, `Array`, `Map`, finite sums, `Perm`, orders, the `Int64` model. Algebra, analysis and topology are out.
- Metaprogramming: user-written tactics, macros over proofs, `syntax` and `elab` extension. The tactic set is fixed and written in Rust.
- Type classes beyond Vyrn's protocols: no instance search with outParams, no coercion classes, no default instances.
- Floats: `Float32` and `Float64` are opaque in the logic, with only the axioms IEEE-754 states for the operations the emitter uses; no theorem about rounding error.
- Effects beyond `alloc` and `trap` in theorems: I/O, `waits`, module state, `extern`, streams and regions have a model only as opaque operations; no theorem reads what a host returns.
- Nested inductives through `Array` (`Tree = Node(Array<Tree>)`): Lean translates them to mutual ones; Vyrn defers them until a program needs one.
- A verified emitter: the model is trusted to match `vyrn-codegen`, witnessed by the model gate, not proved.
- Lean's `grind`, `nlinarith` and `aesop`: `auto` is simp, omega, bounds and ring. `grind` closed B1 and B5 in Lean; Vyrn needs `ring` and `bounds` there instead.

## Sources

Lean 4: de Moura and Ullrich, "The Lean 4 Theorem Prover and Programming Language" (CADE 2021); Carneiro, "The Type Theory of Lean" (2019); the Lean 4.36 toolchain sources (`Lean/Elab`, `Lean/Meta`, `Std/Do`, `Std/Tactic/Do`, the `omega` frontend, `LeanExport`, `LeanChecker`), counted on this machine. Std.Do and `mvcgen`: the Lean 4 release notes and the `Std.Do` documentation. Independent Lean kernels: nanoda_lib, Lean4Lean. Program verification: Ho and Protzenko, "Aeneas: Rust Verification by Functional Translation" (ICFP 2022); Lattuada et al., "Verus" (OOPSLA 2023); Leino, Dafny; Swamy et al., F* and Low*; Vazou et al., refinement reflection in Liquid Haskell; Brady, "Idris 2: Quantitative Type Theory in Practice" (ECOOP 2021). Vyrn: `docs/decisions.md` (lines on refinement types, clauses, promises, invariants, measures, the prover's certificate, opaque atoms, laws), `docs/compiler.md` (the kernel, elision), `docs/memory.md` (refusals), `docs/language.md` (Numbers, Refinement types, Proofs).

## Decisions for the user

1. The foundation is Lean 4's type theory, with the export gate as the proof of parity. Alternative: HOL, a smaller kernel without dependent types. Recommendation: Lean's theory.
2. Dependent types stay in the logic: theorems, logic-only functions and value types. Run-time code gains no new dependent types beyond today's value types. Recommendation: yes; it keeps the ownership kernel and the emitter unchanged.
3. The end state for unproved clauses: every `where` clause is proved or refused in every module, the `proved` key is deleted, and a run-time check is spelled only by a constructor (`T(x)`, `T?(x)`). Until then, outside `proved`, an unproved clause stays a check. Recommendation: yes, switched on per stage as `auto` closes the corpus, with the count of kept clause checks reported at each stage.
