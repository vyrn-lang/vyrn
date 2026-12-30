//! The rules of a region with an `else` ([`vyrn_frontend::attempt`]). Its `else` runs where the
//! region's memory runs out, and finds everything outside as it was before the region. So the
//! region may read what is outside, and change it only once it has ended.

use std::collections::BTreeSet;

use crate::lanes::{any_row, bound, joins, path, reads, written};
use vyrn_frontend::core::{rows, Body, Memory, Name, Rhs, Said, St, Use, Val};
use vyrn_frontend::loader::PLACES_OPEN_ELSE;
use vyrn_frontend::rule;

/// Whether `s` opens a region with an `else`, and the line where it does.
pub(crate) fn opens(s: &St) -> Option<usize> {
    match s {
        St::Do {
            rhs: Rhs::Call { callee, .. },
            line,
            ..
        } if callee == PLACES_OPEN_ELSE => Some(*line),
        _ => None,
    }
}

/// What a region of `b` with an `else` does that the `else` could not undo, apart from the
/// effects of its calls (`Judged::row_rules` in [`crate::effects`]): a change of a name from
/// outside it, a move out of one, and a jump out of it.
pub fn refused(b: &Body) -> Vec<Said> {
    let mut out = Vec::new();
    // Every body is asked, and few have such a region.
    if !any_row(b, |s| opens(s).is_some()) {
        return out;
    }
    for f in b.frames() {
        if rows(&f.stmts).any(|(s, _)| opens(s).is_some()) {
            // The region would copy a value that owns heap, and only `.copy()` does that.
            for info in f.names.iter().filter(|i| i.releases) {
                if let Some(name) = vyrn_frontend::attempt::copied(&info.source) {
                    out.push(Said::line(info.line, rule!(ElseChanges, name)));
                }
            }
            lists(f, &f.stmts, &mut out);
        }
    }
    out
}

fn lists(b: &Body, ss: &[St], out: &mut Vec<Said>) {
    for (i, s) in ss.iter().enumerate() {
        let opened = i.checked_sub(1).and_then(|i| opens(&ss[i]));
        match s {
            St::Block {
                body,
                memory: Memory::Placed,
                ..
            } if opened.is_some() => region(b, body, out),
            _ => {}
        }
        s.lists().for_each(|l| lists(b, l, out));
    }
}

/// Calls `f` with each jump in `ss` that leaves it: the word, and the line.
fn leaves(ss: &[St], within: bool, f: &mut dyn FnMut(&'static str, usize)) {
    for s in ss {
        match s {
            St::Break { line, .. } if !within => f("break", *line),
            St::Continue { line, .. } if !within => f("continue", *line),
            St::Return { line, .. } => f("return` or `?", *line),
            St::Loop { body, .. } => leaves(body, true, f),
            _ => s.lists().for_each(|l| leaves(l, within, f)),
        }
    }
}

fn region(b: &Body, body: &[St], out: &mut Vec<Said>) {
    let mut say = |line: usize, rule| {
        let said = Said::line(line, rule);
        if !out.contains(&said) {
            out.push(said);
        }
    };
    leaves(body, false, &mut |what, line| {
        say(line, rule!(ElseLeaves, what))
    });
    let reads = reads(b);
    let mut inner: BTreeSet<Name> = bound(body);
    inner.extend(joins(b, body));
    let source = |n: Name| b.names[n.index()].source.as_str();
    let own = |n: Name| inner.contains(&n) || vyrn_frontend::attempt::is_kept(source(n));
    let mut last = 0;
    for (s, _) in rows(body) {
        last = match s {
            St::Store { line, .. } => *line,
            _ => crate::verdict::line_of(s, b).unwrap_or(last),
        };
        written(s, &mut |p| match path(&reads, p) {
            Some((at, _)) if own(at.0) => {}
            Some((at, _)) => say(last, rule!(ElseChanges, name = source(at.0))),
            // The effects of the region name module state.
            None => {}
        });
        s.operands(&mut |v, u| {
            let (Val::Name(n), Use::Hand | Use::Key | Use::Release) = (v, u) else {
                return;
            };
            let info = &b.names[n.index()];
            if info.releases && !own(*n) {
                say(last, rule!(ElseTakes, name = source(*n)));
            }
        });
    }
}
