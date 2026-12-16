/-
The logic's definitions of Vyrn's run-time toy fragment, and the theorems the
compiler applies. Lean elaborates this file; `leanexport` writes
`logic.ndjson`, which `vyrn-logic` re-checks before the compiler uses it.

Locals are numbered; an environment maps each to an `Word`. A `Bool` local
holds 0 or 1, as the emitter stores it. A clause reads `Int`: a `Lin` is a
linear sum over the locals' values.
-/
namespace Vyrn

/-- A slot's value: an integer in `[-2^63, 2^64)`, which holds every `Int64`
and every `UInt64`. -/
structure Word where
  val : Int
  lo : -9223372036854775808 <= val
  hi : val < 18446744073709551616

namespace Word

/-- The integer `x` wrapped into `Word`, as `+`, `-` and `*` wrap. -/
def wrap (x : Int) : Word :=
  ⟨(x + 9223372036854775808) % 18446744073709551616 - 9223372036854775808,
    by
      have := Int.emod_nonneg (x + 9223372036854775808) (by decide : (18446744073709551616 : Int) ≠ 0)
      omega,
    by
      have := Int.emod_lt_of_pos (x + 9223372036854775808) (by decide : (0 : Int) < 18446744073709551616)
      omega⟩

theorem wrap_val {x : Int} (h1 : -9223372036854775808 <= x) (h2 : x <= 9223372036854775807) :
    (wrap x).val = x := by
  simp only [wrap]; omega

/-- The integer `x` as a slot's value: itself where it lies in
`[-2^63, 2^64)`, which `ofInt_val` states; a division's or a window's value
always does. -/
def ofInt (x : Int) : Word :=
  ⟨(x + 9223372036854775808) % 27670116110564327424 - 9223372036854775808,
    by
      have := Int.emod_nonneg (x + 9223372036854775808) (by decide : (27670116110564327424 : Int) ≠ 0)
      omega,
    by
      have := Int.emod_lt_of_pos (x + 9223372036854775808) (by decide : (0 : Int) < 27670116110564327424)
      omega⟩

theorem ofInt_val {x : Int} (h1 : -9223372036854775808 <= x) (h2 : x < 18446744073709551616) :
    (ofInt x).val = x := by
  simp only [ofInt]; omega

def add (a b : Word) : Word := wrap (a.val + b.val)
def sub (a b : Word) : Word := wrap (a.val - b.val)
def mul (a b : Word) : Word := wrap (a.val * b.val)
def neg (a : Word) : Word := wrap (-a.val)
def ofBool (b : Bool) : Word := wrap (cond b 1 0)
def truth (a : Word) : Bool := !decide (a.val = 0)

theorem truth_ofBool (b : Bool) : (ofBool b).truth = b := by
  cases b <;> decide

theorem wrap_zero : (wrap 0).val = 0 := wrap_val (by decide) (by decide)

end Word

/-- The locals of one body, by number: each an `Word` (`v`), or an array of
them (`a`). -/
structure Env where
  v : Nat -> Word
  a : Nat -> List Word
  /-- The relations a body reads opaquely, by number: `before<O>` of an
  order the body takes, which no run writes. -/
  r : Nat -> Word -> Word -> Bool
  /-- The functions a body calls whose result clause it assumes, by number,
  on the arrays and words it passes: no run writes them. -/
  c : Nat -> List (List Word) -> List Word -> Word

def Env.set (rho : Env) (x : Nat) (w : Word) : Env :=
  ⟨fun y => cond (Nat.beq y x) w (rho.v y), rho.a, rho.r, rho.c⟩
def Env.zero : Env := ⟨fun _ => Word.wrap 0, fun _ => [], fun _ _ _ => false, fun _ _ _ => Word.wrap 0⟩

/-- Element `j` of array `a`; 0 past its end. -/
def Env.read (rho : Env) (a j : Nat) : Int := ((rho.a a).getD j (Word.wrap 0)).val

/-- Element `i` of array `a`; 0 at a negative index or past its end. -/
def Env.at (rho : Env) (a : Nat) (i : Int) : Int := if i < 0 then 0 else rho.read a i.toNat

/-- `rho` with array `a` holding `l`. -/
def Env.seta (rho : Env) (a : Nat) (l : List Word) : Env :=
  ⟨rho.v, fun b => cond (Nat.beq b a) l (rho.a b), rho.r, rho.c⟩

/-- A clause's atoms are numbered: a local below `atoms`; above, by the
remainder of `atoms + 3 * (a * wide + j) + r` by 3, the length of array `a`
(`r = 0`), its element at local `j` (`r = 1`), or its element `j` (`r = 2`). -/
def atoms : Nat := 1048576
def wide : Nat := 1024

def lenAt (a : Nat) : Nat := atoms + 3 * (a * wide)
def getAt (a x : Nat) : Nat := atoms + 3 * (a * wide + x) + 1
def litAt (a j : Nat) : Nat := atoms + 3 * (a * wide + j) + 2

/-- Each part of a relation atom is an atom code below `span`. -/
def span : Nat := 16777216

/-- The atom of relation `k` applied to the words atoms `x` and `y` hold:
an atom of the length class whose low part is 1, so no length reads it. -/
def relAt (k x y : Nat) : Nat := atoms + 3 * (((k * span + x) * span + y) * wide + 1)

/-- Whether `c` is a relation atom, and its parts. -/
def isRel (c : Nat) : Bool :=
  decide (atoms <= c) && decide ((c - atoms) % 3 = 0) && decide ((c - atoms) / 3 % wide = 1)
def relY (c : Nat) : Nat := (c - atoms) / 3 / wide % span
def relX (c : Nat) : Nat := (c - atoms) / 3 / wide / span % span
def relK (c : Nat) : Nat := (c - atoms) / 3 / wide / span / span

/-- The word atom `c` holds, where it is a local or an element: a local's
word, and an element's word as `Env.at` and `Env.read` read it. -/
def Env.word (rho : Env) (c : Nat) : Word :=
  if c < atoms then rho.v c
  else match (c - atoms) % 3 with
    | 1 => if (rho.v ((c - atoms) / 3 % wide)).val < 0 then Word.wrap 0
      else (rho.a ((c - atoms) / 3 / wide)).getD (rho.v ((c - atoms) / 3 % wide)).val.toNat (Word.wrap 0)
    | 2 => (rho.a ((c - atoms) / 3 / wide)).getD ((c - atoms) / 3 % wide) (Word.wrap 0)
    | _ => Word.wrap 0

/-- The value of atom `c`. -/
def Env.vals (rho : Env) (c : Nat) : Int :=
  if c < atoms then (rho.v c).val
  else match (c - atoms) % 3 with
    | 0 => if (c - atoms) / 3 % wide = 0 then (Word.wrap (rho.a ((c - atoms) / 3 / wide)).length).val
      else if (c - atoms) / 3 % wide = 1 then
        (Word.ofBool (rho.r (relK c) (rho.word (relX c)) (rho.word (relY c)))).val
      else 0
    | 1 => rho.at ((c - atoms) / 3 / wide) (rho.v ((c - atoms) / 3 % wide)).val
    | _ => rho.read ((c - atoms) / 3 / wide) ((c - atoms) / 3 % wide)

/-- Whether atom `c` is an element at local `x`, whose value a write of `x` moves. -/
def dep0 (x c : Nat) : Bool := decide (atoms <= c) && decide ((c - atoms) % 3 = 1) && decide ((c - atoms) / 3 % wide = x)

/-- Whether the word atom `d` reads local `x`: it is `x`, or an element at `x`. -/
def readsLocal (x d : Nat) : Bool := Nat.beq d x || dep0 x d

/-- Whether atom `c`, other than local `x` itself, reads local `x`: an element at
`x`, or a relation atom with a part that reads it. -/
def dep (x c : Nat) : Bool :=
  dep0 x c || (isRel c && (readsLocal x (relX c) || readsLocal x (relY c)))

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

/-! Polynomials over the locals: the normal form a clause and a body's value read. -/

/-- A monomial: the product of the locals it lists, sorted, each as often as it divides it. -/
abbrev Mono := List Nat

def Mono.eval (rho : Nat -> Int) : Mono -> Int
  | [] => 1
  | x :: r => rho x * Mono.eval rho r

/-- `x` inserted into the sorted `m`. -/
def Mono.ins (x : Nat) : Mono -> Mono
  | [] => [x]
  | y :: r => if x <= y then x :: y :: r else y :: Mono.ins x r

def Mono.mul : Mono -> Mono -> Mono
  | [], n => n
  | x :: r, n => Mono.ins x (Mono.mul r n)

def Mono.reads (x : Nat) : Mono -> Bool
  | [] => false
  | y :: r => Nat.beq y x || Mono.reads x r

/-- `c + sum k * m` over the terms `(m, k)`. `add` and `mul` keep one term
per monomial, so a polynomial is zero exactly where each coefficient is. -/
structure Poly where
  c : Int
  ts : List (Prod Mono Int)

def tsum (rho : Nat -> Int) : List (Prod Mono Int) -> Int
  | [] => 0
  | t :: r => t.2 * t.1.eval rho + tsum rho r

def Poly.eval (rho : Nat -> Int) (p : Poly) : Int := p.c + tsum rho p.ts

/-- `ts` with `t` added to the term of its monomial. -/
def addT (t : Prod Mono Int) : List (Prod Mono Int) -> List (Prod Mono Int)
  | [] => [t]
  | u :: r => if t.1 = u.1 then (u.1, u.2 + t.2) :: r else u :: addT t r

def Poly.add (a b : Poly) : Poly := ⟨a.c + b.c, b.ts.foldr addT a.ts⟩
def Poly.scale (k : Int) (a : Poly) : Poly := ⟨k * a.c, a.ts.map (fun t => (t.1, k * t.2))⟩
def Poly.const (c : Int) : Poly := ⟨c, []⟩
def Poly.var (x : Nat) : Poly := ⟨0, [([x], 1)]⟩

/-- The term `t` times `p`. -/
def Poly.mulT (t : Prod Mono Int) (p : Poly) : Poly :=
  ⟨0, (t.1, t.2 * p.c) :: p.ts.map (fun u => (t.1.mul u.1, t.2 * u.2))⟩

def Poly.mul (a b : Poly) : Poly := a.ts.foldr (fun t acc => acc.add (Poly.mulT t b)) (b.scale a.c)

/-- `m` with local `x` replaced by `e`. -/
def Mono.subst (x : Nat) (e : Poly) : Mono -> Poly
  | [] => Poly.const 1
  | y :: r => (cond (Nat.beq y x) e (Poly.var y)).mul (Mono.subst x e r)

/-- `p` with local `x` replaced by `e`. -/
def Poly.subst (p : Poly) (x : Nat) (e : Poly) : Poly :=
  p.ts.foldr (fun t acc => acc.add (cond (t.1.reads x) ((Mono.subst x e t.1).scale t.2) ⟨0, [t]⟩))
    (Poly.const p.c)

/-- No term with a nonzero coefficient reads local `x` or an element at it. -/
def Poly.free (x : Nat) (p : Poly) : Bool :=
  p.ts.all (fun t => decide (t.2 = 0) || t.1.all (fun c => !Nat.beq c x && !dep x c))

/-- No term with a nonzero coefficient reads an element at local `x`. -/
def Poly.clean (x : Nat) (p : Poly) : Bool :=
  p.ts.all (fun t => decide (t.2 = 0) || t.1.all (fun c => Nat.beq c x || !dep x c))

/-- Every coefficient is zero and the constant is not negative. -/
def Poly.nonneg (p : Poly) : Bool := p.ts.all (fun t => decide (t.2 = 0)) && decide (0 <= p.c)

theorem Mono.eval_ins (rho : Nat -> Int) (x : Nat) : forall (m : Mono),
    (Mono.ins x m).eval rho = rho x * m.eval rho
  | [] => by simp [Mono.ins, Mono.eval]
  | y :: r => by
    simp only [Mono.ins]; split
    . rfl
    . simp only [Mono.eval, Mono.eval_ins rho x r]; rw [Int.mul_left_comm]

theorem Mono.eval_mul (rho : Nat -> Int) : forall (m n : Mono), (m.mul n).eval rho = m.eval rho * n.eval rho
  | [], n => by simp [Mono.mul, Mono.eval]
  | x :: r, n => by simp only [Mono.mul, Mono.eval_ins, Mono.eval, Mono.eval_mul rho r n, Int.mul_assoc]

theorem tsum_addT (rho : Nat -> Int) (t : Prod Mono Int) : forall (ts : List (Prod Mono Int)),
    tsum rho (addT t ts) = t.2 * t.1.eval rho + tsum rho ts
  | [] => by simp [addT, tsum]
  | u :: r => by
    simp only [addT]; split
    . rename_i h; simp only [tsum, h, Int.add_mul]; omega
    . simp only [tsum, tsum_addT rho t r]; omega

theorem tsum_foldr (rho : Nat -> Int) (acc : List (Prod Mono Int)) : forall (ts : List (Prod Mono Int)),
    tsum rho (ts.foldr addT acc) = tsum rho ts + tsum rho acc
  | [] => by simp [tsum]
  | t :: r => by simp only [List.foldr, tsum_addT, tsum, tsum_foldr rho acc r]; omega

theorem Poly.eval_add (rho : Nat -> Int) (a b : Poly) : (a.add b).eval rho = a.eval rho + b.eval rho := by
  simp only [Poly.eval, Poly.add, tsum_foldr]; omega

theorem tsum_scale (rho : Nat -> Int) (k : Int) : forall (ts : List (Prod Mono Int)),
    tsum rho (ts.map (fun t => (t.1, k * t.2))) = k * tsum rho ts
  | [] => by simp [tsum]
  | t :: r => by simp only [List.map, tsum, tsum_scale rho k r, Int.mul_add, Int.mul_assoc]

theorem Poly.eval_scale (rho : Nat -> Int) (k : Int) (a : Poly) : (a.scale k).eval rho = k * a.eval rho := by
  simp only [Poly.eval, Poly.scale, tsum_scale, Int.mul_add]

theorem Poly.eval_const (rho : Nat -> Int) (c : Int) : (Poly.const c).eval rho = c := by
  simp [Poly.eval, Poly.const, tsum]

theorem Poly.eval_var (rho : Nat -> Int) (x : Nat) : (Poly.var x).eval rho = rho x := by
  simp [Poly.eval, Poly.var, tsum, Mono.eval]

theorem tsum_mulT (rho : Nat -> Int) (m : Mono) (k : Int) : forall (ts : List (Prod Mono Int)),
    tsum rho (ts.map (fun u => (m.mul u.1, k * u.2))) = k * m.eval rho * tsum rho ts
  | [] => by simp [tsum]
  | u :: r => by
    simp only [List.map, tsum, tsum_mulT rho m k r, Mono.eval_mul, Int.mul_add]
    rw [Int.mul_assoc k u.2, Int.mul_left_comm u.2]; simp only [Int.mul_assoc]

theorem Poly.eval_mulT (rho : Nat -> Int) (t : Prod Mono Int) (p : Poly) :
    (Poly.mulT t p).eval rho = t.2 * t.1.eval rho * p.eval rho := by
  simp only [Poly.eval, Poly.mulT, tsum, tsum_mulT, Int.mul_add]
  rw [Int.mul_assoc t.2 p.c, Int.mul_comm p.c, <- Int.mul_assoc]; omega

theorem Poly.eval_mul (rho : Nat -> Int) (a b : Poly) : (a.mul b).eval rho = a.eval rho * b.eval rho := by
  have h : forall (ts : List (Prod Mono Int)),
      (ts.foldr (fun t acc => acc.add (Poly.mulT t b)) (b.scale a.c)).eval rho
        = (a.c + tsum rho ts) * b.eval rho := by
    intro ts
    induction ts with
    | nil => simp [Poly.eval_scale, tsum]
    | cons t r ih =>
      simp only [List.foldr, Poly.eval_add, Poly.eval_mulT, ih, tsum, Int.add_mul]; omega
  exact h a.ts

/-- The value of `rho` with local `x` read as `w`. -/
def upd (rho : Nat -> Int) (x : Nat) (w : Int) : Nat -> Int := fun y => if y = x then w else rho y

theorem beq_false {y x : Nat} (h : Ne y x) : Nat.beq y x = false := by
  cases hb : Nat.beq y x
  . rfl
  . exact absurd (Nat.eq_of_beq_eq_true hb) h

theorem Mono.eval_subst (rho : Nat -> Int) (x : Nat) (e : Poly) : forall (m : Mono),
    (Mono.subst x e m).eval rho = m.eval (upd rho x (e.eval rho))
  | [] => by simp [Mono.subst, Mono.eval, Poly.eval_const]
  | y :: r => by
    simp only [Mono.subst, Poly.eval_mul, Mono.eval, Mono.eval_subst rho x e r]
    by_cases h : y = x
    . subst h; simp [Nat.beq_refl, upd]
    . simp [beq_false h, upd, h, Poly.eval_var]

theorem Mono.eval_free (rho : Nat -> Int) (x : Nat) (w : Int) : forall (m : Mono),
    m.reads x = false -> m.eval (upd rho x w) = m.eval rho
  | [], _ => rfl
  | y :: r, h => by
    simp only [Mono.reads, Bool.or_eq_false_iff] at h
    have hy : Ne y x := fun e => by subst e; simp [Nat.beq_refl] at h
    simp only [Mono.eval, Mono.eval_free rho x w r h.2, upd, hy, ite_false]

theorem Poly.eval_subst (rho : Nat -> Int) (x : Nat) (e p : Poly) :
    (p.subst x e).eval rho = p.eval (upd rho x (e.eval rho)) := by
  have h : forall (ts : List (Prod Mono Int)),
      (ts.foldr (fun t acc => acc.add (cond (t.1.reads x) ((Mono.subst x e t.1).scale t.2) ⟨0, [t]⟩))
        (Poly.const p.c)).eval rho = p.c + tsum (upd rho x (e.eval rho)) ts := by
    intro ts
    induction ts with
    | nil => simp [Poly.eval_const, tsum]
    | cons t r ih =>
      simp only [List.foldr, Poly.eval_add, ih, tsum]
      cases hr : t.1.reads x
      . simp only [cond, Poly.eval, tsum, Mono.eval_free rho x _ t.1 hr]; omega
      . simp only [cond, Poly.eval_scale, Mono.eval_subst]; omega
  exact h p.ts

theorem Mono.eval_congr (f g : Nat -> Int) : forall (m : Mono), (∀ c ∈ m, f c = g c) -> m.eval f = m.eval g
  | [], _ => rfl
  | c :: r, h => by
    simp only [Mono.eval, h c (List.mem_cons_self ..),
      Mono.eval_congr f g r (fun d hd => h d (List.mem_cons_of_mem _ hd))]

theorem tsum_congr (f g : Nat -> Int) : forall (ts : List (Prod Mono Int)),
    (∀ t ∈ ts, t.2 = 0 \/ ∀ c ∈ t.1, f c = g c) -> tsum f ts = tsum g ts
  | [], _ => rfl
  | t :: r, h => by
    simp only [tsum, tsum_congr f g r (fun u hu => h u (List.mem_cons_of_mem _ hu))]
    rcases h t (List.mem_cons_self ..) with h0 | hc
    . simp [h0]
    . rw [Mono.eval_congr f g t.1 hc]

/-- A polynomial reads its valuation only at the atoms of its terms. -/
theorem Poly.eval_congr (f g : Nat -> Int) (p : Poly)
    (h : ∀ t ∈ p.ts, t.2 = 0 \/ ∀ c ∈ t.1, f c = g c) : p.eval f = p.eval g := by
  simp only [Poly.eval, tsum_congr f g p.ts h]

theorem tsum_zeros (rho : Nat -> Int) : forall (ts : List (Prod Mono Int)),
    ts.all (fun t => decide (t.2 = 0)) = true -> tsum rho ts = 0
  | [], _ => rfl
  | t :: r, h => by
    simp only [List.all_cons, Bool.and_eq_true, decide_eq_true_eq] at h
    simp [tsum, h.1, tsum_zeros rho r h.2]

theorem Poly.nonneg_eval (rho : Nat -> Int) (p : Poly) (h : p.nonneg = true) : 0 <= p.eval rho := by
  simp only [Poly.nonneg, Bool.and_eq_true, decide_eq_true_eq] at h
  simp only [Poly.eval, tsum_zeros rho p.ts h.1]; omega

/-! Certificates over polynomials. -/

/-- The premise numbered `i` of `hs`; 0 past the end. -/
def nth : List Poly -> Nat -> Poly
  | [], _ => Poly.const 0
  | h :: _, 0 => h
  | _ :: r, i + 1 => nth r i

/-- The product of the premises `is` names, by number; 1 for none. -/
def prodOf (hs : List Poly) : List Nat -> Poly
  | [] => Poly.const 1
  | i :: r => (nth hs i).mul (prodOf hs r)

/-- Why `0 <= g` follows from `0 <= h` for each premise `h`: a multiplier
`k >= 0` per product of premises, with `g` minus their sum a constant `>= 0`.
A product of one premise is linear arithmetic; of two, a bound `bounds`
finds. -/
abbrev PCert := List (Prod Int (List Nat))

def presidual (hs : List Poly) (g : Poly) : PCert -> Poly
  | [] => g
  | u :: r => presidual hs (g.add ((prodOf hs u.2).scale (-u.1))) r

def PCert.check (hs : List Poly) (g : Poly) (c : PCert) : Bool :=
  c.all (fun u => decide (0 <= u.1)) && (presidual hs g c).nonneg

/-- Every valuation that makes each premise `>= 0` makes the goal `>= 0`. -/
def Entails (hyps : List Poly) (g : Poly) : Prop :=
  forall rho : Nat -> Int, (∀ h ∈ hyps, 0 <= h.eval rho) -> 0 <= g.eval rho

theorem nth_nonneg (rho : Nat -> Int) : forall (hs : List Poly) (i : Nat),
    (∀ h ∈ hs, 0 <= h.eval rho) -> 0 <= (nth hs i).eval rho
  | [], _, _ => by simp [nth, Poly.eval_const]
  | h :: _, 0, hh => hh h (List.mem_cons_self ..)
  | _ :: r, i + 1, hh => nth_nonneg rho r i (fun h m => hh h (List.mem_cons_of_mem _ m))

theorem prodOf_nonneg (rho : Nat -> Int) (hs : List Poly) (hh : ∀ h ∈ hs, 0 <= h.eval rho) :
    forall (is : List Nat), 0 <= (prodOf hs is).eval rho
  | [] => by simp [prodOf, Poly.eval_const]
  | i :: r => by
    simp only [prodOf, Poly.eval_mul]
    exact Int.mul_nonneg (nth_nonneg rho hs i hh) (prodOf_nonneg rho hs hh r)

theorem presidual_eval (rho : Nat -> Int) (hs : List Poly) (hh : ∀ h ∈ hs, 0 <= h.eval rho) :
    forall (g : Poly) (c : PCert), (∀ u ∈ c, 0 <= u.1) -> (presidual hs g c).eval rho <= g.eval rho
  | g, [], _ => Int.le_refl _
  | g, u :: r, hk => by
    have ih := presidual_eval rho hs hh (g.add ((prodOf hs u.2).scale (-u.1))) r
      (fun v hv => hk v (List.mem_cons_of_mem _ hv))
    simp only [presidual]
    rw [Poly.eval_add, Poly.eval_scale] at ih
    have : 0 <= u.1 * (prodOf hs u.2).eval rho :=
      Int.mul_nonneg (hk u (List.mem_cons_self ..)) (prodOf_nonneg rho hs hh u.2)
    rw [Int.neg_mul] at ih; omega

theorem PCert.check_sound (hs : List Poly) (g : Poly) (c : PCert) (h : c.check hs g = true) :
    Entails hs g := by
  intro rho hh
  simp only [PCert.check, Bool.and_eq_true, List.all_eq_true, decide_eq_true_eq] at h
  have := presidual_eval rho hs hh g c h.1
  have := Poly.nonneg_eval rho _ h.2
  omega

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
  | len (a : Nat)
  | get (a : Nat) (i : Ex)
  | div (a : Ex) (d : Nat)
  | fit (lo : Int) (m : Nat) (a : Ex)
  /-- Relation `k` of the state on the words `a` and `b` hold: an order's
  `before`, which the body reads and no run writes. -/
  | rel (k : Nat) (a b : Ex)
  /-- Function `k` on the arrays `as` and the words of the locals `ws`. -/
  | call (k : Nat) (as ws : List Nat)

/-- `v / d` rounded toward zero, as Vyrn's `/` divides. -/
def Ex.tdiv (v : Int) (d : Nat) : Int := if v < 0 then -((-v) / (d : Int)) else v / (d : Int)

def Ex.eval (rho : Env) : Ex -> Word
  | .var k => rho.v k
  | .lit v => Word.ofInt v
  | .add a b => (a.eval rho).add (b.eval rho)
  | .sub a b => (a.eval rho).sub (b.eval rho)
  | .mul a b => (a.eval rho).mul (b.eval rho)
  | .neg a => (a.eval rho).neg
  | .lt a b => Word.ofBool (decide ((a.eval rho).val < (b.eval rho).val))
  | .le a b => Word.ofBool (decide ((a.eval rho).val <= (b.eval rho).val))
  | .eq a b => Word.ofBool (decide ((a.eval rho).val = (b.eval rho).val))
  | .ne a b => Word.ofBool (decide (Ne (a.eval rho).val (b.eval rho).val))
  | .and a b => Word.ofBool ((a.eval rho).truth && (b.eval rho).truth)
  | .or a b => Word.ofBool ((a.eval rho).truth || (b.eval rho).truth)
  | .not a => Word.ofBool (!(a.eval rho).truth)
  | .len a => Word.wrap (rho.a a).length
  | .get a i => if (i.eval rho).val < 0 then Word.wrap 0 else (rho.a a).getD (i.eval rho).val.toNat (Word.wrap 0)
  | .div a d => Word.ofInt (Ex.tdiv (a.eval rho).val d)
  | .fit lo m a => Word.ofInt (((a.eval rho).val - lo) % (m : Int) + lo)
  | .rel k a b => Word.ofBool (rho.r k (a.eval rho) (b.eval rho))
  | .call k as ws => rho.c k (as.map rho.a) (ws.map rho.v)

/-- The bounds `[lo, hi)` every value of `e` lies in, whatever the locals
hold (`Ex.eval_win`): `Int64`'s for `+ - *` and `-`, which wrap into it, a
`fit`'s window where it holds 0 and lies in `Word`, a quotient's operand's,
and `Word`'s otherwise. -/
def Ex.win : Ex -> Int × Int
  | .add _ _ => (-9223372036854775808, 9223372036854775808)
  | .sub _ _ => (-9223372036854775808, 9223372036854775808)
  | .mul _ _ => (-9223372036854775808, 9223372036854775808)
  | .neg _ => (-9223372036854775808, 9223372036854775808)
  | .div a _ => a.win
  | .fit lo m _ =>
    if decide (-9223372036854775808 <= lo) && decide (lo <= 0) && decide (0 < lo + (m : Int))
        && decide (lo + (m : Int) <= 18446744073709551616)
    then (lo, lo + (m : Int)) else (-9223372036854775808, 18446744073709551616)
  | _ => (-9223372036854775808, 18446744073709551616)

/-! A typing: the window each slot and each array's elements keep. -/

def wordWin : Int × Int := (-9223372036854775808, 18446744073709551616)

/-- Windows by slot or by array; a window counts only where it holds 0 and
lies in `Word`, and `Word` stands for every other. -/
structure Typing where
  v : List (Prod Nat (Prod Int Int))
  a : List (Prod Nat (Prod Int Int))
  /-- The relations that are orders' `before`: none holds both ways. -/
  o : List Nat
  /-- `(t, a, b)`: relation `t` is `a`, then `b` among the pairs `a` ties,
  as `before<Then<A, B>>` is. -/
  t : List (Prod Nat (Prod Nat Nat))

def winOf (l : List (Prod Nat (Prod Int Int))) (x : Nat) : Int × Int :=
  match l.find? (fun p => Nat.beq p.1 x) with
  | some (_, lo, hi) =>
    if decide (-9223372036854775808 <= lo) && decide (lo <= 0) && decide (0 < hi)
        && decide (hi <= 18446744073709551616) then (lo, hi) else wordWin
  | none => wordWin

/-- The relations of `rho` keep the laws `T` states of them: an order's
holds one way at most, and a `Then`'s is its parts' in turn. -/
def Env.lawful (T : Typing) (rho : Env) : Prop :=
  (∀ k ∈ T.o, ∀ x y, rho.r k x y = true -> rho.r k y x = false) /\
  (∀ p ∈ T.t, ∀ x y, rho.r p.1 x y = (rho.r p.2.1 x y || (!rho.r p.2.1 y x && rho.r p.2.2 x y)))

/-- Every slot and every element of `rho` lies in its window under `T`, and
its relations keep `T`'s laws. -/
def Env.typed (T : Typing) (rho : Env) : Prop :=
  (∀ x, (winOf T.v x).1 <= (rho.v x).val /\ (rho.v x).val < (winOf T.v x).2) /\
  (∀ a, ∀ w ∈ rho.a a, (winOf T.a a).1 <= w.val /\ w.val < (winOf T.a a).2) /\
  rho.lawful T

/-- The bounds every value of `e` lies in where the locals are typed by `T`
(`Ex.eval_winT`): a slot's or an array's window, a literal's own, `[0, 2)`
for a comparison and a connective, and `Ex.win` otherwise. -/
def Ex.winT (T : Typing) : Ex -> Int × Int
  | .var x => winOf T.v x
  | .get a _ => winOf T.a a
  | .lit v =>
    if decide (-9223372036854775808 <= v) && decide (v <= 0) then (v, 1)
    else if decide (0 <= v) && decide (v < 18446744073709551616) then (0, v + 1) else wordWin
  | .lt _ _ => (0, 2)
  | .le _ _ => (0, 2)
  | .eq _ _ => (0, 2)
  | .ne _ _ => (0, 2)
  | .and _ _ => (0, 2)
  | .or _ _ => (0, 2)
  | .not _ => (0, 2)
  | .rel _ _ _ => (0, 2)
  | .div a _ => a.winT T
  | .add a b => (Ex.add a b).win
  | .sub a b => (Ex.sub a b).win
  | .mul a b => (Ex.mul a b).win
  | .neg a => (Ex.neg a).win
  | .fit lo m a => (Ex.fit lo m a).win
  | .len a => (Ex.len a).win
  | .call _ _ _ => wordWin

/-- A formula over the locals' values. `tru x a b` reads local `x` as a
Boolean; `all k lo hi b` and `any k lo hi b` bind local `k` to each `Word`
value in `[lo, hi)`, and to one. -/
inductive F where
  | tt
  | atom (l : Poly)
  | and (a b : F)
  | imp (h b : F)
  | tru (x : Nat) (a b : F)
  | all (k : Nat) (lo hi : Poly) (b : F)
  | any (k : Nat) (lo hi : Poly) (b : F)
  /-- The relations keep the laws of the orders `o` and the `Then`s `t`
  (`Env.lawful`): a premise `Pf.law` reads at any relation atom. -/
  | laws (o : List Nat) (t : List (Prod Nat (Prod Nat Nat)))

def F.holds (rho : Env) : F -> Prop
  | .tt => True
  | .atom l => 0 <= l.eval rho.vals
  | .and a b => a.holds rho /\ b.holds rho
  | .imp h b => h.holds rho -> b.holds rho
  | .tru x a b => ((rho.v x).truth = true -> a.holds rho) /\ ((rho.v x).truth = false -> b.holds rho)
  | .all k lo hi b => forall w : Word, lo.eval rho.vals <= w.val -> w.val < hi.eval rho.vals ->
    b.holds (rho.set k w)
  | .any k lo hi b => exists w : Word, lo.eval rho.vals <= w.val /\ w.val < hi.eval rho.vals /\
    b.holds (rho.set k w)
  | .laws o t => rho.lawful ⟨[], [], o, t⟩

/-- A statement of the toy fragment. A `check` holds when each `Poly` is
`>= 0` over the locals' integer values; a loop carries its invariant, which
only proofs read. -/
inductive Stmt where
  | skip
  | set (x : Nat) (e : Ex)
  | seq (a b : Stmt)
  | ite (c : Ex) (a b : Stmt)
  | loop (inv : F) (body : Stmt)
  | brk
  | cont
  | ret (e : Ex)
  | check (c : List Poly)
  | store (a : Nat) (i e : Ex)
  | push (a : Nat) (e : Ex)
  | pop (a : Nat)
  | trap
  /-- Goes on where `f` holds, and runs out of fuel elsewhere: a call takes on
  the callee's proved result clause this way, so a proof that assumes it
  covers every run where each callee keeps its clause. -/
  | assume (f : F)

def winSub (w v : Int × Int) : Bool := decide (v.1 <= w.1) && decide (w.2 <= v.2)

