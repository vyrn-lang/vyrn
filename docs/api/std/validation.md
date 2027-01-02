# std/validation

What a failed `where` reports, and the generators of `validate`, `checkRules`
and `rulesOf`. None of the three needs an import.

```vyrn
import { print } from "std/io"

type SignUp = {
    name: String where filled: value.byteLength > 0,
    age: Int64 where adult: value >= 18,
}

type Draft = { name: String, age: Int64 }

fn main() -> Int64 {
    match validate<SignUp>(Draft { name: "", age: 12 }) {
        Valid(form) => print(form.name),
        Invalid(issues) => {
            for i in issues {
                print("\{i.path}: \{i.rule}")
            }
        }
    }
    return 0
}
```

| Call | Answer |
| --- | --- |
| `validate<T>(v)` | `Valid` with a `T`, or `Invalid` with an `Issue` for each rule that failed. |
| `checkRules<T>(v)` | A `RuleCheck` for each rule of `T`, the kept ones included. |
| `rulesOf<T>()` | The same list with no value: no rule is checked. |

`v` has the fields of `T` without their rules, so a form's draft is an ordinary
record. A union of records and a type that holds itself are checked where a
value is made, so `v` holds them as they are and no list names their rules.

A rule that may trap, as `value[0] == 'a'` may on an empty array, is checked only
if each rule before it holds. A rule of a record is checked if the fields it
reads are valid, whatever the others are.

An answer to a stranger has a largest size. `validate` and `fromJson` stop at about
1,000 issues, enough for a person to see what is wrong with a large import. A path
and a message show a key of a `Map` up to its first 64 bytes, which hold a UUID or a
SHA-256 in hexadecimal, and then an ellipsis. Two longer keys that start alike have
one path. `checkRules` shortens keys too, and lists every rule. A path is the names of
fields and keys with a `.` between them, `[3]` for an element and `["a.b"]` for a key
that is empty or has a `.` or a `[`.

## issue

```vyrn
fn issue(path: String, rule: String, text: String) -> Issue
```

An issue a program words itself: `text` is its English sentence.

## pushRule

```vyrn
fn pushRule(iss: modify Array<Issue>, path: String, rule: String, values: consume Map<String, Int64>) -> Unit
```

Adds the failed `rule` at `path` to `iss`.

## pushCheck

```vyrn
fn pushCheck(out: modify Array<RuleCheck>, path: String, rule: String, values: consume Map<String, Int64>, state: Int64) -> Unit
```

Adds `rule` to `out`, as `state` says: 0 for not checked, 1 for kept, 2 for failed.

## issuesOf

```vyrn
fn issuesOf(out: Array<RuleCheck>) -> Array<Issue>
```

The issues of the failed rules in `out`.

## fieldPath

```vyrn
fn fieldPath(path: String, name: String) -> String
```

`path` and the field `name` below it.

## keyPath

```vyrn
fn keyPath(path: String, key: String) -> String
```

`path` and the entry `key` of a `Map` below it, as `shownKey` shows it: `hosts.main`,
and `hosts["a.b"]` for a key that is empty or has a `.` or a `[`. So two places never
share a path, unless `shownKey` cuts both keys to one text.

## shownKey

```vyrn
fn shownKey(key: String) -> String
```

`key` as an issue shows it: whole up to 64 bytes, and otherwise its first characters
in at most 64 bytes and an ellipsis. The sender chooses a key, and each issue below it
holds a copy.

## mostIssues

```vyrn
fn mostIssues() -> Int64
```

How many issues a value may cause before the rest of its arrays and maps is skipped.

## putUnder

```vyrn
fn putUnder(out: modify Array<RuleCheck>, start: Int64, place: String) -> Unit
```

Puts `place` before the path of each rule in `out` from `start` on. So a map builds
no path for an entry that reports nothing.

## validators

```vyrn
fn validators(t: TypeArg) -> Code
```

Writes `validate` for each root.

## ruleChecks

```vyrn
fn ruleChecks(t: TypeArg) -> Code
```

Writes `checkRules` for each root.

## ruleLists

```vyrn
fn ruleLists(t: TypeArg) -> Code
```

Writes `rulesOf` for each root.

## rulesOver

```vyrn
fn rulesOver(rules: Array<TypeRule>, value: Array<Code>) -> Array<Code>
```

The call that decides each of `rules` over the members `value`.

## ruleCalls

```vyrn
fn ruleCalls(n: TypeNode, value: Array<Code>) -> Array<Code>
```

The call that decides each rule of the node `n` over `value`: the whole value alone,
or one of each member.

## ruleSteps

```vyrn
fn ruleSteps(rules: Array<TypeRule>, holds: Array<Code>, ready: Array<Code>, at: Code, checks: Bool) -> Code
```

The statements that ask each of `rules` by its call in `holds` and report at `at`:
each failed one to `iss`, or where `checks`, to `out`, and each one if `all`.
`ready[k]` says whether member `k` has a value. They write `sure`, which is true while
each rule so far was checked and holds.
