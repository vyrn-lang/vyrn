/-
The logic's definitions of Vyrn's run-time toy fragment, and the theorems the
compiler applies. Lean elaborates this file; `leanexport` writes
`logic.ndjson`, which `vyrn-logic` re-checks before the compiler uses it.

Locals are numbered; an environment maps each to an `Int64`. A `Bool` local
holds 0 or 1, as the emitter stores it. A clause reads `Int`: a `Lin` is a
linear sum over the locals' values.
-/
namespace Vyrn

/-- An `Int64`: an integer in `[-2^63, 2^63)`. -/
structure Int64 where
  val : Int
  lo : -9223372036854775808 <= val
  hi : val < 9223372036854775808

namespace Int64

/-- The integer `x` wrapped into `Int64`, as `+`, `-` and `*` wrap. -/
def wrap (x : Int) : Int64 :=
  ⟨(x + 9223372036854775808) % 18446744073709551616 - 9223372036854775808,
    by
      have h := Int.sub_le_sub_right (Int.emod_nonneg (x + 9223372036854775808)
        (by decide : Ne (18446744073709551616 : Int) 0)) 9223372036854775808
      rwa [Int.zero_sub] at h,
    by
      have h := Int.sub_lt_sub_right (Int.emod_lt_of_pos (x + 9223372036854775808)
        (by decide : (0 : Int) < 18446744073709551616)) 9223372036854775808
      have e : (18446744073709551616 : Int) - 9223372036854775808 = 9223372036854775808 := by
        decide
      rwa [e] at h⟩

theorem wrap_val {x : Int} (h1 : -9223372036854775808 <= x) (h2 : x <= 9223372036854775807) :
    (wrap x).val = x := by
  simp only [wrap]; omega

def add (a b : Int64) : Int64 := wrap (a.val + b.val)
def sub (a b : Int64) : Int64 := wrap (a.val - b.val)
def mul (a b : Int64) : Int64 := wrap (a.val * b.val)
def neg (a : Int64) : Int64 := wrap (-a.val)
def ofBool (b : Bool) : Int64 := wrap (cond b 1 0)
def truth (a : Int64) : Bool := !decide (a.val = 0)

theorem truth_ofBool (b : Bool) : (ofBool b).truth = b := by
  cases b <;> decide

end Int64

/-- The locals of one body, by number. -/
abbrev Env := Nat -> Int64

def Env.set (rho : Env) (x : Nat) (v : Int64) : Env := fun y => cond (Nat.beq y x) v (rho y)
def Env.vals (rho : Env) : Nat -> Int := fun k => (rho k).val
def Env.zero : Env := fun _ => Int64.wrap 0

/-- `c + sum ts[i] * x_i`, dense in the locals' numbers. -/
structure Lin where
  c : Int
  ts : List Int
  deriving DecidableEq

def dot (rho : Nat -> Int) : Nat -> List Int -> Int
  | _, [] => 0
  | i, k :: r => k * rho i + dot rho (i + 1) r

def Lin.eval (rho : Nat -> Int) (l : Lin) : Int := l.c + dot rho 0 l.ts

def zipAdd : List Int -> List Int -> List Int
  | [], b => b
  | a :: r, [] => a :: r
  | x :: a, y :: b => (x + y) :: zipAdd a b

def Lin.add (a b : Lin) : Lin := ⟨a.c + b.c, zipAdd a.ts b.ts⟩
def Lin.scale (k : Int) (a : Lin) : Lin := ⟨k * a.c, a.ts.map (fun x => k * x)⟩
def Lin.const (c : Int) : Lin := ⟨c, []⟩

/-- The value of local `x`. -/
def Lin.var (x : Nat) : Lin := ⟨0, (List.replicate x 0) ++ [1]⟩

theorem dot_zipAdd (rho : Nat -> Int) : forall (i : Nat) (a b : List Int),
    dot rho i (zipAdd a b) = dot rho i a + dot rho i b
  | _, [], b => by simp [zipAdd, dot]
  | _, _ :: _, [] => by simp [zipAdd, dot]
  | i, x :: a, y :: b => by
    simp only [zipAdd, dot, dot_zipAdd rho (i + 1) a b]; rw [Int.add_mul]; omega

theorem dot_scale (rho : Nat -> Int) (k : Int) : forall (i : Nat) (a : List Int),
    dot rho i (a.map (fun x => k * x)) = k * dot rho i a
  | _, [] => by simp [dot]
  | i, x :: a => by
    simp only [List.map, dot, dot_scale rho k (i + 1) a]; rw [Int.mul_add, Int.mul_assoc]

theorem dot_zeros (rho : Nat -> Int) : forall (i : Nat) (a : List Int),
    a.all (fun k => decide (k = 0)) = true -> dot rho i a = 0
  | _, [], _ => rfl
  | i, x :: a, h => by
    simp only [List.all_cons, Bool.and_eq_true, decide_eq_true_eq] at h
    simp [dot, h.1, dot_zeros rho (i + 1) a h.2]

theorem dot_replicate (rho : Nat -> Int) : forall (n i : Nat),
    dot rho i (List.replicate n 0 ++ [1]) = rho (i + n)
  | 0, i => by simp [dot]
  | n + 1, i => by
    simp only [List.replicate_succ, List.cons_append, dot, dot_replicate rho n (i + 1)]
    simp [Nat.add_assoc, Nat.add_comm 1 n]

theorem Lin.eval_add (rho : Nat -> Int) (a b : Lin) : (a.add b).eval rho = a.eval rho + b.eval rho := by
  simp only [Lin.eval, Lin.add, dot_zipAdd]; omega

theorem Lin.eval_scale (rho : Nat -> Int) (k : Int) (a : Lin) :
    (a.scale k).eval rho = k * a.eval rho := by
  simp only [Lin.eval, Lin.scale, dot_scale]; rw [Int.mul_add]

theorem Lin.eval_var (rho : Nat -> Int) (x : Nat) : (Lin.var x).eval rho = rho x := by
  simp [Lin.eval, Lin.var, dot_replicate]

theorem Lin.eval_const (rho : Nat -> Int) (c : Int) : (Lin.const c).eval rho = c := by
  simp [Lin.eval, Lin.const, dot]

/-! Certificates: the reflected `facts::Cert`. -/

/-- Why `0 <= goal` follows from `0 <= h` for its premises `h`: `goal` minus
`sum k * h` is a constant `>= 0` (`sum`), or every coefficient divides by `d`
and `inner` proves the divided goal with its constant floored (`scaled`). -/
inductive Cert where
  | sum (uses : List (Prod Int Lin))
  | scaled (d : Int) (inner : Cert)

def residual (g : Lin) : List (Prod Int Lin) -> Lin
  | [] => g
  | (k, u) :: r => residual (g.add (u.scale (-k))) r

def Cert.hyps : Cert -> List Lin
  | .sum uses => uses.map Prod.snd
  | .scaled _ inner => inner.hyps

def Cert.check : Cert -> Lin -> Bool
  | .sum uses, g =>
    uses.all (fun p => decide (0 <= p.1)) && (residual g uses).ts.all (fun k => decide (k = 0))
      && decide (0 <= (residual g uses).c)
  | .scaled d inner, g =>
    decide (0 < d) && g.ts.all (fun k => decide (k % d = 0)) && inner.check ⟨g.c / d, g.ts.map (fun x => x / d)⟩

/-- Every valuation that makes each premise `>= 0` makes the goal `>= 0`. -/
def Valid (hyps : List Lin) (g : Lin) : Prop :=
  forall rho : Nat -> Int, (∀ h ∈ hyps, 0 <= h.eval rho) -> 0 <= g.eval rho

theorem residual_eval (rho : Nat -> Int) : forall (g : Lin) (uses : List (Prod Int Lin)),
    (∀ p ∈ uses, 0 <= p.1 /\ 0 <= p.2.eval rho) -> (residual g uses).eval rho <= g.eval rho
  | g, [], _ => Int.le_refl _
  | g, (k, u) :: r, h => by
    have hk := h (k, u) (List.mem_cons_self ..)
    have ih := residual_eval rho (g.add (u.scale (-k))) r (fun p hp => h p (List.mem_cons_of_mem _ hp))
    simp only [residual]
    rw [Lin.eval_add, Lin.eval_scale] at ih
    have : 0 <= k * u.eval rho := Int.mul_nonneg hk.1 hk.2
    rw [Int.neg_mul] at ih; omega