/-- Whether every value `p` writes lies in its target's window under `T`, so a
run of `p` keeps the locals typed (`Stmt.run_typed`). -/
def Stmt.typed (T : Typing) : Stmt -> Bool
  | .set x e => winSub (e.winT T) (winOf T.v x)
  | .seq a b => a.typed T && b.typed T
  | .ite _ a b => a.typed T && b.typed T
  | .loop _ b => b.typed T
  | .store a _ e => winSub (e.winT T) (winOf T.a a)
  | .push a e => winSub (e.winT T) (winOf T.a a)
  | _ => true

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
  | ret (v : Word)

/-- A computation over the locals; the `Nat` is fuel. -/
abbrev Run (A : Type) := Env -> Nat -> Outcome (Prod A Env)

def holdsB (l : List Poly) (rho : Env) : Bool := l.all (fun a => decide (0 <= a.eval rho.vals))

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

noncomputable def Stmt.run : Stmt -> Run Ctl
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
  | .store a i e, s, _ =>
    cond (decide (0 <= (i.eval s).val) && decide ((i.eval s).val < (s.a a).length))
      (.ok (.next, s.seta a ((s.a a).set (i.eval s).val.toNat (e.eval s)))) (.trap .check)
  | .push a e, s, _ =>
    cond (decide ((s.a a).length < 9223372036854775807)) (.ok (.next, s.seta a (s.a a ++ [e.eval s]))) .out
  | .pop a, s, _ =>
    cond (decide ((s.a a).length <= 9223372036854775807)) (.ok (.next, s.seta a (s.a a).dropLast)) .out
  | .trap, _, _ => .trap .panic
  | .assume f, s, _ => open Classical in if f.holds s then .ok (.next, s) else .out

/-- A function's result: the value it returns, a trap, or out of fuel. -/
noncomputable def exec (p : Stmt) (s : Env) (fuel : Nat) : Outcome Int :=
  match p.run s fuel with
  | .ok (.ret v, _) => .ok v.val
  | .ok _ => .trap .panic
  | .trap t => .trap t
  | .out => .out

/-- Partial correctness: from a state `pre` admits, `p` returns a value `post`
admits, never traps and never falls off its end; it may run out of fuel. -/
def Triple (pre : Env -> Prop) (p : Stmt) (post : Word -> Env -> Prop) : Prop :=
  forall s f, pre s ->
    match p.run s f with
    | .ok (.ret v, s') => post v s'
    | .ok _ => False
    | .trap _ => False
    | .out => True

/-- A run that returns a value `post` refutes disproves the triple. -/
theorem Triple.refute {pre : Env -> Prop} {p : Stmt} {post : Word -> Env -> Prop}
    (s : Env) (f : Nat) (v : Word) (s' : Env) (hrun : p.run s f = .ok (.ret v, s'))
    (hpre : pre s) (hpost : Not (post v s')) : Not (Triple pre p post) := fun h => by
  have := h s f hpre; rw [hrun] at this; exact hpost this

/-! The verification conditions of the toy fragment, by weakest precondition. -/

def F.ff : F := .atom (Poly.const (-1))

/-- The conjunction of `0 <= l` for each `l`. -/
def F.conj : List Poly -> F
  | [] => .tt
  | l :: r => .and (.atom l) (F.conj r)

/-- No atom reads local `x` or an element at it, and no binder binds `x`. -/
def F.free (x : Nat) : F -> Bool
  | .tt => true
  | .atom l => l.free x
  | .and a b => a.free x && b.free x
  | .imp h b => h.free x && b.free x
  | .tru y a b => !Nat.beq y x && a.free x && b.free x
  | .all k lo hi b => !Nat.beq k x && lo.free x && hi.free x && b.free x
  | .any k lo hi b => !Nat.beq k x && lo.free x && hi.free x && b.free x
  | .laws _ _ => true

def F.subst (x : Nat) (e : Poly) : F -> Option F
  | .tt => some .tt
  | .atom l => if decide (x < atoms) && l.clean x then some (.atom (l.subst x e)) else none
  | .and a b => do some (.and (<- a.subst x e) (<- b.subst x e))
  | .imp h b => do some (.imp (<- h.subst x e) (<- b.subst x e))
  | .tru y a b => if y = x then none else do some (.tru y (<- a.subst x e) (<- b.subst x e))
  | .all k lo hi b =>
    if !Nat.beq k x && e.free k && decide (x < atoms) && lo.clean x && hi.clean x then
      do some (.all k (lo.subst x e) (hi.subst x e) (<- b.subst x e))
    else none
  | .any k lo hi b =>
    if !Nat.beq k x && e.free k && decide (x < atoms) && lo.clean x && hi.clean x then
      do some (.any k (lo.subst x e) (hi.subst x e) (<- b.subst x e))
    else none
  | .laws o t => some (.laws o t)

/-- The atom whose word `e` is: a local, or an element at a local or a literal. -/
def Ex.wordAt : Ex -> Option Nat
  | .var k => if k < atoms then some k else none
  | .get a (.var x) => if x < wide then some (getAt a x) else none
  | .get a (.lit n) => if 0 <= n /\ n < (wide : Int) then some (litAt a n.toNat) else none
  | _ => none

/-- The polynomial of an expression of `+`, `-`, `*` and negation over locals
and reads of arrays. -/
def Ex.poly : Ex -> Option Poly
  | .var k => if k < atoms then some (Poly.var k) else none
  | .len a => some (Poly.var (lenAt a))
  | .get a (.var x) => if x < wide then some (Poly.var (getAt a x)) else none
  | .get a (.lit n) => if 0 <= n /\ n < (wide : Int) then some (Poly.var (litAt a n.toNat)) else none
  | .lit v => some (Poly.const v)
  | .add a b => do some ((<- a.poly).add (<- b.poly))
  | .sub a b => do some ((<- a.poly).add ((<- b.poly).scale (-1)))
  | .neg a => do some ((<- a.poly).scale (-1))
  | .mul a b => do some ((<- a.poly).mul (<- b.poly))
  | .fit _ _ a => a.poly
  | .rel k a b => do
    let x <- a.wordAt
    let y <- b.wordAt
    if x < span /\ y < span then some (Poly.var (relAt k x y)) else none
  | _ => none

def range (l : Poly) : F :=
  .and (.atom (l.add (Poly.const 9223372036854775808)))
    (.atom ((l.scale (-1)).add (Poly.const 9223372036854775807)))

/-- `lo <= l < lo + m`: `l` within the window a width of `m` values from `lo`
holds, so wrapping into it keeps `l`. -/
def window (lo : Int) (m : Nat) (l : Poly) : F :=
  .and (.atom (l.add (Poly.const (-lo))))
    (.atom ((l.scale (-1)).add (Poly.const (lo + (m : Int) - 1))))

/-- Every intermediate value of `e` stays in `Word`, and each value `fit`
wraps stays in its window, so no operation wraps. -/
def Ex.fits : Ex -> F
  | .var _ => .tt
  | .lit v => range (Poly.const v)
  | .add a b => .and (.and a.fits b.fits) (match (Ex.add a b).poly with | some l => range l | none => F.ff)
  | .sub a b => .and (.and a.fits b.fits) (match (Ex.sub a b).poly with | some l => range l | none => F.ff)
  | .neg a => .and a.fits (match (Ex.neg a).poly with | some l => range l | none => F.ff)
  | .mul a b => .and (.and a.fits b.fits) (match (Ex.mul a b).poly with | some l => range l | none => F.ff)
  | .len _ => .tt
  | .get _ i => i.fits
  | .fit lo m a => .and a.fits (match a.poly with | some l => .and (range l) (window lo m l) | none => F.ff)
  | .rel _ a b => .and a.fits b.fits
  | _ => F.ff

/-- `q` with each `tru x` resolved by the comparison `0 <= t` (true) or `0 <= f`
(false), whose disjunction holds. `none` where an atom or a premise reads `x`,
or a binder binds a local `x`, `t` or `f` reads. -/
def F.resolve (x : Nat) (t f : Poly) : F -> Option F
  | .tt => some .tt
  | .atom l => if l.free x then some (.atom l) else none
  | .and a b => do some (.and (<- a.resolve x t f) (<- b.resolve x t f))
  | .imp h b => if h.free x then do some (.imp h (<- b.resolve x t f)) else none
  | .tru y a b =>
    if y = x then do some (.and (.imp (.atom t) (<- a.resolve x t f)) (.imp (.atom f) (<- b.resolve x t f)))
    else do some (.tru y (<- a.resolve x t f) (<- b.resolve x t f))
  | .all k lo hi b =>
    if !Nat.beq k x && lo.free x && hi.free x && t.free k && f.free k then
      do some (.all k lo hi (<- b.resolve x t f))
    else none
  | .any k lo hi b =>
    if !Nat.beq k x && lo.free x && hi.free x && t.free k && f.free k then
      do some (.any k lo hi (<- b.resolve x t f))
    else none
  | .laws o t => some (.laws o t)

/-- What must hold before `set x c`, for a comparison `c`, for `q` to hold after. -/
def cmpF (x : Nat) : Ex -> F -> Option F
  | .lt a b, q => do
    let la <- a.poly; let lb <- b.poly
    some (.and (.and a.fits b.fits) (<- q.resolve x
      ((lb.add (la.scale (-1))).add (Poly.const (-1))) ((la.add (lb.scale (-1))))))
  | .le a b, q => do
    let la <- a.poly; let lb <- b.poly
    some (.and (.and a.fits b.fits) (<- q.resolve x
      (lb.add (la.scale (-1))) ((la.add (lb.scale (-1))).add (Poly.const (-1)))))
  | .rel k a b, q => do
    let l <- (Ex.rel k a b).poly
    some (.and (.and a.fits b.fits) (<- q.resolve x (l.add (Poly.const (-1))) (l.scale (-1))))
  | _, _ => none

/-- `q` at each value `x` may take where `d * x` lies within `d - 1` of `l`
toward zero: the value of `l / d` rounded toward zero. -/
def divQ (x : Nat) (l : Poly) (d : Nat) (w : Int × Int) (q : F) : F :=
  let dx := (Poly.var x).scale (d : Int)
  .all x (Poly.const w.1) (Poly.const w.2)
    (.and (.imp (.atom l) (.imp (.atom (l.add (dx.scale (-1))))
        (.imp (.atom ((dx.add (Poly.const ((d : Int) - 1))).add (l.scale (-1)))) q)))
      (.imp (.atom ((l.scale (-1)).add (Poly.const (-1))))
        (.imp (.atom ((l.add (dx.scale (-1))).add (Poly.const ((d : Int) - 1))))
          (.imp (.atom (dx.add (l.scale (-1)))) q))))

/-- What must hold before `set x (a / d)` for `q` to hold after: `q` at each
value the quotient may take, which binds `x`, so no formula is substituted. -/
def divF (x : Nat) : Ex -> F -> Option F
  | .div a d, q => do
    let la <- a.poly
    if decide (x < atoms) && la.free x && decide (1 <= d) then some (.and a.fits (divQ x la d a.win q)) else none
  | _, _ => none

/-- `q` at the value `x` takes where `x` equals `l`. -/
def eqQ (x : Nat) (l : Poly) (w : Int × Int) (q : F) : F :=
  .all x (Poly.const w.1) (Poly.const w.2)
    (.imp (.atom ((Poly.var x).add (l.scale (-1)))) (.imp (.atom (l.add ((Poly.var x).scale (-1)))) q))

/-- `q` with each branch on local `x` read as `x >= 1` (true) or `x <= 0`
(false), which holds where `x` lies in `[0, 2)`. -/
def F.split (x : Nat) : F -> F
  | .tru y a b =>
    if Nat.beq y x then
      .and (.imp (.atom ((Poly.var x).add (Poly.const (-1)))) (a.split x))
        (.imp (.atom ((Poly.var x).scale (-1))) (b.split x))
    else .tru y (a.split x) (b.split x)
  | .and a b => .and (a.split x) (b.split x)
  | .imp h b => .imp (h.split x) (b.split x)
  | .all k lo hi b => if Nat.beq k x then .all k lo hi b else .all k lo hi (b.split x)
  | .any k lo hi b => if Nat.beq k x then .any k lo hi b else .any k lo hi (b.split x)
  | q => q

/-- The value a `set x e` writes where the logic reads none of `e`: every
value of its window, a branch on `x` split where the window is `[0, 2)`. -/
def havoc (x : Nat) (e : Ex) (q : F) : F :=
  .all x (Poly.const e.win.1) (Poly.const e.win.2)
    (if decide (x < atoms) && decide (0 <= e.win.1) && decide (e.win.2 <= 2) then q.split x else q)

/-- What must hold before `set x e` for `q` to hold after: `q` with `e`
substituted, or, where `q` reads an element at `x`, which `subst` refuses,
`q` at each value equal to `e`, which binds `x`. -/
def setF (x : Nat) (e : Ex) (q : F) : Option F :=
  match e.poly with
  | some l => match q.subst x l with
    | some q' => some (.and e.fits q')
    | none => match cmpF x e q with
      | some q' => some q'
      | none => if decide (x < atoms) && l.free x then some (.and e.fits (eqQ x l e.win q)) else none
  | none => match e with
    | .div _ _ => divF x e q
    | _ => match cmpF x e q with
      | some q' => some q'
      | none => some (havoc x e q)

/-- The index element atom `c` of array `a` reads: a local or a literal. -/
def elemIdx (a c : Nat) : Option Poly :=
  if decide (atoms <= c) && Nat.beq ((c - atoms) / 3 / wide) a then
    match (c - atoms) % 3 with
    | 1 => some (Poly.var ((c - atoms) / 3 % wide))
    | 2 => some (Poly.const (((c - atoms) / 3 % wide : Nat) : Int))
    | _ => none
  else none

/-- Whether the word atom `d` is an element of array `a`. -/
def readsArr (a d : Nat) : Bool :=
  decide (atoms <= d) && !decide ((d - atoms) % 3 = 0) && Nat.beq ((d - atoms) / 3 / wide) a

/-- Whether `c` is a relation atom with a part that is an element of array `a`. -/
def relOn (a c : Nat) : Bool := isRel c && (readsArr a (relX c) || readsArr a (relY c))

/-- No term with a nonzero coefficient reads an element of array `a`. -/
def Poly.noElem (a : Nat) (p : Poly) : Bool :=
  p.ts.all (fun t => decide (t.2 = 0) || t.1.all (fun c => (elemIdx a c).isNone && !relOn a c))

/-- No term with a nonzero coefficient reads array `a`. -/
def Poly.off (a : Nat) (p : Poly) : Bool :=
  p.ts.all (fun t => decide (t.2 = 0) ||
    t.1.all (fun c => (elemIdx a c).isNone && !Nat.beq c (lenAt a) && !relOn a c))

/-- No term with a nonzero coefficient is a relation atom over an element of `a`. -/
def Poly.relFree (a : Nat) (p : Poly) : Bool :=
  p.ts.all (fun t => decide (t.2 = 0) || t.1.all (fun c => !relOn a c))

/-- The element atoms of array `a` that a polynomial reads, in order, so the
cases of `upd1` do not hang on the order of its terms. -/
def Poly.elems (a : Nat) (p : Poly) : List Nat :=
  p.ts.foldr (fun t acc => cond (decide (t.2 = 0)) acc
    (t.1.foldr (fun c acc => cond (elemIdx a c).isSome (Mono.ins c acc) acc) acc)) []

/-- Whether atom `c` holds a word: a local or an element. -/
def wordy (c : Nat) : Bool := decide (c < atoms) || !decide ((c - atoms) % 3 = 0)

/-- The atom `ren` maps `c` to, by its first pair; `c` where none does. -/
def renOf (ren : List (Prod Nat Nat)) (c : Nat) : Nat :=
  match ren.find? (fun p => Nat.beq p.1 c) with
  | some p => p.2
  | none => c

def Mono.renAll (ren : List (Prod Nat Nat)) : Mono -> Poly
  | [] => Poly.const 1
  | c :: r => (Poly.var (renOf ren c)).mul (Mono.renAll ren r)

/-- `p` with each atom `c` read as `renOf ren c`. -/
def Poly.renAll (ren : List (Prod Nat Nat)) (p : Poly) : Poly :=
  p.ts.foldr (fun t acc => acc.add ((Mono.renAll ren t.1).scale t.2)) (Poly.const p.c)

/-- The relation atoms over an element of array `a` that a polynomial reads,
sorted, as `Poly.elems` lists the elements. -/
def Poly.rels (a : Nat) (p : Poly) : List Nat :=
  p.ts.foldr (fun t acc => cond (decide (t.2 = 0)) acc
    (t.1.foldr (fun c acc => cond (relOn a c) (Mono.ins c acc) acc) acc)) []

/-- An atom whose word is `0` in every state, as a length's is: the word a
`pop` leaves past the array's end. -/
def zeroW : Nat := lenAt 0

/-- Whether `v` is the word atom `w`, a local or an element of an array other
than `a`, which a relation atom may hold as a part, or `0` and `w` is
`zeroW`. -/
def wOk (a : Nat) (v : Poly) (w : Nat) : Bool :=
  (decide (v.c = 0) && decide (v.ts = [([w], 1)]) && decide (w < span) && wordy w && !readsArr a w) ||
  (decide (v.c = 0) && decide (v.ts = []) && Nat.beq w zeroW)

/-- The atom `v` is, where it is one; `zeroW` otherwise. -/
def vWord (v : Poly) : Nat :=
  match v.ts with
  | [([w], _)] => w
  | _ => zeroW

/-- A part `p` of a relation atom once array `a` holds the word atom `w` at
index `j`: `w` where `p` is the element at `j`, else `p`, by cases on the
element's index. -/
def relPart (a : Nat) (j : Poly) (w p : Nat) (K : Nat -> F) : F :=
  match elemIdx a p with
  | none => K p
  | some t =>
    .and (.imp (.atom ((t.add (j.scale (-1))).add (Poly.const (-1)))) (K p))
      (.and (.imp (.atom ((j.add (t.scale (-1))).add (Poly.const (-1)))) (K p))
        (.imp (.atom (t.add (j.scale (-1)))) (.imp (.atom (j.add (t.scale (-1)))) (K w))))

/-- `0 <= l` after array `a` changes to hold `v` at index `j` and to have
length `L`, each other element in place, as a formula before the change: a
case on each element atom of `rs`, whether its index is `j`. `keeps` and `eqs`
are the atoms decided so far, and `ren` the relation atoms, each with the
atom before the change that holds its value. -/
def upd1 (a : Nat) (j v L : Poly) (w : Nat) :
    List Nat -> List Nat -> List Nat -> List (Prod Nat Nat) -> Poly -> F
  | [], _, eqs, ren, l => .atom (((eqs.foldr (fun c acc => acc.subst c v) l).renAll ren).subst (lenAt a) L)
  | c :: rs, keeps, eqs, ren, l =>
    if relOn a c then
      if ren.any (fun p => Nat.beq p.1 c) then upd1 a j v L w rs keeps eqs ren l
      else relPart a j w (relX c) (fun x => relPart a j w (relY c) (fun y =>
        upd1 a j v L w rs keeps eqs ((c, relAt (relK c) x y) :: ren) l))
    else
    if keeps.elem c || eqs.elem c then upd1 a j v L w rs keeps eqs ren l else
    match elemIdx a c with
    | none => upd1 a j v L w rs keeps eqs ren l
    | some t =>
      .and (.imp (.atom ((t.add (j.scale (-1))).add (Poly.const (-1)))) (upd1 a j v L w rs (c :: keeps) eqs ren l))
        (.and (.imp (.atom ((j.add (t.scale (-1))).add (Poly.const (-1)))) (upd1 a j v L w rs (c :: keeps) eqs ren l))
          (.imp (.atom (t.add (j.scale (-1)))) (.imp (.atom (j.add (t.scale (-1))))
            (upd1 a j v L w rs keeps (c :: eqs) ren l))))

/-- `q` after array `a` changes to hold `v` at index `j` and to have length
`L`, as a formula before the change. `none` where a binder's bounds read an
element of `a`, or `j`, `v` or `L` reads a local a binder binds. -/
def F.upd (a : Nat) (j v L : Poly) : F -> Option F
  | .tt => some .tt
  | .atom l => if l.relFree a || wOk a v (vWord v) then
      some (upd1 a j v L (vWord v) (l.elems a ++ l.rels a) [] [] [] l) else none
  | .and p q => do some (.and (<- p.upd a j v L) (<- q.upd a j v L))
  | .imp p q => do some (.imp (<- p.upd a j v L) (<- q.upd a j v L))
  | .tru x p q => do some (.tru x (<- p.upd a j v L) (<- q.upd a j v L))
  | .all k lo hi b =>
    if j.free k && v.free k && L.free k && lo.noElem a && hi.noElem a then
      do some (.all k (lo.subst (lenAt a) L) (hi.subst (lenAt a) L) (<- b.upd a j v L))
    else none
  | .any k lo hi b =>
    if j.free k && v.free k && L.free k && lo.noElem a && hi.noElem a then
      do some (.any k (lo.subst (lenAt a) L) (hi.subst (lenAt a) L) (<- b.upd a j v L))
    else none
  | .laws o t => some (.laws o t)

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
    let (qb, ob) <- wp R b ⟨inv, Q.next, inv, Q.ret⟩
    some (inv, .imp inv qb :: ob)
  | .brk, Q => some (Q.brk, [])
  | .cont, Q => some (Q.cont, [])
  | .ret e, Q => do some (.and e.fits (<- Q.ret.subst R (<- e.poly)), [])
  | .check c, Q => some (.and (F.conj c) Q.next, [])
  | .assume f, Q => some (.imp f Q.next, [])
  | .store a i e, Q => do
    let j <- i.poly
    let v <- e.poly
    let L := Poly.var (lenAt a)
    if v.off a then
      some (.and (.and (.and i.fits e.fits) (F.conj [j, (L.add (j.scale (-1))).add (Poly.const (-1))]))
        (<- Q.next.upd a j v L), [])
    else none
  | .push a e, Q => do
    let v <- e.poly
    let L := Poly.var (lenAt a)
    let room := (L.scale (-1)).add (Poly.const 9223372036854775806)
    if v.off a then some (.and e.fits (.imp (.atom room) (<- Q.next.upd a L v (L.add (Poly.const 1)))), []) else none
  | .pop a, Q => do
    let L := Poly.var (lenAt a)
    let q <- Q.next.upd a (L.add (Poly.const (-1))) (Poly.const 0) (L.add (Poly.const (-1)))
    some (.and (.imp (.atom (L.add (Poly.const (-1)))) q) (.imp (.atom (L.scale (-1))) Q.next), [])
  | .trap, _ => some (F.ff, [])

def Post.holds (R : Nat) (Q : Post) : Outcome (Prod Ctl Env) -> Prop
  | .ok (.next, s) => Q.next.holds s
  | .ok (.brk, s) => Q.brk.holds s
  | .ok (.cont, s) => Q.cont.holds s
  | .ok (.ret v, s) => Q.ret.holds (s.set R v)
  | .trap _ => False
  | .out => True

/-- `hs` with the premise `h`, each conjunct of it a premise of its own. -/
def addHyp : F -> List F -> List F
  | .tt, hs => hs
  | .and a b, hs => addHyp b (addHyp a hs)
  | .atom l, hs => .atom l :: hs
  | .imp a b, hs => .imp a b :: hs
  | .tru x a b, hs => .tru x a b :: hs
  | .all k lo hi b, hs => .all k lo hi b :: hs
  | .any k lo hi b, hs => .any k lo hi b :: hs
  | .laws o t, hs => .laws o t :: hs

/-- No atom reads local `x` where `x` is not bound inside: a binder of `x`
reads its own. -/
def F.keeps (x : Nat) : F -> Bool
  | .tt => true
  | .atom l => l.free x
  | .and a b => a.keeps x && b.keeps x
  | .imp h b => h.keeps x && b.keeps x
  | .tru y a b => !Nat.beq y x && a.keeps x && b.keeps x
  | .all k lo hi b => lo.free x && hi.free x && (Nat.beq k x || b.keeps x)
  | .any k lo hi b => lo.free x && hi.free x && (Nat.beq k x || b.keeps x)
  | .laws _ _ => true

/-- The goals of a formula under premises `hs`: each premises and a goal that
is an atom or binds a local. An `all` whose local no premise binds takes the
local as it stands, its range as premises; the premises that read the
local's old value go. -/
def F.goals : F -> List F -> Option (List (Prod (List F) F))
  | .tt, _ => some []
  | .atom l, hs => some [(hs, .atom l)]
  | .and a b, hs => do some ((<- a.goals hs) ++ (<- b.goals hs))
  | .imp h b, hs => b.goals (addHyp h hs)
  | .tru x a b, hs => if x < atoms then do
      some ((<- a.goals (addHyp (.atom ((Poly.var x).add (Poly.const (-1)))) hs))
        ++ (<- a.goals (addHyp (.atom ((Poly.scale (-1) (Poly.var x)).add (Poly.const (-1)))) hs))
        ++ (<- b.goals (addHyp (.atom (Poly.scale (-1) (Poly.var x))) (addHyp (.atom (Poly.var x)) hs))))
    else none
  | .all k lo hi b, hs =>
    if k < atoms && lo.free k && hi.free k && hs.all (fun h => h.free k || !h.keeps k) then
      b.goals (addHyp (.atom ((hi.add (Poly.scale (-1) (Poly.var k))).add (Poly.const (-1))))
        (addHyp (.atom ((Poly.var k).add (Poly.scale (-1) lo))) (hs.filter (F.keeps k))))
    else some [(hs, .all k lo hi b)]
  | .any k lo hi b, hs => some [(hs, .any k lo hi b)]
  | .laws _ _, _ => none

def goalsAll : List F -> Option (List (Prod (List F) F))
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

/-- The atoms among the premises, in order. -/
def atomsOf : List F -> List Poly
  | [] => []
  | .atom l :: r => l :: atomsOf r
  | _ :: r => atomsOf r

/-- The premise numbered `j`; `tt` past the end. -/
def nthF : List F -> Nat -> F
  | [], _ => .tt
  | h :: _, 0 => h
  | _ :: r, j + 1 => nthF r j

/-- Word atom `c` with local `k` read as local `y`. -/
def ren0 (k y c : Nat) : Nat :=
  if c = k then y else if dep0 k c = true then getAt ((c - atoms) / 3 / wide) y else c

/-- Atom `c` with local `k` read as local `y`, in each part of a relation
atom too; a relation atom whose renamed parts leave `span` stays. -/
def ren1 (k y c : Nat) : Nat :=
  if isRel c = true then
    if ren0 k y (relX c) < span /\ ren0 k y (relY c) < span
    then relAt (relK c) (ren0 k y (relX c)) (ren0 k y (relY c)) else c
  else ren0 k y c

def Mono.ren (k y : Nat) (m : Mono) : Mono := m.foldr (fun c acc => Mono.ins (ren1 k y c) acc) []

def Poly.ren (k y : Nat) (p : Poly) : Poly :=
  ⟨p.c, p.ts.foldr (fun t acc => addT (Mono.ren k y t.1, t.2) acc) []⟩

/-- `f` with local `k` read as local `y`; `none` where a binder binds `k` or
`y`, or a `tru` reads `k`. -/
def F.ren (k y : Nat) : F -> Option F
  | .tt => some .tt
  | .atom l => some (.atom (l.ren k y))
  | .and a b => do some (.and (<- a.ren k y) (<- b.ren k y))
  | .imp a b => do some (.imp (<- a.ren k y) (<- b.ren k y))
  | .tru x a b => if Nat.beq x k then none else do some (.tru x (<- a.ren k y) (<- b.ren k y))
  | .all j lo hi b =>
    if Nat.beq j k || Nat.beq j y then none else do some (.all j (lo.ren k y) (hi.ren k y) (<- b.ren k y))
  | .any j lo hi b =>
    if Nat.beq j k || Nat.beq j y then none else do some (.any j (lo.ren k y) (hi.ren k y) (<- b.ren k y))
  | .laws o t => some (.laws o t)

/-- The body `b` of a binder of local `k`, at the value of local `y`. -/
def F.inst (k y : Nat) (b : F) : Option F :=
  if decide (k < atoms) && decide (y < atoms) && decide (y < wide) && !Nat.beq y k then
    match b.ren k y with
    | some b' => if b'.free k then some b' else none
    | none => none
  else none

/-- `y - lo`, which is `>= 0` where `lo <= y`. -/
def geq (y : Nat) (lo : Poly) : Poly := (Poly.var y).add (lo.scale (-1))
/-- `hi - 1 - y`, which is `>= 0` where `y < hi`. -/
def below (y : Nat) (hi : Poly) : Poly := (hi.add (Poly.const (-1))).add ((Poly.var y).scale (-1))

/-- No premise and not the goal reads local `y`. -/
def fresh (y : Nat) (hs : List F) (g : F) : Bool := decide (y < atoms) && hs.all (F.free y) && g.free y

/-- `y - n`, which is zero where local `y` holds `n`. -/
def eqP (y n : Nat) : Poly := (Poly.var y).add (Poly.const (-(n : Int)))
/-- `a[y] - a[n]`, which is zero where local `y` holds `n`. -/
def eqR (a y n : Nat) : Poly := (Poly.var (getAt a y)).add ((Poly.var (litAt a n)).scale (-1))

/-- `y - z`, which is zero where locals `y` and `z` hold one value. -/
def eqL (y z : Nat) : Poly := (Poly.var y).add ((Poly.var z).scale (-1))

/-- The word atom of local `y`, or of `a[y]` where `el`. -/
def wordOf (a y : Nat) (el : Bool) : Nat := if el then getAt a y else y

/-- Relation `k` on `x` and `w`, `x` in the first part where `left`. -/
def relSide (k x w : Nat) (left : Bool) : Nat := if left then relAt k x w else relAt k w x

/-- `rel(.., a[y] or y, ..) - rel(.., a[z] or z, ..)`, zero where `y` and
`z` hold one value. -/
def eqC (k a y z w : Nat) (el left : Bool) : Poly :=
  (Poly.var (relSide k (wordOf a y el) w left)).add
    ((Poly.var (relSide k (wordOf a z el) w left)).scale (-1))


/-- `rel(.., x, ..) - rel(.., x', ..)`. -/
def eqV (k x x' w : Nat) (left : Bool) : Poly :=
  (Poly.var (relSide k x w left)).add ((Poly.var (relSide k x' w left)).scale (-1))

/-- A proof of a goal from premises. `arith` closes an atom by a certificate
over the atom premises, and `scale k` one more than `k - 1` below the atom
times `k >= 1`, which an integer atom meets; `allI y` and `anyE j y` take a fresh local `y` for a
bound one; `allE j y` and `anyI y` read a binder at local `y`; `snoc y`
splits the last value `y` off a range; `pick y n` takes a fresh local `y`
holding `n`; `same a y n c d` reads `a[y]` as `a[n]` where `c` and `d` show
that `y` holds `n`; `cong k a y z w el left c d` reads relation `k` with the
word of local `y` (of `a[y]` where `el`) as with that of `z` (of `a[z]`),
in its first part where `left` and its second otherwise, the other part `w`,
where `c` and `d` show that `y` and `z` hold one value; `congv k x x' w left c
d` reads relation `k` with word atom `x` as with `x'` where `c` and `d` show
that they hold one value; `cases l p q` proves the goal where `0 <= l`
(`p`) and where `l < 0` (`q`); `relb c p` reads relation atom `c` as `0`
or `1`. -/
inductive Pf where
  | arith (c : PCert)
  | scale (k : Nat) (c : PCert)
  | tt
  | andI (p q : Pf)
  | impI (p : Pf)
  | allI (y : Nat) (p : Pf)
  | snoc (y : Nat) (p : Pf)
  | anyI (y : Nat) (p : Pf)
  | allE (j y : Nat) (p : Pf)
  | anyE (j y : Nat) (p : Pf)
  | impE (j : Nat) (p q : Pf)
  | pick (y n : Nat) (p : Pf)
  /-- A fresh local `y` that holds `l`, which lies in `Int64`. -/
  | letP (y : Nat) (l : Poly) (c d : PCert) (p : Pf)
  | same (a y n : Nat) (c d : PCert) (p : Pf)
  | cong (k a y z w : Nat) (el left : Bool) (c d : PCert) (p : Pf)
  | congv (k x x' w : Nat) (left : Bool) (c d : PCert) (p : Pf)
  | cases (l : Poly) (p q : Pf)
  | relb (c : Nat) (p : Pf)
  /-- The laws premise `j` states give of the relation atom `c`. -/
  | law (j c : Nat) (p : Pf)
  | void (c : PCert)

/-- What the laws of `T` say of the relation atom `c`, `r x y`: where `r`
is an order's, `r y x` does not hold with it; where `r` is `a` then `b`,
`a x y` gives it. -/
def Typing.laws (T : Typing) (c : Nat) : List Poly :=
  (if T.o.contains (relK c) then
    [(Poly.const 1).add (((Poly.var c).add (Poly.var (relAt (relK c) (relY c) (relX c)))).scale (-1))]
  else []) ++
  (T.t.filter (fun p => Nat.beq p.1 (relK c))).map (fun p =>
    (Poly.var c).add ((Poly.var (relAt p.2.1 (relX c) (relY c))).scale (-1)))

def Pf.check : Pf -> List F -> F -> Bool
  | .arith c, hs, .atom l => c.check (atomsOf hs) l
  | .scale k c, hs, .atom l => decide (1 <= k) &&
    c.check (atomsOf hs) ((l.scale (k : Int)).add (Poly.const ((k : Int) - 1)))
  | .tt, _, .tt => true
  | .andI p q, hs, .and a b => p.check hs a && q.check hs b
  | .impI p, hs, .imp h b => p.check (addHyp h hs) b
  | .allI y p, hs, .all k lo hi b => fresh y hs (.all k lo hi b) &&
    match b.inst k y with
    | some b' => p.check (.atom (geq y lo) :: .atom (below y hi) :: hs) b'
    | none => false
  | .snoc y p, hs, .all k lo hi b => (below y hi).nonneg && ((below y hi).scale (-1)).nonneg &&
    match b.inst k y with
    | some b' => p.check hs (.and (.all k lo (hi.add (Poly.const (-1))) b) (.imp (.atom (geq y lo)) b'))
    | none => false
  | .anyI y p, hs, .any k lo hi b =>
    match b.inst k y with
    | some b' => p.check hs (.and (.atom (geq y lo)) (.and (.atom (below y hi)) b'))
    | none => false
  | .allE j y p, hs, g =>
    match nthF hs j with
    | .all k lo hi b =>
      match b.inst k y with
      | some b' => p.check (.imp (.atom (geq y lo)) (.imp (.atom (below y hi)) b') :: hs) g
      | none => false
    | _ => false
  | .anyE j y p, hs, g =>
    match nthF hs j with
    | .any k lo hi b => fresh y hs g &&
      match b.inst k y with
      | some b' => p.check (.atom (geq y lo) :: .atom (below y hi) :: addHyp b' hs) g
      | none => false
    | _ => false
  | .impE j p q, hs, g =>
    match nthF hs j with
    | .imp h b => p.check hs h && q.check (addHyp b hs) g
    | _ => false
  | .pick y n p, hs, g => fresh y hs g && decide (n < wide) &&
    p.check (.atom (eqP y n) :: .atom ((eqP y n).scale (-1)) :: hs) g
  | .letP y l c d p, hs, g => fresh y hs g && l.free y &&
    c.check (atomsOf hs) (l.add (Poly.const 9223372036854775808)) &&
    d.check (atomsOf hs) ((l.scale (-1)).add (Poly.const 9223372036854775807)) &&
    p.check (.atom ((Poly.var y).add (l.scale (-1))) :: .atom (l.add ((Poly.var y).scale (-1))) :: hs) g
  | .same a y n c d p, hs, g => decide (y < atoms) && decide (y < wide) && decide (n < wide) &&
    c.check (atomsOf hs) (eqP y n) && d.check (atomsOf hs) ((eqP y n).scale (-1)) &&
    p.check (.atom (eqR a y n) :: .atom ((eqR a y n).scale (-1)) :: hs) g
  | .cong k a y z w el left c d p, hs, g => decide (y < atoms) && decide (z < atoms) &&
    (!el || (decide (y < wide) && decide (z < wide))) &&
    decide (wordOf a y el < span) && decide (wordOf a z el < span) && decide (w < span) &&
    c.check (atomsOf hs) (eqL y z) && d.check (atomsOf hs) ((eqL y z).scale (-1)) &&
    p.check (.atom (eqC k a y z w el left) :: .atom ((eqC k a y z w el left).scale (-1)) :: hs) g
  | .congv k x x' w left c d p, hs, g => wordy x && wordy x' &&
    decide (x < span) && decide (x' < span) && decide (w < span) &&
    c.check (atomsOf hs) (eqL x x') && d.check (atomsOf hs) ((eqL x x').scale (-1)) &&
    p.check (.atom (eqV k x x' w left) :: .atom ((eqV k x x' w left).scale (-1)) :: hs) g
  | .void c, hs, _ => c.check (atomsOf hs) (Poly.const (-1))
  | .cases l p q, hs, g => p.check (.atom l :: hs) g &&
    q.check (.atom ((l.scale (-1)).add (Poly.const (-1))) :: hs) g
  | .relb c p, hs, g => isRel c &&
    p.check (.atom (Poly.var c) :: .atom ((Poly.const 1).add ((Poly.var c).scale (-1))) :: hs) g
  | .law j c p, hs, g => isRel c &&
    match nthF hs j with
    | .laws o t => p.check ((Typing.laws ⟨[], [], o, t⟩ c).map F.atom ++ hs) g
    | _ => false
  | _, _, _ => false

