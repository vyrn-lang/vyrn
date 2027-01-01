Design note rx: complete regular expressions in std/regex and =~

Read-only design at main f5edfe235, 2026-11-27. No build or test ran. Each claim
carries one mark: [verified] read in the source at main, [tested] a test at main
pins it, [seems right] reasoned but unchecked, [guess] an estimate.

1. What is there, and five defects found on the way

Two builders read one grammar, std/regex.syntax (45 lines).
- =~ : compiler/vyrn-frontend/src/regex.rs (1544 lines, tests included). The byte
  parser regex/grammar.rs is written from the grammar; Build makes a Re tree, then
  a Thompson NFA, then a full subset-constructed DFA with 256 u32 columns per state,
  capped at 8192 states. The emitter puts the table in the data segment and
  std/runtime.vyrn regexRun walks it, one load per byte. [verified]
- finite.rs takes the DFA of a pure conjunction of value =~ "lit" clauses, and
  proves interpolation and flow containment by product BFS (regex::contains), with
  a shortest witness. [verified]
- std/regex.vyrn (1152 lines): the same grammar via syntax(), a Thompson NFA in
  parallel arrays, a lazy DFA per search over byte classes, Thompson fallback past
  dfaCap. Leftmost-longest. [verified]
- Island: gen::regex_island and gen::island_verdicts report the grammar's rows at
  their place in the literal, in the catalogue's sentence. [verified]

Defects, each a slice below:
D1. A search is quadratic. nextMatch restarts the DFA at every start offset and runs
    until the dead state, so a*b over n bytes of a with no b takes n^2/2 steps.
    The module doc claims linear time. [verified by reading nextMatch]
D2. Silent meanings. Any escape not listed means the bare character, so \b is b,
    \1 is 1, \A is A; ^ and $ are bytes. [verified: escapeBytes, escape_class]
D3. The two builders disagree outside ASCII. =~'s . and negated classes take one
    byte, std/regex's take one character, so "{e9}" =~ "." is false while
    std/regex finds a whole match. decisions.md records the split. A class that
    lists {e9} is the set of its two bytes in both, so [{e9}] matches a lone 0xC3 and
    std/regex can end a match inside a character. [verified: fragSet, _regex_dot]