theorem dot_div (rho : Nat -> Int) (d : Int) : forall (i : Nat) (a : List Int),
    a.all (fun k => decide (k % d = 0)) = true -> dot rho i a = d * dot rho i (a.map (fun x => x / d))
  | _, [], _ => by simp [dot]
  | i, x :: a, h => by
    simp only [List.all_cons, Bool.and_eq_true, decide_eq_true_eq] at h
    simp only [List.map, dot, dot_div rho d (i + 1) a h.2]
    rw [Int.mul_add, <- Int.mul_assoc, Int.mul_ediv_cancel' (Int.dvd_of_emod_eq_zero h.1)]

theorem check_sound : forall (c : Cert) (g : Lin), c.check g = true -> Valid c.hyps g
  | .sum uses, g, h, rho, hh => by
    simp only [Cert.check, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq] at h
    have hr := residual_eval rho g uses (fun p hp =>
      ⟨h.1.1 p hp, hh p.2 (by simp only [Cert.hyps, List.mem_map]; exact ⟨p, hp, rfl⟩)⟩)
    have hz : dot rho 0 (residual g uses).ts = 0 := dot_zeros rho 0 _ (List.all_eq_true.2 (fun x hx => decide_eq_true (h.1.2 x hx)))
    simp only [Lin.eval, hz] at hr |-; omega
  | .scaled d inner, g, h, rho, hh => by
    simp only [Cert.check, Bool.and_eq_true, decide_eq_true_eq] at h
    have hi := check_sound inner _ h.2 rho hh
    simp only [Lin.eval] at hi |-
    rw [dot_div rho d 0 g.ts h.1.2]
    have h1 : d * (g.c / d) <= g.c := Int.mul_ediv_self_le (Int.ne_of_gt h.1.1)
    have h2 : 0 <= d * (g.c / d + dot rho 0 (g.ts.map (fun x => x / d))) := Int.mul_nonneg (Int.le_of_lt h.1.1) hi
    rw [Int.mul_add] at h2; omega

/-! The toy fragment: expressions, statements and their run in a state-and-failure monad. -/

/-- An expression over the locals. A comparison or a Boolean operator yields 0 or 1. -/
inductive Ex where
  | var (k : Nat)
  | lit (v : Int)
  | add (a b : Ex)
  | sub (a b : Ex)
  | mul (a b : Ex)
  | neg (a : Ex)
  | lt (a b : Ex)
  | le (a b : Ex)
  | eq (a b : Ex)
  | ne (a b : Ex)
  | and (a b : Ex)
  | or (a b : Ex)
  | not (a : Ex)

def Ex.eval (rho : Env) : Ex -> Int64
  | .var k => rho k
  | .lit v => Int64.wrap v
  | .add a b => (a.eval rho).add (b.eval rho)
  | .sub a b => (a.eval rho).sub (b.eval rho)
  | .mul a b => (a.eval rho).mul (b.eval rho)
  | .neg a => (a.eval rho).neg
  | .lt a b => Int64.ofBool (decide ((a.eval rho).val < (b.eval rho).val))
  | .le a b => Int64.ofBool (decide ((a.eval rho).val <= (b.eval rho).val))
  | .eq a b => Int64.ofBool (decide ((a.eval rho).val = (b.eval rho).val))
  | .ne a b => Int64.ofBool (decide (Ne (a.eval rho).val (b.eval rho).val))
  | .and a b => Int64.ofBool ((a.eval rho).truth && (b.eval rho).truth)
  | .or a b => Int64.ofBool ((a.eval rho).truth || (b.eval rho).truth)
  | .not a => Int64.ofBool (!(a.eval rho).truth)

/-- A statement of the toy fragment. A `check` holds when each `Lin` is
`>= 0` over the locals' integer values; a loop carries its invariant, which
only proofs read. -/
inductive Stmt where
  | skip
  | set (x : Nat) (e : Ex)
  | seq (a b : Stmt)
  | ite (c : Ex) (a b : Stmt)
  | loop (inv : List Lin) (body : Stmt)
  | brk
  | cont
  | ret (e : Ex)
  | check (c : List Lin)
  | trap

inductive Trap where
  | check
  | panic

/-- How a run ends: a value, a trap, or out of fuel. Fuel is a proof device;
no emitted code runs out of it. -/
inductive Outcome (A : Type) where
  | ok (v : A)
  | trap (t : Trap)
  | out

/-- Where control goes after a statement. -/
inductive Ctl where
  | next
  | brk
  | cont
  | ret (v : Int64)

/-- A computation over the locals; the `Nat` is fuel. -/
abbrev Run (A : Type) := Env -> Nat -> Outcome (Prod A Env)

def holdsB (l : List Lin) (rho : Env) : Bool := l.all (fun a => decide (0 <= a.eval rho.vals))

/-- Runs `body` until it breaks or returns, one unit of fuel per turn. -/
def Run.loop (body : Run Ctl) : Run Ctl := fun s f => go f s
where
  go : Nat -> Env -> Outcome (Prod Ctl Env)
    | 0, _ => .out
    | f + 1, s =>
      match body s f with
      | .ok (.brk, s') => .ok (.next, s')
      | .ok (.ret v, s') => .ok (.ret v, s')
      | .ok (.next, s') => go f s'
      | .ok (.cont, s') => go f s'
      | .trap t => .trap t
      | .out => .out

def Stmt.run : Stmt -> Run Ctl
  | .skip, s, _ => .ok (.next, s)
  | .set x e, s, _ => .ok (.next, s.set x (e.eval s))
  | .seq a b, s, f =>
    match a.run s f with
    | .ok (.next, s') => b.run s' f
    | r => r
  | .ite c a b, s, f => cond (c.eval s).truth (a.run s f) (b.run s f)
  | .loop _ b, s, f => Run.loop b.run s f
  | .brk, s, _ => .ok (.brk, s)
  | .cont, s, _ => .ok (.cont, s)
  | .ret e, s, _ => .ok (.ret (e.eval s), s)
  | .check c, s, _ => cond (holdsB c s) (.ok (.next, s)) (.trap .check)
  | .trap, _, _ => .trap .panic

/-- A function's result: the value it returns, a trap, or out of fuel. -/
def exec (p : Stmt) (s : Env) (fuel : Nat) : Outcome Int :=
  match p.run s fuel with
  | .ok (.ret v, _) => .ok v.val
  | .ok _ => .trap .panic
  | .trap t => .trap t
  | .out => .out

/-- Partial correctness: from a state `pre` admits, `p` returns a value `post`
admits, never traps and never falls off its end; it may run out of fuel. -/
def Triple (pre : Env -> Prop) (p : Stmt) (post : Int64 -> Env -> Prop) : Prop :=
  forall s f, pre s ->
    match p.run s f with
    | .ok (.ret v, s') => post v s'
    | .ok _ => False
    | .trap _ => False
    | .out => True

/-- A run that returns a value `post` refutes disproves the triple. -/
theorem Triple.refute {pre : Env -> Prop} {p : Stmt} {post : Int64 -> Env -> Prop}
    (s : Env) (f : Nat) (v : Int64) (s' : Env) (hrun : p.run s f = .ok (.ret v, s'))
    (hpre : pre s) (hpost : Not (post v s')) : Not (Triple pre p post) := fun h => by
  have := h s f hpre; rw [hrun] at this; exact hpost this

/-! The verification conditions of the toy fragment, by weakest precondition. -/

/-- A formula over the locals' values. `tru x a b` reads local `x` as a Boolean. -/
inductive F where
  | tt
  | atom (l : Lin)
  | and (a b : F)
  | imp (h : Lin) (b : F)
  | tru (x : Nat) (a b : F)

def F.holds (rho : Env) : F -> Prop
  | .tt => True
  | .atom l => 0 <= l.eval rho.vals
  | .and a b => a.holds rho /\ b.holds rho
  | .imp h b => 0 <= h.eval rho.vals -> b.holds rho
  | .tru x a b => ((rho x).truth = true -> a.holds rho) /\ ((rho x).truth = false -> b.holds rho)

def F.ff : F := .atom (Lin.const (-1))

def F.all : List Lin -> F
  | [] => .tt
  | l :: r => .and (.atom l) (F.all r)

def F.imps : List Lin -> F -> F
  | [], b => b
  | l :: r, b => .imp l (F.imps r b)

/-- `l` with local `x` replaced by `e`. -/
def Lin.subst (l : Lin) (x : Nat) (e : Lin) : Lin :=
  (Lin.mk l.c (l.ts.set x 0)).add (e.scale (l.ts.getD x 0))

def F.subst (x : Nat) (e : Lin) : F -> Option F
  | .tt => some .tt
  | .atom l => some (.atom (l.subst x e))
  | .and a b => do some (.and (<- a.subst x e) (<- b.subst x e))
  | .imp h b => do some (.imp (h.subst x e) (<- b.subst x e))
  | .tru y a b => if y = x then none else do some (.tru y (<- a.subst x e) (<- b.subst x e))

def Ex.litOf : Ex -> Option Int
  | .lit v => some v
  | _ => none

theorem Ex.litOf_some {e : Ex} {v : Int} (h : e.litOf = some v) : e = .lit v := by
  cases e <;> simp_all [Ex.litOf]

/-- The linear form of an expression of `+`, `-`, negation and a literal factor. -/
def Ex.lin : Ex -> Option Lin
  | .var k => some (Lin.var k)
  | .lit v => some (Lin.const v)
  | .add a b => do some ((<- a.lin).add (<- b.lin))
  | .sub a b => do some ((<- a.lin).add ((<- b.lin).scale (-1)))
  | .neg a => do some ((<- a.lin).scale (-1))
  | .mul a b =>
    match a.litOf, b.litOf with
    | some v, _ => do some ((<- b.lin).scale v)
    | none, some v => do some ((<- a.lin).scale v)
    | none, none => none
  | _ => none

def range (l : Lin) : F :=
  .and (.atom (l.add (Lin.const 9223372036854775808)))
    (.atom ((l.scale (-1)).add (Lin.const 9223372036854775807)))

/-- Every intermediate value of `e` stays in `Int64`, so no operation wraps. -/
def Ex.fits : Ex -> F
  | .var _ => .tt
  | .lit v => range (Lin.const v)
  | .add a b => .and (.and a.fits b.fits) (match (Ex.add a b).lin with | some l => range l | none => F.ff)
  | .sub a b => .and (.and a.fits b.fits) (match (Ex.sub a b).lin with | some l => range l | none => F.ff)
  | .neg a => .and a.fits (match (Ex.neg a).lin with | some l => range l | none => F.ff)
  | .mul a b => .and (.and a.fits b.fits) (match (Ex.mul a b).lin with | some l => range l | none => F.ff)
  | _ => F.ff

/-- `q` with each `tru x` resolved by the comparison `0 <= t` (true) or `0 <= f`
(false), whose disjunction holds. `none` where a `Lin` reads `x`. -/
def F.resolve (x : Nat) (t f : Lin) : F -> Option F
  | .tt => some .tt
  | .atom l => if l.ts.getD x 0 = 0 then some (.atom l) else none
  | .and a b => do some (.and (<- a.resolve x t f) (<- b.resolve x t f))
  | .imp h b => if h.ts.getD x 0 = 0 then do some (.imp h (<- b.resolve x t f)) else none
  | .tru y a b =>
    if y = x then do some (.and (.imp t (<- a.resolve x t f)) (.imp f (<- b.resolve x t f)))
    else do some (.tru y (<- a.resolve x t f) (<- b.resolve x t f))

/-- What must hold before `set x c`, for a comparison `c`, for `q` to hold after. -/
def cmpF (x : Nat) : Ex -> F -> Option F
  | .lt a b, q => do
    let la <- a.lin; let lb <- b.lin
    some (.and (.and a.fits b.fits) (<- q.resolve x
      ((lb.add (la.scale (-1))).add (Lin.const (-1))) ((la.add (lb.scale (-1))))))
  | .le a b, q => do
    let la <- a.lin; let lb <- b.lin
    some (.and (.and a.fits b.fits) (<- q.resolve x
      (lb.add (la.scale (-1))) ((la.add (lb.scale (-1))).add (Lin.const (-1)))))
  | _, _ => none

/-- What must hold before `set x e` for `q` to hold after. -/
def setF (x : Nat) (e : Ex) (q : F) : Option F :=
  match e.lin with
  | some l => do some (.and e.fits (<- q.subst x l))
  | none => cmpF x e q

/-- What must hold after a statement, by where control goes. `ret` reads the
returned value as local `R` of `wp`. -/
structure Post where
  next : F
  brk : F
  cont : F
  ret : F

/-- The weakest precondition of `p` for `Q`, and the obligations of its loops,
each to hold in every state. `none` outside the fragment this calculus covers. -/
def wp (R : Nat) : Stmt -> Post -> Option (Prod F (List F))
  | .skip, Q => some (Q.next, [])
  | .set x e, Q => do some (<- setF x e Q.next, [])
  | .seq a b, Q => do
    let (qb, ob) <- wp R b Q
    let (qa, oa) <- wp R a { Q with next := qb }
    some (qa, oa ++ ob)
  | .ite (.var x) a b, Q => do
    let (qa, oa) <- wp R a Q
    let (qb, ob) <- wp R b Q
    some (.tru x qa qb, oa ++ ob)
  | .ite _ _ _, _ => none
  | .loop inv b, Q => do
    let (qb, ob) <- wp R b ⟨F.all inv, Q.next, F.all inv, Q.ret⟩
    some (F.all inv, F.imps inv qb :: ob)
  | .brk, Q => some (Q.brk, [])
  | .cont, Q => some (Q.cont, [])
  | .ret e, Q => do some (.and e.fits (<- Q.ret.subst R (<- e.lin)), [])
  | .check c, Q => some (.and (F.all c) Q.next, [])
  | .trap, _ => some (F.ff, [])

def Post.holds (R : Nat) (Q : Post) : Outcome (Prod Ctl Env) -> Prop
  | .ok (.next, s) => Q.next.holds s
  | .ok (.brk, s) => Q.brk.holds s
  | .ok (.cont, s) => Q.cont.holds s
  | .ok (.ret v, s) => Q.ret.holds (s.set R v)
  | .trap _ => False
  | .out => True

/-- The goals of a formula under premises `hs`: each premises and a goal. -/
def F.goals : F -> List Lin -> Option (List (Prod (List Lin) Lin))
  | .tt, _ => some []
  | .atom l, hs => some [(hs, l)]
  | .and a b, hs => do some ((<- a.goals hs) ++ (<- b.goals hs))
  | .imp h b, hs => b.goals (h :: hs)
  | .tru _ _ _, _ => none

def goalsAll : List F -> Option (List (Prod (List Lin) Lin))
  | [] => some []
  | f :: r => do some ((<- f.goals []) ++ (<- goalsAll r))

def memB (a : Lin) : List Lin -> Bool
  | [] => false
  | b :: r => decide (a = b) || memB a r

theorem memB_mem {a : Lin} : forall {l : List Lin}, memB a l = true -> a ∈ l
  | [], h => by simp [memB] at h
  | b :: r, h => by
    simp only [memB, Bool.or_eq_true, decide_eq_true_eq] at h
    cases h with
    | inl h => exact h ▸ List.mem_cons_self ..
    | inr h => exact List.mem_cons_of_mem _ (memB_mem h)

/-- Each goal has its certificate, whose premises are among the goal's. -/
def certsOk : List (Prod (List Lin) Lin) -> List Cert -> Bool
  | [], [] => true
  | (hs, g) :: r, c :: cs => c.check g && c.hyps.all (fun a => memB a hs) && certsOk r cs
  | _, _ => false

/-- The toy verifier: the conditions of `p` from `pre` to `post`, each closed by
its certificate. `post` reads the returned value as local `R`. -/
def Toy.check (R : Nat) (p : Stmt) (pre : List Lin) (post : F) (certs : List Cert) : Bool :=
  match wp R p ⟨F.ff, F.ff, F.ff, post⟩ with
  | some (q, os) =>
    match goalsAll (F.imps pre q :: os) with
    | some gs => certsOk gs certs
    | none => false
  | none => false

/-! Soundness of the toy verifier. -/

def upd (rho : Nat -> Int) (x : Nat) (w : Int) : Nat -> Int := fun y => if y = x then w else rho y

theorem dot_upd_lt (rho : Nat -> Int) (x : Nat) (w : Int) : forall (i : Nat) (ts : List Int),
    x < i -> dot (upd rho x w) i ts = dot rho i ts
  | _, [], _ => rfl
  | i, k :: r, h => by
    have : Ne i x := by omega
    simp only [dot, dot_upd_lt rho x w (i + 1) r (by omega), upd, this, ite_false]

theorem dot_upd (rho : Nat -> Int) (x : Nat) (w : Int) : forall (ts : List Int) (i : Nat),
    i <= x -> dot (upd rho x w) i ts = dot rho i (ts.set (x - i) 0) + ts.getD (x - i) 0 * w
  | [], _, _ => by simp [dot]
  | k :: r, i, h => by
    by_cases hx : i = x
    . subst hx
      simp [dot, dot_upd_lt rho i w (i + 1) r (by omega), upd]
      omega
    . have hs : x - i = (x - (i + 1)) + 1 := by omega
      rw [hs]
      simp only [List.set_cons_succ, List.getD_cons_succ, dot,
        dot_upd rho x w r (i + 1) (by omega), upd, hx, ite_false]
      omega

theorem Lin.eval_subst (rho : Nat -> Int) (x : Nat) (e l : Lin) :
    (l.subst x e).eval rho = l.eval (upd rho x (e.eval rho)) := by
  rw [Lin.subst, Lin.eval_add, Lin.eval_scale]
  simp only [Lin.eval]
  rw [dot_upd rho x (e.c + dot rho 0 e.ts) l.ts 0 (Nat.zero_le _)]
  simp only [Nat.sub_zero]; rw [Int.mul_comm (l.ts.getD x 0)]; omega

theorem beq_false {y x : Nat} (h : Ne y x) : Nat.beq y x = false := by
  cases hb : Nat.beq y x
  . rfl
  . exact absurd (Nat.eq_of_beq_eq_true hb) h

theorem upd_self (rho : Nat -> Int) (x : Nat) : upd rho x (rho x) = rho := by
  funext y; simp only [upd]; split <;> simp_all

theorem Lin.eval_upd_free (rho : Nat -> Int) (x : Nat) (w : Int) (l : Lin)
    (h : l.ts.getD x 0 = 0) : l.eval (upd rho x w) = l.eval rho := by
  have h1 := dot_upd rho x w l.ts 0 (Nat.zero_le _)
  have h2 := dot_upd rho x (rho x) l.ts 0 (Nat.zero_le _)
  rw [upd_self] at h2
  simp only [Nat.sub_zero, h, Int.zero_mul, Int.add_zero] at h1 h2
  simp only [Lin.eval, h1, h2]

theorem vals_set (rho : Env) (x : Nat) (v : Int64) : (rho.set x v).vals = upd rho.vals x v.val := by
  funext y
  simp only [Env.vals, Env.set, upd]
  by_cases h : y = x
  . subst h; simp [Nat.beq_refl]
  . simp [beq_false h, h]

theorem set_other (rho : Env) (x y : Nat) (v : Int64) (h : Ne y x) : (rho.set x v) y = rho y := by
  simp [Env.set, beq_false h]

theorem set_same (rho : Env) (x : Nat) (v : Int64) : (rho.set x v) x = v := by
  simp [Env.set, Nat.beq_refl]

theorem F.subst_sound (x : Nat) (e : Lin) (rho : Env) (v : Int64) (hv : v.val = e.eval rho.vals) :
    forall (q q' : F), q.subst x e = some q' -> q'.holds rho -> q.holds (rho.set x v)
  | .tt, _, _, _ => trivial
  | .atom l, q', h, hq => by
    simp only [F.subst, Option.some.injEq] at h; subst h
    simp only [F.holds, Lin.eval_subst] at hq |-; rw [vals_set, hv]; exact hq
  | .and a b, q', h, hq => by
    simp only [F.subst, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    exact ⟨F.subst_sound x e rho v hv a a' ha hq.1, F.subst_sound x e rho v hv b b' hb hq.2⟩
  | .imp l b, q', h, hq => by
    simp only [F.subst, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨b', hb, rfl⟩ := h
    intro hl
    apply F.subst_sound x e rho v hv b b' hb
    simp only [F.holds] at hq hl
    apply hq
    rw [Lin.eval_subst, <- hv, <- vals_set]; exact hl
  | .tru y a b, q', h, hq => by
    simp only [F.subst] at h
    split at h
    . exact absurd h (by simp)
    . rename_i hy
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, set_other rho x y v hy] at hq |-
      exact ⟨fun t => F.subst_sound x e rho v hv a a' ha (hq.1 t),
        fun t => F.subst_sound x e rho v hv b b' hb (hq.2 t)⟩

theorem F.resolve_sound (x : Nat) (t f : Lin) (rho : Env) (v : Int64)
    (hv : (v.truth = true -> 0 <= t.eval rho.vals) /\ (v.truth = false -> 0 <= f.eval rho.vals)) :
    forall (q q' : F), q.resolve x t f = some q' -> q'.holds rho -> q.holds (rho.set x v)
  | .tt, _, _, _ => trivial
  | .atom l, q', h, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hl
      simp only [Option.some.injEq] at h; subst h
      simp only [F.holds] at hq |-; rw [vals_set, Lin.eval_upd_free _ _ _ _ hl]; exact hq
    . exact absurd h (by simp)
  | .and a b, q', h, hq => by
    simp only [F.resolve, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    exact ⟨F.resolve_sound x t f rho v hv a a' ha hq.1, F.resolve_sound x t f rho v hv b b' hb hq.2⟩
  | .imp l b, q', h, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hl
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      intro h'
      rw [vals_set, Lin.eval_upd_free _ _ _ _ hl] at h'
      exact F.resolve_sound x t f rho v hv b b' hb (hq h')
    . exact absurd h (by simp)
  | .tru y a b, q', h, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hy; subst hy
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, set_same] at hq |-
      exact ⟨fun ht => F.resolve_sound y t f rho v hv a a' ha (hq.1 (hv.1 ht)),
        fun hf => F.resolve_sound y t f rho v hv b b' hb (hq.2 (hv.2 hf))⟩
    . rename_i hy
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, set_other rho x y v hy] at hq |-
      exact ⟨fun t' => F.resolve_sound x t f rho v hv a a' ha (hq.1 t'),
        fun f' => F.resolve_sound x t f rho v hv b b' hb (hq.2 f')⟩

theorem range_val {l : Lin} {rho : Env} (h : (range l).holds rho) :
    -9223372036854775808 <= l.eval rho.vals /\ l.eval rho.vals <= 9223372036854775807 := by
  simp only [range, F.holds, Lin.eval_add, Lin.eval_scale, Lin.eval_const] at h; omega

theorem Ex.lin_sound (rho : Env) : forall (e : Ex) (l : Lin), e.lin = some l -> e.fits.holds rho ->
    (e.eval rho).val = l.eval rho.vals
  | .var k, l, h, _ => by
    simp only [Ex.lin, Option.some.injEq] at h; subst h; simp [Ex.eval, Lin.eval_var, Env.vals]
  | .lit v, l, h, hf => by
    simp only [Ex.lin, Option.some.injEq] at h; subst h
    have := range_val hf; rw [Lin.eval_const] at this |-
    exact Int64.wrap_val this.1 this.2
  | .add a b, l, h, hf => by
    have hl := h
    simp only [Ex.lin, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Int64.add, Ex.lin_sound rho a la ha hf.1.1, Ex.lin_sound rho b lb hb hf.1.2,
      Lin.eval_add] at r |-
    exact Int64.wrap_val r.1 r.2
  | .sub a b, l, h, hf => by
    have hl := h
    simp only [Ex.lin, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Int64.sub, Ex.lin_sound rho a la ha hf.1.1, Ex.lin_sound rho b lb hb hf.1.2,
      Lin.eval_add, Lin.eval_scale] at r |-
    rw [Int.sub_eq_add_neg, <- Int.neg_one_mul]; exact Int64.wrap_val r.1 r.2
  | .neg a, l, h, hf => by
    have hl := h
    simp only [Ex.lin, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Int64.neg, Ex.lin_sound rho a la ha hf.1, Lin.eval_scale] at r |-
    rw [<- Int.neg_one_mul]; exact Int64.wrap_val r.1 r.2
  | .mul a b, l, h, hf => by
    have hl := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.lin] at h
    cases ha : a.litOf with
    | some v =>
      rw [ha] at h
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨lb, hb, rfl⟩ := h
      have ea := Ex.litOf_some ha; subst ea
      have hv := Ex.lin_sound rho (.lit v) (Lin.const v) rfl hf.1.1
      simp only [Ex.eval, Int64.mul, Ex.lin_sound rho b lb hb hf.1.2, Lin.eval_scale] at r |-
      rw [show (Int64.wrap v).val = v by simpa [Ex.eval, Lin.eval_const] using hv]
      exact Int64.wrap_val r.1 r.2
    | none =>
      cases hb : b.litOf with
      | some v =>
        rw [ha, hb] at h
        simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
        obtain ⟨la, hla, rfl⟩ := h
        have eb := Ex.litOf_some hb; subst eb
        have hv := Ex.lin_sound rho (.lit v) (Lin.const v) rfl hf.1.2
        simp only [Ex.eval, Int64.mul, Ex.lin_sound rho a la hla hf.1.1, Lin.eval_scale] at r |-
        rw [show (Int64.wrap v).val = v by simpa [Ex.eval, Lin.eval_const] using hv, Int.mul_comm]
        exact Int64.wrap_val r.1 r.2
      | none => rw [ha, hb] at h; simp at h
  | .lt _ _, _, h, _ => by simp [Ex.lin] at h
  | .le _ _, _, h, _ => by simp [Ex.lin] at h
  | .eq _ _, _, h, _ => by simp [Ex.lin] at h
  | .ne _ _, _, h, _ => by simp [Ex.lin] at h
  | .and _ _, _, h, _ => by simp [Ex.lin] at h
  | .or _ _, _, h, _ => by simp [Ex.lin] at h
  | .not _, _, h, _ => by simp [Ex.lin] at h

theorem F.all_holds (rho : Env) : forall (l : List Lin), (F.all l).holds rho <-> ∀ a ∈ l, 0 <= a.eval rho.vals
  | [] => by simp [F.all, F.holds]
  | a :: r => by simp [F.all, F.holds, F.all_holds rho r]

theorem F.imps_holds (rho : Env) (q : F) : forall (l : List Lin),
    (F.imps l q).holds rho -> (F.all l).holds rho -> q.holds rho
  | [], h, _ => h
  | a :: r, h, ha => by
    simp only [F.imps, F.all, F.holds] at h ha
    exact F.imps_holds rho q r (h ha.1) ha.2

theorem holdsB_true (l : List Lin) (rho : Env) (h : (F.all l).holds rho) : holdsB l rho = true := by
  rw [F.all_holds] at h; simp only [holdsB, List.all_eq_true, decide_eq_true_eq]; exact h

theorem F.ff_false (rho : Env) : Not (F.ff.holds rho) := by
  simp [F.ff, F.holds, Lin.eval_const]

theorem cmpF_sound (x : Nat) (e : Ex) (q q' : F) (h : cmpF x e q = some q') (rho : Env)
    (hq : q'.holds rho) : q.holds (rho.set x (e.eval rho)) := by
  cases e with
  | lt a b =>
    simp only [cmpF, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, q'', hr, rfl⟩ := h
    apply F.resolve_sound x _ _ rho _ _ q q'' hr hq.2
    simp only [Ex.eval, Int64.truth_ofBool, decide_eq_true_eq, decide_eq_false_iff_not,
      Lin.eval_add, Lin.eval_scale, Lin.eval_const,
      <- Ex.lin_sound rho a la ha hq.1.1, <- Ex.lin_sound rho b lb hb hq.1.2]
    omega
  | le a b =>
    simp only [cmpF, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, q'', hr, rfl⟩ := h
    apply F.resolve_sound x _ _ rho _ _ q q'' hr hq.2
    simp only [Ex.eval, Int64.truth_ofBool, decide_eq_true_eq, decide_eq_false_iff_not,
      Lin.eval_add, Lin.eval_scale, Lin.eval_const,
      <- Ex.lin_sound rho a la ha hq.1.1, <- Ex.lin_sound rho b lb hb hq.1.2]
    omega
  | _ => simp [cmpF] at h

theorem setF_sound (x : Nat) (e : Ex) (q q' : F) (h : setF x e q = some q') (rho : Env)
    (hq : q'.holds rho) : q.holds (rho.set x (e.eval rho)) := by
  unfold setF at h
  split at h
  . rename_i l hl
    simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨q'', hs, rfl⟩ := h
    exact F.subst_sound x l rho _ (Ex.lin_sound rho e l hl hq.1) q q'' hs hq.2
  . exact cmpF_sound x e q q' h rho hq

theorem wp_sound (R : Nat) : forall (p : Stmt) (Q : Post) (q : F) (os : List F),
    wp R p Q = some (q, os) -> (∀ o ∈ os, forall rho, o.holds rho) ->
    forall f s, q.holds s -> Q.holds R (p.run s f)
  | .skip, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    exact hq
  | .set x e, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq,
      Prod.mk.injEq] at h
    obtain ⟨q', hs, rfl, -⟩ := h
    exact setF_sound x e Q.next _ hs s hq
  | .seq a b, Q, q, os, h, hos, f, s, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨⟨qb, ob⟩, hb, ⟨qa, oa⟩, ha, h⟩ := h
    simp only [Prod.mk.injEq] at h; obtain ⟨rfl, rfl⟩ := h
    have iha := wp_sound R a _ qa oa ha (fun o ho => hos o (List.mem_append_left _ ho)) f s hq
    simp only [Stmt.run]
    cases hrun : a.run s f with
    | ok p =>
      obtain ⟨c, s'⟩ := p
      rw [hrun] at iha
      cases c with
      | next =>
        exact wp_sound R b Q qb ob hb (fun o ho => hos o (List.mem_append_right _ ho)) f s' iha
      | brk => exact iha
      | cont => exact iha
      | ret v => exact iha
    | trap t => rw [hrun] at iha; exact iha
    | out => rw [hrun] at iha; exact iha
  | .ite c a b, Q, q, os, h, hos, f, s, hq => by
    cases c with
    | var x =>
      simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨⟨qa, oa⟩, ha, ⟨qb, ob⟩, hb, h⟩ := h
      simp only [Prod.mk.injEq] at h; obtain ⟨rfl, rfl⟩ := h
      simp only [Stmt.run, Ex.eval]
      simp only [F.holds] at hq
      cases ht : (s x).truth
      . exact wp_sound R b Q qb ob hb (fun o ho => hos o (List.mem_append_right _ ho)) f s (hq.2 ht)
      . exact wp_sound R a Q qa oa ha (fun o ho => hos o (List.mem_append_left _ ho)) f s (hq.1 ht)
    | _ => simp [wp] at h
  | .loop inv b, Q, q, os, h, hos, f, s, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨⟨qb, ob⟩, hb, h⟩ := h
    simp only [Prod.mk.injEq] at h; obtain ⟨rfl, rfl⟩ := h
    have hinv : forall rho, (F.all inv).holds rho -> qb.holds rho := fun rho hi =>
      F.imps_holds rho qb inv (hos _ (List.mem_cons_self ..) rho) hi
    have ihb := wp_sound R b _ qb ob hb (fun o ho => hos o (List.mem_cons_of_mem _ ho))
    simp only [Stmt.run, Run.loop]
    induction f generalizing s with
    | zero => simp [Run.loop.go, Post.holds]
    | succ n ih =>
      have hb' := ihb n s (hinv s hq)
      simp only [Run.loop.go]
      revert hb'
      cases b.run s n with
      | ok p =>
        obtain ⟨c, s'⟩ := p
        cases c with
        | next => exact fun h => ih s' h
        | cont => exact fun h => ih s' h
        | brk => exact id
        | ret v => exact id
      | trap t => exact id
      | out => exact id
  | .brk, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h; exact hq
  | .cont, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h; exact hq
  | .ret e, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq,
      Prod.mk.injEq] at h
    obtain ⟨l, hl, q', hs, rfl, -⟩ := h
    exact F.subst_sound R l s _ (Ex.lin_sound s e l hl hq.1) Q.ret q' hs hq.2
  | .check c, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    simp only [Stmt.run, holdsB_true c s hq.1]; exact hq.2
  | .trap, Q, q, os, h, _, f, s, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    exact absurd hq (F.ff_false s)

theorem F.goals_sound : forall (q : F) (hs : List Lin) (gs : List (Prod (List Lin) Lin)),
    q.goals hs = some gs -> (∀ g ∈ gs, Valid g.1 g.2) ->
    forall rho : Env, (∀ h ∈ hs, 0 <= h.eval rho.vals) -> q.holds rho
  | .tt, _, _, _, _, _, _ => trivial
  | .atom l, hs, gs, h, hv, rho, hh => by
    simp only [F.goals, Option.some.injEq] at h; subst h
    exact hv _ (List.mem_singleton_self _) rho.vals hh
  | .and a b, hs, gs, h, hv, rho, hh => by
    simp only [F.goals, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨ga, ha, gb, hb, rfl⟩ := h
    exact ⟨F.goals_sound a hs ga ha (fun g hg => hv g (List.mem_append_left _ hg)) rho hh,
      F.goals_sound b hs gb hb (fun g hg => hv g (List.mem_append_right _ hg)) rho hh⟩
  | .imp l b, hs, gs, h, hv, rho, hh => fun hl =>
    F.goals_sound b (l :: hs) gs h hv rho (by
      intro x hx; cases hx with | head => exact hl | tail _ hx => exact hh x hx)
  | .tru _ _ _, _, _, h, _, _, _ => by simp [F.goals] at h

theorem goalsAll_sound : forall (os : List F) (gs : List (Prod (List Lin) Lin)),
    goalsAll os = some gs -> (∀ g ∈ gs, Valid g.1 g.2) -> ∀ o ∈ os, forall rho, o.holds rho
  | [], _, _, _, _, ho, _ => absurd ho (List.not_mem_nil)
  | o :: r, gs, h, hv, x, hx, rho => by
    simp only [goalsAll, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨g1, h1, g2, h2, rfl⟩ := h
    cases hx with
    | head =>
      exact F.goals_sound o [] g1 h1 (fun g hg => hv g (List.mem_append_left _ hg)) rho
        (fun _ h => absurd h List.not_mem_nil)
    | tail _ hx => exact goalsAll_sound r g2 h2 (fun g hg => hv g (List.mem_append_right _ hg)) x hx rho

theorem certsOk_sound : forall (gs : List (Prod (List Lin) Lin)) (cs : List Cert),
    certsOk gs cs = true -> ∀ g ∈ gs, Valid g.1 g.2
  | [], [], _, _, hg => absurd hg (List.not_mem_nil)
  | (hs, g) :: r, c :: cs, h, x, hx => by
    simp only [certsOk, Bool.and_eq_true, List.all_eq_true] at h
    cases hx with
    | head =>
      intro rho hh
      exact check_sound c g h.1.1 rho (fun u hu => hh u (memB_mem (h.1.2 u hu)))
    | tail _ hx => exact certsOk_sound r cs h.2 x hx
  | [], _ :: _, h, _, _ => by simp [certsOk] at h
  | _ :: _, [], h, _, _ => by simp [certsOk] at h

/-- The toy verifier is sound: what it accepts is a valid triple. -/
theorem toy_sound (R : Nat) (p : Stmt) (pre : List Lin) (post : F) (certs : List Cert)
    (h : Toy.check R p pre post certs = true) :
    Triple (fun s => (F.all pre).holds s) p (fun v s' => post.holds (s'.set R v)) := by
  unfold Toy.check at h
  split at h
  . rename_i q os hw
    split at h
    . rename_i gs hg
      have hv := certsOk_sound gs certs h
      have hall := goalsAll_sound _ gs hg hv
      intro s f hpre
      have hq := F.imps_holds s q pre (hall _ (List.mem_cons_self ..) s) hpre
      have := wp_sound R p _ q os hw (fun o ho => hall o (List.mem_cons_of_mem _ ho)) f s hq
      revert this
      cases p.run s f with
      | ok x =>
        obtain ⟨c, s'⟩ := x
        cases c with
        | ret v => exact id
        | _ => exact fun h => F.ff_false _ h
      | trap t => exact id
      | out => exact fun _ => trivial
    . exact absurd h (by simp)
  . exact absurd h (by simp)

theorem holdsB_holds (l : List Lin) (rho : Env) (h : holdsB l rho = true) : (F.all l).holds rho := by
  rw [F.all_holds]; simp only [holdsB, List.all_eq_true, decide_eq_true_eq] at h; exact h

/-- A run that traps from a state the precondition admits refutes the triple
`toy_sound` states. -/
theorem Toy.refute (R : Nat) (p : Stmt) (pre : List Lin) (post : F) (s : Env) (f : Nat)
    (t : Trap) (hrun : p.run s f = .trap t) (hpre : holdsB pre s = true) :
    Not (Triple (fun s => (F.all pre).holds s) p (fun v s' => post.holds (s'.set R v))) :=
  fun h => by
    have := h s f (holdsB_holds pre s hpre)
    rw [hrun] at this
    exact this

end Vyrn

/-! `omega`'s certificates over a type's linear expressions: the data each
type's `omega_eq` reads, with no type in it. -/

namespace Vyrn
open _root_.Nat.Internal

def toLin : Linear.Expr -> Lin
  | .num n => Lin.const n
  | .var v => Lin.var v
  | .add a b => (toLin a).add (toLin b)
  | .mulL k a => (toLin a).scale k
  | .mulR a k => (toLin a).scale k

def diff (a b : Linear.Expr) : Lin := (toLin a).add ((toLin b).scale (-1))

/-- Each equation's two differences, which are never negative where it holds. -/
def hypLins : List (Prod Linear.Expr Linear.Expr) -> List Lin
  | [] => []
  | (a, b) :: r => diff a b :: diff b a :: hypLins r

/-- Each order `a <= b`'s difference `b - a`, which is never negative where it holds. -/
def leLins : List (Prod Linear.Expr Linear.Expr) -> List Lin
  | [] => []
  | (a, b) :: r => diff b a :: leLins r

/-- The greatest common divisor of `l`'s coefficients. -/
def Lin.gcd (l : Lin) : Int := (l.ts.foldl (fun g k => Nat.gcd g k.natAbs) 0 : Nat)

/-- `l` with its coefficients divided by their greatest common divisor and its
constant floored. Over the integers `0 <= l` gives `0 <= l.tight`, which the
rationals do not: `2x - 1 >= 0` tightens to `x - 1 >= 0`. -/
def Lin.tight (l : Lin) : Lin :=
  if 0 < l.gcd && l.ts.all (fun k => decide (k % l.gcd = 0)) then
    ⟨l.c / l.gcd, l.ts.map (fun x => x / l.gcd)⟩
  else l

theorem Lin.tight_eval (rho : Nat -> Int) (l : Lin) (h : 0 <= l.eval rho) : 0 <= l.tight.eval rho := by
  unfold Lin.tight
  split
  next hd =>
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hd
    simp only [Lin.eval] at h |-
    rw [dot_div rho l.gcd 0 l.ts hd.2] at h
    have h1 : l.c < (l.c / l.gcd + 1) * l.gcd := Int.lt_ediv_add_one_mul_self _ hd.1
    have h2 : l.gcd * (-1) < l.gcd * (l.c / l.gcd + dot rho 0 (l.ts.map (fun x => x / l.gcd))) := by
      rw [Int.add_mul, Int.one_mul, Int.mul_comm] at h1
      rw [Int.mul_add]; omega
    have := Int.lt_of_mul_lt_mul_left h2 (Int.le_of_lt hd.1)
    omega
  next => exact h

/-- The premises the facts give: each equation's two differences, then each order's. -/
def premises (hs ls : List (Prod Linear.Expr Linear.Expr)) : List Lin := hypLins hs ++ leLins ls

/-- A premise a certificate may use: an atom, which is never negative, a
difference of a fact, or that difference tightened. -/
def allowed (hs ls : List (Prod Linear.Expr Linear.Expr)) (l : Lin) : Bool :=
  l == Lin.var (l.ts.length - 1) || memB l (premises hs ls) || memB l ((premises hs ls).map Lin.tight)

/-- `0 <= g` scaled by `mu`: `mu * g + (mu - 1)`, which implies it over the
integers. At `mu = 0` it is `-1`, which only contradictory premises imply. -/
def scaled (mu : Nat) (g : Lin) : Lin := (g.scale mu).add (Lin.const ((mu : Int) - 1))

def certOk (hs ls : List (Prod Linear.Expr Linear.Expr)) (mu : Nat) (g : Lin) (c : Cert) : Bool :=
  c.check (scaled mu g) && c.hyps.all (allowed hs ls)

end Vyrn

namespace std.logic

/-- Vyrn's `enum Nat { Zero, Succ(Nat) }` of std/logic. Each operation is
written with the recursor, as the elaborator writes a structural function. -/
inductive Nat where
  | Zero
  | Succ (n : Nat)

namespace Nat

noncomputable def add (a b : Nat) : Nat :=
  @std.logic.Nat.rec (fun _ => Nat) a (fun _ ih => Succ ih) b
noncomputable def mul (a b : Nat) : Nat :=
  @std.logic.Nat.rec (fun _ => Nat) Zero (fun _ ih => add ih a) b
noncomputable def ofNat (n : _root_.Nat) : Nat :=
  @_root_.Nat.rec (fun _ => Nat) Zero (fun _ ih => Succ ih) n
noncomputable def toNat (a : Nat) : _root_.Nat :=
  @std.logic.Nat.rec (fun _ => _root_.Nat) 0 (fun _ ih => _root_.Nat.succ ih) a

theorem toNat_add (a b : Nat) : toNat (add a b) = toNat a + toNat b := by
  induction b with
  | Zero => rfl
  | Succ b ih => show _root_.Nat.succ (toNat (add a b)) = _; rw [ih]; rfl

theorem toNat_mul (a b : Nat) : toNat (mul a b) = toNat a * toNat b := by
  induction b with
  | Zero => show 0 = toNat a * 0; rw [_root_.Nat.mul_zero]
  | Succ b ih =>
    show toNat (add (mul a b) a) = toNat a * _root_.Nat.succ (toNat b)
    rw [toNat_add, ih, _root_.Nat.mul_succ]

theorem toNat_ofNat (n : _root_.Nat) : toNat (ofNat n) = n := by
  induction n with
  | zero => rfl
  | succ n ih => show _root_.Nat.succ (toNat (ofNat n)) = _; rw [ih]

theorem toNat_inj : forall {a b : Nat}, toNat a = toNat b -> a = b
  | Zero, Zero, _ => rfl
  | Succ _, Succ _, h => congrArg Succ (toNat_inj (_root_.Nat.succ.inj h))
  | Zero, Succ _, h => _root_.Nat.noConfusion h
  | Succ _, Zero, h => _root_.Nat.noConfusion h

/-- `a <= b`, in the shape of Lean's `Nat.le`: `b` is `a` after some successors. -/
inductive le (n : Nat) : Nat -> Prop
  | refl : le n n
  | step {m : Nat} : le n m -> le n (Succ m)

/-- `a < b`, in the shape of Lean's `Nat.lt`. -/
def lt (n m : Nat) : Prop := le (Succ n) m

theorem toNat_le {a b : Nat} (h : le a b) : toNat a <= toNat b := by
  induction h with
  | refl => exact _root_.Nat.le_refl _
  | step _ ih => exact _root_.Nat.le_succ_of_le ih

theorem le_of_toNat : forall {a b : Nat}, toNat a <= toNat b -> le a b
  | a, Zero, h => by
    have : a = Zero := toNat_inj (_root_.Nat.le_zero.mp h)
    subst this; exact .refl
  | a, Succ b, h => by
    rcases _root_.Nat.lt_or_eq_of_le h with h | h
    . exact .step (le_of_toNat (_root_.Nat.le_of_lt_succ h))
    . have : a = Succ b := toNat_inj h
      subst this; exact .refl

/-- The decision of `a <= b`, which `decide` evaluates and an `if` reads. -/
noncomputable def le.dec (a b : Nat) : Decidable (le a b) :=
  decidable_of_iff (toNat a <= toNat b) ⟨le_of_toNat, toNat_le⟩

/-- The decision of `a < b`. -/
noncomputable def lt.dec (a b : Nat) : Decidable (lt a b) := le.dec (Succ a) b

/-- A refuted order is the other order: `omega` reads `!(a <= b)` as `b < a`. -/
theorem lt_of_not_le (a b : Nat) (h : Not (le a b)) : lt b a :=
  le_of_toNat (_root_.Nat.lt_of_not_le (fun h' => h (le_of_toNat h')))

theorem le_of_not_lt (a b : Nat) (h : Not (lt a b)) : le b a :=
  le_of_toNat (_root_.Nat.le_of_not_lt (fun h' => h (le_of_toNat h')))

open _root_.Nat.Internal

/-- The values of `ctx` read through `toNat`. -/
def rmap (f : Nat -> _root_.Nat) : Lean.RArray Nat -> Lean.RArray _root_.Nat
  | .leaf x => .leaf (f x)
  | .branch p l r => .branch p (rmap f l) (rmap f r)

theorem get_rmap (f : Nat -> _root_.Nat) (v : _root_.Nat) (a : Lean.RArray Nat) :
    (rmap f a).get v = f (a.get v) := by
  rw [Lean.RArray.get_eq_getImpl]
  induction a with
  | leaf _ => rfl
  | branch p l r ihl ihr => simp only [rmap, Lean.RArray.getImpl]; split <;> assumption

/-- A ring expression read over `Nat`, the atoms from `ctx`. -/
noncomputable def denote (ctx : Lean.RArray Nat) : SOM.Expr -> Nat
  | .num n => ofNat n
  | .var v => Bool.rec (ctx.get v) (Succ Zero) (_root_.Nat.beq v Linear.fixedVar)
  | .add a b => add (denote ctx a) (denote ctx b)
  | .mul a b => mul (denote ctx a) (denote ctx b)

theorem toNat_denote (ctx : Lean.RArray Nat) (e : SOM.Expr) :
    toNat (denote ctx e) = e.denote (rmap toNat ctx) := by
  induction e with
  | num n => exact toNat_ofNat n
  | var v =>
    show toNat (Bool.rec (ctx.get v) (Succ Zero) (_root_.Nat.beq v Linear.fixedVar)) =
      Bool.rec ((rmap toNat ctx).get v) 1 (_root_.Nat.beq v Linear.fixedVar)
    cases _root_.Nat.beq v Linear.fixedVar
    . exact (get_rmap toNat v ctx).symm
    . rfl
  | add a b iha ihb => show toNat (add _ _) = _; rw [toNat_add, iha, ihb]; rfl
  | mul a b iha ihb => show toNat (mul _ _) = _; rw [toNat_mul, iha, ihb]; rfl

/-- `ring`'s certificate: two expressions with one normal form are equal. The
kernel evaluates the `==` of the two normal forms. -/
theorem ring_eq (ctx : Lean.RArray Nat) (a b : SOM.Expr)
    (h : (a.toPoly == b.toPoly) = true) : denote ctx a = denote ctx b :=
  toNat_inj (by rw [toNat_denote, toNat_denote]; exact SOM.Expr.eq_of_toPoly_eq _ a b h)

/-- A linear expression read over `Nat`, the atoms from `ctx`. -/
noncomputable def ldenote (ctx : Lean.RArray Nat) : Linear.Expr -> Nat
  | .num n => ofNat n
  | .var v => ctx.get v
  | .add a b => add (ldenote ctx a) (ldenote ctx b)
  | .mulL k a => mul (ofNat k) (ldenote ctx a)
  | .mulR a k => mul (ldenote ctx a) (ofNat k)

/-- The atoms of `ctx` as integers. -/
noncomputable def rho (ctx : Lean.RArray Nat) : _root_.Nat -> Int := fun i => ((ctx.get i).toNat : Int)

theorem toLin_eval (ctx : Lean.RArray Nat) (e : Linear.Expr) :
    (Vyrn.toLin e).eval (rho ctx) = ((ldenote ctx e).toNat : Int) := by
  induction e with
  | num n => simp only [Vyrn.toLin, ldenote, Vyrn.Lin.eval_const, toNat_ofNat]
  | var v => simp only [Vyrn.toLin, ldenote, Vyrn.Lin.eval_var, rho]
  | add a b iha ihb => simp only [Vyrn.toLin, ldenote, Vyrn.Lin.eval_add, iha, ihb, toNat_add, Int.natCast_add]
  | mulL k a ih => simp only [Vyrn.toLin, ldenote, Vyrn.Lin.eval_scale, ih, toNat_mul, toNat_ofNat, Int.natCast_mul]
  | mulR a k ih =>
    simp only [Vyrn.toLin, ldenote, Vyrn.Lin.eval_scale, ih, toNat_mul, toNat_ofNat, Int.natCast_mul]
    exact Int.mul_comm _ _

/-- Each equation's sides denote one number. -/
def Holds (ctx : Lean.RArray Nat) : _root_.List (Prod Linear.Expr Linear.Expr) -> Prop
  | [] => True
  | (a, b) :: r => ldenote ctx a = ldenote ctx b /\ Holds ctx r

/-- Each order's left side is at most its right. -/
def HoldsLe (ctx : Lean.RArray Nat) : _root_.List (Prod Linear.Expr Linear.Expr) -> Prop
  | [] => True
  | (a, b) :: r => le (ldenote ctx a) (ldenote ctx b) /\ HoldsLe ctx r

theorem diff_eval (ctx : Lean.RArray Nat) (a b : Linear.Expr) :
    (Vyrn.diff a b).eval (rho ctx) = ((ldenote ctx a).toNat : Int) - ((ldenote ctx b).toNat : Int) := by
  simp only [Vyrn.diff, Vyrn.Lin.eval_add, Vyrn.Lin.eval_scale, toLin_eval]; omega

theorem hypLins_nonneg (ctx : Lean.RArray Nat) : forall (hs : _root_.List (Prod Linear.Expr Linear.Expr)),
    Holds ctx hs -> forall l, l ∈ Vyrn.hypLins hs -> 0 <= l.eval (rho ctx)
  | [], _, l, h => by simp [Vyrn.hypLins] at h
  | (a, b) :: r, h, l, hl => by
    simp only [Vyrn.hypLins, _root_.List.mem_cons] at hl
    have e := h.1
    rcases hl with hl | hl | hl
    . subst hl; rw [diff_eval, e]; omega
    . subst hl; rw [diff_eval, e]; omega
    . exact hypLins_nonneg ctx r h.2 l hl

theorem leLins_nonneg (ctx : Lean.RArray Nat) : forall (ls : _root_.List (Prod Linear.Expr Linear.Expr)),
    HoldsLe ctx ls -> forall l, l ∈ Vyrn.leLins ls -> 0 <= l.eval (rho ctx)
  | [], _, l, h => by simp [Vyrn.leLins] at h
  | (a, b) :: r, h, l, hl => by
    simp only [Vyrn.leLins, _root_.List.mem_cons] at hl
    have e := toNat_le h.1
    rcases hl with hl | hl
    . subst hl; rw [diff_eval]; omega
    . exact leLins_nonneg ctx r h.2 l hl

theorem premises_nonneg (ctx : Lean.RArray Nat) (hs ls : _root_.List (Prod Linear.Expr Linear.Expr))
    (hh : Holds ctx hs) (hl : HoldsLe ctx ls) : forall l, l ∈ Vyrn.premises hs ls -> 0 <= l.eval (rho ctx) := by
  intro l h
  simp only [Vyrn.premises, _root_.List.mem_append] at h
  rcases h with h | h
  . exact hypLins_nonneg ctx hs hh l h
  . exact leLins_nonneg ctx ls hl l h

theorem le_of_cert (ctx : Lean.RArray Nat) (hs ls : _root_.List (Prod Linear.Expr Linear.Expr)) (mu : _root_.Nat)
    (g : Vyrn.Lin) (c : Vyrn.Cert) (h : Vyrn.certOk hs ls mu g c = true) (hh : Holds ctx hs)
    (hl : HoldsLe ctx ls) : 0 <= g.eval (rho ctx) := by
  simp only [Vyrn.certOk, Bool.and_eq_true, _root_.List.all_eq_true] at h
  have v := Vyrn.check_sound c _ h.1 (rho ctx) (fun l hl' => by
    have a := h.2 l hl'
    simp only [Vyrn.allowed, Bool.or_eq_true, beq_iff_eq] at a
    rcases a with (a | a) | a
    . rw [a, Vyrn.Lin.eval_var]; simp [rho]
    . exact premises_nonneg ctx hs ls hh hl l (Vyrn.memB_mem a)
    . have m := Vyrn.memB_mem a
      simp only [_root_.List.mem_map] at m
      obtain ⟨p, hp, e⟩ := m
      rw [<- e]
      exact Vyrn.Lin.tight_eval _ p (premises_nonneg ctx hs ls hh hl p hp))
  simp only [Vyrn.scaled, Vyrn.Lin.eval_add, Vyrn.Lin.eval_scale, Vyrn.Lin.eval_const] at v
  apply Classical.byContradiction
  intro hn
  have : (mu : Int) * g.eval (rho ctx) <= (mu : Int) * (-1) :=
    Int.mul_le_mul_of_nonneg_left (by omega) (by omega)
  omega

/-- `omega`'s certificate for an equation: two refutations prove `a == b` from
the equations `hs` and the orders `ls`. -/
theorem omega_eq (ctx : Lean.RArray Nat) (hs ls : _root_.List (Prod Linear.Expr Linear.Expr))
    (a b : Linear.Expr) (mu1 mu2 : _root_.Nat) (c1 c2 : Vyrn.Cert)
    (h : (Vyrn.certOk hs ls mu1 (Vyrn.diff b a) c1 && Vyrn.certOk hs ls mu2 (Vyrn.diff a b) c2) = true)
    (hh : Holds ctx hs) (hl : HoldsLe ctx ls) : ldenote ctx a = ldenote ctx b := by
  simp only [Bool.and_eq_true] at h
  have l1 := le_of_cert ctx hs ls mu1 _ c1 h.1 hh hl
  have l2 := le_of_cert ctx hs ls mu2 _ c2 h.2 hh hl
  rw [diff_eval] at l1 l2
  exact toNat_inj (by omega)

/-- `omega`'s certificate for an order: one refutation proves `a <= b`. -/
theorem omega_le (ctx : Lean.RArray Nat) (hs ls : _root_.List (Prod Linear.Expr Linear.Expr))
    (a b : Linear.Expr) (mu : _root_.Nat) (c : Vyrn.Cert)
    (h : Vyrn.certOk hs ls mu (Vyrn.diff b a) c = true)
    (hh : Holds ctx hs) (hl : HoldsLe ctx ls) : le (ldenote ctx a) (ldenote ctx b) := by
  have l := le_of_cert ctx hs ls mu _ c h hh hl
  rw [diff_eval] at l
  exact le_of_toNat (by omega)

deriving instance DecidableEq for Nat

/-- The decision of `a == b`, which `decide` evaluates. -/
def decEq (a b : Nat) : Decidable (a = b) := inferInstance

end Nat

universe u

/-- Vyrn's `enum List<T> { Nil, Cons(T, List<T>) }` of std/logic. -/
inductive List (T : Type u) where
  | Nil
  | Cons (head : T) (tail : List T)

/-- The decision of each connective from its operands', which `decide` builds. -/
def decNot (p : Prop) (dp : Decidable p) : Decidable (Not p) := inferInstance
def decAnd (p q : Prop) (dp : Decidable p) (dq : Decidable q) : Decidable (p /\ q) := inferInstance
def decOr (p q : Prop) (dp : Decidable p) (dq : Decidable q) : Decidable (p \/ q) := inferInstance
def decImp (p q : Prop) (dp : Decidable p) (dq : Decidable q) : Decidable (p -> q) := inferInstance

end std.logic