/-- Each goal has its proof. -/
def pfsOk : List (Prod (List F) F) -> List Pf -> Bool
  | [], [] => true
  | (hs, g) :: r, c :: cs => c.check hs g && pfsOk r cs
  | _, _ => false

/-- `0 <= c - lo` and `0 <= hi - 1 - c`: atom `c` within window `w`. -/
def winFacts (c : Nat) (w : Int × Int) : List Poly :=
  [(Poly.var c).add (Poly.const (-w.1)), (Poly.const (w.2 - 1)).add ((Poly.var c).scale (-1))]

/-- What typing `T` says of atom `c`: a local within its slot's window, an
element within its array's, a relation atom `0` or `1`, nothing of a length. -/
def Typing.fact (T : Typing) (c : Nat) : List Poly :=
  if c < atoms then winFacts c (winOf T.v c)
  else if (c - atoms) % 3 = 0 then (if (c - atoms) / 3 % wide = 1 then winFacts c (0, 2) else [])
  else winFacts c (winOf T.a ((c - atoms) / 3 / wide))

/-- The facts `T` gives of each atom of `cs`, which hold at every typed state,
after its relations' laws. -/
def Typing.facts (T : Typing) (cs : List Nat) : F := .and (.laws T.o T.t) (F.conj (cs.flatMap T.fact))

/-- Whether `p` keeps typing `T`: the empty typing holds of every state, so it
skips the walk (`Typing.keeps_typed`). -/
def Typing.keeps (T : Typing) (p : Stmt) : Bool := (T.v.isEmpty && T.a.isEmpty) || p.typed T

/-- The toy verifier: `p` keeps typing `T`, and each goal of its weakest
precondition, with the facts `T` gives of the atoms `cs` as premises, closes
by its certificate in `pfs`. `post` reads the returned value as local `R`. -/
def Toy.check (T : Typing) (cs : List Nat) (R : Nat) (p : Stmt) (pre post : F) (pfs : List Pf) : Bool :=
  T.keeps p &&
  match wp R p ⟨F.ff, F.ff, F.ff, post⟩ with
  | some (q, os) =>
    match goalsAll ((.imp pre q :: os).map (F.imp (T.facts cs))) with
    | some gs => pfsOk gs pfs
    | none => false
  | none => false

/-! Soundness of the toy verifier. -/

theorem set_other (rho : Env) (x y : Nat) (v : Word) (h : Ne y x) : (rho.set x v).v y = rho.v y := by
  show cond (Nat.beq y x) v (rho.v y) = rho.v y; rw [beq_false h]; rfl

theorem set_same (rho : Env) (x : Nat) (v : Word) : (rho.set x v).v x = v := by
  show cond (Nat.beq x x) v (rho.v x) = v; rw [Nat.beq_refl]; rfl

theorem word_set_other (rho : Env) (x d : Nat) (v : Word) (h : readsLocal x d = false) :
    (rho.set x v).word d = rho.word d := by
  simp only [readsLocal, Bool.or_eq_false_iff] at h
  have h1 : Ne d x := fun e => by subst e; simp [Nat.beq_refl] at h
  unfold Env.word
  by_cases hc : d < atoms
  . simp only [hc, ite_true]; rw [set_other rho x d v h1]
  . simp only [hc, ite_false]
    split
    . rename_i hr
      have hx : Ne ((d - atoms) / 3 % wide) x := fun e => by
        have : dep0 x d = true := by
          simp only [dep0, Bool.and_eq_true, decide_eq_true_eq]; exact ⟨⟨by omega, hr⟩, e⟩
        rw [h.2] at this; exact Bool.false_ne_true this
      simp only [set_other rho x _ v hx]; rfl
    . rfl
    . rfl

theorem vals_set_other (rho : Env) (x c : Nat) (v : Word) (h1 : Ne c x) (h2 : dep x c = false) :
    (rho.set x v).vals c = rho.vals c := by
  simp only [dep, Bool.or_eq_false_iff] at h2
  unfold Env.vals
  by_cases hc : c < atoms
  . simp only [hc, ite_true]; rw [set_other rho x c v h1]
  . simp only [hc, ite_false]
    split
    . rename_i hr
      by_cases h0 : (c - atoms) / 3 % wide = 0
      . simp only [h0, ite_true]; rfl
      . by_cases hk : (c - atoms) / 3 % wide = 1
        . have hrel : isRel c = true := by
            simp only [isRel, Bool.and_eq_true, decide_eq_true_eq]; exact ⟨⟨by omega, hr⟩, hk⟩
          simp only [hrel, Bool.true_and, Bool.or_eq_false_iff] at h2
          simp only [hk,
            word_set_other rho x _ v h2.2.1, word_set_other rho x _ v h2.2.2]
          rfl
        . simp only [h0, hk, ite_false]
    . rename_i hr
      have hx : Ne ((c - atoms) / 3 % wide) x := fun e => by
        have : dep0 x c = true := by
          simp only [dep0, Bool.and_eq_true, decide_eq_true_eq]; exact ⟨⟨by omega, hr⟩, e⟩
        rw [h2.1] at this; exact Bool.false_ne_true this
      simp only [set_other rho x _ v hx]; rfl
    . rfl

theorem vals_set_same (rho : Env) (x : Nat) (v : Word) (h : x < atoms) : (rho.set x v).vals x = v.val := by
  simp [Env.vals, h, set_same]