D4. The compiler's sentences for the grammar's rows are a second copy (regex.rs
    Hooks::refuse, and the Builder strings "reversed range ...", "repetition count
    ... exceeds"), different from std/regex.errors/en.json. They reach users through
    schema.rs import errors and the emitter's gap message. [verified]
D5. JSON Schema import strips one ^ and one $ and reads the rest as a whole match.
    A JSON Schema pattern is unanchored, so "pattern": "a" means contains an a, and
    Vyrn imports exactly a. [verified schema.rs add_pattern; semantics of JSON
    Schema patterns: seems right]

2. Why the editor colours a pattern poorly

vyrn_syntax::colour::runs gives a strong mark only to a rule whose name is in
textmate::CLASSES or PARTS (doc, comment, string, class, builtin, byte, number,
head, ref, capture, label, escape, any). [verified]
- No rule of regex.syntax has such a name: RegexClass, RegexEscape, regexInt and
  the rest all miss. So a class, an escape, a group, a count and . get no colour.
- What remains are literal marks: a punctuation literal that is no bracket or
  separator is an Operator. So | * + ? ^ - and the backslash share one colour;
  ( ) [ ] { } . , get none; in \d the backslash is an operator and d is string.
- scope_token in vyrn-lsp maps Scope::Escape to the STRING token (11), so an
  escape could not show apart from the literal even if a rule named it.
- A refusal returns Step::End and the reading stops: in a** or a pattern being
  typed, nothing after the refusal is coloured, and the enclosing rules lose their
  marks because rule() marks only on Step::To.

3. The feature list

The language is the union of what PCRE2, ECMA-262 (u and v modes) and Rust regex
accept, minus what section 3.9 refuses. Meanings follow ECMA-262 where engines
differ, as today. A pattern is UTF-8 text; a literal or class member is a code
point (D3 fix, open question Q2).

3.1 Escapes. Every escape is meaningful or refused (D2).
- Shorthands \d \D \w \W \s \S: ASCII, as JS and as today. \h \H (PCRE horizontal
  space: tab and space), \N outside a class (any but \n), \R (\r\n or one of
  \n \v \f \r, no atomicity needed for a whole-string or leftmost-first match).
- Controls \t \n \r \f \v (\v is VT, as JS; PCRE's vertical-space \v is refused
  by meaning, not spelling), \a (0x07), \e (0x1B), \cX (X & 31, X a letter).
- Code points \xHH, \x{H..}, \uHHHH, \u{H..}, \o{O..}: one code point, its UTF-8
  bytes. A code point above 10FFFF or a surrogate is refused.
- NUL: \0, \x00, \u{0} refused, because a String holds no NUL byte (lexer.rs
  NulInString); a class that can never match is a silent trap.
- Octal \012 refused: it reads as a backreference in PCRE. The sentence says \x0A.
- Identity: a backslash before ASCII punctuation is that character. Before a letter
  or digit not listed here, refused (UnknownEscape(c)). Before non-ASCII, refused.
- \Q...\E quotes literally to \E or the end.
- Refused, each with its sentence: \p{..} \P{..} (Q4), \X, \C, \K, \G.

3.2 Classes. [..], [^..], ranges, escapes inside (in a class \b is 0x08, as all
three engines; an anchor or a backreference inside is refused). POSIX [:alpha:]
and the other eleven names, [:^alpha:] negated, inside a class. Nested classes and
set operations [a-z&&[^aeiou]], [\w--\d] (Rust, JS v) and ~~ (Rust symmetric
difference). A member is a code point, so [{e9}] is one character, compiled to UTF-8
byte sequences as Rust's utf8 module does. The empty class stays refused.

3.3 Groups. (..) captures; (?:..) does not; (?<n>..), (?P<n>..), (?'n'..) capture
by name. A name is [A-Za-z_][A-Za-z0-9_]*; a repeated name is refused (JS refuses
it outside alternatives; one rule is shorter). (?#..) is a comment. Group numbers
count opening parens of capturing groups, left to right.

3.4 Quantifiers. * + ? {m} {m,} {m,n} {,n} (Rust, PCRE2 10.43), counts at most 255,
16384 copied terms. Lazy *? +? ?? {..}? are accepted: in =~ they mean what the
greedy form means (a whole match has one language), in std/regex they change which
match a search reports (Q1). Possessive *+ and atomic (?>..): Q3. A quantifier on
an assertion is refused (JS u mode refuses it; (?=a)* says nothing).

3.5 Flags. (?i) (?m) (?s) (?x), negated (?-i), combined (?im-s), scoped (?i:..).
i folds ASCII letters only (Q8). m makes ^ and $ line anchors. s lets . take \n
and \r. x ignores ASCII space and # comments outside a class. Refused with a
sentence each: U (Rust's greed swap), u, R, n, J, xx.

3.6 Anchors and boundaries, each a lookaround over one character (one home in the
engine, 4.3): ^ = (?<![\s\S]), or (?<![^\n]) under m. $ = (?![\s\S]), or
(?![^\n]) under m. This is JS's $; PCRE's "before a final newline" is \Z. \A, \z,
\Z = (?=\n?\z). \b = (?<=\w)(?!\w)|(?<!\w)(?=\w); \B its complement. Rust's
\b{start} \< , \b{end} \>, \b{start-half}, \b{end-half}.

3.7 Lookaround. (?=..) (?!..) (?<=..) (?<!..), unrestricted bodies, nested to any
depth, of any direction. A capturing group inside a lookaround: Q7.

3.8 Backreferences. \N (1 to 99, not starting 0), \gN, \g{N}, \g{-N}, \k<n>,
\k'n', \k{n}, (?P=n). A reference to a group that does not exist is refused
(builder row BackrefMissing: the grammar cannot count groups). A reference to a
group that has not closed when it is read (inside its own group) matches the empty
string, as JS; PCRE fails it. Engines run it on the backtracker, section 6.

3.9 Refused PCRE-only control: recursion (?R) (?1) (?&n), conditionals (?(..)..|..),
verbs (*SKIP) (*FAIL) and the rest, callouts (?C), \K, \G, branch reset (?|..).
They are not regular and no other engine of the three has them. One row each, so
a reader learns which form it wrote.

4. Engine design

4.1 =~ : one exact DFA by derivatives (regex.rs)

The hard part is lookahead and lookbehind in a single DFA, because containment
needs the exact language (section 5). The construction is Brzozowski derivatives
over extended terms, as RE# does (Varatalu, Veanes and Ernits, POPL 2025), with one
addition for lookbehind. [seems right; the proof is the toy below plus the
differential test of slice T3.3]

Terms: Empty, Eps, Class(set), Cat, Alt, Star, And, Not, Ahead(pos, A),
Behind(k, pos). Alt and And are sets (sorted, deduplicated), with the similarity
rules: Empty absorbs Cat and And, Eps is the unit of Cat, Not Not r is r, Sigma*
is the unit of And. Those rules make the derivative set finite (Brzozowski 1964
for the Boolean operators). Counted repetition expands as today.

A DFA state is the main term plus one component per lookbehind body B_k: the
derivative of Sigma* B_k, run forward over the whole input from its start. The
component says, at each position, whether the prefix ends in a match of B_k.

The future condition F(r) of a term at a position is the set of suffixes under
which r matches the empty string there: F(Eps) = Sigma*, F(Class) = Empty,
F(Ahead(+,A)) = A Sigma*, F(Ahead(-,A)) = Not(A Sigma*), F(Behind(k,+)) = F of
component k (Sigma* or Empty, or a lookahead condition when B_k ends in one),
F(Behind(k,-)) = Not of that, F(Alt) = Alt of F, F(Cat) and F(And) = And of F,
F(Star) = Sigma*, F(Not r) = Not F(r). For a term with no lookaround F is Sigma*
or Empty, which is plain nullability.

Derivative by byte class c: d(Cat(r, s)) = Alt(Cat(d r, s), d(And(F(r), s))).
Everything else is textbook. The state accepts at the end of input when the main
term's F holds the empty suffix. So (?=A) T becomes A Sigma* & T and (?!A) T
becomes Not(A Sigma*) & T exactly where T is the whole rest of the string, which
the derivative state always is. A lookahead inside a lookbehind reaches the main
term through F of the component. A lookbehind inside a lookahead reads its
component at the position the derivative reaches it.

Toy, (?!\.)[a-z]+ over the classes {a-z}, {.}, {other}:
- T0 = Not(\. Sigma*) & [a-z]+. F(T0) = Sigma* & Empty = Empty: rejects "".
- d_a T0 = Not(d_a(\. Sigma*)) & [a-z]* = Not(Empty) & [a-z]* = [a-z]* = T1.
- d_. T0 = Not(Sigma*) & Empty = Empty. d_other T0 = Sigma* & Empty = Empty.
- d_a T1 = T1, F(T1) = Sigma*, accepts; d_. T1 = d_other T1 = Empty.
Three states, the DFA of [a-z]+: the lookahead is redundant and the construction
finds it. A lookbehind sanity check: whole-match (?<=a)b is the empty language,
because component Sigma* a rejects at offset 0, so F(Behind) = Empty and every
derivative is Empty. JS agrees: no string is wholly (?<=a)b.

Then minimize (Hopcroft over the byte classes) and number states breadth-first
from the start, byte order. A minimal DFA is unique up to numbering, so the table
bytes depend on the language alone, not on the construction (slice T3.1 licence).

Complexity. Run time is unchanged: one table load per byte, linear, for every
pattern with no backreference. Compile time is exponential in the worst case, as
subset construction is today; DFA_STATE_BUDGET (8192) stays the one bound, and
its refusal stays the compiler's alone. Lookaround with negation can need more
states than the same pattern without it [seems right].

4.2 std/regex search: linear, leftmost-first, captures

The search is three passes, the layout of Rust regex-automata's hybrid engine:
- forward: a lazy DFA of the unanchored pattern (a Sigma* loop of lowest priority
  before it) finds the end of the leftmost-first match, one table read per byte;
- reverse: a lazy DFA of the reversed pattern, anchored at that end, finds its
  start;
- captures, when asked: a Pike VM over that span only, O(pattern x span).
A search is O(pattern x n) with the Thompson fallback past dfaCap and one table
read per byte below it; countMatches and replaceAll stay O(pattern x n) over the
whole haystack, because each pass starts where the last match ended (D1).

Leftmost-first: a DFA state is its pcs in priority order, not ascending, and a
state drops every pc after a match pc. intern's key becomes the ordered list. The
split's a-before-b order is already the priority (addThread). Lazy quantifiers
swap the split's operands. Q1 is the breaking change this makes.

4.3 std/regex assertions: one bit per position per lookaround

Every assertion, anchors and \b included, is a test of a bit at the current
position: opAssert(k, positive). Bits come from passes run before the search,
innermost body first, so a body's own assertions have their bits when it runs:
- lookbehind body B: a forward pass of the anonymous DFA of Sigma* B; bit i is
  "the prefix to i ends in B";
- lookahead body A: a backward pass of the DFA of Sigma* reverse(A) from the end;
  bit i is "A matches at i".
The main forward and reverse DFAs key a transition on (state, byte class, the
assertion bits at the next position), the bits folded into one signature index;
signatures are at most min(2^k, states of the bit passes). This is the oracle
construction of Barriere and Pit-Claudel (PLDI 2024), generalized here from
captureless lookbehind to both directions by running each body in its own
direction [seems right].

Toy, (?!\.)[a-z]+ on ".ab": the backward pass of Sigma* \. gives bits 1,0,0,0 at
offsets 0..3. At 0 the assertion fails and only the Sigma* prefix thread lives;
at 1 it holds, [a-z]+ takes a and b, and the forward pass ends at 3; the reverse
pass from 3 finds 1. Match 1..3, as ".ab".match(/(?!\.)[a-z]+/) answers.

Costs of this layout: k bit arrays of n bits for k lookaround bodies, and one
pass per nesting level. A pattern with no lookaround builds none. A one-character
assertion (anchors, \b, \B, (?=[x]), (?<=[x])) does not need a pass: its bit is a
function of the bytes beside the position. That shortcut is slice T3.6, and only
the benchmark licenses it.

5. Containment and finite types

The finite string type proof (docs/language.md: Types, finite string types) needs
one thing from the engine: regex::compile returns the exact DFA of the language.
The derivative construction gives one, so is_finite, enumerate,
enumerate_without, intersect, contains and its shortest witness keep their code
and their meaning. [seems right; licensed by T3.3]
- Anchors become meaningful: "a^b" is the empty language, finite with no member.
  Today it is the three-byte string a^b. A type whose language is empty is Q10.
- A pattern with a backreference is not regular. compile returns
  NotRegular(program) beside Ok(Dfa) and Err(Refusal). regex_dfa_of_type already
  takes .ok()?, so such a type is never finite, never proved, and its check runs
  at run time. Q9 names the over-approximation that could prove a flow out of it.
- The witness of a failed containment stays a shortest string; with lookaround it
  can be longer than any literal in the pattern, because the BFS runs the product
  DFA, not the pattern.

6. The backreference path

- Grammar: RegexBackref. Builder: it resolves a name to a number and refuses
  BackrefMissing. Both builders mark the pattern non-regular.
- Matcher: a backtracking VM in std/regex, the one home: an explicit stack of
  (pc, position, capture undo), priority order as section 4.2, captures as
  offsets. No memo of (pc, position): with captures in the state that memo is
  unsound. Possessive and atomic forms run here too if Q3 is decided so.
- Budget: a count of VM steps per search call. Past it, the search traps with the
  sentence "a backtracking pattern ran past its step budget of N steps". The
  value is Q6. A trap is declared, never silent: compile's doc and
  vyrn why --cost both say it.
- =~ with a backreference: the checker lowers s =~ "p" to a call of an std/regex
  function that matches whole on a compiled program, memoized per pattern in
  module state (Q5). consteval folds it with the Rust port of the same VM under
  the same budget, or leaves it unfolded; recommend unfolded (no second VM).
- A refinement type over such a pattern: never finite, never proved, always
  checked (section 5).
- vyrn why --cost: a new row verb, "backtracks", on the line of the =~ or the
  compile call: "the pattern has a backreference: time is exponential in the
  worst case and traps past N steps". The editor shows it as the other rows.

7. Grammar and catalogue changes

The grammar stays shape only. New rules, in the style of regex.syntax (sketch; the
builders' hooks follow the names):

  nest RegexAlt = branches:RegexBranch (regexAlternation branches:RegexBranch)*
  regexAlternation = '|'
  RegexPiece = atom:RegexAtom quant:RegexQuantifier?
  RegexQuantifier = (op:regexOp / count:RegexCount) lazy:regexLazy?
                    (&'+' ^Possessive)?
  RegexAtom = RegexLookaround / RegexGroup / RegexClass / RegexAnchor
              / RegexBackref / RegexEscape / RegexAny / RegexQuote / ...
  RegexLookaround = regexLookaroundOpen alt:RegexAlt (regexLookaroundEnd / ^GroupUnclosed)
  regexLookaroundOpen = '(?' ('=' / '!' / '<=' / '<!')
  RegexGroup = regexGroupOpen alt:RegexAlt (regexGroupEnd / ^GroupUnclosed)
  regexGroupOpen = '(' ('?:' / '?<' regexName '>' / '?P<' regexName '>'
                   / '?\'' regexName '\'' / '?' regexFlags ':' / &'?' ^GroupForm)?
  RegexEscape = '\\' (regexControl / regexCodepoint / regexShorthand
                / regexPunct / ^UnknownEscape(c=.) / ^PatternBackslash)

Each new rule is also a TextMate and colour rule (section 8). Removed: the
NonGreedy row. New grammar rows, each with a sentence in en.json and a witness in
check/ and refusals.rs: UnknownEscape(c), NulEscape, OctalEscape, HexDigits,
CodepointRange, ClassAnchor, GroupForm, GroupName, FlagUnknown(f), Possessive
(if Q3 refuses), AssertionRepeat, PropertyClass, PcreControl(form). New builder
rows (the grammar compares no names or counts): BackrefMissing, NameTwice.

D4: regex.rs reads std/regex.errors/en.json with include_str!, as colour.rs reads
syntax.syntax, and every refusal it states is a row with the catalogue's sentence.
Hooks::refuse and the Builder format strings are deleted.

8. Colouring

8.1 Scope by rule name, less the grammar's prefix. A rule's name is looked up in
the vocabulary after removing the grammar's syntax name as a prefix, case
ignored, and taking the next capitalized word: RegexClass is class,
regexGroupOpen and regexGroupEnd are group. This keeps decision 491 and 542 (scope
from the rule name, one table) and keeps the prefix that program-wide type names
need. A grep of the eight .syntax files found no rule outside regex.syntax that
would gain a colour (Vyx rules: Text, Css, Close and the rest are no vocabulary
word). [verified by grep]

8.2 Vocabulary words, Scope variants and their TextMate names (the names the
tmLanguage regex grammars of VS Code use, so a theme colours them):
- class: [..] and . (any): constant.other.character-class.regexp (exists)
- escape: \d \n \x41 \. : constant.character.escape (exists)
- group: ( ) (?: (?<n> : punctuation.definition.group.regexp
- lookaround: (?= (?! (?<= (?<! and its ) : keyword.operator.lookaround.regexp
- quantifier: * + ? {m,n} and the lazy ? : keyword.operator.quantifier.regexp
- number: the digits of a count (exists; inner outranks the quantifier)
- anchor: ^ $ \b \B \A \z \Z : keyword.control.anchor.regexp
- alternation: | : keyword.operator.or.regexp
- backref: \1 \k<n> : keyword.other.back-reference.regexp
- name: a group name inside (?<..>) and \k<..> : variable.other (exists)
A literal character keeps the string colour. Inside a class, a range's - and the
negating ^ are operators, as today.

8.3 The LSP. Each new Scope gets a custom semantic token type (regexpGroup,
regexpQuantifier, ...) with superType regexp, and Escape stops mapping to STRING.
VS Code maps a custom type to a TextMate scope through
contributes.semanticTokenScopes; that list is written from Scope::name by the
same writer that writes the editor grammar, so the name has one home.

8.4 Colours continue after a refusal. Step::End carries its offset. Reader::repeat
on End(p) keeps the marks it has, moves one character past max(p, at), and
continues the repetition; runs() does the same at the top level until the text
ends. Each restart moves at least one character, so a literal of n bytes restarts
at most n times. rule() marks its span on End as well as on To. The refusal
itself has the diagnostic's squiggle and no colour of its own.

9. Costs and licences

- =~ wasm: minimization shrinks every =~ table (twdemo's UtilityClasses: 781 states, 799,744
  bytes at 1 KB a state). The manifest moves once, in T3.1, every moved row a
  smaller table of an equal language; T3.2 moves no row. Byte-class columns
  (the ponytail note in direct.rs regex_dfa) stay out until a size target exists.
- std/regex size: guess 1152 to about 1900 lines over tracks T1, T2, T3 and T4,
  and regex.rs from 1544 to about 1500 (the derivative engine replaces the NFA and
  the subset construction, and D4 deletes the sentences). [guess]
- Allocs: a bigger std/regex costs every root that imports it at compile time;
  check-allocs will move past 0.1 percent there. Each commit that moves it states
  Allocs-Budget with the gain beside it. compiler_scaling does not move: no new
  walk over the program.
- Fuel: regexredux's patterns are literals, classes and alternations of equal
  length, so leftmost-first changes no count and no replacement [seems right].
  The forward-reverse search removes the restart per offset, so its fuel should
  drop [guess]; T2.1 re-pins it. Lookaround and backreference code runs only for
  patterns that hold them: one branch per search on a flag.
- Speed: the Benchmarks Game table for regexredux, interleaved, best of 5, both
  engines, before and after T2.1 and T2.2. A compiler speed claim for T3.2 runs
  check-speed.sh without incremental.
- Refusal corpus: each lost refusal is a user decision of 2026-11-27 (NonGreedy,
  the (?=..) refusal of schema.rs's test, the meanings of ^ $ \b and the rest);
  each gained one has a witness.

10. Slices, in four tracks

One commit per slice, gates once at each track's tip. A grammar slice changes both
builders in its commit, because both accept one language (decision 410).

Track T1, language and colour (Sonnet with exact briefs; editor and grammar).
- T1.1 refactor(frontend): regex.rs states the catalogue's sentences (D4).
- T1.2 feat(std): every escape is meaningful or refused (3.1), both builders.
- T1.3 feat(std): a class is a set of code points with POSIX names, nesting and
  set operations; . and negated classes take one character in =~ too (D3, Q2).
- T1.4 feat(std): (?:..), named groups, (?#..), flags i m s x (m and the anchors
  wait for T3; until then ^ and $ stay refused as AnchorPending, not bytes).
- T1.5 feat(syntax): scope by rule name less the prefix, the regex vocabulary,
  custom LSP types (8.1 to 8.3).
- T1.6 fix(syntax): colours continue after a refusal (8.4).

Track T2, the std/regex search (Opus).
- T2.1 fix(std): a search is linear: forward and reverse lazy DFAs (D1).
- T2.2 feat(std): leftmost-first and lazy quantifiers. BREAKING (Q1).
- T2.3 feat(std): captures and group by name or number (Pike VM over the span).

Track T3, assertions and containment (Opus, the hard part).
- T3.1 perf(frontend): =~ DFAs are minimal and numbered breadth-first.
- T3.2 refactor(frontend): =~ builds its DFA by derivatives; the manifest does
  not move (licence: the minimal DFA depends on the language alone).
- T3.3 feat(std): lookahead, lookbehind, ^ $ \A \z \Z \b \B in both builders. The
  differential test: every generated pattern, =~ whole match against std/regex
  whole match, plus Rust regex or a JS engine as a third opinion where they agree
  in meaning (open: which is cheaper in the test harness).
- T3.4 fix(frontend): JSON Schema patterns import unanchored and export anchored
  (D5).
- T3.5 docs: language.md, std.md, decisions.md 409 to 411 rewritten.
- T3.6 perf(std): one-character assertions without a pass, only if the bench
  licenses it.

Track T4, backreferences (Opus).
- T4.1 feat(std): the backtracking VM, its budget and trap, \N \k<n> and the other
  spellings, NotRegular in regex.rs.
- T4.2 feat(frontend): =~ with a backreference lowers to std/regex; such a type is
  checked at run time and never proved.
- T4.3 feat(cli): the backtracks row of vyrn why --cost and its inlay hint.

Order: T1, then T2 and T3 in parallel worktrees (T2 touches std/regex's search,
T3 its builder and regex.rs; T3.3 rebases on T2 for std/regex), then T4.

11. Open questions, each with a recommendation

Q1. Leftmost-first for std/regex search. Lazy quantifiers mean nothing under
    leftmost-longest, and every engine the user named is leftmost-first. BREAKING:
    a|ab on ab finds a. Recommend leftmost-first, BREAKING CHANGE in T2.2.
Q2. One meaning of . outside ASCII. Recommend character semantics in both, with
    classes as code point sets; BREAKING for =~ on non-ASCII text, and it deletes
    the last sentence of decision 410.
Q3. Possessive quantifiers and atomic groups. Their meaning is defined by
    backtracking order. Recommend accept them on the backtracking path, marked
    as a backreference is. Berglund and van der Merwe show atomic subgroups keep
    the language regular [guess], so a later linear path is possible.
Q4. Unicode properties \p{..}. They need generated Unicode tables (size and a data
    source). Recommend refuse with PropertyClass now; a later track with a std
    table generator, licensed by wasm size.
Q5. Where =~'s backtracking match lives. Recommend std/regex (one VM), reached by
    a lowering the checker writes, with the compiled program memoized in module
    state. The alternative, a VM in std/runtime, is a second home.
Q6. The step budget. Recommend 1,000,000 steps plus 1,000 per haystack byte per
    search call, one constant pair in std/regex, named in the trap sentence.
Q7. A capturing group inside a lookaround. JS reports it; the bit construction
    loses it. Recommend refuse with a sentence that names (?:..) until a user needs
    it.
Q8. (?i) outside ASCII. Recommend ASCII folding only, stated in the module doc;
    full case folding needs the Q4 tables.
Q9. A flow out of a backreference type into a regular type could be proved with
    the regular superset (each \N replaced by its group's language). Recommend
    not now: no program needs it.
Q10. A refinement type whose language is empty ("a^b"). Recommend a refusal at
    the type, "no string satisfies this pattern", as a value of it cannot exist.
Q11. replaceAll with $1 and ${name}. Recommend replaceAll stays literal, and
    captures returns offsets; a template replacement is a new function only when a
    program asks.
Q12. compile's parameter as an island. A literal passed to std/regex compile would
    be coloured, refused at compile time and costed by vyrn why --cost. Recommend
    yes, in T1.4, if the island type can name a parameter (decision 327 names only
    =~'s).

Sources: Barriere and Pit-Claudel, Linear Matching of JavaScript Regular
Expressions, PLDI 2024, arXiv 2311.17620. Varatalu, Veanes and Ernits, RE#: High
Performance Derivative-Based Regex Matching with Intersection, Complement, and
Restricted Lookarounds, POPL 2025, arXiv 2407.20479.

Decisions (user, 2026-11-27): Q1 leftmost-first and Q2 character semantics, both BREAKING. Q4 \p{..} with generated tables (and full (?i) folding), Q7 captures inside a lookaround, Q11 $1 and ${name} templates in replaceAll: all three included, a fifth track, wasm size measured. Q3, Q5, Q6, Q9, Q10, Q12 as recommended. Q8 follows Q4: full folding.
