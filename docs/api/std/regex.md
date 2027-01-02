# std/regex

A regular expression that searches, counts and replaces.

`=~` only answers whether a whole string matches a constant pattern. The walk
is Vyrn, not a builtin, so every engine runs one source and agrees on offsets
and counts.

The language is `std/regex.syntax`, the one `=~` reads, and a pattern means what
it means there: `.` is any character but `\n` and `\r`. `\d`, `\w`, `\s` and `\h`
are shorthands, their capitals negate them, and `\N` is any character but `\n`. `\t`,
`\n`, `\r`, `\f`, `\v`, `\a`, `\e` and `\cX` are control characters, and `\xHH`,
`\x{H..}`, `\uHHHH`, `\u{H..}` and `\o{O..}` are code points. `\R` is a line
break, `\Q` quotes the text up to `\E` or the end, and a backslash before ASCII
punctuation makes it literal. Every other escape is refused. `{m,n}` repeats a
term `m` to `n` times, each count at most 255, and a `?` after a repeat or a
count makes it lazy. `(?:..)` groups without a name, `(?<n>..)`, `(?P<n>..)`
and `(?'n'..)` name a group, and `(?#..)` is a comment.
The flags `i` (ASCII case folding), `s` (`.` takes `\n` and `\r`) and `m` hold
for the rest of a group after `(?ims-ims)`, or inside `(?ims-ims:..)`, and the
empty pattern matches the empty string. A pattern with no backreference is a
Thompson NFA with no backtracking, so the time of one search is linear in the
pattern size times the text it reads. A search runs it as two lazy DFAs, one forward
to a match's end and one back to its start: one table read per byte. It reads on
until no match it prefers is possible, so `count` and `replaceAll` of `a*b|a` read a
run of `a` to its end for each `a` in it, which takes the square of its length.

`\1` to `\99`, `\gN` and `\g{N}` refer to a group by number, `\g{-N}` to the Nth
group opened before it, and `\k<n>`, `\k'n'`, `\k{n}` and `(?P=n)` by name. A
backreference matches the text its group spans, or the empty string if the
group has not closed or took no part; under `i` it folds ASCII case. A reference
to a group the pattern does not have is refused. `(?>..)` is an atomic group,
which keeps the first way its body matches, and a `+` after a repeat or a count
makes it possessive, an atomic group around it. A search of a pattern with a
backreference, an atomic group or a possessive repeat backtracks from each
offset in turn, which takes time exponential in the pattern in the worst case,
so one call of `find`, `count`, `replaceAll` or `captures` takes at most
1000000 steps and 1000 more per byte of the haystack, where 8 bytes a
backreference compares are one step, and past them it traps with `a backtracking pattern ran past its step budget of N steps`. A repeat
that comes back to its loop at the offset it left it ends there, as a thread
the NFA drops.

`(?=..)`, `(?!..)`, `(?<=..)` and `(?<!..)` look ahead and behind, nested to any
depth, and see the whole text, before `from` too. `^` and `$` are the text's ends,
or a line's under `m`; `\A` and `\z` are the text's ends, and `\Z` is the end
or a final `\n`. `\b` is a word boundary and `\B` any other position, `\<` and
`\b{start}` a word's start, `\>` and `\b{end}` its end, and `\b{start-half}` and
`\b{end-half}` the side of each that is not a word character. A search of a pattern
with an assertion steps the NFA, not the lazy DFAs, beside one pass per lookaround
body over the text the search reads: the time stays linear. A capturing group inside
a lookaround is refused.

`captures` gives a match's groups, numbered from 1 in the order of their `(`;
`(?:..)` and `(?i:..)` do not count. `group` and `named` read one.

Leftmost-first, as Perl, PCRE and RE2 match: of the matches that start
leftmost, the one the pattern prefers, so an earlier alternative wins, a greedy
repeat takes as much as it can and a lazy one as little. `a|ab` against `ab`
matches `a`.

A class is a set of code points: it unites its members, ranges, POSIX classes
such as `[:alpha:]` and nested classes, and `&&`, `--` and `~~` intersect,
subtract and take the symmetric difference of the unions beside them. A literal,
a class and `.` each match one whole character, so offsets are bytes and every
match starts and ends on a character boundary.

## Regex

```vyrn
type Regex = { fwd: Program, rev: Program, names: Array<String>, looks: Array<Look>, backtrack: Bool }
```

A compiled pattern: `fwd` is the pattern after a loop over any byte, so a forward
pass finds where the leftmost match ends, and `rev`, its reverse, reads that match
back to its start. A pattern with a backreference is searched by backtracking
over `fwd`, and its `rev` serves only its regular lookahead bodies.

## Match

```vyrn
type Match = { at: Int64, end: Int64 }
```

One match: a half-open byte range of the haystack.

## matchesWhole

```vyrn
fn matchesWhole(hay: String, pattern: String) -> Bool
```

Whether all of `hay` matches `pattern`, which the compiler has checked: `=~`
over a pattern only the backtracking search matches calls it. It traps past the
step budget, as a search does.

ponytail: compiles the pattern on every call. A memo in module state costs
every search of this module 22% more fuel (regexredux, 2026-11-28); a memo the
emitter owns, one slot per pattern, if a program matches often.

## Regex.compile

```vyrn
fn Regex.compile(pattern: String) -> Result<Regex, String>
```

Compiles `pattern`, or says what is wrong with it. Compile once and search
often: the whole cost of a pattern is paid here.

## Regex.find

```vyrn
fn Regex.find(self: Regex, hay: String, from: Int64 = 0) -> Option<Match>
```

The first match at or after `from`, or `None`. A match starts at a character, so a
`from` inside one searches from the next. It reads `hay` from there to the match's
end, and back to its start.

## Regex.count

```vyrn
fn Regex.count(self: Regex, hay: String) -> Int64
```

How many non-overlapping matches there are in `hay`: `aa` in `aaa` is one. An
empty match advances by one character. Each match is a search of its own, so a
pattern that reads far past its matches, as `a*b|a` does, takes the square of the
time.

## Regex.replaceAll

```vyrn
fn Regex.replaceAll(self: Regex, hay: String, with: String) -> String
```

`hay` with every non-overlapping match replaced by `with`, taken literally:
`$1` is two characters, not a group.

## Regex.captures

```vyrn
fn Regex.captures(self: Regex, hay: String, from: Int64 = 0) -> Option<Captures>
```

The first match at or after `from` and its groups, or `None`. The groups cost a
Thompson simulation over the match alone; a backtracking search has them.

## Captures

```vyrn
type Captures = { whole: Match, spans: Array<Int64>, names: Array<String> }
```

A match and the span of each group of its pattern that took part in it.

## Captures.group

```vyrn
fn Captures.group(self: Captures, k: Int64) -> Option<Match>
```

Group `k`: the whole match for 0, or `None` if the group took no part or the
pattern does not have it.

## Captures.named

```vyrn
fn Captures.named(self: Captures, name: String) -> Option<Match>
```

The group with this name, or `None`.