/-- A write of local `x` moves no term of a polynomial free of `x`. -/
theorem Poly.eval_set_free (rho : Env) (x : Nat) (v : Word) (p : Poly) (h : p.free x = true) :
    p.eval (rho.set x v).vals = p.eval rho.vals := by
  apply Poly.eval_congr
  intro t ht
  simp only [Poly.free, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq, Bool.and_eq_true,
    Bool.not_eq_true'] at h
  rcases h t ht with h0 | hc
  . exact Or.inl h0
  . exact Or.inr fun c hm => vals_set_other rho x c v
      (fun e => by have := (hc c hm).1; subst e; simp [Nat.beq_refl] at this) (hc c hm).2

/-- A write of local `x` is a substitution for `x` in a polynomial clean of `x`. -/
theorem Poly.eval_set_clean (rho : Env) (x : Nat) (v : Word) (p : Poly) (hx : x < atoms)
    (h : p.clean x = true) : p.eval (rho.set x v).vals = p.eval (upd rho.vals x v.val) := by
  apply Poly.eval_congr
  intro t ht
  simp only [Poly.clean, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq,
    Bool.not_eq_true'] at h
  rcases h t ht with h0 | hc
  . exact Or.inl h0
  . refine Or.inr fun c hm => ?_
    by_cases e : c = x
    . subst e; simp [upd, vals_set_same rho c v hx]
    . rcases hc c hm with hb | hd
      . exact absurd (Nat.eq_of_beq_eq_true hb) e
      . simp [upd, e, vals_set_other rho x c v e hd]

theorem Env.set_comm (rho : Env) {x y : Nat} (a b : Word) (h : Ne x y) :
    (rho.set x a).set y b = (rho.set y b).set x a := by
  show Env.mk _ _ _ _ = Env.mk _ _ _ _
  congr 1
  funext z
  by_cases hx : z = x
  . subst hx
    show cond (Nat.beq z y) b (cond (Nat.beq z z) a (rho.v z)) = cond (Nat.beq z z) a (cond (Nat.beq z y) b (rho.v z))
    rw [beq_false h, Nat.beq_refl]; rfl
  . show cond (Nat.beq z y) b (cond (Nat.beq z x) a (rho.v z)) = cond (Nat.beq z x) a (cond (Nat.beq z y) b (rho.v z))
    rw [beq_false hx]; rfl

theorem ne_of_beq {k x : Nat} (h : (!Nat.beq k x) = true) : Ne k x := fun e => by
  subst e; simp [Nat.beq_refl] at h

/-- A write of local `x` moves no formula free of `x`. -/
theorem F.free_iff (x : Nat) (v : Word) : forall (f : F) (rho : Env), f.free x = true ->
    (f.holds (rho.set x v) <-> f.holds rho)
  | .tt, _, _ => Iff.rfl
  | .laws _ _, _, _ => Iff.rfl
  | .atom l, rho, h => by
    simp only [F.free] at h; simp only [F.holds, Poly.eval_set_free rho x v l h]
  | .and a b, rho, h => by
    simp only [F.free, Bool.and_eq_true] at h
    simp only [F.holds, F.free_iff x v a rho h.1, F.free_iff x v b rho h.2]
  | .imp a b, rho, h => by
    simp only [F.free, Bool.and_eq_true] at h
    simp only [F.holds, F.free_iff x v a rho h.1, F.free_iff x v b rho h.2]
  | .tru y a b, rho, h => by
    simp only [F.free, Bool.and_eq_true] at h
    obtain ⟨⟨hy, ha⟩, hb⟩ := h
    simp only [F.holds, set_other rho x y v (ne_of_beq hy), F.free_iff x v a rho ha, F.free_iff x v b rho hb]
  | .all k lo hi b, rho, h => by
    simp only [F.free, Bool.and_eq_true] at h
    obtain ⟨⟨⟨hk, hlo⟩, hhi⟩, hb⟩ := h
    simp only [F.holds, Poly.eval_set_free rho x v lo hlo, Poly.eval_set_free rho x v hi hhi]
    refine forall_congr' fun w => imp_congr_right fun _ => imp_congr_right fun _ => ?_
    rw [Env.set_comm rho v w (Ne.symm (ne_of_beq hk)), F.free_iff x v b (rho.set k w) hb]
  | .any k lo hi b, rho, h => by
    simp only [F.free, Bool.and_eq_true] at h
    obtain ⟨⟨⟨hk, hlo⟩, hhi⟩, hb⟩ := h
    simp only [F.holds, Poly.eval_set_free rho x v lo hlo, Poly.eval_set_free rho x v hi hhi]
    refine exists_congr fun w => and_congr_right fun _ => and_congr_right fun _ => ?_
    rw [Env.set_comm rho v w (Ne.symm (ne_of_beq hk)), F.free_iff x v b (rho.set k w) hb]

theorem Env.set_set (rho : Env) (x : Nat) (v w : Word) : (rho.set x v).set x w = rho.set x w := by
  simp only [Env.set]; congr 1; funext y; cases Nat.beq y x <;> rfl

/-- A write of local `x` moves no formula that keeps `x`. -/
theorem F.keeps_iff (x : Nat) (v : Word) : forall (f : F) (rho : Env), f.keeps x = true ->
    (f.holds (rho.set x v) <-> f.holds rho)
  | .tt, _, _ => Iff.rfl
  | .laws _ _, _, _ => Iff.rfl
  | .atom l, rho, h => by
    simp only [F.keeps] at h; simp only [F.holds, Poly.eval_set_free rho x v l h]
  | .and a b, rho, h => by
    simp only [F.keeps, Bool.and_eq_true] at h
    simp only [F.holds, F.keeps_iff x v a rho h.1, F.keeps_iff x v b rho h.2]
  | .imp a b, rho, h => by
    simp only [F.keeps, Bool.and_eq_true] at h
    simp only [F.holds, F.keeps_iff x v a rho h.1, F.keeps_iff x v b rho h.2]
  | .tru y a b, rho, h => by
    simp only [F.keeps, Bool.and_eq_true] at h
    obtain ⟨⟨hy, ha⟩, hb⟩ := h
    simp only [F.holds, set_other rho x y v (ne_of_beq hy), F.keeps_iff x v a rho ha,
      F.keeps_iff x v b rho hb]
  | .all k lo hi b, rho, h => by
    simp only [F.keeps, Bool.and_eq_true, Bool.or_eq_true] at h
    obtain ⟨⟨hlo, hhi⟩, hb⟩ := h
    simp only [F.holds, Poly.eval_set_free rho x v lo hlo, Poly.eval_set_free rho x v hi hhi]
    refine forall_congr' fun w => imp_congr_right fun _ => imp_congr_right fun _ => ?_
    rcases hb with hk | hb
    · have e : k = x := Nat.eq_of_beq_eq_true hk
      subst e; rw [Env.set_set]
    · by_cases e : k = x
      · subst e; rw [Env.set_set]
      · rw [Env.set_comm rho v w (Ne.symm e), F.keeps_iff x v b (rho.set k w) hb]
  | .any k lo hi b, rho, h => by
    simp only [F.keeps, Bool.and_eq_true, Bool.or_eq_true] at h
    obtain ⟨⟨hlo, hhi⟩, hb⟩ := h
    simp only [F.holds, Poly.eval_set_free rho x v lo hlo, Poly.eval_set_free rho x v hi hhi]
    refine exists_congr fun w => and_congr_right fun _ => and_congr_right fun _ => ?_
    rcases hb with hk | hb
    · have e : k = x := Nat.eq_of_beq_eq_true hk
      subst e; rw [Env.set_set]
    · by_cases e : k = x
      · subst e; rw [Env.set_set]
      · rw [Env.set_comm rho v w (Ne.symm e), F.keeps_iff x v b (rho.set k w) hb]

theorem Poly.eval_subst_set (rho : Env) (x : Nat) (e l : Poly) (v : Word) (hx : x < atoms)
    (hc : l.clean x = true) (hv : v.val = e.eval rho.vals) :
    (l.subst x e).eval rho.vals = l.eval (rho.set x v).vals := by
  rw [Poly.eval_subst, Poly.eval_set_clean rho x v l hx hc, hv]

/-- A write of `e`'s value to local `x` is the substitution `subst` makes. -/
theorem F.subst_iff (x : Nat) (e : Poly) : forall (q q' : F), q.subst x e = some q' ->
    forall (rho : Env) (v : Word), v.val = e.eval rho.vals -> (q'.holds rho <-> q.holds (rho.set x v))
  | .tt, q', h, _, _, _ => by simp only [F.subst, Option.some.injEq] at h; subst h; exact Iff.rfl
  | .laws o t, q', h, _, _, _ => by simp only [F.subst, Option.some.injEq] at h; subst h; exact Iff.rfl
  | .atom l, q', h, rho, v, hv => by
    simp only [F.subst] at h
    split at h
    . rename_i hc
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      simp only [Option.some.injEq] at h; subst h
      simp only [F.holds, Poly.eval_subst_set rho x e l v hc.1 hc.2 hv]
    . exact absurd h (by simp)
  | .and a b, q', h, rho, v, hv => by
    simp only [F.subst, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    simp only [F.holds, F.subst_iff x e a a' ha rho v hv, F.subst_iff x e b b' hb rho v hv]
  | .imp a b, q', h, rho, v, hv => by
    simp only [F.subst, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    simp only [F.holds, F.subst_iff x e a a' ha rho v hv, F.subst_iff x e b b' hb rho v hv]
  | .tru y a b, q', h, rho, v, hv => by
    simp only [F.subst] at h
    split at h
    . exact absurd h (by simp)
    . rename_i hy
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, set_other rho x y v hy, F.subst_iff x e a a' ha rho v hv,
        F.subst_iff x e b b' hb rho v hv]
  | .all k lo hi b, q', h, rho, v, hv => by
    simp only [F.subst] at h
    split at h
    . rename_i hc
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      obtain ⟨⟨⟨⟨hk, he⟩, hx⟩, hlo⟩, hhi⟩ := hc
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      simp only [F.holds, Poly.eval_subst_set rho x e lo v hx hlo hv, Poly.eval_subst_set rho x e hi v hx hhi hv]
      refine forall_congr' fun w => imp_congr_right fun _ => imp_congr_right fun _ => ?_
      rw [F.subst_iff x e b b' hb (rho.set k w) v (by rw [Poly.eval_set_free rho k w e he]; exact hv),
        Env.set_comm rho v w (Ne.symm (ne_of_beq hk))]
    . exact absurd h (by simp)
  | .any k lo hi b, q', h, rho, v, hv => by
    simp only [F.subst] at h
    split at h
    . rename_i hc
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      obtain ⟨⟨⟨⟨hk, he⟩, hx⟩, hlo⟩, hhi⟩ := hc
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      simp only [F.holds, Poly.eval_subst_set rho x e lo v hx hlo hv, Poly.eval_subst_set rho x e hi v hx hhi hv]
      refine exists_congr fun w => and_congr_right fun _ => and_congr_right fun _ => ?_
      rw [F.subst_iff x e b b' hb (rho.set k w) v (by rw [Poly.eval_set_free rho k w e he]; exact hv),
        Env.set_comm rho v w (Ne.symm (ne_of_beq hk))]
    . exact absurd h (by simp)

theorem F.resolve_sound (x : Nat) (t f : Poly) (v : Word) : forall (q q' : F), q.resolve x t f = some q' ->
    forall (rho : Env), ((v.truth = true -> 0 <= t.eval rho.vals) /\ (v.truth = false -> 0 <= f.eval rho.vals)) ->
    q'.holds rho -> q.holds (rho.set x v)
  | .tt, _, _, _, _, _ => trivial
  | .laws o t, q', h, rho, _, hq => by simp only [F.resolve, Option.some.injEq] at h; subst h; exact hq
  | .atom l, q', h, rho, hv, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hl
      simp only [Option.some.injEq] at h; subst h
      simp only [F.holds] at hq |-; rw [Poly.eval_set_free rho x v l hl]; exact hq
    . exact absurd h (by simp)
  | .and a b, q', h, rho, hv, hq => by
    simp only [F.resolve, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    exact ⟨F.resolve_sound x t f v a a' ha rho hv hq.1, F.resolve_sound x t f v b b' hb rho hv hq.2⟩
  | .imp l b, q', h, rho, hv, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hl
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      intro h'
      rw [F.free_iff x v l rho hl] at h'
      exact F.resolve_sound x t f v b b' hb rho hv (hq h')
    . exact absurd h (by simp)
  | .tru y a b, q', h, rho, hv, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hy; subst hy
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, set_same] at hq |-
      exact ⟨fun ht => F.resolve_sound y t f v a a' ha rho hv (hq.1 (hv.1 ht)),
        fun hf => F.resolve_sound y t f v b b' hb rho hv (hq.2 (hv.2 hf))⟩
    . rename_i hy
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, set_other rho x y v hy] at hq |-
      exact ⟨fun t' => F.resolve_sound x t f v a a' ha rho hv (hq.1 t'),
        fun f' => F.resolve_sound x t f v b b' hb rho hv (hq.2 f')⟩
  | .all k lo hi b, q', h, rho, hv, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hc
      simp only [Bool.and_eq_true] at hc
      obtain ⟨⟨⟨⟨hk, hlo⟩, hhi⟩, ht⟩, hf⟩ := hc
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      simp only [F.holds, Poly.eval_set_free rho x v lo hlo, Poly.eval_set_free rho x v hi hhi] at hq |-
      intro w h1 h2
      rw [Env.set_comm rho v w (Ne.symm (ne_of_beq hk))]
      exact F.resolve_sound x t f v b b' hb (rho.set k w)
        (by rw [Poly.eval_set_free rho k w t ht, Poly.eval_set_free rho k w f hf]; exact hv) (hq w h1 h2)
    . exact absurd h (by simp)
  | .any k lo hi b, q', h, rho, hv, hq => by
    simp only [F.resolve] at h
    split at h
    . rename_i hc
      simp only [Bool.and_eq_true] at hc
      obtain ⟨⟨⟨⟨hk, hlo⟩, hhi⟩, ht⟩, hf⟩ := hc
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      simp only [F.holds, Poly.eval_set_free rho x v lo hlo, Poly.eval_set_free rho x v hi hhi] at hq |-
      obtain ⟨w, h1, h2, h3⟩ := hq
      refine ⟨w, h1, h2, ?_⟩
      rw [Env.set_comm rho v w (Ne.symm (ne_of_beq hk))]
      exact F.resolve_sound x t f v b b' hb (rho.set k w)
        (by rw [Poly.eval_set_free rho k w t ht, Poly.eval_set_free rho k w f hf]; exact hv) h3
    . exact absurd h (by simp)

theorem range_val {l : Poly} {rho : Env} (h : (range l).holds rho) :
    -9223372036854775808 <= l.eval rho.vals /\ l.eval rho.vals <= 9223372036854775807 := by
  simp only [range, F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const] at h; omega

theorem window_val {lo : Int} {m : Nat} {l : Poly} {rho : Env} (h : (window lo m l).holds rho) :
    lo <= l.eval rho.vals /\ l.eval rho.vals < lo + (m : Int) := by
  simp only [window, F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const] at h; omega

theorem relAt_vals (rho : Env) (k x y : Nat) (hx : x < span) (hy : y < span) :
    rho.vals (relAt k x y) = (Word.ofBool (rho.r k (rho.word x) (rho.word y))).val := by
  have h1 : Not (relAt k x y < atoms) := by simp only [relAt]; omega
  have h2 : (relAt k x y - atoms) % 3 = 0 := by simp only [relAt]; omega
  have e : (relAt k x y - atoms) / 3 = ((k * span + x) * span + y) * wide + 1 := by
    simp only [relAt]; omega
  have h4 : (relAt k x y - atoms) / 3 % wide = 1 := by rw [e]; simp only [wide]; omega
  have e2 : (relAt k x y - atoms) / 3 / wide = (k * span + x) * span + y := by rw [e]; simp only [wide]; omega
  simp only [span] at hx hy
  have hy' : relY (relAt k x y) = y := by simp only [relY, e2, span]; omega
  have hx' : relX (relAt k x y) = x := by simp only [relX, e2, span]; omega
  have hk' : relK (relAt k x y) = k := by simp only [relK, e2, span]; omega
  simp only [Env.vals, h1, ite_false, h2, h4, hk', hx', hy']
  simp

theorem Ex.wordAt_sound (rho : Env) : forall (e : Ex) (c : Nat), e.wordAt = some c -> rho.word c = e.eval rho
  | .var k, c, h => by
    simp only [Ex.wordAt] at h
    split at h
    . rename_i hk; simp only [Option.some.injEq] at h; subst h; simp [Env.word, Ex.eval, hk]
    . simp at h
  | .get a (.var x), c, h => by
    simp only [Ex.wordAt] at h
    split at h
    . rename_i hx; simp only [Option.some.injEq] at h; subst h
      have h1 : Not (getAt a x < atoms) := by simp only [getAt]; omega
      have h2 : (getAt a x - atoms) % 3 = 1 := by simp only [getAt]; omega
      have h3 : (getAt a x - atoms) / 3 / wide = a := by simp only [getAt, wide] at hx |-; omega
      have h4 : (getAt a x - atoms) / 3 % wide = x := by simp only [getAt, wide] at hx |-; omega
      simp only [Env.word, h1, ite_false, h2, h3, h4, Ex.eval]
      rfl
    . simp at h
  | .get a (.lit n), c, h => by
    simp only [Ex.wordAt] at h
    split at h
    . rename_i hn; simp only [Option.some.injEq] at h; subst h
      have h1 : Not (litAt a n.toNat < atoms) := by simp only [litAt]; omega
      have h2 : (litAt a n.toNat - atoms) % 3 = 2 := by simp only [litAt]; omega
      have h3 : (litAt a n.toNat - atoms) / 3 / wide = a := by simp only [litAt, wide] at hn |-; omega
      have h4 : (litAt a n.toNat - atoms) / 3 % wide = n.toNat := by simp only [litAt, wide] at hn |-; omega
      have hv : (Word.ofInt n).val = n := Word.ofInt_val (by omega) (by simp only [wide] at hn; omega)
      have hn' : Not (n < 0) := by omega
      simp only [Env.word, h1, ite_false, h2, h3, h4, Ex.eval, hv, hn']
    . simp at h
  | .lit _, _, h | .add _ _, _, h | .sub _ _, _, h | .mul _ _, _, h | .neg _, _, h
  | .lt _ _, _, h | .le _ _, _, h | .eq _ _, _, h | .ne _ _, _, h | .and _ _, _, h | .or _ _, _, h
  | .not _, _, h | .len _, _, h | .div _ _, _, h | .fit _ _ _, _, h | .rel _ _ _, _, h => by
    simp [Ex.wordAt] at h
  | .get _ (.add _ _), _, h | .get _ (.sub _ _), _, h | .get _ (.mul _ _), _, h | .get _ (.neg _), _, h
  | .get _ (.lt _ _), _, h | .get _ (.le _ _), _, h | .get _ (.eq _ _), _, h | .get _ (.ne _ _), _, h
  | .get _ (.and _ _), _, h | .get _ (.or _ _), _, h | .get _ (.not _), _, h | .get _ (.len _), _, h
  | .get _ (.get _ _), _, h | .get _ (.div _ _), _, h | .get _ (.fit _ _ _), _, h
  | .get _ (.rel _ _ _), _, h => by simp [Ex.wordAt] at h

theorem Ex.poly_sound (rho : Env) : forall (e : Ex) (l : Poly), e.poly = some l -> e.fits.holds rho ->
    (e.eval rho).val = l.eval rho.vals
  | .var k, l, h, _ => by
    simp only [Ex.poly] at h
    split at h
    . rename_i hk; simp only [Option.some.injEq] at h; subst h
      simp [Ex.eval, Poly.eval_var, Env.vals, hk]
    . exact absurd h (by simp)
  | .len a, l, h, _ => by
    simp only [Ex.poly, Option.some.injEq] at h; subst h
    have h1 : Not (lenAt a < atoms) := by simp only [lenAt]; omega
    have h2 : (lenAt a - atoms) % 3 = 0 := by simp only [lenAt]; omega
    have h3 : (lenAt a - atoms) / 3 / wide = a := by simp only [lenAt, wide]; omega
    have h4 : (lenAt a - atoms) / 3 % wide = 0 := by simp only [lenAt, wide]; omega
    simp only [Ex.eval, Poly.eval_var, Env.vals, h1, ite_false, h2, h3, h4, ite_true]
  | .get a i, l, h, hf => by
    cases i
    case var x =>
      simp only [Ex.poly] at h
      split at h
      . rename_i hx; simp only [Option.some.injEq] at h; subst h
        have h1 : Not (getAt a x < atoms) := by simp only [getAt]; omega
        have h2 : (getAt a x - atoms) % 3 = 1 := by simp only [getAt]; omega
        have h3 : (getAt a x - atoms) / 3 / wide = a := by simp only [getAt, wide] at hx |-; omega
        have h4 : (getAt a x - atoms) / 3 % wide = x := by simp only [getAt, wide] at hx |-; omega
        simp only [Ex.eval, Poly.eval_var, Env.vals, h1, ite_false, h2, h3, h4, Env.at, Env.read]
        by_cases hv : (rho.v x).val < 0 <;> simp [hv, Word.wrap_zero]
      . exact absurd h (by simp)
    case lit n =>
      simp only [Ex.poly] at h
      split at h
      . rename_i hn; simp only [Option.some.injEq] at h; subst h
        have h1 : Not (litAt a n.toNat < atoms) := by simp only [litAt]; omega
        have h2 : (litAt a n.toNat - atoms) % 3 = 2 := by simp only [litAt]; omega
        have h3 : (litAt a n.toNat - atoms) / 3 / wide = a := by simp only [litAt, wide] at hn |-; omega
        have h4 : (litAt a n.toNat - atoms) / 3 % wide = n.toNat := by simp only [litAt, wide] at hn |-; omega
        have h5 : (Word.ofInt n).val = n := Word.ofInt_val (by simp only [wide] at hn; omega) (by simp only [wide] at hn; omega)
        simp only [Ex.eval, Poly.eval_var, Env.vals, h1, ite_false, h2, h3, h4, Env.read, h5]
        simp only [show Not (n < 0) by omega, ite_false]
      . exact absurd h (by simp)
    all_goals simp [Ex.poly] at h
  | .lit v, l, h, hf => by
    simp only [Ex.poly, Option.some.injEq] at h; subst h
    have := range_val hf; rw [Poly.eval_const] at this |-
    exact Word.ofInt_val this.1 (by omega)
  | .add a b, l, h, hf => by
    have hl := h
    simp only [Ex.poly, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Word.add, Ex.poly_sound rho a la ha hf.1.1, Ex.poly_sound rho b lb hb hf.1.2,
      Poly.eval_add] at r |-
    exact Word.wrap_val r.1 r.2
  | .sub a b, l, h, hf => by
    have hl := h
    simp only [Ex.poly, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Word.sub, Ex.poly_sound rho a la ha hf.1.1, Ex.poly_sound rho b lb hb hf.1.2,
      Poly.eval_add, Poly.eval_scale] at r |-
    rw [Int.sub_eq_add_neg, <- Int.neg_one_mul]; exact Word.wrap_val r.1 r.2
  | .neg a, l, h, hf => by
    have hl := h
    simp only [Ex.poly, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Word.neg, Ex.poly_sound rho a la ha hf.1, Poly.eval_scale] at r |-
    rw [<- Int.neg_one_mul]; exact Word.wrap_val r.1 r.2
  | .mul a b, l, h, hf => by
    have hl := h
    simp only [Ex.poly, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, rfl⟩ := h
    simp only [Ex.fits, F.holds, hl] at hf
    have r := range_val hf.2
    simp only [Ex.eval, Word.mul, Ex.poly_sound rho a la ha hf.1.1, Ex.poly_sound rho b lb hb hf.1.2,
      Poly.eval_mul] at r |-
    exact Word.wrap_val r.1 r.2
  | .lt _ _, _, h, _ => by simp [Ex.poly] at h
  | .le _ _, _, h, _ => by simp [Ex.poly] at h
  | .eq _ _, _, h, _ => by simp [Ex.poly] at h
  | .ne _ _, _, h, _ => by simp [Ex.poly] at h
  | .and _ _, _, h, _ => by simp [Ex.poly] at h
  | .or _ _, _, h, _ => by simp [Ex.poly] at h
  | .not _, _, h, _ => by simp [Ex.poly] at h
  | .div _ _, _, h, _ => by simp [Ex.poly] at h
  | .fit lo m a, l, h, hf => by
    simp only [Ex.poly] at h
    simp only [Ex.fits, F.holds, h] at hf
    have r := range_val hf.2.1
    have w := window_val hf.2.2
    simp only [Ex.eval, Ex.poly_sound rho a l h hf.1]
    rw [Int.emod_eq_of_lt (by omega) (by omega), Int.sub_add_cancel]
    exact Word.ofInt_val (by omega) (by omega)
  | .rel k a b, l, h, _ => by
    simp only [Ex.poly, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨x, hx, y, hy, h⟩ := h
    split at h
    . rename_i hs; simp only [Option.some.injEq] at h; subst h
      rw [Poly.eval_var, relAt_vals rho k x y hs.1 hs.2, Ex.wordAt_sound rho a x hx,
        Ex.wordAt_sound rho b y hy]; rfl
    . simp at h

theorem F.conj_holds (rho : Env) : forall (l : List Poly), (F.conj l).holds rho <-> ∀ a ∈ l, 0 <= a.eval rho.vals
  | [] => by simp [F.conj, F.holds]
  | a :: r => by simp [F.conj, F.holds, F.conj_holds rho r]

theorem holdsB_true (l : List Poly) (rho : Env) (h : (F.conj l).holds rho) : holdsB l rho = true := by
  rw [F.conj_holds] at h; simp only [holdsB, List.all_eq_true, decide_eq_true_eq]; exact h

theorem F.ff_false (rho : Env) : Not (F.ff.holds rho) := by
  simp [F.ff, F.holds, Poly.eval_const]

theorem Word.ofBool_range (b : Bool) : 0 <= (Word.ofBool b).val /\ (Word.ofBool b).val < 2 := by
  cases b <;> simp only [Word.ofBool, cond] <;> rw [Word.wrap_val (by omega) (by omega)] <;> omega

theorem Word.ofBool_val (b : Bool) : (Word.ofBool b).val = cond b 1 0 := by
  cases b <;> simp only [Word.ofBool, cond] <;> rw [Word.wrap_val (by omega) (by omega)]

theorem cmpF_sound (x : Nat) (e : Ex) (q q' : F) (h : cmpF x e q = some q') (rho : Env)
    (hq : q'.holds rho) : q.holds (rho.set x (e.eval rho)) := by
  cases e with
  | lt a b =>
    simp only [cmpF, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, q'', hr, rfl⟩ := h
    apply F.resolve_sound x _ _ _ q q'' hr rho _ hq.2
    simp only [Ex.eval, Word.truth_ofBool, decide_eq_true_eq, decide_eq_false_iff_not,
      Poly.eval_add, Poly.eval_scale, Poly.eval_const,
      <- Ex.poly_sound rho a la ha hq.1.1, <- Ex.poly_sound rho b lb hb hq.1.2]
    omega
  | le a b =>
    simp only [cmpF, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨la, ha, lb, hb, q'', hr, rfl⟩ := h
    apply F.resolve_sound x _ _ _ q q'' hr rho _ hq.2
    simp only [Ex.eval, Word.truth_ofBool, decide_eq_true_eq, decide_eq_false_iff_not,
      Poly.eval_add, Poly.eval_scale, Poly.eval_const,
      <- Ex.poly_sound rho a la ha hq.1.1, <- Ex.poly_sound rho b lb hb hq.1.2]
    omega
  | rel k a b =>
    simp only [cmpF, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨l, hl, q'', hr, rfl⟩ := h
    apply F.resolve_sound x _ _ _ q q'' hr rho _ hq.2
    have e := Ex.poly_sound rho (.rel k a b) l hl hq.1
    simp only [Ex.eval] at e |-
    generalize rho.r k (Ex.eval rho a) (Ex.eval rho b) = bb at e |-
    have v0 : (Word.ofBool false).val = 0 := by
      simp only [Word.ofBool, cond]; rw [Word.wrap_val (by omega) (by omega)]
    have v1 : (Word.ofBool true).val = 1 := by
      simp only [Word.ofBool, cond]; rw [Word.wrap_val (by omega) (by omega)]
    cases bb
    all_goals simp only [Word.truth_ofBool, Poly.eval_add, Poly.eval_scale, Poly.eval_const,
      v0, v1] at e |-
    all_goals (constructor <;> intro hh <;> (try simp at hh) <;> omega)
  | _ => simp [cmpF] at h

/-- `v / d` rounded toward zero lies between `0` and `v`, so in `Word`. -/
theorem Ex.tdiv_range (v : Int) (d : Nat) (hd : 1 <= d) :
    (0 <= v -> 0 <= Ex.tdiv v d /\ Ex.tdiv v d <= v) /\ (v < 0 -> v <= Ex.tdiv v d /\ Ex.tdiv v d <= 0) := by
  constructor
  . intro hv
    simp only [Ex.tdiv, show Not (v < 0) by omega, ite_false]
    exact ⟨Int.ediv_nonneg hv (by omega), Int.ediv_le_self _ hv⟩
  . intro hv
    simp only [Ex.tdiv, hv, ite_true]
    have h1 := Int.ediv_nonneg (show 0 <= -v by omega) (show (0 : Int) <= d by omega)
    have h2 := Int.ediv_le_self (d : Int) (show 0 <= -v by omega)
    omega

/-- The quotient rounded toward zero is the one `divQ` bounds. -/
theorem Ex.tdiv_bounds (v : Int) (d : Nat) (hd : 1 <= d) :
    (0 <= v -> 0 <= v - d * Ex.tdiv v d /\ 0 <= d * Ex.tdiv v d + ((d : Int) - 1) - v) /\
    (v < 0 -> 0 <= v - d * Ex.tdiv v d + ((d : Int) - 1) /\ 0 <= d * Ex.tdiv v d - v) := by
  constructor
  . intro hv
    simp only [Ex.tdiv, show Not (v < 0) by omega, ite_false]
    have h1 := Int.mul_ediv_add_emod v d
    have h2 := Int.emod_nonneg v (show (d : Int) ≠ 0 by omega)
    have h3 := Int.emod_lt_of_pos v (show (0 : Int) < d by omega)
    omega
  . intro hv
    simp only [Ex.tdiv, hv, ite_true]
    have h1 := Int.mul_ediv_add_emod (-v) d
    have h2 := Int.emod_nonneg (-v) (show (d : Int) ≠ 0 by omega)
    have h3 := Int.emod_lt_of_pos (-v) (show (0 : Int) < d by omega)
    have h4 : (d : Int) * -((-v) / (d : Int)) = -((d : Int) * ((-v) / (d : Int))) := Int.mul_neg _ _
    omega

theorem Word.wrap_range (x : Int) :
    -9223372036854775808 <= (Word.wrap x).val /\ (Word.wrap x).val < 9223372036854775808 := by
  simp only [Word.wrap]
  have := Int.emod_nonneg (x + 9223372036854775808) (by decide : (18446744073709551616 : Int) ≠ 0)
  have := Int.emod_lt_of_pos (x + 9223372036854775808) (by decide : (0 : Int) < 18446744073709551616)
  omega

/-- Every `win` holds 0 and lies in `Word`. -/
theorem Ex.win_zero : (e : Ex) -> -9223372036854775808 <= e.win.1 /\ e.win.1 <= 0 /\
    0 < e.win.2 /\ e.win.2 <= 18446744073709551616
  | .div a _ => by simp only [Ex.win]; exact Ex.win_zero a
  | .fit lo m _ => by
    simp only [Ex.win]
    split
    . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h; simp only; omega
    . simp only; omega
  | .var _ | .lit _ | .lt _ _ | .le _ _ | .eq _ _ | .ne _ _ | .and _ _ | .or _ _ | .not _
  | .len _ | .get _ _ | .add _ _ | .sub _ _ | .mul _ _ | .neg _ | .rel _ _ _ | .call _ _ _ => by
    simp only [Ex.win]; omega

/-- Every value of `e` lies in its `win`. -/
theorem Ex.eval_win (rho : Env) : (e : Ex) -> e.win.1 <= (e.eval rho).val /\ (e.eval rho).val < e.win.2
  | .add a b => by simp only [Ex.win, Ex.eval, Word.add]; exact Word.wrap_range _
  | .sub a b => by simp only [Ex.win, Ex.eval, Word.sub]; exact Word.wrap_range _
  | .mul a b => by simp only [Ex.win, Ex.eval, Word.mul]; exact Word.wrap_range _
  | .neg a => by simp only [Ex.win, Ex.eval, Word.neg]; exact Word.wrap_range _
  | .div a d => by
    have ih := Ex.eval_win rho a
    have z := Ex.win_zero a
    have := (a.eval rho).lo; have := (a.eval rho).hi
    simp only [Ex.win, Ex.eval]
    have r : a.win.1 <= Ex.tdiv (a.eval rho).val d /\ Ex.tdiv (a.eval rho).val d < a.win.2 := by
      by_cases hd : 1 <= d
      . have t := Ex.tdiv_range (a.eval rho).val d hd
        by_cases hv : 0 <= (a.eval rho).val
        . have := t.1 hv; omega
        . have := t.2 (by omega); omega
      . have h0 : d = 0 := by omega
        subst h0; simp only [Ex.tdiv, Int.natCast_zero, Int.ediv_zero]; split <;> omega
    rw [Word.ofInt_val (by omega) (by omega)]; exact r
  | .fit lo m a => by
    simp only [Ex.win, Ex.eval]
    split
    . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h
      have := Int.emod_nonneg ((a.eval rho).val - lo) (show (m : Int) ≠ 0 by omega)
      have := Int.emod_lt_of_pos ((a.eval rho).val - lo) (show (0 : Int) < m by omega)
      rw [Word.ofInt_val (by omega) (by omega)]; simp only; omega
    . have := (Word.ofInt (((a.eval rho).val - lo) % (m : Int) + lo)).lo
      have := (Word.ofInt (((a.eval rho).val - lo) % (m : Int) + lo)).hi
      simp only; omega
  | .var _ | .lit _ | .lt _ _ | .le _ _ | .eq _ _ | .ne _ _ | .and _ _ | .or _ _ | .not _
  | .len _ | .get _ _ | .rel _ _ _ | .call _ _ _ => by
    constructor
    . exact Word.lo _
    . exact Word.hi _

theorem winOf_ok (l : List (Prod Nat (Prod Int Int))) (x : Nat) :
    -9223372036854775808 <= (winOf l x).1 /\ (winOf l x).1 <= 0 /\
    0 < (winOf l x).2 /\ (winOf l x).2 <= 18446744073709551616 := by
  unfold winOf
  split
  . split
    . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h; simp only; omega
    . simp only [wordWin]; omega
  . simp only [wordWin]; omega

/-- Every `winT` holds 0 and lies in `Word`. -/
theorem Ex.winT_ok (T : Typing) : (e : Ex) -> -9223372036854775808 <= (e.winT T).1 /\
    (e.winT T).1 <= 0 /\ 0 < (e.winT T).2 /\ (e.winT T).2 <= 18446744073709551616
  | .var x => by simp only [Ex.winT]; exact winOf_ok _ _
  | .get a _ => by simp only [Ex.winT]; exact winOf_ok _ _
  | .lit v => by
    simp only [Ex.winT]
    split
    . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h; simp only; omega
    . split
      . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h; simp only; omega
      . simp only [wordWin]; omega
  | .lt _ _ | .le _ _ | .eq _ _ | .ne _ _ | .and _ _ | .or _ _ | .not _ | .rel _ _ _ => by
    simp only [Ex.winT]; omega
  | .div a _ => by simp only [Ex.winT]; exact Ex.winT_ok T a
  | .add a b => by simp only [Ex.winT]; exact Ex.win_zero _
  | .sub a b => by simp only [Ex.winT]; exact Ex.win_zero _
  | .mul a b => by simp only [Ex.winT]; exact Ex.win_zero _
  | .neg a => by simp only [Ex.winT]; exact Ex.win_zero _
  | .fit lo m a => by simp only [Ex.winT]; exact Ex.win_zero _
  | .len a => by simp only [Ex.winT]; exact Ex.win_zero _
  | .call _ _ _ => by simp only [Ex.winT, wordWin]; omega

theorem Env.read_typed {T : Typing} {rho : Env} (ht : rho.typed T) (a j : Nat) :
    (winOf T.a a).1 <= rho.read a j /\ rho.read a j < (winOf T.a a).2 := by
  have z := winOf_ok T.a a
  unfold Env.read
  rw [List.getD_eq_getElem?_getD]
  cases h : (rho.a a)[j]? with
  | none => simp only [Option.getD_none]; rw [Word.wrap_val (by omega) (by omega)]; omega
  | some w => simp only [Option.getD_some]; exact ht.2.1 a w (List.mem_of_getElem? h)

theorem Env.at_typed {T : Typing} {rho : Env} (ht : rho.typed T) (a : Nat) (i : Int) :
    (winOf T.a a).1 <= rho.at a i /\ rho.at a i < (winOf T.a a).2 := by
  have z := winOf_ok T.a a
  unfold Env.at
  split
  . omega
  . exact Env.read_typed ht a _

/-- Every value of `e` at typed locals lies in its `winT`. -/
theorem Ex.eval_winT (T : Typing) (rho : Env) (ht : rho.typed T) : (e : Ex) ->
    (e.winT T).1 <= (e.eval rho).val /\ (e.eval rho).val < (e.winT T).2
  | .var x => by simp only [Ex.winT, Ex.eval]; exact ht.1 x
  | .get a i => by
    have z := winOf_ok T.a a
    simp only [Ex.winT, Ex.eval]
    split
    . rw [Word.wrap_val (by omega) (by omega)]; omega
    . have := Env.read_typed ht a (i.eval rho).val.toNat
      unfold Env.read at this; exact this
  | .lit v => by
    simp only [Ex.winT, Ex.eval]
    split
    . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h
      rw [Word.ofInt_val (by omega) (by omega)]; simp only; omega
    . split
      . rename_i h; simp only [Bool.and_eq_true, decide_eq_true_eq] at h
        rw [Word.ofInt_val (by omega) (by omega)]; simp only; omega
      . simp only [wordWin]; exact ⟨Word.lo _, Word.hi _⟩
  | .lt _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .le _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .eq _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .ne _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .and _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .or _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .not _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .rel _ _ _ => by simp only [Ex.winT, Ex.eval]; exact Word.ofBool_range _
  | .div a d => by
    have ih := Ex.eval_winT T rho ht a
    have z := Ex.winT_ok T a
    have := (a.eval rho).lo; have := (a.eval rho).hi
    simp only [Ex.winT, Ex.eval]
    have r : (a.winT T).1 <= Ex.tdiv (a.eval rho).val d /\ Ex.tdiv (a.eval rho).val d < (a.winT T).2 := by
      by_cases hd : 1 <= d
      . have t := Ex.tdiv_range (a.eval rho).val d hd
        by_cases hv : 0 <= (a.eval rho).val
        . have := t.1 hv; omega
        . have := t.2 (by omega); omega
      . have h0 : d = 0 := by omega
        subst h0; simp only [Ex.tdiv, Int.natCast_zero, Int.ediv_zero]; split <;> omega
    rw [Word.ofInt_val (by omega) (by omega)]; exact r
  | .add a b => by simp only [Ex.winT]; exact Ex.eval_win rho _
  | .sub a b => by simp only [Ex.winT]; exact Ex.eval_win rho _
  | .mul a b => by simp only [Ex.winT]; exact Ex.eval_win rho _
  | .neg a => by simp only [Ex.winT]; exact Ex.eval_win rho _
  | .fit lo m a => by simp only [Ex.winT]; exact Ex.eval_win rho _
  | .len a => by simp only [Ex.winT]; exact Ex.eval_win rho _
  | .call _ _ _ => by simp only [Ex.winT, wordWin]; exact ⟨Word.lo _, Word.hi _⟩

theorem winSub_le {w v : Int × Int} (h : winSub w v = true) : v.1 <= w.1 /\ w.2 <= v.2 := by
  simp only [winSub, Bool.and_eq_true, decide_eq_true_eq] at h; exact h

theorem Env.set_typed {T : Typing} {rho : Env} (ht : rho.typed T) (x : Nat) (w : Word)
    (hw : (winOf T.v x).1 <= w.val /\ w.val < (winOf T.v x).2) : (rho.set x w).typed T := by
  constructor
  . intro y
    simp only [Env.set]
    cases h : Nat.beq y x
    . exact ht.1 y
    . have := Nat.eq_of_beq_eq_true h; subst this; exact hw
  . exact ht.2

theorem Env.seta_typed {T : Typing} {rho : Env} (ht : rho.typed T) (a : Nat) (l : List Word)
    (hl : ∀ w ∈ l, (winOf T.a a).1 <= w.val /\ w.val < (winOf T.a a).2) : (rho.seta a l).typed T := by
  refine ⟨ht.1, ?_, ht.2.2⟩
  intro b w hw
  simp only [Env.seta] at hw
  cases h : Nat.beq b a
  . rw [h] at hw; exact ht.2.1 b w hw
  . rw [h] at hw; have := Nat.eq_of_beq_eq_true h; subst this; exact hl w hw

/-- A typed statement keeps the locals typed. -/
theorem Stmt.run_typed (T : Typing) : (p : Stmt) -> p.typed T = true -> forall (s : Env) (f : Nat)
    (c : Ctl) (s' : Env), s.typed T -> p.run s f = .ok (c, s') -> s'.typed T
  | .skip, _, s, f, c, s', hs, h => by
    simp only [Stmt.run, Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact hs
  | .set x e, hp, s, f, c, s', hs, h => by
    simp only [Stmt.run, Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h
    have sub := winSub_le hp
    have ev := Ex.eval_winT T s hs e
    exact Env.set_typed hs x _ ⟨by omega, by omega⟩
  | .seq a b, hp, s, f, c, s', hs, h => by
    simp only [Stmt.typed, Bool.and_eq_true] at hp
    simp only [Stmt.run] at h
    split at h
    . rename_i s1 h1
      exact Stmt.run_typed T b hp.2 s1 f c s' (Stmt.run_typed T a hp.1 s f .next s1 hs h1) h
    . rename_i r hr
      cases ha : a.run s f with
      | ok p =>
        obtain ⟨c1, s1⟩ := p
        rw [ha] at h
        simp only [Outcome.ok.injEq, Prod.mk.injEq] at h
        obtain ⟨-, rfl⟩ := h
        exact Stmt.run_typed T a hp.1 s f c1 s1 hs ha
      | trap t => rw [ha] at h; simp at h
      | out => rw [ha] at h; simp at h
  | .ite cnd a b, hp, s, f, c, s', hs, h => by
    simp only [Stmt.typed, Bool.and_eq_true] at hp
    simp only [Stmt.run] at h
    cases ht : (cnd.eval s).truth
    . rw [ht] at h; exact Stmt.run_typed T b hp.2 s f c s' hs h
    . rw [ht] at h; exact Stmt.run_typed T a hp.1 s f c s' hs h
  | .loop inv b, hp, s, f, c, s', hs, h => by
    simp only [Stmt.typed] at hp
    simp only [Stmt.run, Run.loop] at h
    induction f generalizing s with
    | zero => simp [Run.loop.go] at h
    | succ n ih =>
      simp only [Run.loop.go] at h
      cases hb : b.run s n with
      | ok p =>
        obtain ⟨c1, s1⟩ := p
        have t1 := Stmt.run_typed T b hp s n c1 s1 hs hb
        rw [hb] at h
        cases c1 with
        | brk => simp only [Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact t1
        | ret v => simp only [Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact t1
        | next => exact ih s1 t1 h
        | cont => exact ih s1 t1 h
      | trap t => rw [hb] at h; simp at h
      | out => rw [hb] at h; simp at h
  | .brk, _, s, f, c, s', hs, h => by
    simp only [Stmt.run, Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact hs
  | .cont, _, s, f, c, s', hs, h => by
    simp only [Stmt.run, Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact hs
  | .ret e, _, s, f, c, s', hs, h => by
    simp only [Stmt.run, Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact hs
  | .assume g, _, s, f, c, s', hs, h => by
    simp only [Stmt.run] at h
    split at h
    . simp only [Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact hs
    . simp at h
  | .check l, _, s, f, c, s', hs, h => by
    simp only [Stmt.run] at h
    cases hb : holdsB l s
    . rw [hb] at h; simp [cond] at h
    . rw [hb] at h; simp only [cond, Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h; exact hs
  | .store a i e, hp, s, f, c, s', hs, h => by
    simp only [Stmt.run, cond_eq_ite] at h
    split at h
    . rename_i hc
      simp only [Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h
      have sub := winSub_le hp
      have ev := Ex.eval_winT T s hs e
      apply Env.seta_typed hs
      intro w hw
      cases List.mem_or_eq_of_mem_set hw with
      | inl hm => exact hs.2.1 a w hm
      | inr he => subst he; omega
    . simp at h
  | .push a e, hp, s, f, c, s', hs, h => by
    simp only [Stmt.run, cond_eq_ite] at h
    split at h
    . simp only [Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h
      have sub := winSub_le hp
      have ev := Ex.eval_winT T s hs e
      apply Env.seta_typed hs
      intro w hw
      cases List.mem_append.mp hw with
      | inl hm => exact hs.2.1 a w hm
      | inr he => simp only [List.mem_singleton] at he; subst he; omega
    . simp at h
  | .pop a, _, s, f, c, s', hs, h => by
    simp only [Stmt.run, cond_eq_ite] at h
    split at h
    . simp only [Outcome.ok.injEq, Prod.mk.injEq] at h; obtain ⟨-, rfl⟩ := h
      exact Env.seta_typed hs a _ (fun w hw => hs.2.1 a w ((List.dropLast_sublist _).subset hw))
    . simp at h
  | .trap, _, s, f, c, s', hs, h => by simp [Stmt.run] at h

theorem divF_sound (x : Nat) (e : Ex) (q q' : F) (h : divF x e q = some q') (rho : Env)
    (hq : q'.holds rho) : q.holds (rho.set x (e.eval rho)) := by
  cases e with
  | div a d =>
    simp only [divF, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨la, ha, h⟩ := h
    split at h
    . rename_i hc
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      obtain ⟨⟨hx, hf⟩, hd⟩ := hc
      simp only [Option.some.injEq] at h; subst h
      have hv := Ex.poly_sound rho a la ha hq.1
      let w := (Ex.div a d).eval rho
      have ew := Ex.eval_win rho (Ex.div a d)
      simp only [Ex.win] at ew
      have b := hq.2 w (by simp only [Poly.eval_const]; exact ew.1) (by simp only [Poly.eval_const]; exact ew.2)
      have hl : la.eval (rho.set x w).vals = (a.eval rho).val := by
        rw [Poly.eval_set_free rho x w la hf, hv]
      have hw : w.val = Ex.tdiv (a.eval rho).val d := by
        have r := Ex.tdiv_range (a.eval rho).val d hd
        have := (a.eval rho).lo; have := (a.eval rho).hi
        apply Word.ofInt_val <;> omega
      have bd := Ex.tdiv_bounds (a.eval rho).val d hd
      simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const, Poly.eval_var,
        vals_set_same rho x w hx, hl, hw] at b
      by_cases hn : (a.eval rho).val < 0
      . exact b.2 (by omega) (by have := (bd.2 hn).1; omega) (by have := (bd.2 hn).2; omega)
      . exact b.1 (by omega) (by have := (bd.1 (by omega)).1; omega) (by have := (bd.1 (by omega)).2; omega)
    . exact absurd h (by simp)
  | _ => simp [divF] at h

theorem F.split_iff (x : Nat) (hx : x < atoms) : forall (q : F) (rho : Env),
    0 <= (rho.v x).val -> (rho.v x).val < 2 -> ((q.split x).holds rho <-> q.holds rho)
  | .laws _ _, _, _, _ => Iff.rfl
  | .tru y a b, rho, h0, h1 => by
    have ia := F.split_iff x hx a rho h0 h1
    have ib := F.split_iff x hx b rho h0 h1
    simp only [F.split]
    by_cases hy : y = x
    . subst hy
      simp only [Nat.beq_refl, ite_true, F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_var,
        Poly.eval_const, Env.vals, hx, ite_true, Word.truth, ia, ib]
      constructor
      . intro ⟨p, q⟩; constructor
        . intro t; apply p; simp at t; omega
        . intro t; apply q; simp at t; omega
      . intro ⟨p, q⟩; constructor
        . intro t; apply p; simp; omega
        . intro t; apply q; simp; omega
    . simp only [beq_false hy, Bool.false_eq_true, ite_false, F.holds, ia, ib]
  | .and a b, rho, h0, h1 => by
    simp only [F.split, F.holds, F.split_iff x hx a rho h0 h1, F.split_iff x hx b rho h0 h1]
  | .imp a b, rho, h0, h1 => by
    simp only [F.split, F.holds, F.split_iff x hx a rho h0 h1, F.split_iff x hx b rho h0 h1]
  | .all k lo hi b, rho, h0, h1 => by
    simp only [F.split]
    by_cases hk : k = x
    . simp only [hk, Nat.beq_refl, ite_true]
    . simp only [beq_false hk, Bool.false_eq_true, ite_false, F.holds]
      constructor
      . intro p w a c; exact (F.split_iff x hx b (rho.set k w) (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h0)
          (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h1)).mp (p w a c)
      . intro p w a c; exact (F.split_iff x hx b (rho.set k w) (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h0)
          (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h1)).mpr (p w a c)
  | .any k lo hi b, rho, h0, h1 => by
    simp only [F.split]
    by_cases hk : k = x
    . simp only [hk, Nat.beq_refl, ite_true]
    . simp only [beq_false hk, Bool.false_eq_true, ite_false, F.holds]
      constructor
      . intro ⟨w, a, c, p⟩; exact ⟨w, a, c, (F.split_iff x hx b (rho.set k w)
          (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h0)
          (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h1)).mp p⟩
      . intro ⟨w, a, c, p⟩; exact ⟨w, a, c, (F.split_iff x hx b (rho.set k w)
          (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h0)
          (by rw [set_other _ _ _ _ (Ne.symm hk)]; exact h1)).mpr p⟩
  | .tt, _, _, _ => by simp only [F.split]
  | .atom _, _, _, _ => by simp only [F.split]

theorem havoc_sound (x : Nat) (e : Ex) (q : F) (rho : Env) (hq : (havoc x e q).holds rho) :
    q.holds (rho.set x (e.eval rho)) := by
  have ew := Ex.eval_win rho e
  have b := hq (e.eval rho) (by simp only [Poly.eval_const]; exact ew.1) (by simp only [Poly.eval_const]; exact ew.2)
  split at b
  . rename_i hc
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
    exact (F.split_iff x hc.1.1 q _ (by rw [set_same]; omega) (by rw [set_same]; omega)).mp b
  . exact b

theorem setF_sound (x : Nat) (e : Ex) (q q' : F) (h : setF x e q = some q') (rho : Env)
    (hq : q'.holds rho) : q.holds (rho.set x (e.eval rho)) := by
  unfold setF at h
  split at h
  . rename_i l hl
    split at h
    . rename_i q'' hs
      simp only [Option.some.injEq] at h; subst h
      exact (F.subst_iff x l q q'' hs rho _ (Ex.poly_sound rho e l hl hq.1)).mp hq.2
    . split at h
      . rename_i q'' hc
        simp only [Option.some.injEq] at h; subst h
        exact cmpF_sound x e q _ hc rho hq
      . split at h
        . rename_i hc
          simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
          simp only [Option.some.injEq] at h; subst h
          let w := e.eval rho
          have hw : w.val = l.eval rho.vals := Ex.poly_sound rho e l hl hq.1
          have ew := Ex.eval_win rho e
          have b := hq.2 w (by simp only [Poly.eval_const]; exact ew.1) (by simp only [Poly.eval_const]; exact ew.2)
          simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_var,
            vals_set_same rho x w hc.1, Poly.eval_set_free rho x w l hc.2] at b
          exact b (by omega) (by omega)
        . exact absurd h (by simp)
  . split at h
    . exact divF_sound x _ q q' h rho hq
    . split at h
      . rename_i q'' hc
        simp only [Option.some.injEq] at h; subst h
        exact cmpF_sound x e q _ hc rho hq
      . simp only [Option.some.injEq] at h; subst h
        exact havoc_sound x e q rho hq

theorem Env.at_nat (rho : Env) (a n : Nat) : rho.at a n = rho.read a n := by
  unfold Env.at; simp only [show Not ((n : Int) < 0) by omega, ite_false, Int.toNat_natCast]

theorem Env.seta_self (rho : Env) (a : Nat) : rho.seta a (rho.a a) = rho := by
  cases rho with
  | mk v ar r c =>
    show Env.mk _ _ _ _ = _
    congr 1; funext b
    by_cases h : b = a
    . subst h; simp [Nat.beq_refl]
    . simp [beq_false h]

theorem Word.ext' {a b : Word} (h : a.val = b.val) : a = b := by
  cases a; cases b; simp only at h; subst h; rfl

/-- A word atom's value is its word's. -/
theorem vals_word (rho : Env) (c : Nat) (h : wordy c = true) : rho.vals c = (rho.word c).val := by
  simp only [wordy, Bool.or_eq_true, decide_eq_true_eq, Bool.not_eq_true',
    decide_eq_false_iff_not] at h
  by_cases hc : c < atoms
  . simp [Env.vals, Env.word, hc]
  . have h3 : (c - atoms) % 3 = 1 \/ (c - atoms) % 3 = 2 := by omega
    rcases h3 with h3 | h3
    . simp only [Env.vals, Env.word, hc, ite_false, h3, Env.at, Env.read]
      split <;> simp [Word.wrap_zero]
    . simp only [Env.vals, Env.word, hc, ite_false, h3, Env.read]

/-- `rho'` is `rho` after array `a` changes to hold `v` at index `j` and to
have length `L`, each other element in place. -/
structure UpdOk (a : Nat) (j v L : Poly) (rho rho' : Env) : Prop where
  v_eq : rho'.v = rho.v
  a_eq : ∀ b, Ne b a -> rho'.a b = rho.a b
  at_eq : ∀ t : Int, rho'.at a t = if t = j.eval rho.vals then v.eval rho.vals else rho.at a t
  len_eq : (Word.wrap (rho'.a a).length).val = L.eval rho.vals
  r_eq : rho'.r = rho.r

theorem UpdOk.word {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho') (d : Nat)
    (hd : readsArr a d = false) : rho'.word d = rho.word d := by
  unfold Env.word
  by_cases hc : d < atoms
  . simp only [hc, ite_true, h.v_eq]
  . simp only [hc, ite_false]
    have ha : (d - atoms) % 3 = 0 \/ Ne ((d - atoms) / 3 / wide) a := by
      by_cases e : (d - atoms) % 3 = 0
      . exact Or.inl e
      . refine Or.inr fun e2 => ?_
        have : readsArr a d = true := by
          simp only [readsArr, e, e2, Nat.beq_refl]; simp; omega
        rw [hd] at this; exact Bool.false_ne_true this
    split
    . rename_i r
      rcases ha with e | e
      . omega
      . simp only [h.v_eq, h.a_eq _ e]
    . rename_i r
      rcases ha with e | e
      . omega
      . simp only [h.a_eq _ e]
    . rfl

theorem UpdOk.rel {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho') (c : Nat)
    (hrel : relOn a c = false) (hc : Not (c < atoms)) (r : (c - atoms) % 3 = 0) :
    (if (c - atoms) / 3 % wide = 1 then
      (Word.ofBool (rho'.r (relK c) (rho'.word (relX c)) (rho'.word (relY c)))).val else 0) =
    (if (c - atoms) / 3 % wide = 1 then
      (Word.ofBool (rho.r (relK c) (rho.word (relX c)) (rho.word (relY c)))).val else 0) := by
  by_cases k : (c - atoms) / 3 % wide = 1
  . have hi : isRel c = true := by
      simp only [isRel, Bool.and_eq_true, decide_eq_true_eq]; exact ⟨⟨by omega, r⟩, k⟩
    simp only [relOn, hi, Bool.true_and, Bool.or_eq_false_iff] at hrel
    simp only [k, ite_true, h.word _ hrel.1, h.word _ hrel.2, h.r_eq]
  . simp only [k, ite_false]

theorem UpdOk.vals {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho') (c : Nat)
    (hrel : relOn a c = false) :
    rho'.vals c = if c = lenAt a then L.eval rho.vals else
      match elemIdx a c with
      | some t => if t.eval rho.vals = j.eval rho.vals then v.eval rho.vals else rho.vals c
      | none => rho.vals c := by
  by_cases hc : c < atoms
  . have h1 : Ne c (lenAt a) := by simp only [lenAt]; omega
    have h2 : elemIdx a c = none := by simp only [elemIdx]; simp [show Not (atoms <= c) by omega]
    simp only [h1, h2, ite_false, Env.vals, hc, ite_true, h.v_eq]
  . have hr : (c - atoms) % 3 < 3 := Nat.mod_lt _ (by decide)
    by_cases ha : (c - atoms) / 3 / wide = a
    . have hb : (decide (atoms <= c) && Nat.beq ((c - atoms) / 3 / wide) a) = true := by
        simp [ha]; omega
      rcases (show (c - atoms) % 3 = 0 \/ (c - atoms) % 3 = 1 \/ (c - atoms) % 3 = 2 by omega) with r | r | r
      . have h2 : elemIdx a c = none := by simp only [elemIdx, hb, ite_true, r]
        simp only [h2]
        by_cases hl : c = lenAt a
        . subst hl
          have e : (lenAt a - atoms) / 3 % wide = 0 := by simp only [lenAt, wide]; omega
          simp only [ite_true, Env.vals, hc, ite_false, r, e, ha, h.len_eq]
        . have e : Not ((c - atoms) / 3 % wide = 0) := by
            intro e; apply hl; simp only [lenAt, wide] at ha e |-; omega
          simp only [hl, ite_false, Env.vals, hc, r, e]
          exact h.rel c hrel hc r
      . have hl : Ne c (lenAt a) := by simp only [lenAt]; omega
        have h2 : elemIdx a c = some (Poly.var ((c - atoms) / 3 % wide)) := by
          simp only [elemIdx, hb, ite_true, r]
        have hx : (c - atoms) / 3 % wide < atoms := by
          have := Nat.mod_lt ((c - atoms) / 3) (show 0 < wide by decide)
          simp only [wide, atoms] at this |-; omega
        simp only [hl, ite_false, h2, Poly.eval_var, Env.vals, hc, r, ha, hx, ite_true, h.v_eq,
          h.at_eq]
      . have hl : Ne c (lenAt a) := by simp only [lenAt]; omega
        have h2 : elemIdx a c = some (Poly.const (((c - atoms) / 3 % wide : Nat) : Int)) := by
          simp only [elemIdx, hb, ite_true, r]
        have e1 := (Env.at_nat rho' a ((c - atoms) / 3 % wide)).symm
        have e2 := (Env.at_nat rho a ((c - atoms) / 3 % wide)).symm
        simp only [hl, ite_false, h2, Poly.eval_const, Env.vals, hc, r, ha, e1, e2, h.at_eq]
    . have h2 : elemIdx a c = none := by simp [elemIdx, ha]
      have hl : Ne c (lenAt a) := by
        intro e; apply ha; subst e; simp only [lenAt, wide]; omega
      simp only [hl, h2, ite_false]
      unfold Env.vals
      simp only [hc, ite_false]
      split
      . rename_i r
        rw [h.a_eq _ ha, h.rel c hrel hc r]
      . simp only [Env.at, Env.read, h.v_eq, h.a_eq _ ha]
      . simp only [Env.read, h.a_eq _ ha]

theorem lenAt_vals (rho : Env) (a : Nat) : rho.vals (lenAt a) = (Word.wrap (rho.a a).length).val := by
  have h1 : Not (lenAt a < atoms) := by simp only [lenAt]; omega
  have h2 : (lenAt a - atoms) % 3 = 0 := by simp only [lenAt]; omega
  have h3 : (lenAt a - atoms) / 3 / wide = a := by simp only [lenAt, wide]; omega
  have h4 : (lenAt a - atoms) / 3 % wide = 0 := by simp only [lenAt, wide]; omega
  simp only [Env.vals, h1, ite_false, h2, h3, h4, ite_true]

theorem Word.wrap_le {x : Int} (h : 0 <= x) : (Word.wrap x).val <= x := by
  simp only [Word.wrap]; omega

theorem elemIdx_ne_len {a c : Nat} {t : Poly} (h : elemIdx a c = some t) : Ne c (lenAt a) := by
  intro e; subst e
  have h2 : (lenAt a - atoms) % 3 = 0 := by simp only [lenAt]; omega
  simp only [elemIdx, h2] at h
  split at h <;> simp at h

/-- A polynomial clean of array `a` reads the same before and after it changes. -/
theorem Poly.eval_off {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho')
    (p : Poly) (hp : p.off a = true) : p.eval rho'.vals = p.eval rho.vals := by
  apply Poly.eval_congr
  intro t ht
  simp only [Poly.off, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq, Bool.and_eq_true,
    Option.isNone_iff_eq_none, Bool.not_eq_true'] at hp
  rcases hp t ht with h0 | hc
  . exact Or.inl h0
  . refine Or.inr fun c hm => ?_
    have hl : Ne c (lenAt a) := fun e => by have := (hc c hm).1.2; subst e; simp [Nat.beq_refl] at this
    rw [h.vals c (hc c hm).2]; simp only [hl, ite_false, (hc c hm).1.1]

/-- A bound clean of the elements of array `a` after the change is the bound
with `L` for the length before it. -/
theorem Poly.eval_noElem {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho')
    (p : Poly) (hp : p.noElem a = true) : (p.subst (lenAt a) L).eval rho.vals = p.eval rho'.vals := by
  rw [Poly.eval_subst]
  apply Poly.eval_congr
  intro t ht
  simp only [Poly.noElem, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq, Bool.and_eq_true,
    Option.isNone_iff_eq_none, Bool.not_eq_true'] at hp
  rcases hp t ht with h0 | hc
  . exact Or.inl h0
  . refine Or.inr fun c hm => ?_
    rw [h.vals c (hc c hm).2]
    by_cases hl : c = lenAt a
    . simp [upd, hl]
    . simp only [upd, hl, ite_false, (hc c hm).1]

theorem Mono.mem_ins (x c : Nat) : ∀ (m : Mono), c ∈ m -> c ∈ Mono.ins x m
  | [], h => by simp at h
  | y :: r, h => by
    simp only [Mono.ins]; split
    . exact List.mem_cons_of_mem _ h
    . rcases List.mem_cons.mp h with rfl | h
      . exact List.mem_cons_self ..
      . exact List.mem_cons_of_mem _ (Mono.mem_ins x c r h)

theorem Mono.ins_mem (x : Nat) : ∀ (m : Mono), x ∈ Mono.ins x m
  | [] => by simp [Mono.ins]
  | y :: r => by
    simp only [Mono.ins]; split
    . exact List.mem_cons_self ..
    . exact List.mem_cons_of_mem _ (Mono.ins_mem x r)

theorem elems_step (a c : Nat) (m : Mono) (acc : List Nat) (hs : (elemIdx a c).isSome = true) :
    (c ∈ m -> c ∈ m.foldr (fun c acc => cond (elemIdx a c).isSome (Mono.ins c acc) acc) acc) /\
    (∀ d ∈ acc, d ∈ m.foldr (fun c acc => cond (elemIdx a c).isSome (Mono.ins c acc) acc) acc) := by
  induction m with
  | nil => exact ⟨fun h => by simp at h, fun d hd => hd⟩
  | cons y r ih =>
    simp only [List.foldr]
    constructor
    . intro h
      rcases List.mem_cons.mp h with rfl | h
      . simp only [hs, cond]; exact Mono.ins_mem _ _
      . cases (elemIdx a y).isSome with
        | true => exact Mono.mem_ins _ _ _ (ih.1 h)
        | false => exact ih.1 h
    . intro d hd
      cases (elemIdx a y).isSome with
      | true => exact Mono.mem_ins _ _ _ (ih.2 d hd)
      | false => exact ih.2 d hd

theorem Poly.mem_elems (a : Nat) (p : Poly) : ∀ t ∈ p.ts, Ne t.2 0 -> ∀ c ∈ t.1,
    (elemIdx a c).isSome = true -> c ∈ p.elems a := by
  intro t ht h0 c hc hs
  unfold Poly.elems
  revert ht
  induction p.ts with
  | nil => intro ht; simp at ht
  | cons u r ih =>
    intro ht
    simp only [List.foldr]
    rcases List.mem_cons.mp ht with rfl | hr
    . simp only [show decide (t.2 = 0) = false by simp [h0], cond]
      exact (elems_step a c t.1 _ hs).1 hc
    . cases decide (u.2 = 0) with
      | true => exact ih hr
      | false => exact (elems_step a c u.1 _ hs).2 _ (ih hr)

theorem eval_substs (v : Poly) (a : Nat) (hv : v.off a = true) (l : Poly) :
    ∀ (eqs : List Nat) (W : Nat -> Int), (∀ c ∈ eqs, (elemIdx a c).isSome = true) ->
    (eqs.foldr (fun c acc => acc.subst c v) l).eval W =
      l.eval (fun d => if d ∈ eqs then v.eval W else W d)
  | [], W, _ => by simp
  | c :: r, W, he => by
    simp only [List.foldr]
    rw [Poly.eval_subst, eval_substs v a hv l r _ (fun d hd => he d (List.mem_cons_of_mem _ hd))]
    have hvc : v.eval (upd W c (v.eval W)) = v.eval W := by
      apply Poly.eval_congr
      intro t ht
      simp only [Poly.off, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq, Bool.and_eq_true,
        Option.isNone_iff_eq_none] at hv
      rcases hv t ht with h0 | hc
      . exact Or.inl h0
      . refine Or.inr fun d hd => ?_
        have hn : Ne d c := fun e => by
          subst e; have := he d (List.mem_cons_self ..); rw [(hc d hd).1.1] at this; simp at this
        simp [upd, hn]
    rw [hvc]
    congr 1; funext d
    by_cases hd : d ∈ r
    . simp [hd]
    . by_cases hc : d = c
      . subst hc; simp [upd]
      . simp [hd, hc, upd]

theorem relOn_lenAt (a b : Nat) : relOn a (lenAt b) = false := by
  have e : (lenAt b - atoms) / 3 % wide = 0 := by simp only [lenAt, wide]; omega
  have : isRel (lenAt b) = false := by simp [isRel, e]
  simp [relOn, this]

theorem Mono.mem_of_ins (x c : Nat) : ∀ (m : Mono), c ∈ Mono.ins x m -> c = x \/ c ∈ m
  | [], h => by simp [Mono.ins] at h; exact Or.inl h
  | y :: r, h => by
    simp only [Mono.ins] at h; split at h
    . rcases List.mem_cons.mp h with e | e
      . exact Or.inl e
      . exact Or.inr e
    . rcases List.mem_cons.mp h with e | e
      . exact Or.inr (e ▸ List.mem_cons_self ..)
      . rcases Mono.mem_of_ins x c r e with e | e
        . exact Or.inl e
        . exact Or.inr (List.mem_cons_of_mem _ e)

theorem Poly.elems_some (a : Nat) (p : Poly) : ∀ c ∈ p.elems a, (elemIdx a c).isSome = true := by
  unfold Poly.elems
  generalize p.ts = ts
  induction ts with
  | nil => simp
  | cons t r ih =>
    intro c hc
    simp only [List.foldr] at hc
    cases h0 : decide (t.2 = 0) with
    | true => simp only [h0, Bool.cond_true] at hc; exact ih c hc
    | false =>
      simp only [h0, Bool.cond_false] at hc
      revert hc
      generalize t.1 = m
      induction m with
      | nil => exact ih c
      | cons d ds ihm =>
        intro hc
        simp only [List.foldr] at hc
        cases hs : (elemIdx a d).isSome with
        | true =>
          simp only [hs, Bool.cond_true] at hc
          rcases Mono.mem_of_ins d c _ hc with e | e
          . subst e; exact hs
          . exact ihm e
        | false => simp only [hs, Bool.cond_false] at hc; exact ihm hc

theorem relOn_of_elem {a b c : Nat} {t : Poly} (h : elemIdx b c = some t) : relOn a c = false := by
  have : isRel c = false := by
    simp only [elemIdx] at h
    split at h
    . split at h
      . simp only [isRel, Bool.and_eq_false_iff, decide_eq_false_iff_not]; left; right; omega
      . simp only [isRel, Bool.and_eq_false_iff, decide_eq_false_iff_not]; left; right; omega
      . simp at h
    . simp at h
  simp [relOn, this]

theorem Mono.eval_renAll (ren : List (Prod Nat Nat)) (W : Nat -> Int) : ∀ (m : Mono),
    (Mono.renAll ren m).eval W = m.eval (fun d => W (renOf ren d))
  | [] => by simp [Mono.renAll, Poly.eval_const, Mono.eval]
  | c :: r => by
    simp only [Mono.renAll, Poly.eval_mul, Poly.eval_var, Mono.eval, Mono.eval_renAll ren W r]

theorem Poly.eval_renAll (ren : List (Prod Nat Nat)) (W : Nat -> Int) (p : Poly) :
    (p.renAll ren).eval W = p.eval (fun d => W (renOf ren d)) := by
  have h : ∀ (ts : List (Prod Mono Int)),
      (ts.foldr (fun t acc => acc.add ((Mono.renAll ren t.1).scale t.2)) (Poly.const p.c)).eval W =
        p.c + tsum (fun d => W (renOf ren d)) ts := by
    intro ts
    induction ts with
    | nil => simp [Poly.eval_const, tsum]
    | cons t r ih =>
      simp only [List.foldr, Poly.eval_add, ih, Poly.eval_scale, Mono.eval_renAll, tsum]; omega
  exact h p.ts

theorem renOf_not (ren : List (Prod Nat Nat)) (c : Nat) (h : ∀ p ∈ ren, Ne p.1 c) : renOf ren c = c := by
  unfold renOf
  rw [List.find?_eq_none.mpr (fun p hp => by simp [Nat.beq_eq, h p hp])]

theorem renOf_mem (ren : List (Prod Nat Nat)) (c : Nat) (h : ∃ p ∈ ren, p.1 = c) :
    (c, renOf ren c) ∈ ren := by
  unfold renOf
  cases hf : ren.find? (fun p => Nat.beq p.1 c) with
  | none =>
    rw [List.find?_eq_none] at hf
    obtain ⟨p, hp, e⟩ := h
    have := hf p hp; simp [e] at this
  | some p =>
    have hm := List.mem_of_find?_eq_some hf
    have hp := List.find?_some hf
    simp only [Nat.beq_eq] at hp
    obtain ⟨p1, p2⟩ := p
    simp only at hp |-; subst hp; exact hm

theorem rels_step (a c : Nat) (m : Mono) (acc : List Nat) (hs : relOn a c = true) :
    (c ∈ m -> c ∈ m.foldr (fun c acc => cond (relOn a c) (Mono.ins c acc) acc) acc) /\
    (∀ d ∈ acc, d ∈ m.foldr (fun c acc => cond (relOn a c) (Mono.ins c acc) acc) acc) := by
  induction m with
  | nil => exact ⟨fun h => by simp at h, fun d hd => hd⟩
  | cons y r ih =>
    simp only [List.foldr]
    constructor
    . intro h
      rcases List.mem_cons.mp h with rfl | h
      . simp only [hs, cond]; exact Mono.ins_mem _ _
      . cases relOn a y with
        | true => exact Mono.mem_ins _ _ _ (ih.1 h)
        | false => exact ih.1 h
    . intro d hd
      cases relOn a y with
      | true => exact Mono.mem_ins _ _ _ (ih.2 d hd)
      | false => exact ih.2 d hd

theorem Poly.mem_rels (a : Nat) (p : Poly) : ∀ t ∈ p.ts, Ne t.2 0 -> ∀ c ∈ t.1,
    relOn a c = true -> c ∈ p.rels a := by
  intro t ht h0 c hc hs
  unfold Poly.rels
  revert ht
  induction p.ts with
  | nil => intro ht; simp at ht
  | cons u r ih =>
    intro ht
    simp only [List.foldr]
    rcases List.mem_cons.mp ht with rfl | hr
    . simp only [show decide (t.2 = 0) = false by simp [h0], cond]
      exact (rels_step a c t.1 _ hs).1 hc
    . cases decide (u.2 = 0) with
      | true => exact ih hr
      | false => exact (rels_step a c u.1 _ hs).2 _ (ih hr)

theorem Poly.rels_from (a : Nat) (p : Poly) : ∀ c ∈ p.rels a,
    relOn a c = true /\ ∃ t ∈ p.ts, Ne t.2 0 /\ c ∈ t.1 := by
  unfold Poly.rels
  induction p.ts with
  | nil => simp
  | cons t r ih =>
    intro c hc
    simp only [List.foldr] at hc
    cases h0 : decide (t.2 = 0) with
    | true =>
      simp only [h0, Bool.cond_true] at hc
      obtain ⟨x, u, hu, y⟩ := ih c hc
      exact ⟨x, u, List.mem_cons_of_mem _ hu, y⟩
    | false =>
      simp only [h0, Bool.cond_false] at hc
      have h0' : Ne t.2 0 := by simpa using h0
      revert hc
      have key : ∀ (m : Mono), (∀ d ∈ m, d ∈ t.1) ->
          c ∈ m.foldr (fun c acc => cond (relOn a c) (Mono.ins c acc) acc)
            (r.foldr (fun t acc => cond (decide (t.2 = 0)) acc
              (t.1.foldr (fun c acc => cond (relOn a c) (Mono.ins c acc) acc) acc)) []) ->
          relOn a c = true /\ ∃ u ∈ t :: r, Ne u.2 0 /\ c ∈ u.1 := by
        intro m
        induction m with
        | nil =>
          intro _ hc
          obtain ⟨x, u, hu, y⟩ := ih c hc
          exact ⟨x, u, List.mem_cons_of_mem _ hu, y⟩
        | cons d ds ihm =>
          intro hsub hc
          simp only [List.foldr] at hc
          cases hs : relOn a d with
          | true =>
            simp only [hs, Bool.cond_true] at hc
            rcases Mono.mem_of_ins d c _ hc with e | e
            . subst e
              exact ⟨hs, t, List.mem_cons_self .., h0', hsub c (List.mem_cons_self ..)⟩
            . exact ihm (fun x hx => hsub x (List.mem_cons_of_mem _ hx)) e
          | false =>
            simp only [hs, Bool.cond_false] at hc
            exact ihm (fun x hx => hsub x (List.mem_cons_of_mem _ hx)) hc
      exact key t.1 (fun _ x => x)

theorem relAt_parts (c : Nat) (h : isRel c = true) : relAt (relK c) (relX c) (relY c) = c := by
  simp only [isRel, Bool.and_eq_true, decide_eq_true_eq] at h
  simp only [relAt, relK, relX, relY, span, wide] at *
  omega

theorem relX_lt (c : Nat) : relX c < span := by simp only [relX, span]; omega
theorem relY_lt (c : Nat) : relY c < span := by simp only [relY, span]; omega

theorem relAt_ne_len (k x y a : Nat) : Ne (relAt k x y) (lenAt a) := by
  simp only [relAt, lenAt, wide]; omega

theorem readsArr_none {a p : Nat} (h : elemIdx a p = none) : readsArr a p = false := by
  unfold elemIdx at h
  unfold readsArr
  by_cases h1 : atoms <= p
  . by_cases h2 : (p - atoms) / 3 / wide = a
    . have hb : (decide (atoms <= p) && Nat.beq ((p - atoms) / 3 / wide) a) = true := by simp [h1, h2]
      rw [ite_eq_left hb] at h
      have r0 : (p - atoms) % 3 = 0 := by
        rcases (show (p - atoms) % 3 = 0 \/ (p - atoms) % 3 = 1 \/ (p - atoms) % 3 = 2 by omega) with r | r | r
        . exact r
        . rw [r] at h; simp at h
        . rw [r] at h; simp at h
      simp [r0]
    . have : Nat.beq ((p - atoms) / 3 / wide) a = false := beq_false h2
      simp [this]
  . simp [h1]

theorem word_elem {a p : Nat} {t : Poly} (h : elemIdx a p = some t) (r : Env) :
    (r.word p).val = r.at a (t.eval r.vals) := by
  unfold elemIdx at h
  by_cases hb : (decide (atoms <= p) && Nat.beq ((p - atoms) / 3 / wide) a) = true
  . rw [ite_eq_left hb] at h
    simp only [Bool.and_eq_true, decide_eq_true_eq, Nat.beq_eq] at hb
    have hp : Not (p < atoms) := by omega
    have hw : (p - atoms) / 3 % wide < atoms := by simp only [wide, atoms]; omega
    rcases (show (p - atoms) % 3 = 0 \/ (p - atoms) % 3 = 1 \/ (p - atoms) % 3 = 2 by omega) with r1 | r1 | r1
    . rw [r1] at h; simp at h
    . rw [r1] at h
      simp only [Option.some.injEq] at h; subst h
      have ev : (Poly.var ((p - atoms) / 3 % wide)).eval r.vals = (r.v ((p - atoms) / 3 % wide)).val := by
        simp [Poly.eval_var, Env.vals, hw]
      rw [ev]
      unfold Env.word Env.at Env.read
      rw [ite_eq_right hp]
      simp only [r1, hb.2]
      split
      . rfl
      . rfl
    . rw [r1] at h
      simp only [Option.some.injEq] at h; subst h
      rw [Poly.eval_const]
      unfold Env.word Env.at Env.read
      rw [ite_eq_right hp]
      simp only [r1, hb.2]
      have : Not (((((p - atoms) / 3 % wide : Nat)) : Int) < 0) := by omega
      rw [ite_eq_right this, Int.toNat_natCast]
  . rw [ite_eq_right hb] at h; simp at h

theorem idx_eval {a p : Nat} {t : Poly} (h : elemIdx a p = some t) (r r' : Env) (hv : r'.v = r.v) :
    t.eval r'.vals = t.eval r.vals := by
  simp only [elemIdx] at h
  split at h
  . split at h
    . simp only [Option.some.injEq] at h; subst h
      have hw : (p - atoms) / 3 % wide < atoms := by simp only [wide, atoms]; omega
      simp only [Poly.eval_var, Env.vals, hw, ite_true, hv]
    . simp only [Option.some.injEq] at h; subst h; simp only [Poly.eval_const]
    . simp at h
  . simp at h

theorem wOk_eval_old {w : Nat} {v : Poly} (hc : v.c = 0) (hts : v.ts = [([w], 1)]) (W : Nat -> Int) :
    v.eval W = W w := by
  obtain ⟨c, ts⟩ := v
  simp only at hc hts; subst hc; subst hts
  simp [Poly.eval, tsum, Mono.eval]

theorem zeroW_word (rho : Env) : rho.word zeroW = Word.wrap 0 := by
  have h1 : Not (zeroW < atoms) := by simp only [zeroW, lenAt]; omega
  have h2 : (zeroW - atoms) % 3 = 0 := by simp only [zeroW, lenAt]; omega
  simp only [Env.word, h1, ite_false, h2]

theorem wOk_word {a w : Nat} {v : Poly} (h : wOk a v w = true) (rho : Env) :
    v.eval rho.vals = (rho.word w).val := by
  simp only [wOk, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq] at h
  rcases h with h | ⟨⟨hc, hts⟩, hw⟩
  . rw [wOk_eval_old h.1.1.1.1 h.1.1.1.2]; exact vals_word rho w h.1.2
  . have := Nat.eq_of_beq_eq_true hw; subst this
    obtain ⟨c, ts⟩ := v
    simp only at hc hts; subst hc; subst hts
    rw [zeroW_word, Word.wrap_val (by omega) (by omega)]
    simp [Poly.eval, tsum]

theorem wOk_parts {a w : Nat} {v : Poly} (h : wOk a v w = true) : w < span := by
  simp only [wOk, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq] at h
  rcases h with h | ⟨_, hw⟩
  . exact h.1.1.2
  . have := Nat.eq_of_beq_eq_true hw; subst this; simp [zeroW, lenAt, span, atoms]

theorem relPart_iff {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho') (w p : Nat)
    (hw : wOk a v w = true) (P : Prop) (K : Nat -> F)
    (hK : ∀ p', (p' = p \/ p' = w) -> rho'.word p = rho.word p' -> ((K p').holds rho <-> P)) :
    (relPart a j w p K).holds rho <-> P := by
  unfold relPart
  cases hc : elemIdx a p with
  | none => exact hK p (Or.inl rfl) (h.word p (readsArr_none hc))
  | some t =>
    simp only []
    have et := idx_eval hc rho rho' h.v_eq
    have w1 := word_elem hc rho'
    have w2 := word_elem hc rho
    simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const]
    by_cases e : t.eval rho.vals = j.eval rho.vals
    . have hpw : rho'.word p = rho.word w := by
        apply Word.ext'
        rw [w1, et, h.at_eq, ite_eq_left e, wOk_word hw rho]
      rw [<- hK w (Or.inr rfl) hpw]
      constructor
      . intro hh; exact hh.2.2 (by omega) (by omega)
      . intro hh; exact ⟨fun x => by omega, fun x => by omega, fun _ _ => hh⟩
    . have hpp : rho'.word p = rho.word p := by
        apply Word.ext'
        rw [w1, et, h.at_eq, ite_eq_right e, <- w2]
      rw [<- hK p (Or.inl rfl) hpp]
      rcases Int.lt_or_gt_of_ne e with e2 | e2
      . constructor
        . intro hh; exact hh.2.1 (by omega)
        . intro hh; exact ⟨fun x => by omega, fun _ => hh, fun x y => by omega⟩
      . constructor
        . intro hh; exact hh.1 (by omega)
        . intro hh; exact ⟨fun _ => hh, fun x => by omega, fun x y => by omega⟩

theorem upd1_holds (a : Nat) (j v L : Poly) (w : Nat) (rho rho' : Env) (h : UpdOk a j v L rho rho')
    (hv : v.off a = true) : ∀ (rs keeps eqs : List Nat) (ren : List (Prod Nat Nat)) (l : Poly),
    (∀ c ∈ keeps, rho'.vals c = rho.vals c /\ Not (c ∈ eqs) /\ Ne c (lenAt a)) ->
    (∀ c ∈ eqs, rho'.vals c = v.eval rho.vals /\ Ne c (lenAt a) /\ (elemIdx a c).isSome = true) ->
    (∀ p ∈ ren, rho'.vals p.1 = rho.vals p.2 /\ Ne p.2 (lenAt a) /\ relOn a p.1 = true) ->
    (∀ t ∈ l.ts, t.2 = 0 \/ ∀ c ∈ t.1,
      c = lenAt a \/ c ∈ rs \/ c ∈ keeps \/ c ∈ eqs \/ rho'.vals c = rho.vals c \/ c ∈ ren.map Prod.fst) ->
    (∀ c ∈ rs, relOn a c = true -> wOk a v w = true) ->
    ((upd1 a j v L w rs keeps eqs ren l).holds rho <-> 0 <= l.eval rho'.vals)
  | [], keeps, eqs, ren, l, hk, he, hr, hl, _ => by
    simp only [upd1, F.holds]
    rw [Poly.eval_subst, Poly.eval_renAll, eval_substs v a hv l eqs _ (fun c hc => (he c hc).2.2)]
    have hvl : v.eval (fun d => upd rho.vals (lenAt a) (L.eval rho.vals) (renOf ren d)) = v.eval rho.vals := by
      apply Poly.eval_congr
      intro t ht
      simp only [Poly.off, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq, Bool.and_eq_true,
        Option.isNone_iff_eq_none, Bool.not_eq_true'] at hv
      rcases hv t ht with h0 | hc
      . exact Or.inl h0
      . refine Or.inr fun d hd => ?_
        have hn : Ne d (lenAt a) := fun e => by
          have := (hc d hd).1.2; subst e; simp [Nat.beq_refl] at this
        have hro : relOn a d = false := (hc d hd).2
        have hren : renOf ren d = d := renOf_not ren d (fun p hp e => by
          have := (hr p hp).2.2; rw [e, hro] at this; exact Bool.false_ne_true this)
        simp [upd, hn, hren]
    rw [hvl]
    suffices e : l.eval (fun d => if d ∈ eqs then v.eval rho.vals
        else upd rho.vals (lenAt a) (L.eval rho.vals) (renOf ren d)) = l.eval rho'.vals by rw [e]
    apply Poly.eval_congr
    intro t ht
    rcases hl t ht with h0 | hc
    . exact Or.inl h0
    . refine Or.inr fun d hd => ?_
      by_cases hde : d ∈ eqs
      . simp only [hde, ite_true, (he d hde).1]
      . simp only [hde, ite_false]
        by_cases hdr : ∃ p ∈ ren, p.1 = d
        . have hm := hr _ (renOf_mem ren d hdr)
          simp only [upd, hm.2.1, ite_false]; exact hm.1.symm
        . have hn : renOf ren d = d := renOf_not ren d (fun p hp e => hdr ⟨p, hp, e⟩)
          rw [hn]; simp only [upd]
          by_cases hdl : d = lenAt a
          . subst hdl; rw [h.vals _ (relOn_lenAt a a)]; simp
          . simp only [hdl, ite_false]
            rcases hc d hd with e | e | e | e | e | e
            . exact absurd e hdl
            . simp at e
            . exact (hk d e).1.symm
            . exact absurd e hde
            . exact e.symm
            . obtain ⟨p, hp, rfl⟩ := List.mem_map.mp e
              exact absurd ⟨p, hp, rfl⟩ hdr
  | c :: rs, keeps, eqs, ren, l, hk, he, hr, hl, hrs => by
    have hrs' : ∀ d ∈ rs, relOn a d = true -> wOk a v w = true :=
      fun d hd => hrs d (List.mem_cons_of_mem _ hd)
    have hl' : ∀ (keeps' eqs' : List Nat) (ren' : List (Prod Nat Nat)),
        (c ∈ keeps' \/ c ∈ eqs' \/ c = lenAt a \/ rho'.vals c = rho.vals c \/ c ∈ ren'.map Prod.fst) ->
        (∀ d ∈ keeps, d ∈ keeps') -> (∀ d ∈ eqs, d ∈ eqs') ->
        (∀ d ∈ ren.map Prod.fst, d ∈ ren'.map Prod.fst) ->
        ∀ t ∈ l.ts, t.2 = 0 \/ ∀ d ∈ t.1,
          d = lenAt a \/ d ∈ rs \/ d ∈ keeps' \/ d ∈ eqs' \/ rho'.vals d = rho.vals d \/
            d ∈ ren'.map Prod.fst := by
      intro keeps' eqs' ren' hc' hks hes hrn t ht
      rcases hl t ht with h0 | hd
      . exact Or.inl h0
      . refine Or.inr fun d hm => ?_
        rcases hd d hm with e | e | e | e | e | e
        . exact Or.inl e
        . rcases List.mem_cons.mp e with rfl | e
          . rcases hc' with x | x | x | x | x
            . exact Or.inr (Or.inr (Or.inl x))
            . exact Or.inr (Or.inr (Or.inr (Or.inl x)))
            . exact Or.inl x
            . exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl x))))
            . exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr x))))
          . exact Or.inr (Or.inl e)
        . exact Or.inr (Or.inr (Or.inl (hks d e)))
        . exact Or.inr (Or.inr (Or.inr (Or.inl (hes d e))))
        . exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl e))))
        . exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr (hrn d e)))))
    simp only [upd1]
    by_cases hrel : relOn a c = true
    . simp only [hrel, ite_true]
      by_cases hany : ren.any (fun p => Nat.beq p.1 c) = true
      . simp only [hany, ite_true]
        obtain ⟨p, hp, hpc⟩ := List.any_eq_true.mp hany
        simp only [Nat.beq_eq] at hpc
        exact upd1_holds a j v L w rho rho' h hv rs keeps eqs ren l hk he hr
          (hl' keeps eqs ren (Or.inr (Or.inr (Or.inr (Or.inr (List.mem_map.mpr ⟨p, hp, hpc⟩)))))
            (fun _ x => x) (fun _ x => x) (fun _ x => x)) hrs'
      . simp only [hany, Bool.false_eq_true, ite_false]
        have hwok := hrs c (List.mem_cons_self ..) hrel
        have hisr : isRel c = true := by
          simp only [relOn, Bool.and_eq_true] at hrel; exact hrel.1
        have hceq := relAt_parts c hisr
        apply relPart_iff h w (relX c) hwok
        intro x hx hxw
        apply relPart_iff h w (relY c) hwok
        intro y hy hyw
        have xs : x < span := by
          rcases hx with rfl | rfl
          . exact relX_lt c
          . exact wOk_parts hwok
        have ys : y < span := by
          rcases hy with rfl | rfl
          . exact relY_lt c
          . exact wOk_parts hwok
        apply upd1_holds a j v L w rho rho' h hv rs keeps eqs ((c, relAt (relK c) x y) :: ren) l hk he
        . intro p hp
          rcases List.mem_cons.mp hp with rfl | hp
          . refine ⟨?_, relAt_ne_len _ _ _ a, hrel⟩
            show rho'.vals c = rho.vals (relAt (relK c) x y)
            conv => lhs; rw [<- hceq]
            rw [relAt_vals rho' _ _ _ (relX_lt c) (relY_lt c), relAt_vals rho _ _ _ xs ys, h.r_eq, hxw, hyw]
          . exact hr p hp
        . exact hl' keeps eqs _ (Or.inr (Or.inr (Or.inr (Or.inr (List.mem_cons_self ..)))))
            (fun _ x => x) (fun _ x => x) (fun _ x => List.mem_cons_of_mem _ x)
        . exact hrs'
    . have hrel' : relOn a c = false := by simpa using hrel
      simp only [hrel', Bool.false_eq_true, ite_false]
      by_cases hb : (keeps.elem c || eqs.elem c) = true
      . simp only [hb, ite_true]
        simp only [Bool.or_eq_true, List.elem_iff] at hb
        exact upd1_holds a j v L w rho rho' h hv rs keeps eqs ren l hk he hr
          (hl' keeps eqs ren (by rcases hb with x | x; exact Or.inl x; exact Or.inr (Or.inl x))
            (fun _ x => x) (fun _ x => x) (fun _ x => x)) hrs'
      . simp only [hb, Bool.false_eq_true, ite_false]
        simp only [Bool.or_eq_true, List.elem_iff, not_or] at hb
        cases hc : elemIdx a c with
        | none =>
          simp only []
          have hv' := h.vals c hrel'
          simp only [hc] at hv'
          exact upd1_holds a j v L w rho rho' h hv rs keeps eqs ren l hk he hr
            (hl' keeps eqs ren (by
              by_cases e : c = lenAt a
              . exact Or.inr (Or.inr (Or.inl e))
              . simp only [e, ite_false] at hv'; exact Or.inr (Or.inr (Or.inr (Or.inl hv'))))
              (fun _ x => x) (fun _ x => x) (fun _ x => x))
            hrs'
        | some t =>
          simp only []
          have hcl := elemIdx_ne_len hc
          have hv' := h.vals c hrel'
          simp only [hcl, ite_false, hc] at hv'
          have keep : t.eval rho.vals ≠ j.eval rho.vals ->
              ((upd1 a j v L w rs (c :: keeps) eqs ren l).holds rho <-> 0 <= l.eval rho'.vals) := fun hne => by
            simp only [hne, ite_false] at hv'
            exact upd1_holds a j v L w rho rho' h hv rs (c :: keeps) eqs ren l
              (fun d hd => by
                rcases List.mem_cons.mp hd with rfl | hd
                . exact ⟨hv', hb.2, hcl⟩
                . exact hk d hd) he hr
              (hl' (c :: keeps) eqs ren (Or.inl (List.mem_cons_self ..))
                (fun _ x => List.mem_cons_of_mem _ x) (fun _ x => x) (fun _ x => x)) hrs'
          simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const]
          by_cases e1 : t.eval rho.vals = j.eval rho.vals
          . simp only [e1, ite_true] at hv'
            have eq := upd1_holds a j v L w rho rho' h hv rs keeps (c :: eqs) ren l
              (fun d hd => ⟨(hk d hd).1, fun x => by
                rcases List.mem_cons.mp x with rfl | x
                . exact hb.1 hd
                . exact (hk d hd).2.1 x, (hk d hd).2.2⟩)
              (fun d hd => by
                rcases List.mem_cons.mp hd with rfl | hd
                . exact ⟨hv', hcl, by simp [hc]⟩
                . exact he d hd) hr
              (hl' keeps (c :: eqs) ren (Or.inr (Or.inl (List.mem_cons_self ..)))
                (fun _ x => x) (fun _ x => List.mem_cons_of_mem _ x) (fun _ x => x)) hrs'
            rw [<- eq]
            constructor
            . intro hh; exact hh.2.2 (by omega) (by omega)
            . intro hh; exact ⟨fun x => by omega, fun x => by omega, fun _ _ => hh⟩
          . rw [<- keep e1]
            rcases Int.lt_or_gt_of_ne e1 with e2 | e2
            . constructor
              . intro hh; exact hh.2.1 (by omega)
              . intro hh; exact ⟨fun x => by omega, fun _ => hh, fun x y => by omega⟩
            . constructor
              . intro hh; exact hh.1 (by omega)
              . intro hh; exact ⟨fun _ => hh, fun x => by omega, fun x y => by omega⟩

theorem UpdOk.set {a : Nat} {j v L : Poly} {rho rho' : Env} (h : UpdOk a j v L rho rho') (k : Nat) (w : Word)
    (hj : j.free k = true) (hv : v.free k = true) (hL : L.free k = true) :
    UpdOk a j v L (rho.set k w) (rho'.set k w) where
  v_eq := by show (fun y => cond (Nat.beq y k) w (rho'.v y)) = (fun y => cond (Nat.beq y k) w (rho.v y)); rw [h.v_eq]
  a_eq := h.a_eq
  at_eq := fun t => by
    rw [Poly.eval_set_free rho k w j hj, Poly.eval_set_free rho k w v hv]; exact h.at_eq t
  len_eq := by rw [Poly.eval_set_free rho k w L hL]; exact h.len_eq
  r_eq := h.r_eq

theorem F.upd_iff (a : Nat) (j v L : Poly) (hv : v.off a = true) : ∀ (q q' : F), q.upd a j v L = some q' ->
    ∀ rho rho', UpdOk a j v L rho rho' -> (q'.holds rho <-> q.holds rho')
  | .tt, q', hq, _, _, _ => by
    simp only [F.upd, Option.some.injEq] at hq; subst hq; exact Iff.rfl
  | .laws o t, q', hq, rho, rho', h => by
    simp only [F.upd, Option.some.injEq] at hq; subst hq; simp only [F.holds, Env.lawful, h.r_eq]
  | .atom l, q', hq, rho, rho', h => by
    simp only [F.upd] at hq
    split at hq
    case isFalse => simp at hq
    rename_i hf
    simp only [Option.some.injEq] at hq; subst hq
    simp only [F.holds]
    refine upd1_holds a j v L (vWord v) rho rho' h hv (l.elems a ++ l.rels a) [] [] [] l
      (by simp) (by simp) (by simp) ?_ ?_
    . intro t ht
      by_cases h0 : t.2 = 0
      . exact Or.inl h0
      . refine Or.inr fun c hc => ?_
        cases hs : elemIdx a c with
        | some _ =>
          exact Or.inr (Or.inl (List.mem_append_left _ (Poly.mem_elems a l t ht h0 c hc (by simp [hs]))))
        | none =>
          by_cases hro : relOn a c = true
          . exact Or.inr (Or.inl (List.mem_append_right _ (Poly.mem_rels a l t ht h0 c hc hro)))
          . have hv' := h.vals c (by simpa using hro)
            simp only [hs] at hv'
            by_cases e : c = lenAt a
            . exact Or.inl e
            . simp only [e, ite_false] at hv'; exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl hv'))))
    . intro c hc hro
      simp only [Bool.or_eq_true] at hf
      rcases hf with hf | hf
      . exfalso
        rcases List.mem_append.mp hc with hc | hc
        . have := Poly.elems_some a l c hc
          cases hs : elemIdx a c with
          | none => simp [hs] at this
          | some t => rw [relOn_of_elem hs] at hro; exact Bool.false_ne_true hro
        . obtain ⟨_, t, ht, h0, hct⟩ := Poly.rels_from a l c hc
          simp only [Poly.relFree, List.all_eq_true, Bool.or_eq_true, decide_eq_true_eq,
            Bool.not_eq_true'] at hf
          rcases hf t ht with e | e
          . exact h0 e
          . rw [e c hct] at hro; exact Bool.false_ne_true hro
      . exact hf
  | .and p q, q', hq, rho, rho', h => by
    simp only [F.upd, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hq
    obtain ⟨p', hp, r', hr, rfl⟩ := hq
    simp only [F.holds, F.upd_iff a j v L hv p p' hp rho rho' h, F.upd_iff a j v L hv q r' hr rho rho' h]
  | .imp p q, q', hq, rho, rho', h => by
    simp only [F.upd, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hq
    obtain ⟨p', hp, r', hr, rfl⟩ := hq
    simp only [F.holds, F.upd_iff a j v L hv p p' hp rho rho' h, F.upd_iff a j v L hv q r' hr rho rho' h]
  | .tru x p q, q', hq, rho, rho', h => by
    simp only [F.upd, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hq
    obtain ⟨p', hp, r', hr, rfl⟩ := hq
    simp only [F.holds, F.upd_iff a j v L hv p p' hp rho rho' h, F.upd_iff a j v L hv q r' hr rho rho' h,
      h.v_eq]
  | .all k lo hi b, q', hq, rho, rho', h => by
    simp only [F.upd] at hq
    split at hq
    . rename_i hc
      simp only [Bool.and_eq_true] at hc
      obtain ⟨⟨⟨⟨hj, hvk⟩, hL⟩, hlo⟩, hhi⟩ := hc
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hq
      obtain ⟨b', hb, rfl⟩ := hq
      simp only [F.holds, Poly.eval_noElem h lo hlo, Poly.eval_noElem h hi hhi]
      refine forall_congr' fun w => imp_congr_right fun _ => imp_congr_right fun _ => ?_
      exact F.upd_iff a j v L hv b b' hb _ _ (h.set k w hj hvk hL)
    . exact absurd hq (by simp)
  | .any k lo hi b, q', hq, rho, rho', h => by
    simp only [F.upd] at hq
    split at hq
    . rename_i hc
      simp only [Bool.and_eq_true] at hc
      obtain ⟨⟨⟨⟨hj, hvk⟩, hL⟩, hlo⟩, hhi⟩ := hc
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at hq
      obtain ⟨b', hb, rfl⟩ := hq
      simp only [F.holds, Poly.eval_noElem h lo hlo, Poly.eval_noElem h hi hhi]
      refine exists_congr fun w => and_congr_right fun _ => and_congr_right fun _ => ?_
      exact F.upd_iff a j v L hv b b' hb _ _ (h.set k w hj hvk hL)
    . exact absurd hq (by simp)

theorem seta_at (rho : Env) (a : Nat) (l : List Word) (t : Int) :
    (rho.seta a l).at a t = if t < 0 then 0 else (l.getD t.toNat (Word.wrap 0)).val := by
  simp [Env.at, Env.read, Env.seta]

theorem seta_len (rho : Env) (a : Nat) (l : List Word) : (rho.seta a l).a a = l := by
  simp [Env.seta]

theorem seta_other (rho : Env) (a : Nat) (l : List Word) (b : Nat) (h : Ne b a) :
    (rho.seta a l).a b = rho.a b := by
  simp [Env.seta, h]

theorem store_ok (s : Env) (a : Nat) (j v : Poly) (n : Int) (x : Word)
    (hn : 0 <= n) (hl : n < (s.a a).length) (hj : j.eval s.vals = n) (hx : v.eval s.vals = x.val) :
    UpdOk a j v (Poly.var (lenAt a)) s (s.seta a ((s.a a).set n.toNat x)) where
  v_eq := rfl
  r_eq := rfl
  a_eq := seta_other s a _
  at_eq := fun t => by
    rw [seta_at, hj, hx]
    simp only [Env.at, Env.read, List.getD_eq_getElem?_getD, List.getElem?_set]
    by_cases ht : t < 0
    . simp [ht, show Ne t n by omega]
    . by_cases e : t = n
      . subst e; simp [ht, show t.toNat < (s.a a).length by omega]
      . simp [ht, e, show Ne n.toNat t.toNat by omega]
  len_eq := by rw [seta_len, List.length_set, Poly.eval_var, lenAt_vals]

theorem push_ok (s : Env) (a : Nat) (v : Poly) (x : Word)
    (hl : (s.a a).length < 9223372036854775807) (hx : v.eval s.vals = x.val) :
    UpdOk a (Poly.var (lenAt a)) v ((Poly.var (lenAt a)).add (Poly.const 1)) s (s.seta a (s.a a ++ [x])) where
  v_eq := rfl
  r_eq := rfl
  a_eq := seta_other s a _
  at_eq := fun t => by
    have hw : (Word.wrap (s.a a).length).val = (s.a a).length := Word.wrap_val (by omega) (by omega)
    rw [seta_at, Poly.eval_var, lenAt_vals, hw, hx]
    simp only [Env.at, Env.read, List.getD_eq_getElem?_getD, List.getElem?_append, List.getElem?_singleton]
    by_cases ht : t < 0
    . simp [ht, show Ne t (s.a a).length by omega]
    . by_cases e : t = (s.a a).length
      . subst e; simp [show Not (((s.a a).length : Int) < 0) by omega]
      . by_cases e2 : t.toNat < (s.a a).length
        . simp [ht, e, e2]
        . simp [ht, e, e2, show Ne (t.toNat - (s.a a).length) 0 by omega]
  len_eq := by
    rw [seta_len, Poly.eval_add, Poly.eval_var, Poly.eval_const, lenAt_vals, List.length_append,
      List.length_singleton]
    rw [Word.wrap_val (by omega) (by omega), Word.wrap_val (by omega) (by omega)]; omega

theorem pop_ok (s : Env) (a : Nat) (hl : (s.a a).length <= 9223372036854775807) (h1 : 1 <= (s.a a).length) :
    UpdOk a ((Poly.var (lenAt a)).add (Poly.const (-1))) (Poly.const 0)
      ((Poly.var (lenAt a)).add (Poly.const (-1))) s (s.seta a (s.a a).dropLast) where
  v_eq := rfl
  r_eq := rfl
  a_eq := seta_other s a _
  at_eq := fun t => by
    have hw : (Word.wrap (s.a a).length).val = (s.a a).length := Word.wrap_val (by omega) (by omega)
    rw [seta_at, Poly.eval_add, Poly.eval_var, Poly.eval_const, Poly.eval_const, lenAt_vals, hw]
    simp only [Env.at, Env.read, List.getD_eq_getElem?_getD, List.getElem?_dropLast]
    by_cases ht : t < 0
    . simp [ht, show Ne t ((s.a a).length + -1) by omega]
    . by_cases e : t = (s.a a).length + -1
      . subst e
        simp [show Not ((((s.a a).length : Int) + -1) < 0) by omega,
          show Not ((((s.a a).length : Int) + -1).toNat < (s.a a).length - 1) by omega, Word.wrap_zero]
      . by_cases e2 : t.toNat < (s.a a).length - 1
        . simp [ht, e, e2]
        . simp [ht, e, e2, List.getElem?_eq_none (show (s.a a).length <= t.toNat by omega)]
  len_eq := by
    rw [seta_len, Poly.eval_add, Poly.eval_var, Poly.eval_const, lenAt_vals, List.length_dropLast]
    rw [Word.wrap_val (by omega) (by omega), Word.wrap_val (by omega) (by omega)]; omega

theorem wp_sound (R : Nat) (T : Typing) : forall (p : Stmt) (Q : Post) (q : F) (os : List F),
    wp R p Q = some (q, os) -> p.typed T = true -> (∀ o ∈ os, forall rho, rho.typed T -> o.holds rho) ->
    forall f s, s.typed T -> q.holds s -> Q.holds R (p.run s f)
  | .skip, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    exact hq
  | .set x e, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq,
      Prod.mk.injEq] at h
    obtain ⟨q', hs, rfl, -⟩ := h
    exact setF_sound x e Q.next _ hs s hq
  | .seq a b, Q, q, os, h, hp, hos, f, s, hs, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨⟨qb, ob⟩, hb, ⟨qa, oa⟩, ha, h⟩ := h
    simp only [Prod.mk.injEq] at h; obtain ⟨rfl, rfl⟩ := h
    simp only [Stmt.typed, Bool.and_eq_true] at hp
    have iha := wp_sound R T a _ qa oa ha hp.1 (fun o ho => hos o (List.mem_append_left _ ho)) f s hs hq
    simp only [Stmt.run]
    cases hrun : a.run s f with
    | ok p =>
      obtain ⟨c, s'⟩ := p
      rw [hrun] at iha
      cases c with
      | next =>
        exact wp_sound R T b Q qb ob hb hp.2 (fun o ho => hos o (List.mem_append_right _ ho)) f s'
          (Stmt.run_typed T a hp.1 s f .next s' hs hrun) iha
      | brk => exact iha
      | cont => exact iha
      | ret v => exact iha
    | trap t => rw [hrun] at iha; exact iha
    | out => rw [hrun] at iha; exact iha
  | .ite c a b, Q, q, os, h, hp, hos, f, s, hs, hq => by
    cases c with
    | var x =>
      simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨⟨qa, oa⟩, ha, ⟨qb, ob⟩, hb, h⟩ := h
      simp only [Prod.mk.injEq] at h; obtain ⟨rfl, rfl⟩ := h
      simp only [Stmt.run, Ex.eval]
      simp only [F.holds] at hq
      simp only [Stmt.typed, Bool.and_eq_true] at hp
      cases ht : (s.v x).truth
      . exact wp_sound R T b Q qb ob hb hp.2 (fun o ho => hos o (List.mem_append_right _ ho)) f s hs (hq.2 ht)
      . exact wp_sound R T a Q qa oa ha hp.1 (fun o ho => hos o (List.mem_append_left _ ho)) f s hs (hq.1 ht)
    | _ => simp [wp] at h
  | .loop inv b, Q, q, os, h, hp, hos, f, s, hs, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨⟨qb, ob⟩, hb, h⟩ := h
    simp only [Prod.mk.injEq] at h; obtain ⟨rfl, rfl⟩ := h
    simp only [Stmt.typed] at hp
    have hinv : forall rho, rho.typed T -> inv.holds rho -> qb.holds rho := fun rho ht hi =>
      hos _ (List.mem_cons_self ..) rho ht hi
    have ihb := wp_sound R T b _ qb ob hb hp (fun o ho => hos o (List.mem_cons_of_mem _ ho))
    simp only [Stmt.run, Run.loop]
    induction f generalizing s with
    | zero => simp [Run.loop.go, Post.holds]
    | succ n ih =>
      have hb' := ihb n s hs (hinv s hs hq)
      simp only [Run.loop.go]
      revert hb'
      cases hrun : b.run s n with
      | ok p =>
        obtain ⟨c, s'⟩ := p
        have t' := Stmt.run_typed T b hp s n c s' hs hrun
        cases c with
        | next => exact fun h => ih s' t' h
        | cont => exact fun h => ih s' t' h
        | brk => exact id
        | ret v => exact id
      | trap t => exact id
      | out => exact id
  | .brk, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h; exact hq
  | .cont, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h; exact hq
  | .ret e, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq,
      Prod.mk.injEq] at h
    obtain ⟨l, hl, q', hs, rfl, -⟩ := h
    exact (F.subst_iff R l Q.ret q' hs s _ (Ex.poly_sound s e l hl hq.1)).mp hq.2
  | .assume g, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    simp only [Stmt.run]
    split
    . rename_i hg; exact hq hg
    . trivial
  | .check c, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    simp only [Stmt.run, holdsB_true c s hq.1]; exact hq.2
  | .store a i e, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨j, hj, v, hv, h⟩ := h
    split at h
    . rename_i hoff
      simp only [Option.bind_eq_some_iff, Option.some.injEq, Prod.mk.injEq] at h
      obtain ⟨q', hu, rfl, -⟩ := h
      simp only [F.holds, F.conj, Poly.eval_add, Poly.eval_scale, Poly.eval_const, Poly.eval_var,
        lenAt_vals] at hq
      obtain ⟨⟨⟨hi, he⟩, h0, h1, -⟩, hq⟩ := hq
      have ej := Ex.poly_sound s i j hj hi
      have ev := Ex.poly_sound s e v hv he
      have hle := Word.wrap_le (show (0 : Int) <= (s.a a).length by omega)
      simp only [Stmt.run, show (decide (0 <= (i.eval s).val) && decide ((i.eval s).val < (s.a a).length)) = true
        by simp only [Bool.and_eq_true, decide_eq_true_eq]; omega, cond]
      exact (F.upd_iff a j v _ hoff Q.next q' hu s _
        (store_ok s a j v (i.eval s).val (e.eval s) (by omega) (by omega) ej.symm ev.symm)).mp hq
    . exact absurd h (by simp)
  | .push a e, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff] at h
    obtain ⟨v, hv, h⟩ := h
    split at h
    . rename_i hoff
      simp only [Option.bind_eq_some_iff, Option.some.injEq, Prod.mk.injEq] at h
      obtain ⟨q', hu, rfl, -⟩ := h
      simp only [F.holds] at hq
      have ev := Ex.poly_sound s e v hv hq.1
      simp only [Stmt.run]
      by_cases hl : (s.a a).length < 9223372036854775807
      . simp only [show decide ((s.a a).length < 9223372036854775807) = true by simp [hl], cond]
        have h2 := hq.2
        simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_const, Poly.eval_var, lenAt_vals] at h2
        have hw : (Word.wrap (s.a a).length).val = (s.a a).length := Word.wrap_val (by omega) (by omega)
        rw [hw] at h2
        exact (F.upd_iff a _ v _ hoff Q.next q' hu s _ (push_ok s a v (e.eval s) hl ev.symm)).mp (h2 (by omega))
      . simp only [show decide ((s.a a).length < 9223372036854775807) = false by simp [hl], cond]
        trivial
    . exact absurd h (by simp)
  | .pop a, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq, Prod.mk.injEq] at h
    obtain ⟨q', hu, rfl, -⟩ := h
    simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const, Poly.eval_var, lenAt_vals] at hq
    simp only [Stmt.run]
    by_cases hl : (s.a a).length <= 9223372036854775807
    . simp only [show decide ((s.a a).length <= 9223372036854775807) = true by simp [hl], cond]
      have hw : (Word.wrap (s.a a).length).val = (s.a a).length := Word.wrap_val (by omega) (by omega)
      rw [hw] at hq
      by_cases h1 : 1 <= (s.a a).length
      . exact (F.upd_iff a _ _ _ (by simp [Poly.off, Poly.const]) Q.next q' hu s _ (pop_ok s a hl h1)).mp (hq.1 (by omega))
      . have e0 : s.a a = [] := List.eq_nil_of_length_eq_zero (by omega)
        show Q.next.holds (s.seta a (s.a a).dropLast)
        rw [e0, List.dropLast_nil, <- e0, Env.seta_self]
        exact hq.2 (by omega)
    . simp only [show decide ((s.a a).length <= 9223372036854775807) = false by simp [hl], cond]
      trivial
  | .trap, Q, q, os, h, _, _, f, s, _, hq => by
    simp only [wp, Option.some.injEq, Prod.mk.injEq] at h; obtain ⟨rfl, -⟩ := h
    exact absurd hq (F.ff_false s)

/-- Each premise of `hs` with `h` holds where `h` and each of `hs` does. -/
theorem addHyp_holds (rho : Env) : forall (h : F) (hs : List F), h.holds rho ->
    (∀ x ∈ hs, x.holds rho) -> ∀ x ∈ addHyp h hs, x.holds rho
  | .tt, _, _, hh => hh
  | .laws _ _, _, h, hh => fun x hx => by
    simp only [addHyp, List.mem_cons] at hx; rcases hx with rfl | hx; exact h; exact hh x hx
  | .and a b, hs, h, hh => addHyp_holds rho b _ h.2 (addHyp_holds rho a hs h.1 hh)
  | .atom _, _, h, hh => fun x hx => by
    simp only [addHyp, List.mem_cons] at hx; rcases hx with rfl | hx; exact h; exact hh x hx
  | .imp _ _, _, h, hh => fun x hx => by
    simp only [addHyp, List.mem_cons] at hx; rcases hx with rfl | hx; exact h; exact hh x hx
  | .tru _ _ _, _, h, hh => fun x hx => by
    simp only [addHyp, List.mem_cons] at hx; rcases hx with rfl | hx; exact h; exact hh x hx
  | .all _ _ _ _, _, h, hh => fun x hx => by
    simp only [addHyp, List.mem_cons] at hx; rcases hx with rfl | hx; exact h; exact hh x hx
  | .any _ _ _ _, _, h, hh => fun x hx => by
    simp only [addHyp, List.mem_cons] at hx; rcases hx with rfl | hx; exact h; exact hh x hx

theorem atomsOf_holds (rho : Env) : forall (hs : List F), (∀ x ∈ hs, x.holds rho) ->
    ∀ l ∈ atomsOf hs, 0 <= l.eval rho.vals
  | [], _ => fun _ h => absurd h List.not_mem_nil
  | h :: r, hh => by
    have ih := atomsOf_holds rho r (fun x hx => hh x (List.mem_cons_of_mem _ hx))
    cases h with
    | atom l =>
      intro x hx; simp only [atomsOf, List.mem_cons] at hx
      rcases hx with rfl | hx
      . exact hh (.atom x) (List.mem_cons_self ..)
      . exact ih x hx
    | _ => exact ih

theorem nthF_holds (rho : Env) : forall (hs : List F) (j : Nat), (∀ x ∈ hs, x.holds rho) -> (nthF hs j).holds rho
  | [], _, _ => trivial
  | h :: _, 0, hh => hh h (List.mem_cons_self ..)
  | _ :: r, j + 1, hh => nthF_holds rho r j (fun x hx => hh x (List.mem_cons_of_mem _ hx))

theorem frees (y : Nat) (v : Word) (rho : Env) (hs : List F) (h : hs.all (F.free y) = true)
    (hh : ∀ x ∈ hs, x.holds rho) : ∀ x ∈ hs, x.holds (rho.set y v) := fun x hx => by
  rw [F.free_iff y v x rho (List.all_eq_true.mp h x hx)]; exact hh x hx

theorem getAt_vals (rho : Env) (a y : Nat) (hy : y < wide) :
    rho.vals (getAt a y) = rho.at a (rho.v y).val := by
  have h1 : Not (getAt a y < atoms) := by simp only [getAt]; omega
  have h2 : (getAt a y - atoms) % 3 = 1 := by simp only [getAt]; omega
  have h3 : (getAt a y - atoms) / 3 / wide = a := by simp only [getAt, wide] at hy |-; omega
  have h4 : (getAt a y - atoms) / 3 % wide = y := by simp only [getAt, wide] at hy |-; omega
  simp only [Env.vals, h1, ite_false, h2, h3, h4]

/-- `a[y]` and `a[z]` hold one word where `y` and `z` do. -/
theorem word_getAt_congr (rho : Env) (a y z : Nat) (hy : y < wide) (hz : z < wide)
    (hv : rho.v y = rho.v z) : rho.word (getAt a y) = rho.word (getAt a z) := by
  have g1 : Not (getAt a y < atoms) := by simp only [getAt]; omega
  have g2 : (getAt a y - atoms) % 3 = 1 := by simp only [getAt]; omega
  have g3 : (getAt a y - atoms) / 3 / wide = a := by simp only [getAt, wide] at hy |-; omega
  have g4 : (getAt a y - atoms) / 3 % wide = y := by simp only [getAt, wide] at hy |-; omega
  have f1 : Not (getAt a z < atoms) := by simp only [getAt]; omega
  have f2 : (getAt a z - atoms) % 3 = 1 := by simp only [getAt]; omega
  have f3 : (getAt a z - atoms) / 3 / wide = a := by simp only [getAt, wide] at hz |-; omega
  have f4 : (getAt a z - atoms) / 3 % wide = z := by simp only [getAt, wide] at hz |-; omega
  simp only [Env.word, g1, g2, g3, g4, f1, f2, f3, f4, ite_false, hv]

theorem word_ren0 (env : Env) (k y d : Nat) (hk : k < atoms) (hy : y < atoms) (hw : y < wide)
    (he : env.v k = env.v y) : env.word (ren0 k y d) = env.word d := by
  unfold ren0
  by_cases hc : d = k
  . subst hc; simp [Env.word, hk, hy, he]
  . simp only [hc, ite_false]
    split
    . rename_i hd
      simp only [dep0, Bool.and_eq_true, decide_eq_true_eq] at hd
      obtain ⟨⟨h0, h1⟩, h2⟩ := hd
      have g1 : Not (getAt ((d - atoms) / 3 / wide) y < atoms) := by simp only [getAt]; omega
      have g2 : (getAt ((d - atoms) / 3 / wide) y - atoms) % 3 = 1 := by simp only [getAt]; omega
      have g3 : (getAt ((d - atoms) / 3 / wide) y - atoms) / 3 / wide = (d - atoms) / 3 / wide := by
        simp only [getAt, wide] at hw |-; omega
      have g4 : (getAt ((d - atoms) / 3 / wide) y - atoms) / 3 % wide = y := by
        simp only [getAt, wide] at hw |-; omega
      have hn : Not (d < atoms) := by omega
      simp only [Env.word, g1, hn, ite_false, g2, g3, g4, h1, h2, he]
    . rfl

theorem ren1_vals (env : Env) (k y c : Nat) (hk : k < atoms) (hy : y < atoms) (hw : y < wide)
    (he : env.v k = env.v y) : env.vals (ren1 k y c) = env.vals c := by
  unfold ren1
  split
  . rename_i hr
    split
    . rename_i hs
      rw [relAt_vals env _ _ _ hs.1 hs.2, word_ren0 env k y _ hk hy hw he, word_ren0 env k y _ hk hy hw he]
      simp only [isRel, Bool.and_eq_true, decide_eq_true_eq] at hr
      obtain ⟨⟨h0, h1⟩, h2⟩ := hr
      have hn : Not (c < atoms) := by omega
      simp only [Env.vals, hn, ite_false, h1, h2]
      simp
    . rfl
  unfold ren0
  by_cases hc : c = k
  . subst hc; simp [Env.vals, hk, hy, he]
  . simp only [hc, ite_false]
    split
    . rename_i hd
      simp only [dep0, Bool.and_eq_true, decide_eq_true_eq] at hd
      obtain ⟨⟨h0, h1⟩, h2⟩ := hd
      rw [getAt_vals env _ y hw]
      have hn : Not (c < atoms) := by omega
      simp only [Env.vals, hn, ite_false, h1, h2, he]
    . rfl

theorem Mono.eval_ren (env : Env) (k y : Nat) (hk : k < atoms) (hy : y < atoms) (hw : y < wide)
    (he : env.v k = env.v y) : forall (m : Mono), (Mono.ren k y m).eval env.vals = m.eval env.vals
  | [] => rfl
  | c :: r => by
    simp only [Mono.ren, List.foldr] at |-
    rw [Mono.eval_ins, ren1_vals env k y c hk hy hw he]
    simp only [Mono.eval]
    rw [<- Mono.eval_ren env k y hk hy hw he r]; rfl

theorem Poly.eval_ren (env : Env) (k y : Nat) (hk : k < atoms) (hy : y < atoms) (hw : y < wide)
    (he : env.v k = env.v y) (p : Poly) : (p.ren k y).eval env.vals = p.eval env.vals := by
  have h : forall (ts : List (Prod Mono Int)),
      tsum env.vals (ts.foldr (fun t acc => addT (Mono.ren k y t.1, t.2) acc) []) = tsum env.vals ts := by
    intro ts
    induction ts with
    | nil => rfl
    | cons t r ih => simp only [List.foldr, tsum_addT, tsum, ih, Mono.eval_ren env k y hk hy hw he]
  simp only [Poly.eval, Poly.ren, h]

theorem F.ren_iff (k y : Nat) (hk : k < atoms) (hy : y < atoms) (hw : y < wide) :
    forall (f f' : F), f.ren k y = some f' -> forall (env : Env), env.v k = env.v y -> (f'.holds env <-> f.holds env)
  | .tt, f', h, _, _ => by simp only [F.ren, Option.some.injEq] at h; subst h; exact Iff.rfl
  | .laws o t, f', h, _, _ => by simp only [F.ren, Option.some.injEq] at h; subst h; exact Iff.rfl
  | .atom l, f', h, env, he => by
    simp only [F.ren, Option.some.injEq] at h; subst h
    simp only [F.holds, Poly.eval_ren env k y hk hy hw he]
  | .and a b, f', h, env, he => by
    simp only [F.ren, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    simp only [F.holds, F.ren_iff k y hk hy hw a a' ha env he, F.ren_iff k y hk hy hw b b' hb env he]
  | .imp a b, f', h, env, he => by
    simp only [F.ren, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨a', ha, b', hb, rfl⟩ := h
    simp only [F.holds, F.ren_iff k y hk hy hw a a' ha env he, F.ren_iff k y hk hy hw b b' hb env he]
  | .tru x a b, f', h, env, he => by
    simp only [F.ren] at h
    split at h
    . exact absurd h (by simp)
    . simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨a', ha, b', hb, rfl⟩ := h
      simp only [F.holds, F.ren_iff k y hk hy hw a a' ha env he, F.ren_iff k y hk hy hw b b' hb env he]
  | .all j lo hi b, f', h, env, he => by
    simp only [F.ren] at h
    split at h
    . exact absurd h (by simp)
    . rename_i hj
      simp only [Bool.or_eq_true, not_or, Bool.not_eq_true] at hj
      have hjk : Ne k j := fun e => by subst e; simp [Nat.beq_refl] at hj
      have hjy : Ne y j := fun e => by subst e; simp [Nat.beq_refl] at hj
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      simp only [F.holds, Poly.eval_ren env k y hk hy hw he]
      refine forall_congr' fun w => imp_congr_right fun _ => imp_congr_right fun _ => ?_
      exact F.ren_iff k y hk hy hw b b' hb (env.set j w) (by rw [set_other env j k w hjk, set_other env j y w hjy]; exact he)
  | .any j lo hi b, f', h, env, he => by
    simp only [F.ren] at h
    split at h
    . exact absurd h (by simp)
    . rename_i hj
      simp only [Bool.or_eq_true, not_or, Bool.not_eq_true] at hj
      have hjk : Ne k j := fun e => by subst e; simp [Nat.beq_refl] at hj
      have hjy : Ne y j := fun e => by subst e; simp [Nat.beq_refl] at hj
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨b', hb, rfl⟩ := h
      simp only [F.holds, Poly.eval_ren env k y hk hy hw he]
      refine exists_congr fun w => and_congr_right fun _ => and_congr_right fun _ => ?_
      exact F.ren_iff k y hk hy hw b b' hb (env.set j w) (by rw [set_other env j k w hjk, set_other env j y w hjy]; exact he)

theorem F.inst_cond {k y : Nat} {b b' : F} (h : b.inst k y = some b') : y < atoms := by
  unfold F.inst at h
  split at h
  . rename_i hc; simp only [Bool.and_eq_true, decide_eq_true_eq] at hc; exact hc.1.1.2
  . exact absurd h (by simp)

/-- A binder's body at local `y` is the instance `inst` makes. -/
theorem F.inst_iff (k y : Nat) (b b' : F) (h : b.inst k y = some b') (rho : Env) :
    b'.holds rho <-> b.holds (rho.set k (rho.v y)) := by
  unfold F.inst at h
  split at h
  . rename_i hc
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
    obtain ⟨⟨⟨hk, hy⟩, hw⟩, hyk⟩ := hc
    have hne := ne_of_beq hyk
    split at h
    . rename_i b'' hr
      split at h
      . rename_i hf
        simp only [Option.some.injEq] at h; subst h
        rw [<- F.free_iff k (rho.v y) b'' rho hf]
        exact F.ren_iff k y hk hy hw b b'' hr (rho.set k (rho.v y))
          (by rw [set_same, set_other rho k y _ hne])
      . exact absurd h (by simp)
    . exact absurd h (by simp)
  . exact absurd h (by simp)

theorem geq_eval (rho : Env) (y : Nat) (lo : Poly) (hy : y < atoms) :
    (geq y lo).eval rho.vals = (rho.v y).val - lo.eval rho.vals := by
  simp only [geq, Poly.eval_add, Poly.eval_scale, Poly.eval_var, Env.vals, hy, ite_true]; omega

theorem below_eval (rho : Env) (y : Nat) (hi : Poly) (hy : y < atoms) :
    (below y hi).eval rho.vals = hi.eval rho.vals - 1 - (rho.v y).val := by
  simp only [below, Poly.eval_add, Poly.eval_scale, Poly.eval_var, Poly.eval_const, Env.vals, hy, ite_true]; omega

theorem litAt_vals (rho : Env) (a n : Nat) (hn : n < wide) : rho.vals (litAt a n) = rho.read a n := by
  have h1 : Not (litAt a n < atoms) := by simp only [litAt]; omega
  have h2 : (litAt a n - atoms) % 3 = 2 := by simp only [litAt]; omega
  have h3 : (litAt a n - atoms) / 3 / wide = a := by simp only [litAt, wide] at hn |-; omega
  have h4 : (litAt a n - atoms) / 3 % wide = n := by simp only [litAt, wide] at hn |-; omega
  simp only [Env.vals, h1, ite_false, h2, h3, h4]

theorem eqP_eval (rho : Env) (y n : Nat) (hy : y < atoms) :
    (eqP y n).eval rho.vals = (rho.v y).val - n := by
  simp only [eqP, Poly.eval_add, Poly.eval_var, Poly.eval_const, Env.vals, hy, ite_true]; omega

theorem Typing.laws_holds (T : Typing) (c : Nat) (rho : Env) (hl : rho.lawful T)
    (hr : isRel c = true) : ∀ a ∈ T.laws c, 0 <= a.eval rho.vals := by
  have hc := relAt_parts c hr
  have hx : relX c < span := by simp only [relX]; exact Nat.mod_lt _ (by simp [span])
  have hy : relY c < span := by simp only [relY]; exact Nat.mod_lt _ (by simp [span])
  have vc : rho.vals c = (Word.ofBool (rho.r (relK c) (rho.word (relX c)) (rho.word (relY c)))).val := by
    have := relAt_vals rho (relK c) (relX c) (relY c) hx hy; rw [hc] at this; exact this
  intro a ha
  simp only [Typing.laws, List.mem_append, List.mem_map, List.mem_filter] at ha
  rcases ha with ha | ⟨p, ⟨hp, hk⟩, rfl⟩
  . split at ha
    . rename_i ho
      simp only [List.mem_singleton] at ha; subst ha
      have hasym := hl.1 (relK c) (List.contains_iff_mem.mp ho) (rho.word (relX c)) (rho.word (relY c))
      simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_var, Poly.eval_const]
      rw [vc, relAt_vals rho _ _ _ hy hx]
      cases h1 : rho.r (relK c) (rho.word (relX c)) (rho.word (relY c))
      . cases rho.r (relK c) (rho.word (relY c)) (rho.word (relX c)) <;> simp [Word.ofBool_val]
      . rw [hasym h1]; simp [Word.ofBool_val]
    . simp at ha
  . have hk : p.1 = relK c := Nat.eq_of_beq_eq_true hk
    have heq := hl.2 p hp (rho.word (relX c)) (rho.word (relY c))
    rw [hk] at heq
    simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_var]
    rw [vc, relAt_vals rho _ _ _ hx hy, heq]
    cases rho.r p.2.1 (rho.word (relX c)) (rho.word (relY c)) <;>
      cases rho.r p.2.1 (rho.word (relY c)) (rho.word (relX c)) <;>
      cases rho.r p.2.2 (rho.word (relX c)) (rho.word (relY c)) <;>
      simp [Word.ofBool_val]

/-- What `Pf.check` accepts holds wherever its premises do. -/
theorem Pf.check_sound : forall (p : Pf) (hs : List F) (g : F), p.check hs g = true ->
    forall rho : Env, (∀ x ∈ hs, x.holds rho) -> g.holds rho
  | .law j c p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true] at h
    obtain ⟨hr, h⟩ := h
    have hn := nthF_holds rho hs j hh
    split at h
    . rename_i o t he
      rw [he] at hn
      apply Pf.check_sound p _ g h rho
      intro x hx
      cases List.mem_append.mp hx with
      | inl hx =>
        obtain ⟨l, hl, rfl⟩ := List.mem_map.mp hx
        exact Typing.laws_holds ⟨[], [], o, t⟩ c rho hn hr l hl
      | inr hx => exact hh x hx
    . simp at h
  | .arith c, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.false_eq_true] at h
    exact PCert.check_sound _ _ c h rho.vals (atomsOf_holds rho hs hh)
  | .scale k c, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.and_eq_true, decide_eq_true_eq, Bool.false_eq_true] at h
    rename_i l
    have := PCert.check_sound _ _ c h.2 rho.vals (atomsOf_holds rho hs hh)
    simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const] at this |-
    apply Classical.byContradiction; intro hn
    have := Int.mul_le_mul_of_nonneg_left (show l.eval rho.vals <= -1 by omega) (show (0 : Int) <= k by omega)
    omega
  | .tt, hs, g, h, rho, hh => by cases g <;> simp only [Pf.check, Bool.false_eq_true] at h; trivial
  | .void c, hs, g, h, rho, hh => by
    have := PCert.check_sound _ _ c (by cases g <;> exact h) rho.vals (atomsOf_holds rho hs hh)
    simp [Poly.eval, Poly.const, tsum] at this
  | .andI p q, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.and_eq_true, Bool.false_eq_true] at h
    exact ⟨Pf.check_sound p hs _ h.1 rho hh, Pf.check_sound q hs _ h.2 rho hh⟩
  | .impI p, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.false_eq_true] at h
    exact fun ha => Pf.check_sound p _ _ h rho (addHyp_holds rho _ hs ha hh)
  | .allI y p, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.and_eq_true, Bool.false_eq_true] at h
    rename_i k lo hi b
    obtain ⟨hf, h⟩ := h
    simp only [fresh, Bool.and_eq_true, decide_eq_true_eq] at hf
    obtain ⟨⟨hy, hfs⟩, hfg⟩ := hf
    split at h
    . rename_i b' hi'
      intro w h1 h2
      have hfg' := hfg
      simp only [F.free, Bool.and_eq_true] at hfg'
      obtain ⟨⟨⟨hky, hlo⟩, hhi⟩, hb⟩ := hfg'
      let r := rho.set y w
      have hb' := Pf.check_sound p _ b' h r (by
        intro x hx
        simp only [List.mem_cons] at hx
        rcases hx with rfl | rfl | hx
        . simp only [F.holds, geq_eval r y lo hy, set_same, r, Poly.eval_set_free rho y w lo hlo]; omega
        . simp only [F.holds, below_eval r y hi hy, set_same, r, Poly.eval_set_free rho y w hi hhi]; omega
        . exact frees y w rho hs hfs hh x hx)
      rw [F.inst_iff k y b b' hi' r] at hb'
      simp only [r, set_same] at hb'
      rw [Env.set_comm rho w w (Ne.symm (ne_of_beq hky))] at hb'
      exact (F.free_iff y w b (rho.set k w) hb).mp hb'
    . exact absurd h (by simp)
  | .snoc y p, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.and_eq_true, Bool.false_eq_true] at h
    rename_i k lo hi b
    obtain ⟨⟨hd1, hd2⟩, h⟩ := h
    split at h
    . rename_i b' hi'
      have hy := F.inst_cond hi'
      have hq := Pf.check_sound p hs _ h rho hh
      simp only [F.holds, Poly.eval_add, Poly.eval_const] at hq
      have e1 := Poly.nonneg_eval rho.vals _ hd1
      have e2 := Poly.nonneg_eval rho.vals _ hd2
      rw [Poly.eval_scale, below_eval rho y hi hy] at e2
      rw [below_eval rho y hi hy] at e1
      intro w h1 h2
      by_cases hw : w.val < hi.eval rho.vals + -1
      . exact hq.1 w h1 hw
      . have hwv : w = rho.v y := Word.ext' (by omega)
        subst hwv
        have := hq.2 (by rw [geq_eval rho y lo hy]; omega)
        exact (F.inst_iff k y b b' hi' rho).mp this
    . exact absurd h (by simp)
  | .anyI y p, hs, g, h, rho, hh => by
    cases g <;> simp only [Pf.check, Bool.false_eq_true] at h
    rename_i k lo hi b
    split at h
    . rename_i b' hi'
      have hy := F.inst_cond hi'
      have hq := Pf.check_sound p hs _ h rho hh
      simp only [F.holds, geq_eval rho y lo hy, below_eval rho y hi hy] at hq
      exact ⟨rho.v y, by omega, by omega, (F.inst_iff k y b b' hi' rho).mp hq.2.2⟩
    . exact absurd h (by simp)
  | .allE j y p, hs, g, h, rho, hh => by
    simp only [Pf.check] at h
    split at h
    . rename_i k lo hi b hn
      split at h
      . rename_i b' hi'
        have hy := F.inst_cond hi'
        have ha := nthF_holds rho hs j hh
        rw [hn] at ha
        apply Pf.check_sound p _ g h rho
        intro x hx
        simp only [List.mem_cons] at hx
        rcases hx with rfl | hx
        . intro h1 h2
          simp only [F.holds, geq_eval rho y lo hy, below_eval rho y hi hy] at h1 h2
          exact (F.inst_iff k y b b' hi' rho).mpr (ha (rho.v y) (by omega) (by omega))
        . exact hh x hx
      . exact absurd h (by simp)
    . exact absurd h (by simp)
  | .anyE j y p, hs, g, h, rho, hh => by
    simp only [Pf.check] at h
    split at h
    . rename_i k lo hi b hn
      simp only [Bool.and_eq_true] at h
      obtain ⟨hf, h⟩ := h
      simp only [fresh, Bool.and_eq_true, decide_eq_true_eq] at hf
      obtain ⟨⟨hy, hfs⟩, hfg⟩ := hf
      split at h
      . rename_i b' hi'
        have ha := nthF_holds rho hs j hh
        rw [hn] at ha
        have hfa : (nthF hs j).free y = true := by
          have : nthF hs j ∈ hs \/ nthF hs j = .tt := by
            clear ha hn h hi'
            induction hs generalizing j with
            | nil => exact Or.inr rfl
            | cons x r ih =>
              cases j with
              | zero => exact Or.inl (List.mem_cons_self ..)
              | succ j =>
                rcases ih j (fun x hx => hh x (List.mem_cons_of_mem _ hx))
                  (by simp only [List.all_cons, Bool.and_eq_true] at hfs; exact hfs.2) with m | m
                . exact Or.inl (List.mem_cons_of_mem _ m)
                . exact Or.inr m
          rcases this with m | m
          . exact List.all_eq_true.mp hfs _ m
          . rw [m]; rfl
        rw [hn] at hfa
        simp only [F.free, Bool.and_eq_true] at hfa
        obtain ⟨⟨⟨hky, hlo⟩, hhi⟩, hb⟩ := hfa
        obtain ⟨w, h1, h2, h3⟩ := ha
        let r := rho.set y w
        have hg := Pf.check_sound p _ g h r (by
          intro x hx
          simp only [List.mem_cons] at hx
          rcases hx with rfl | rfl | hx
          . simp only [F.holds, geq_eval r y lo hy, set_same, r, Poly.eval_set_free rho y w lo hlo]; omega
          . simp only [F.holds, below_eval r y hi hy, set_same, r, Poly.eval_set_free rho y w hi hhi]; omega
          . apply addHyp_holds r b' hs _ (frees y w rho hs hfs hh) x hx
            rw [F.inst_iff k y b b' hi' r]
            simp only [r, set_same]
            rw [Env.set_comm rho w w (Ne.symm (ne_of_beq hky))]
            exact (F.free_iff y w b (rho.set k w) hb).mpr h3)
        exact (F.free_iff y w g rho hfg).mp hg
      . exact absurd h (by simp)
    . exact absurd h (by simp)
  | .impE j p q, hs, g, h, rho, hh => by
    simp only [Pf.check] at h
    split at h
    . rename_i a b hn
      simp only [Bool.and_eq_true] at h
      have ha := nthF_holds rho hs j hh
      rw [hn] at ha
      have hb := ha (Pf.check_sound p hs a h.1 rho hh)
      exact Pf.check_sound q _ g h.2 rho (addHyp_holds rho b hs hb hh)
    . exact absurd h (by simp)
  | .relb c p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true] at h
    obtain ⟨hr, h⟩ := h
    simp only [isRel, Bool.and_eq_true, decide_eq_true_eq] at hr
    obtain ⟨⟨h1, h2⟩, h3⟩ := hr
    have hv : rho.vals c = (Word.ofBool (rho.r (relK c) (rho.word (relX c)) (rho.word (relY c)))).val := by
      simp only [Env.vals, show ¬ c < atoms by omega, ite_false, h2, h3, ite_true]; rfl
    have hb := Word.ofBool_range (rho.r (relK c) (rho.word (relX c)) (rho.word (relY c)))
    exact Pf.check_sound p _ g h rho (by
      intro x hx
      simp only [List.mem_cons] at hx
      rcases hx with rfl | rfl | hx
      . simp only [F.holds, Poly.eval_var, hv]; omega
      . simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const, Poly.eval_var, hv]; omega
      . exact hh x hx)
  | .cases l p q, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true] at h
    by_cases hl : 0 <= l.eval rho.vals
    . exact Pf.check_sound p _ g h.1 rho (by
        intro x hx
        rcases List.mem_cons.mp hx with rfl | hx
        . exact hl
        . exact hh x hx)
    . exact Pf.check_sound q _ g h.2 rho (by
        intro x hx
        rcases List.mem_cons.mp hx with rfl | hx
        . simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_const]; omega
        . exact hh x hx)
  | .pick y n p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨hf, hn⟩, h⟩ := h
    simp only [fresh, Bool.and_eq_true, decide_eq_true_eq] at hf
    obtain ⟨⟨hy, hfs⟩, hfg⟩ := hf
    have hw : (Word.wrap n).val = n := Word.wrap_val (by omega) (by simp only [wide] at hn; omega)
    let r := rho.set y (Word.wrap n)
    have hg := Pf.check_sound p _ g h r (by
      intro x hx
      simp only [List.mem_cons] at hx
      rcases hx with rfl | rfl | hx
      . simp only [F.holds, eqP_eval r y n hy, r, set_same, hw]; omega
      . simp only [F.holds, Poly.eval_scale, eqP_eval r y n hy, r, set_same, hw]; omega
      . exact frees y _ rho hs hfs hh x hx)
    exact (F.free_iff y _ g rho hfg).mp hg
  | .letP y l c d p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true] at h
    obtain ⟨⟨⟨⟨hf, hl⟩, hc⟩, hd⟩, h⟩ := h
    simp only [fresh, Bool.and_eq_true, decide_eq_true_eq] at hf
    obtain ⟨⟨hy, hfs⟩, hfg⟩ := hf
    have e1 := PCert.check_sound _ _ c hc rho.vals (atomsOf_holds rho hs hh)
    have e2 := PCert.check_sound _ _ d hd rho.vals (atomsOf_holds rho hs hh)
    simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_const] at e1 e2
    have hw : (Word.wrap (l.eval rho.vals)).val = l.eval rho.vals := Word.wrap_val (by omega) (by omega)
    let r := rho.set y (Word.wrap (l.eval rho.vals))
    have hlr : l.eval r.vals = l.eval rho.vals := Poly.eval_set_free rho y _ l hl
    have hyr : r.vals y = l.eval rho.vals := by
      simp only [r, vals_set_same rho y _ hy, hw]
    have hg := Pf.check_sound p _ g h r (by
      intro x hx
      simp only [List.mem_cons] at hx
      rcases hx with rfl | rfl | hx
      . simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_var, hyr, hlr]; omega
      . simp only [F.holds, Poly.eval_add, Poly.eval_scale, Poly.eval_var, hyr, hlr]; omega
      . exact frees y _ rho hs hfs hh x hx)
    exact (F.free_iff y _ g rho hfg).mp hg
  | .same a y n c d p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨⟨⟨⟨hy, hw⟩, hn⟩, hc⟩, hd⟩, h⟩ := h
    have e1 := PCert.check_sound _ _ c hc rho.vals (atomsOf_holds rho hs hh)
    have e2 := PCert.check_sound _ _ d hd rho.vals (atomsOf_holds rho hs hh)
    rw [eqP_eval rho y n hy] at e1
    rw [Poly.eval_scale, eqP_eval rho y n hy] at e2
    have hv : (rho.v y).val.toNat = n := by omega
    have hr : (eqR a y n).eval rho.vals = 0 := by
      simp only [eqR, Poly.eval_add, Poly.eval_scale, Poly.eval_var, getAt_vals rho a y hw, Env.at,
        show Not ((rho.v y).val < 0) by omega, ite_false,
        litAt_vals rho a n hn, hv]; omega
    apply Pf.check_sound p _ g h rho
    intro x hx
    simp only [List.mem_cons] at hx
    rcases hx with rfl | rfl | hx
    . simp only [F.holds, hr]; omega
    . simp only [F.holds, Poly.eval_scale, hr]; omega
    . exact hh x hx
  | .cong k a y z w el left c d p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨⟨⟨⟨⟨⟨⟨hy, hz⟩, hel⟩, hx1⟩, hx2⟩, hw⟩, hc⟩, hd⟩, h⟩ := h
    have e1 := PCert.check_sound _ _ c hc rho.vals (atomsOf_holds rho hs hh)
    have e2 := PCert.check_sound _ _ d hd rho.vals (atomsOf_holds rho hs hh)
    simp only [eqL, Poly.eval_scale, Poly.eval_add, Poly.eval_var] at e1 e2
    have hv : rho.v y = rho.v z := by
      apply Word.ext'
      simp only [Env.vals, hy, hz, ite_true] at e1 e2; omega
    have hwd : rho.word (wordOf a y el) = rho.word (wordOf a z el) := by
      cases el
      . simp only [wordOf, Bool.false_eq_true, ite_false, Env.word, hy, hz, ite_true, hv]
      . simp only [Bool.not_true, Bool.false_or, Bool.and_eq_true, decide_eq_true_eq] at hel
        simp only [wordOf, ite_true] at hx1 hx2 |-
        exact word_getAt_congr rho a y z hel.1 hel.2 hv
    have hr : (eqC k a y z w el left).eval rho.vals = 0 := by
      cases left
      . simp only [eqC, relSide, Bool.false_eq_true, ite_false, Poly.eval_add, Poly.eval_scale,
          Poly.eval_var, relAt_vals rho k w _ hw hx1, relAt_vals rho k w _ hw hx2, hwd]; omega
      . simp only [eqC, relSide, ite_true, Poly.eval_add, Poly.eval_scale,
          Poly.eval_var, relAt_vals rho k _ w hx1 hw, relAt_vals rho k _ w hx2 hw, hwd]; omega
    apply Pf.check_sound p _ g h rho
    intro x hx
    simp only [List.mem_cons] at hx
    rcases hx with rfl | rfl | hx
    . simp only [F.holds, hr]; omega
    . simp only [F.holds, Poly.eval_scale, hr]; omega
    . exact hh x hx
  | .congv k x x' w left c d p, hs, g, h, rho, hh => by
    simp only [Pf.check, Bool.and_eq_true, decide_eq_true_eq] at h
    obtain ⟨⟨⟨⟨⟨⟨⟨hx, hx'⟩, h1⟩, h2⟩, hw⟩, hc⟩, hd⟩, h⟩ := h
    have e1 := PCert.check_sound _ _ c hc rho.vals (atomsOf_holds rho hs hh)
    have e2 := PCert.check_sound _ _ d hd rho.vals (atomsOf_holds rho hs hh)
    simp only [eqL, Poly.eval_scale, Poly.eval_add, Poly.eval_var] at e1 e2
    have hwd : rho.word x = rho.word x' := by
      apply Word.ext'
      rw [← vals_word rho x hx, ← vals_word rho x' hx']; omega
    have hr : (eqV k x x' w left).eval rho.vals = 0 := by
      cases left
      . simp only [eqV, relSide, Bool.false_eq_true, ite_false, Poly.eval_add, Poly.eval_scale,
          Poly.eval_var, relAt_vals rho k w _ hw h1, relAt_vals rho k w _ hw h2, hwd]; omega
      . simp only [eqV, relSide, ite_true, Poly.eval_add, Poly.eval_scale,
          Poly.eval_var, relAt_vals rho k _ w h1 hw, relAt_vals rho k _ w h2 hw, hwd]; omega
    apply Pf.check_sound p _ g h rho
    intro x hx
    simp only [List.mem_cons] at hx
    rcases hx with rfl | rfl | hx
    . simp only [F.holds, hr]; omega
    . simp only [F.holds, Poly.eval_scale, hr]; omega
    . exact hh x hx

/-- The goal holds wherever each premise does. -/
def Closes (hs : List F) (g : F) : Prop := forall rho : Env, (∀ x ∈ hs, x.holds rho) -> g.holds rho

theorem F.goals_sound : forall (q : F) (hs : List F) (gs : List (Prod (List F) F)),
    q.goals hs = some gs -> (∀ g ∈ gs, Closes g.1 g.2) ->
    forall rho : Env, (∀ x ∈ hs, x.holds rho) -> q.holds rho
  | .tt, _, _, _, _, _, _ => trivial
  | .laws _ _, _, _, h, _, _, _ => by simp [F.goals] at h
  | .atom l, hs, gs, h, hv, rho, hh => by
    simp only [F.goals, Option.some.injEq] at h; subst h
    exact hv _ (List.mem_singleton_self _) rho hh
  | .and a b, hs, gs, h, hv, rho, hh => by
    simp only [F.goals, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨ga, ha, gb, hb, rfl⟩ := h
    exact ⟨F.goals_sound a hs ga ha (fun g hg => hv g (List.mem_append_left _ hg)) rho hh,
      F.goals_sound b hs gb hb (fun g hg => hv g (List.mem_append_right _ hg)) rho hh⟩
  | .imp l b, hs, gs, h, hv, rho, hh => fun hl =>
    F.goals_sound b (addHyp l hs) gs h hv rho (addHyp_holds rho l hs hl hh)
  | .tru x a b, hs, gs, h, hv, rho, hh => by
    simp only [F.goals] at h
    split at h
    · rename_i hx
      simp only [Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
      obtain ⟨g1, h1, g2, h2, g3, h3, rfl⟩ := h
      have hval : rho.vals x = (rho.v x).val := by simp [Env.vals, hx]
      have hev : forall l : Poly, (F.atom l).holds rho = (0 <= l.eval rho.vals) := fun _ => rfl
      refine ⟨fun ht => ?_, fun hf => ?_⟩
      · simp only [Word.truth, Bool.not_eq_true', decide_eq_false_iff_not] at ht
        rcases Int.lt_or_lt_of_ne ht with hn | hp
        · refine F.goals_sound a _ g2 h2 (fun g hg => hv g (by simp [hg])) rho
            (addHyp_holds rho _ hs ?_ hh)
          rw [hev]; simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_var, Poly.eval_const, hval]; omega
        · refine F.goals_sound a _ g1 h1 (fun g hg => hv g (by simp [hg])) rho
            (addHyp_holds rho _ hs ?_ hh)
          rw [hev]; simp only [Poly.eval_add, Poly.eval_var, Poly.eval_const, hval]; omega
      · simp only [Word.truth, Bool.not_eq_false', decide_eq_true_eq] at hf
        refine F.goals_sound b _ g3 h3 (fun g hg => hv g (by simp [hg])) rho
          (addHyp_holds rho _ _ ?_ (addHyp_holds rho _ hs ?_ hh))
        · rw [hev]; simp only [Poly.eval_scale, Poly.eval_var, hval]; omega
        · rw [hev]; simp only [Poly.eval_var, hval]; omega
    · simp at h
  | .all k lo hi b, hs, gs, h, hv, rho, hh => by
    simp only [F.goals] at h
    split at h
    · rename_i hc
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hc
      obtain ⟨⟨⟨hk, hlo⟩, hhi⟩, -⟩ := hc
      intro w hw1 hw2
      have hs' : ∀ x ∈ hs.filter (F.keeps k), x.holds (rho.set k w) := fun x hx => by
        rw [List.mem_filter] at hx
        exact (F.keeps_iff k w x rho hx.2).2 (hh x hx.1)
      have hev : forall l : Poly, (F.atom l).holds (rho.set k w) = (0 <= l.eval (rho.set k w).vals) :=
        fun _ => rfl
      refine F.goals_sound b _ gs h hv (rho.set k w)
        (addHyp_holds _ _ _ ?_ (addHyp_holds _ _ _ ?_ hs'))
      · rw [hev]; simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_var, Poly.eval_const,
          vals_set_same rho k w hk, Poly.eval_set_free rho k w hi hhi]; omega
      · rw [hev]; simp only [Poly.eval_add, Poly.eval_scale, Poly.eval_var,
          vals_set_same rho k w hk, Poly.eval_set_free rho k w lo hlo]; omega
    · simp only [Option.some.injEq] at h; subst h
      exact hv _ (List.mem_singleton_self _) rho hh
  | .any k lo hi b, hs, gs, h, hv, rho, hh => by
    simp only [F.goals, Option.some.injEq] at h; subst h
    exact hv _ (List.mem_singleton_self _) rho hh

theorem goalsAll_sound : forall (os : List F) (gs : List (Prod (List F) F)),
    goalsAll os = some gs -> (∀ g ∈ gs, Closes g.1 g.2) -> ∀ o ∈ os, forall rho, o.holds rho
  | [], _, _, _, _, ho, _ => absurd ho (List.not_mem_nil)
  | o :: r, gs, h, hv, x, hx, rho => by
    simp only [goalsAll, Option.bind_eq_bind, Option.bind_eq_some_iff, Option.some.injEq] at h
    obtain ⟨g1, h1, g2, h2, rfl⟩ := h
    cases hx with
    | head =>
      exact F.goals_sound o [] g1 h1 (fun g hg => hv g (List.mem_append_left _ hg)) rho
        (fun _ h => absurd h List.not_mem_nil)
    | tail _ hx => exact goalsAll_sound r g2 h2 (fun g hg => hv g (List.mem_append_right _ hg)) x hx rho

theorem pfsOk_sound : forall (gs : List (Prod (List F) F)) (cs : List Pf),
    pfsOk gs cs = true -> ∀ g ∈ gs, Closes g.1 g.2
  | [], [], _, _, hg => absurd hg (List.not_mem_nil)
  | (hs, g) :: r, c :: cs, h, x, hx => by
    simp only [pfsOk, Bool.and_eq_true] at h
    cases hx with
    | head => exact Pf.check_sound c hs g h.1
    | tail _ hx => exact pfsOk_sound r cs h.2 x hx
  | [], _ :: _, h, _, _ => by simp [pfsOk] at h
  | _ :: _, [], h, _, _ => by simp [pfsOk] at h

theorem winFacts_holds (rho : Env) (c : Nat) (w : Int × Int) (h : w.1 <= rho.vals c /\ rho.vals c < w.2) :
    ∀ a ∈ winFacts c w, 0 <= a.eval rho.vals := by
  intro a ha
  simp only [winFacts, List.mem_cons, List.not_mem_nil, or_false] at ha
  cases ha with
  | inl e => subst e; simp only [Poly.eval_add, Poly.eval_var, Poly.eval_const]; omega
  | inr e => subst e; simp only [Poly.eval_add, Poly.eval_var, Poly.eval_const, Poly.eval_scale]; omega

theorem Typing.facts_holds (T : Typing) (cs : List Nat) (rho : Env) (ht : rho.typed T) :
    (T.facts cs).holds rho := by
  unfold Typing.facts
  refine ⟨ht.2.2, ?_⟩
  rw [F.conj_holds]
  intro a ha
  obtain ⟨c, -, hc⟩ := List.mem_flatMap.mp ha
  unfold Typing.fact at hc
  split at hc
  . rename_i hl
    apply winFacts_holds rho c _ _ a hc
    simp only [Env.vals, hl, ite_true]; exact ht.1 c
  . rename_i hl
    split at hc
    . rename_i h0
      split at hc
      . rename_i h1
        apply winFacts_holds rho c _ _ a hc
        simp only [Env.vals, hl, ite_false, h0, h1, ite_true]
        exact Word.ofBool_range _
      . simp at hc
    . rename_i h3
      apply winFacts_holds rho c _ _ a hc
      simp only [Env.vals, hl, ite_false]
      split
      . omega
      . exact Env.at_typed ht _ _
      . exact Env.read_typed ht _ _

/-- The empty typing types every program: each `winT` lies in `Word`. -/
theorem Stmt.typed_nil (o : List Nat) (t : List (Prod Nat (Prod Nat Nat))) :
    (p : Stmt) -> p.typed ⟨[], [], o, t⟩ = true
  | .set _ e | .store _ _ e | .push _ e => by
    have := Ex.winT_ok ⟨[], [], o, t⟩ e
    show winSub _ (winOf [] _) = true
    simp only [winOf, List.find?_nil, winSub, wordWin, Bool.and_eq_true]
    exact ⟨decide_eq_true this.1, decide_eq_true this.2.2.2⟩
  | .seq a b | .ite _ a b => by
    simp only [Stmt.typed, Stmt.typed_nil o t a, Stmt.typed_nil o t b, Bool.and_self]
  | .loop _ b => by simp only [Stmt.typed, Stmt.typed_nil o t b]
  | .skip | .brk | .cont | .ret _ | .check _ | .pop _ | .trap | .assume _ => rfl

theorem Typing.keeps_typed (T : Typing) (p : Stmt) (h : T.keeps p = true) : p.typed T = true := by
  simp only [Typing.keeps, Bool.or_eq_true, Bool.and_eq_true, List.isEmpty_iff] at h
  rcases h with ⟨hv, ha⟩ | h
  . obtain ⟨v, a, o, t⟩ := T; simp only at hv ha; subst hv; subst ha; exact Stmt.typed_nil o t p
  . exact h

/-- The toy verifier is sound: what it accepts is a valid triple from every
typed state. -/
theorem toy_sound (T : Typing) (cs : List Nat) (R : Nat) (p : Stmt) (pre post : F) (pfs : List Pf)
    (h : Toy.check T cs R p pre post pfs = true) :
    Triple (fun s => s.typed T /\ pre.holds s) p (fun v s' => post.holds (s'.set R v)) := by
  unfold Toy.check at h
  simp only [Bool.and_eq_true] at h
  obtain ⟨hp, h⟩ := h
  have hp := Typing.keeps_typed T p hp
  split at h
  . rename_i q os hw
    split at h
    . rename_i gs hg
      have hv := pfsOk_sound gs pfs h
      have hall := goalsAll_sound _ gs hg hv
      have hall' : ∀ o ∈ (F.imp pre q :: os), ∀ rho, rho.typed T -> o.holds rho := fun o ho rho ht =>
        hall _ (List.mem_map.mpr ⟨o, ho, rfl⟩) rho (Typing.facts_holds T cs rho ht)
      intro s f hpre
      have hq := hall' _ (List.mem_cons_self ..) s hpre.1 hpre.2
      have := wp_sound R T p _ q os hw hp (fun o ho => hall' o (List.mem_cons_of_mem _ ho)) f s hpre.1 hq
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

theorem holdsB_holds (l : List Poly) (rho : Env) (h : holdsB l rho = true) : (F.conj l).holds rho := by
  rw [F.conj_holds]; simp only [holdsB, List.all_eq_true, decide_eq_true_eq] at h; exact h

/-- The state with each `(slot, value)` of `args` set, the first last. -/
def Env.ofArgs : List (Prod Nat Int) -> Env
  | [] => Env.zero
  | (x, v) :: r => (Env.ofArgs r).set x (Word.ofInt v)

/-- Whether each value of `args` lies in its slot's window under `T`. -/
def argsOk (T : Typing) : List (Prod Nat Int) -> Bool
  | [] => true
  | (x, v) :: r => decide ((winOf T.v x).1 <= v) && decide (v < (winOf T.v x).2) && argsOk T r

theorem Env.zero_typed (T : Typing) : Env.zero.typed T := by
  refine ⟨?_, ?_, ?_, ?_⟩
  . intro x
    have := winOf_ok T.v x
    simp only [Env.zero]; rw [Word.wrap_val (by omega) (by omega)]; omega
  . intro a w hw; simp [Env.zero] at hw
  . intro _ _ _ _ h; simp [Env.zero] at h
  . intro _ _ _ _; simp [Env.zero]

theorem Env.ofArgs_typed (T : Typing) : (args : List (Prod Nat Int)) -> argsOk T args = true ->
    (Env.ofArgs args).typed T
  | [], _ => Env.zero_typed T
  | (x, v) :: r, h => by
    simp only [argsOk, Bool.and_eq_true, decide_eq_true_eq] at h
    have := winOf_ok T.v x
    simp only [Env.ofArgs]
    apply Env.set_typed (Env.ofArgs_typed T r h.2) x
    rw [Word.ofInt_val (by omega) (by omega)]; exact h.1

/-- A run that traps from a typed state the precondition admits refutes the
triple `toy_sound` states. -/
theorem Toy.refute (T : Typing) (R : Nat) (p : Stmt) (pre : List Poly) (post : F)
    (args : List (Prod Nat Int)) (f : Nat) (t : Trap) (hrun : p.run (Env.ofArgs args) f = .trap t)
    (hargs : argsOk T args = true) (hpre : holdsB pre (Env.ofArgs args) = true) :
    Not (Triple (fun s => s.typed T /\ (F.conj pre).holds s) p (fun v s' => post.holds (s'.set R v))) :=
  fun h => by
    have := h (Env.ofArgs args) f ⟨Env.ofArgs_typed T args hargs, holdsB_holds pre _ hpre⟩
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

/-
The facts of sequences under a `before` relation, which the fact judgment's
certificates read: `sorted` and `strict` of std/order, the rules the walk
applies to a push, a pop and an order chain, and the strict weak order each
order of std/order is. A value is a `V`; `d` stands for an element outside a
sequence.
-/
namespace Vyrn
namespace Seq

/-- Element `i` of `xs`, or `d` where `i` is outside it. -/
def get {V : Type} (d : V) (xs : List V) (i : Int) : V :=
  if i < 0 then d else xs.getD i.toNat d

/-- The last element of `xs`, or `d` where it is empty. -/
def last {V : Type} (d : V) (xs : List V) : V := get d xs (xs.length - 1)

/-- `xs` followed by `v`: a push. -/
def snoc {V : Type} (xs : List V) (v : V) : List V := xs ++ [v]

/-- At most one element: every order holds of it. -/
def small {V : Type} (xs : List V) : Prop := xs.length <= 1

/-- `a` is not after `b` under `before`. -/
def le {V : Type} (r : V -> V -> Bool) (a b : V) : Prop := r b a = false

/-- `a` is before `b`. -/
def lt {V : Type} (r : V -> V -> Bool) (a b : V) : Prop := r a b = true

/-- `sorted<O>(xs)`: no value is before the one ahead of it. -/
def Sorted {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) : Prop :=
  forall i : Int, 1 <= i -> i < xs.length -> le r (get d xs (i - 1)) (get d xs i)

/-- `strict<O>(xs)`: each value is before the next. -/
def Strict {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) : Prop :=
  forall i : Int, 1 <= i -> i < xs.length -> lt r (get d xs (i - 1)) (get d xs i)

/-- A rewrite: what holds of `b` holds of `a = b`. -/
theorem back {A : Type} (P : A -> Prop) (a b : A) (h : a = b) (p : P b) : P a := by
  subst h; exact p

/-- What holds of `a` holds of what `a` equals. -/
theorem fwd {A : Type} (P : A -> Prop) (a b : A) (h : a = b) (p : P a) : P b := by
  subst h; exact p

/-- A guard on an empty sequence never holds. -/
theorem vacuous {V : Type} (P : Prop) (xs : List V) (h : xs = []) (g : Ne xs []) : P :=
  absurd h g

theorem nil_cases {V : Type} (P : Prop) (xs : List V) (h1 : xs = [] -> P) (h2 : Ne xs [] -> P) :
    P := by
  cases xs with
  | nil => exact h1 rfl
  | cons a t => exact h2 (by simp)

theorem get_append_left {V : Type} (d : V) (xs ys : List V) (i : Int) (h : i < xs.length) :
    get d (xs ++ ys) i = get d xs i := by
  unfold get
  split
  . rfl
  . simp only [List.getD_eq_getElem?_getD]
    rw [List.getElem?_append_left (by omega)]

theorem get_snoc {V : Type} (d : V) (xs : List V) (v : V) : get d (snoc xs v) xs.length = v := by
  unfold get snoc
  simp only [Int.toNat_natCast, List.getD_eq_getElem?_getD, List.getElem?_concat_length, Option.getD_some]
  split <;> first | rfl | omega

theorem last_snoc {V : Type} (d : V) (xs : List V) (v : V) : last d (snoc xs v) = v := by
  unfold last; simp only [snoc, List.length_append, List.length_singleton]
  have : ((xs.length + 1 : Nat) : Int) - 1 = (xs.length : Int) := by omega
  rw [this]; exact get_snoc d xs v

theorem snoc_ne {V : Type} (xs : List V) (v : V) : Ne (snoc xs v) [] := by simp [snoc]

/-- What holds of `v` holds of the last of a push of `v`. -/
theorem snoc_last {V : Type} (d : V) (xs : List V) (v : V) (P : V -> Prop) (h : P v) :
    Ne (snoc xs v) [] -> P (last d (snoc xs v)) := fun _ => by rw [last_snoc]; exact h

theorem small_nil {V : Type} (xs : List V) (h : xs = []) : small xs := by subst h; simp [small]

theorem small_snoc {V : Type} (xs : List V) (v : V) (h : xs = []) : small (snoc xs v) := by
  subst h; simp [small, snoc]

theorem sorted_small {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (h : small xs) :
    Sorted r d xs := by
  intro i h1 h2; unfold small at h; omega

theorem strict_small {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (h : small xs) :
    Strict r d xs := by
  intro i h1 h2; unfold small at h; omega

theorem sorted_prefix {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (y : V)
    (h : Sorted r d (snoc xs y)) : Sorted r d xs := by
  intro i h1 h2
  have := h i h1 (by simp [snoc]; omega)
  unfold snoc at this
  rwa [get_append_left d xs [y] i h2, get_append_left d xs [y] (i - 1) (by omega)] at this

theorem strict_prefix {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (y : V)
    (h : Strict r d (snoc xs y)) : Strict r d xs := by
  intro i h1 h2
  have := h i h1 (by simp [snoc]; omega)
  unfold snoc at this
  rwa [get_append_left d xs [y] i h2, get_append_left d xs [y] (i - 1) (by omega)] at this

theorem sorted_snoc {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (v : V)
    (h : Sorted r d xs) (hv : Ne xs [] -> le r (last d xs) v) : Sorted r d (snoc xs v) := by
  intro i h1 h2
  simp [snoc] at h2
  by_cases e : i = xs.length
  . subst e
    have ne : Ne xs [] := by intro n; subst n; simp at h1
    rw [get_snoc]; unfold snoc; rw [get_append_left d xs [v] _ (by omega)]
    exact hv ne
  . unfold snoc
    rw [get_append_left d xs [v] i (by omega), get_append_left d xs [v] (i - 1) (by omega)]
    exact h i h1 (by omega)

theorem strict_snoc {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (v : V)
    (h : Strict r d xs) (hv : Ne xs [] -> lt r (last d xs) v) : Strict r d (snoc xs v) := by
  intro i h1 h2
  simp [snoc] at h2
  by_cases e : i = xs.length
  . subst e
    have ne : Ne xs [] := by intro n; subst n; simp at h1
    rw [get_snoc]; unfold snoc; rw [get_append_left d xs [v] _ (by omega)]
    exact hv ne
  . unfold snoc
    rw [get_append_left d xs [v] i (by omega), get_append_left d xs [v] (i - 1) (by omega)]
    exact h i h1 (by omega)

theorem sorted_last {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (y : V)
    (h : Sorted r d (snoc xs y)) (ne : Ne xs []) : le r (last d xs) y := by
  have l : 1 <= xs.length := by cases xs <;> simp_all
  have := h xs.length (by omega) (by simp only [snoc, List.length_append, List.length_singleton]; omega)
  rw [get_snoc] at this; unfold snoc at this
  rwa [get_append_left d xs [y] _ (by omega)] at this

theorem strict_last {V : Type} (r : V -> V -> Bool) (d : V) (xs : List V) (y : V)
    (h : Strict r d (snoc xs y)) (ne : Ne xs []) : lt r (last d xs) y := by
  have l : 1 <= xs.length := by cases xs <;> simp_all
  have := h xs.length (by omega) (by simp only [snoc, List.length_append, List.length_singleton]; omega)
  rw [get_snoc] at this; unfold snoc at this
  rwa [get_append_left d xs [y] _ (by omega)] at this

/-- A strict weak order, as a `before` relation. -/
structure Weak {V : Type} (r : V -> V -> Bool) : Prop where
  irrefl : forall a, r a a = false
  trans : forall a b c, r a b = true -> r b c = true -> r a c = true
  split : forall a b c, r a c = true -> r a b = true \/ r b c = true

theorem le_refl {V : Type} (r : V -> V -> Bool) (w : Weak r) (a : V) : le r a a := w.irrefl a

theorem le_of_lt {V : Type} (r : V -> V -> Bool) (w : Weak r) (a b : V) (h : lt r a b) :
    le r a b := by
  unfold le; unfold lt at h
  cases e : r b a
  . rfl
  . have := w.irrefl a; rw [w.trans a b a h e] at this; simp at this

theorem le_trans {V : Type} (r : V -> V -> Bool) (w : Weak r) (a b c : V)
    (h1 : le r a b) (h2 : le r b c) : le r a c := by
  unfold le at *
  cases e : r c a
  . rfl
  . rcases w.split c b a e with x | x <;> simp_all

theorem lt_le {V : Type} (r : V -> V -> Bool) (w : Weak r) (a b c : V)
    (h1 : lt r a b) (h2 : le r b c) : lt r a c := by
  unfold le lt at *
  rcases w.split a c b h1 with x | x <;> simp_all

theorem le_lt {V : Type} (r : V -> V -> Bool) (w : Weak r) (a b c : V)
    (h1 : le r a b) (h2 : lt r b c) : lt r a c := by
  unfold le lt at *
  rcases w.split b a c h2 with x | x <;> simp_all

theorem lt_lt {V : Type} (r : V -> V -> Bool) (w : Weak r) (a b c : V)
    (h1 : lt r a b) (h2 : lt r b c) : lt r a c := w.trans a b c h1 h2

theorem strict_sorted {V : Type} (r : V -> V -> Bool) (w : Weak r) (d : V) (xs : List V)
    (h : Strict r d xs) : Sorted r d xs := fun i h1 h2 => le_of_lt r w _ _ (h i h1 h2)

/-- `r` with its operands swapped: the order reversed. -/
def flip {V : Type} (r : V -> V -> Bool) : V -> V -> Bool := fun a b => r b a

theorem weak_flip {V : Type} (r : V -> V -> Bool) (w : Weak r) : Weak (flip r) where
  irrefl a := w.irrefl a
  trans a b c h1 h2 := w.trans c b a h2 h1
  split a b c h := (w.split c b a h).symm

/-- The order that compares by `ks` in turn: the first key on which two values
differ decides. -/
def lex {V : Type} : List (V -> V -> Bool) -> V -> V -> Bool
  | [], _, _ => false
  | k :: ks, a, b => k a b || (!k b a && lex ks a b)

theorem weak_nil {V : Type} : Weak (lex ([] : List (V -> V -> Bool))) where
  irrefl _ := rfl
  trans _ _ _ h _ := by simp [lex] at h
  split _ _ _ h := by simp [lex] at h

theorem weak_cons {V : Type} (k : V -> V -> Bool) (ks : List (V -> V -> Bool)) (hk : Weak k)
    (hs : Weak (lex ks)) : Weak (lex (k :: ks)) := by
  have lt_le := fun a b c (h1 : k a b = true) (h2 : k c b = false) =>
    Seq.lt_le k hk a b c h1 h2
  have le_lt := fun a b c (h1 : k b a = false) (h2 : k b c = true) =>
    Seq.le_lt k hk a b c h1 h2
  have le_tr := fun a b c (h1 : k b a = false) (h2 : k c b = false) =>
    Seq.le_trans k hk a b c h1 h2
  constructor
  . intro a; simp [lex, hk.irrefl, hs.irrefl]
  . intro a b c h1 h2
    simp only [lex, Bool.or_eq_true, Bool.and_eq_true, Bool.not_eq_true'] at *
    rcases h1 with x | ⟨x1, x2⟩ <;> rcases h2 with y | ⟨y1, y2⟩
    . exact .inl (hk.trans _ _ _ x y)
    . exact .inl (lt_le _ _ _ x y1)
    . exact .inl (le_lt _ _ _ x1 y)
    . right; exact ⟨le_tr a b c x1 y1, hs.trans _ _ _ x2 y2⟩
  . intro a b c h
    simp only [lex, Bool.or_eq_true, Bool.and_eq_true, Bool.not_eq_true'] at *
    rcases h with x | ⟨x1, x2⟩
    . rcases hk.split a b c x with y | y
      . exact .inl (.inl y)
      . exact .inr (.inl y)
    . cases e1 : k a b
      . cases e2 : k b a
        . cases e3 : k b c
          . have e4 : k c b = false := by
              cases e5 : k c b
              . rfl
              . have := lt_le c b a e5 e1
                unfold lt at this; rw [x1] at this; simp at this
            rcases hs.split a b c x2 with y | y
            . exact .inl (.inr ⟨rfl, y⟩)
            . exact .inr (.inr ⟨e4, y⟩)
          . exact .inr (.inl rfl)
        . exact .inr (.inl (lt_le b a c e2 x1))
      . exact .inl (.inl rfl)

theorem lex_append {V : Type} : forall (ks ks' : List (V -> V -> Bool)) (a b : V),
    lex ks a b = true -> lex (ks ++ ks') a b = true
  | [], _, _, _, h => by simp [lex] at h
  | k :: ks, ks', a, b, h => by
    simp only [lex, List.cons_append, Bool.or_eq_true, Bool.and_eq_true] at *
    rcases h with x | ⟨x1, x2⟩
    . exact .inl x
    . exact .inr ⟨x1, lex_append ks ks' a b x2⟩

/-- An array sorted by an order is sorted by each order it refines. -/
theorem sorted_coarse {V : Type} (ks ks' : List (V -> V -> Bool)) (d : V) (xs : List V)
    (h : Sorted (lex (ks ++ ks')) d xs) : Sorted (lex ks) d xs := by
  intro i h1 h2
  have := h i h1 h2; unfold le at *
  cases e : lex ks (get d xs i) (get d xs (i - 1))
  . rfl
  . rw [lex_append ks ks' _ _ e] at this; exact this

theorem sorted_coarse_flip {V : Type} (ks ks' : List (V -> V -> Bool)) (d : V) (xs : List V)
    (h : Sorted (flip (lex (ks ++ ks'))) d xs) : Sorted (flip (lex ks)) d xs := by
  intro i h1 h2
  have := h i h1 h2; unfold le flip at *
  cases e : lex ks (get d xs (i - 1)) (get d xs i)
  . rfl
  . rw [lex_append ks ks' _ _ e] at this; exact this

/-- An array strict by an order is strict by each order that refines it. -/
theorem strict_fine {V : Type} (ks ks' : List (V -> V -> Bool)) (d : V) (xs : List V)
    (h : Strict (lex ks) d xs) : Strict (lex (ks ++ ks')) d xs :=
  fun i h1 h2 => lex_append ks ks' _ _ (h i h1 h2)

theorem strict_fine_flip {V : Type} (ks ks' : List (V -> V -> Bool)) (d : V) (xs : List V)
    (h : Strict (flip (lex ks)) d xs) : Strict (flip (lex (ks ++ ks'))) d xs :=
  fun i h1 h2 => lex_append ks ks' _ _ (h i h1 h2)

/-- An integer key: `a` before `b` where `g a < g b`. -/
def keyInt {V : Type} (g : V -> Int) : V -> V -> Bool := fun a b => decide (g a < g b)
/-- A `Bool` key: `false` before `true`. -/
def keyBool {V : Type} (g : V -> Bool) : V -> V -> Bool := fun a b => !g a && g b
/-- A byte-string key, compared bytewise. -/
def keyBytes {V : Type} (g : V -> List Nat) : V -> V -> Bool := fun a b => decide (g a < g b)

theorem weak_int {V : Type} (g : V -> Int) : Weak (keyInt g) where
  irrefl a := by simp [keyInt]
  trans a b c h1 h2 := by simp [keyInt] at *; omega
  split a b c h := by simp [keyInt] at *; omega

theorem weak_bool {V : Type} (g : V -> Bool) : Weak (keyBool g) where
  irrefl a := by simp [keyBool]
  trans a b c h1 h2 := by simp [keyBool] at *; simp_all
  split a b c h := by cases e : g b <;> simp_all [keyBool]

theorem weak_bytes {V : Type} (g : V -> List Nat) : Weak (keyBytes g) where
  irrefl a := by simp [keyBytes]
  trans a b c h1 h2 := by simp [keyBytes] at *; exact List.lt_trans h1 h2
  split a b c h := by
    simp only [keyBytes, decide_eq_true_eq] at *
    by_cases x : g a < g b
    . exact .inl x
    . exact .inr (List.lt_of_le_of_lt (List.not_lt.mp x) h)

/-- A pop: `t` is `none` and `b` is empty, or `t` holds the last of `a` and
`b` is the rest. -/
def Pop {V : Type} (a b : List V) : Option V -> Prop
  | none => b = []
  | some y => a = snoc b y

/-- std/option's `prefix(xs, n)`: the first `n` elements of `xs`, none where
`n < 0`. -/
def pre {V : Type} (xs : List V) (n : Int) : List V := xs.take n.toNat

/-- std/option's `suffix(xs, n)`: `xs` without its first `n` elements. -/
def suf {V : Type} (xs : List V) (n : Int) : List V := xs.drop n.toNat

/-- std/option's `update(xs, i, v)`: `xs` with element `i` replaced by `v`;
an `i` out of range replaces nothing. -/
def upd {V : Type} (xs : List V) (i : Int) (v : V) : List V :=
  if i < 0 then xs else xs.set i.toNat v

/-- std/option's `payload(o)`: the value `Some` holds, or `d`. -/
def payload {V : Type} (d : V) (o : Option V) : V := o.getD d

/-- What a result clause of an extension states (`Flow::Extend`):
`value.length == xs.length + 1`, `prefix(value, xs.length) == xs` and
`value[xs.length] == v`. -/
def Extends {V : Type} (d : V) (t xs : List V) (v : V) : Prop :=
  t.length = xs.length + 1 /\ pre t xs.length = xs /\ get d t xs.length = v

/-- What the clauses of a truncation state (`Flow::Truncate`): under
`isSome(value)`, `xs.length == old(xs.length) - 1`,
`xs == prefix(old(xs), xs.length)` and
`payload(value) == old(xs)[xs.length]`; under `isNone(value)`,
`xs.length == 0`. -/
def Truncates {V : Type} (d : V) (old xs : List V) (o : Option V) : Prop :=
  (o.isSome = true -> (xs.length : Int) = old.length - 1 /\ xs = pre old xs.length /\
      payload d o = get d old xs.length) /\
    (o.isNone = true -> xs.length = 0)

theorem one_drop {V : Type} (t : List V) (n : Nat) (h : t.length = n + 1) :
    t.drop n = [t[n]'(by omega)] := by
  apply List.ext_getElem
  . simp; omega
  . intro i h1 h2
    simp at h2; subst h2; simp

/-- An extension's clause makes its result a push. -/
theorem extends_snoc {V : Type} (d : V) (t xs : List V) (v : V) (h : Extends d t xs v) :
    t = snoc xs v := by
  obtain ⟨hl, hp, hv⟩ := h
  have hp' : t.take xs.length = xs := hp
  have hv' : t[xs.length]'(by omega) = v := by
    have z : ¬ ((xs.length : Int) < 0) := by omega
    simp [get, List.getD_eq_getElem?_getD, hl, z] at hv; exact hv
  rw [<- List.take_append_drop xs.length t, hp', one_drop t xs.length hl, hv']; rfl

/-- A truncation's clauses make it a pop. -/
theorem truncates_pop {V : Type} (d : V) (old xs : List V) (o : Option V)
    (h : Truncates d old xs o) : Pop old xs o := by
  cases o with
  | none => simp only [Pop]; exact List.eq_nil_of_length_eq_zero (h.2 rfl)
  | some y =>
    obtain ⟨hl, hp, hv⟩ := h.1 rfl
    simp only [Pop]
    have hl' : old.length = xs.length + 1 := by omega
    have hp' : old.take xs.length = xs := hp.symm
    have hv' : old[xs.length]'(by omega) = y := by
      have z : ¬ ((xs.length : Int) < 0) := by omega
      simp [get, List.getD_eq_getElem?_getD, hl', z, payload] at hv; simp [hv]
    conv => lhs; rw [<- List.take_append_drop xs.length old]
    rw [hp', one_drop old xs.length hl', hv']; rfl

theorem pop_sorted {V : Type} (r : V -> V -> Bool) (d : V) (a b : List V) (t : Option V)
    (hp : Pop a b t) (h : Sorted r d a) : Sorted r d b := by
  cases t with
  | none => exact sorted_small r d b (by simp [Pop] at hp; simp [small, hp])
  | some y => simp only [Pop] at hp; subst hp; exact sorted_prefix r d b y h

theorem pop_strict {V : Type} (r : V -> V -> Bool) (d : V) (a b : List V) (t : Option V)
    (hp : Pop a b t) (h : Strict r d a) : Strict r d b := by
  cases t with
  | none => exact strict_small r d b (by simp [Pop] at hp; simp [small, hp])
  | some y => simp only [Pop] at hp; subst hp; exact strict_prefix r d b y h

/-- The new last of a sorted pop is not after the element it took. -/
theorem pop_sorted_le {V : Type} (r : V -> V -> Bool) (d : V) (a b : List V) (t : Option V)
    (hp : Pop a b t) (h : Sorted r d a) :
    forall y, t = some y -> Ne b [] -> le r (last d b) y := by
  intro y e ne; subst e; simp only [Pop] at hp; subst hp; exact sorted_last r d b y h ne

theorem pop_strict_lt {V : Type} (r : V -> V -> Bool) (d : V) (a b : List V) (t : Option V)
    (hp : Pop a b t) (h : Strict r d a) :
    forall y, t = some y -> Ne b [] -> lt r (last d b) y := by
  intro y e ne; subst e; simp only [Pop] at hp; subst hp; exact strict_last r d b y h ne

/-- What holds of the last of `a` holds of the element a pop of `a` took. -/
theorem pop_last {V : Type} (d : V) (a b : List V) (t : Option V) (P : V -> Prop)
    (hp : Pop a b t) (h : Ne a [] -> P (last d a)) : forall y, t = some y -> P y := by
  intro y e; subst e; simp only [Pop] at hp; subst hp
  have := h (snoc_ne b y); rwa [last_snoc] at this

theorem pop_none {V : Type} (a b : List V) (t : Option V) (hp : Pop a b t) :
    t = none -> b = [] := by
  intro e; subst e; exact hp

theorem pop_of_nil {V : Type} (a b : List V) (t : Option V) (hp : Pop a b t) (h : a = []) :
    t = none := by
  cases t with
  | none => rfl
  | some y => simp only [Pop] at hp; subst h; simp [snoc] at hp

theorem pop_small {V : Type} (a b : List V) (t : Option V) (hp : Pop a b t) (h : small a) :
    b = [] := by
  cases t with
  | none => exact hp
  | some y =>
    simp only [Pop] at hp; subst hp; simp [small, snoc] at h; exact h

/-- An arm that binds `some y` of an `Option` known `none` never runs. -/
theorem some_none {V : Type} (P : Prop) (t : Option V) (y : V) (h1 : t = none) (h2 : t = some y) :
    P := by subst h1; exact nomatch h2

/-- A Bool a row bound to `y` answers `b` where it answers it. -/
theorem cond_of (x y b : Bool) (g : x = y) (h : x = b) : y = b := by subst g; exact h

theorem eq_snoc_ne {V : Type} (a xs : List V) (v : V) (h : a = snoc xs v) : Ne a [] := by
  subst h; exact snoc_ne xs v

theorem eq_last_snoc {V : Type} (d : V) (a xs : List V) (v : V) (h : a = snoc xs v) :
    last d a = v := by
  subst h; exact last_snoc d xs v

theorem pop_ne {V : Type} (a b : List V) (t : Option V) (y : V) (hp : Pop a b t) (e : t = some y) :
    Ne a [] := by
  subst e; simp only [Pop] at hp; subst hp; exact snoc_ne b y

theorem pop_last_eq {V : Type} (d : V) (a b : List V) (t : Option V) (y : V) (hp : Pop a b t)
    (e : t = some y) : last d a = y := by
  subst e; simp only [Pop] at hp; subst hp; exact last_snoc d b y

/-! The rules the fact judgment keeps an opaque atom `f(s, j)` by across a
call that writes `s` into `t` (`fact_flow`'s `framed` and `same_kept`), for
any `f`: a frame `forall j, j ≠ k -> f t j = f s j`, or `forall j, f t j = f s j`
where it keeps every key. -/

/-- A guarded frame keeps an atom at a key other than the call's. -/
theorem frame_keep {S K : Type} (f : S -> K -> Bool) (s t : S) (k j : K) (b : Bool)
    (fr : forall j, j ≠ k -> f t j = f s j) (h : f s j = b) (ne : j ≠ k) : f t j = b :=
  Eq.trans (fr j ne) h

/-- A frame that keeps every key keeps every atom. -/
theorem every_keep {S K : Type} (f : S -> K -> Bool) (s t : S) (j : K) (b : Bool)
    (fr : forall j, f t j = f s j) (h : f s j = b) : f t j = b :=
  Eq.trans (fr j) h

/-- A guarded frame keeps every key where the atom at its own key has the
same truth before and after (`m[k] = v` at a key `m` holds). -/
theorem frame_same {S K : Type} [DecidableEq K] (f : S -> K -> Bool) (s t : S) (k : K) (c : Bool)
    (fr : forall j, j ≠ k -> f t j = f s j) (hb : f s k = c) (ha : f t k = c) :
    forall j, f t j = f s j := by
  intro j
  by_cases e : j = k
  . subst e; rw [ha, hb]
  . exact fr j e

/-- Keeping every key composes: `t` has `s`'s keys, which has `o`'s. -/
theorem same_trans {S K : Type} (f : S -> K -> Bool) (o s t : S)
    (a : forall j, f t j = f s j) (b : forall j, f s j = f o j) : forall j, f t j = f o j :=
  fun j => Eq.trans (a j) (b j)

/-! A `Map<K, V>` as the logic reads it: its entries in insertion order.
`has`, `set` and `remove` are `m.has(k)`, `m[k] = v` and `m.remove(k)`;
the frame theorems are the clauses std/builtins and std/map state of them. -/
namespace Map

/-- A `Map<K, V>`: its entries in insertion order, each key once. -/
def get {K V : Type} [DecidableEq K] : List (K × V) -> K -> Option V
  | [], _ => none
  | (j, v) :: t, k => if j = k then some v else get t k

/-- `m.has(k)`. -/
def has {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) : Bool := (get m k).isSome

/-- `m[k] = v`: updates the entry of `k` in place, or appends one. -/
def set {K V : Type} [DecidableEq K] : List (K × V) -> K -> V -> List (K × V)
  | [], k, v => [(k, v)]
  | (j, w) :: t, k, v => if j = k then (j, v) :: t else (j, w) :: set t k v

/-- `m.remove(k)`. -/
def remove {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) : List (K × V) :=
  m.filter (fun e => !decide (e.1 = k))

/-- `sameKeys(a, b)`: `a` holds exactly the keys `b` holds. -/
def SameKeys {K V : Type} [DecidableEq K] (a b : List (K × V)) : Prop :=
  forall k, has a k = has b k

theorem get_set {K V : Type} [DecidableEq K] (m : List (K × V)) (k j : K) (v : V) :
    get (set m k v) j = if k = j then some v else get m j := by
  induction m with
  | nil => simp [set, get]
  | cons e t ih =>
    obtain ⟨i, w⟩ := e
    by_cases h : i = k
    . subst h; by_cases h2 : i = j <;> simp [set, get, h2]
    . simp only [set, h, ite_false, get]
      by_cases h3 : i = j
      . subst h3; simp [Ne.symm h]
      . simp [h3, ih]

/-- `atSet`'s clause: the map holds `k` ... -/
theorem has_set_self {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) (v : V) :
    has (set m k v) k = true := by simp [has, get_set]

/-- ... and every other key exactly where it held it before. -/
theorem has_set_other {K V : Type} [DecidableEq K] (m : List (K × V)) (k j : K) (v : V)
    (h : j ≠ k) : has (set m k v) j = has m j := by
  simp [has, get_set, Ne.symm h]

theorem get_remove {K V : Type} [DecidableEq K] (m : List (K × V)) (k j : K) :
    get (remove m k) j = if k = j then none else get m j := by
  induction m with
  | nil => simp [remove, get]
  | cons e t ih =>
    obtain ⟨i, w⟩ := e
    simp only [remove] at ih
    by_cases h : i = k
    . subst h; simp [remove, List.filter, ih]
      by_cases h2 : i = j <;> simp [get, h2]
    . simp [remove, List.filter, h, get, ih]
      by_cases h3 : i = j <;> by_cases h4 : k = j <;> simp_all

theorem has_remove_self {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) :
    has (remove m k) k = false := by simp [has, get_remove]

theorem has_remove_other {K V : Type} [DecidableEq K] (m : List (K × V)) (k j : K)
    (h : j ≠ k) : has (remove m k) j = has m j := by
  simp [has, get_remove, Ne.symm h]

/-- An update of a key the map holds keeps its keys. -/
theorem same_keys_set {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) (v : V)
    (h : has m k = true) : SameKeys (set m k v) m := by
  intro j; by_cases e : j = k
  . subst e; rw [has_set_self, h]
  . exact has_set_other m k j v e

/-- `m.get(k)` of a `Key<m>`: a key the map holds has a value. -/
theorem get_of_has {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K)
    (h : has m k = true) : exists v, get m k = some v := by
  simp only [has, Option.isSome_iff_exists] at h; exact h

/-- `m[k] = v`'s clause in std/builtins (`IndexStore for Map`'s `atSet`):
`self.has(k) && forall j: K, j != k ==> self.has(j) == old(self).has(j)`. -/
theorem atSet_clause {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) (v : V) :
    has (set m k v) k = true /\ forall j, j ≠ k -> has (set m k v) j = has m j :=
  ⟨has_set_self m k v, fun j h => has_set_other m k j v h⟩

/-- `m.remove(k)`'s clause in std/map:
`!self.has(k) && forall j: K, j != k ==> self.has(j) == old(self).has(j)`. -/
theorem remove_clause {K V : Type} [DecidableEq K] (m : List (K × V)) (k : K) :
    has (remove m k) k = false /\ forall j, j ≠ k -> has (remove m k) j = has m j :=
  ⟨has_remove_self m k, fun j h => has_remove_other m k j h⟩

/-- A key of `b` is a key of a map with `b`'s keys. -/
theorem has_same_keys {K V : Type} [DecidableEq K] (a b : List (K × V)) (k : K)
    (s : SameKeys a b) (h : has b k = true) : has a k = true := by rw [s k]; exact h

end Map

end Seq
end Vyrn
