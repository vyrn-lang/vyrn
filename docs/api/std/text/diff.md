# std/text/diff

What changed between two texts: lines, words, and patches as git writes them.

```vyrn
import { fileDiff, patchText } from "std/text/diff"

fn changes(before: String, after: String) -> String {
    return patchText(fileDiff("notes.txt", before, after))
}
```

`fileDiff` compares two texts and `patchFiles` reads a patch, such as the answer of
`git diff`. Both give a `FileDiff`: its rows in order, and the hunks that show them.
`splitRows` puts the rows of a hunk side by side, and `wordMarks` finds the words a
changed line keeps.

Lines that occur once in both texts anchor the comparison, and between two anchors it is
the shortest one (Myers, 1986). Past 1,000 changes between two anchors it goes on from the
furthest place it reached, so its time grows with the length of the texts. The result is
right either way: it only shows more lines than it has to.

## DiffRow

```vyrn
type DiffRow = { sign: UInt8, old: Int64, new: Int64 }
```

A row of a diff: `' '` for a line of both texts, `'-'` for one that is gone and `'+'` for
a new one. `old` and `new` index the lines of the texts. A new row's `old` is the line it
stands before, and so is the `new` of a row that is gone.

## Hunk

```vyrn
type Hunk = { from: Int64, to: Int64, oldFirst: Int64, newFirst: Int64, skipped: Int64, heading: String }
```

The rows `from..to` of a diff, which are shown together. `skipped` lines of both texts
are left out before it. `oldFirst` and `newFirst` are the numbers of its first line,
from 1, and `heading` is what git writes after them.

## FileChange

```vyrn
type FileChange = "added" | "deleted" | "modified" | "renamed" | "same"
```

What became of a file.

## FileDiff

```vyrn
type FileDiff = { name: String, was: String, change: FileChange, binary: Bool, oldLines: Array<String>, newLines: Array<String>, oldCut: Bool, newCut: Bool, rows: Array<DiffRow>, hunks: Array<Hunk> }
```

One file's changes. `was` is its name before. A file that is "added" and has another `was`
is a copy of that one. The lines are all of a text for `fileDiff`,
and the ones the patch shows for `patchFiles`. `binary` says that the patch shows none.
`oldCut` and `newCut` say that the last line of a text has no newline after it.

## SplitRow

```vyrn
type SplitRow = { left: Int64, right: Int64 }
```

Two rows side by side, by their index, or -1 for none.

## Mark

```vyrn
type Mark = { start: Int64, stop: Int64 }
```

A part of a line, in bytes.

## partners

```vyrn
fn partners(a: Array<String>, b: Array<String>) -> Array<Int64>
```

The partner in `b` of each text of `a`, or -1. The partners are in order, so the texts
with one are a common subsequence.

## diffRows

```vyrn
fn diffRows(a: Array<String>, b: Array<String>) -> Array<DiffRow>
```

The rows of the diff from `a` to `b`: what is gone stands before what is new.

## fileDiff

```vyrn
fn fileDiff(name: String, before: String, after: String, around: Int64 where value >= 0 = 3) -> FileDiff
```

The changes from the text `before` to the text `after` of the file `name`, with `around`
lines before and after each. A file with no text before is "added". One with no text after
is "modified", because its patch would delete an empty file that is still there: a program
that deleted the file sets `change` to "deleted".

## hunksOf

```vyrn
fn hunksOf(rows: Array<DiffRow>, around: Int64 where value >= 0) -> Array<Hunk>
```

The hunks of `rows`: each change with `around` rows before and after it. Two that touch are one.

## countOf

```vyrn
fn countOf(d: FileDiff, sign: UInt8) -> Int64
```

How many rows of `d` have the sign `sign`.

## splitRows

```vyrn
fn splitRows(d: FileDiff, h: Hunk) -> Array<SplitRow>
```

The rows of `h` side by side: a line of both texts stands on both sides, and the lines a
change removes stand beside the ones it adds.

## withoutHunk

```vyrn
fn withoutHunk(d: FileDiff, h: Hunk) -> String
```

The text after the change with the rows of `h` as they were before it. Of a patch, it is
the lines that the patch shows.

## WordMarks

```vyrn
type WordMarks = { old: Array<Mark>, new: Array<Mark> }
```

What two versions of a line do not share: the parts of the old one and of the new one.

## wordMarks

```vyrn
fn wordMarks(old: String, new: String) -> WordMarks
```

The parts of `old` and `new` that differ, by word. Two parts with a blank between them are
one. Lines that share less than a third of their text have no marks, since marks over
nearly all of a line show nothing.

## patchText

```vyrn
fn patchText(d: FileDiff) -> String
```

`d` as a patch, the way `git diff` writes one. A file with no changes is "".

## patchFiles

```vyrn
fn patchFiles(text: String) -> Array<FileDiff>
```

The files of the patch `text`: the answer of `git diff` or `diff -u`, or a file of
GitHub's `.diff`. A line that belongs to no hunk and names nothing, such as a commit's
message, is passed over, so any text has an answer.
