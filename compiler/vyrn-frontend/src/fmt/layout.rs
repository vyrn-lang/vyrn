//! Where the formatter's lines break and how deep each one sits.
//!
//! The grammar says what a list is and what stands on its own: [`recognizer::layout`]
//! returns every `many` and every `list` the file matched. A `many` has nothing between
//! its items, so each takes a line; a `list` breaks where it does not fit. This module
//! knows no rule of the language by itself beyond its brackets and its operators.

use super::{Breaks, Item, Kind, Style, Text};
use crate::lexer::Tok;
use crate::recognizer::{self, Form, Group};

/// The layout of a file, by item.
pub struct Layout {
    /// The newlines before the item: 0, 1 or 2.
    pub nl: Vec<u8>,
    /// The depth of the line the item starts.
    pub depth: Vec<u16>,
    /// Whether a `,` follows the item that the source does not hold.
    pub comma: Vec<bool>,
    /// Whether the item, a `,`, goes.
    pub gone: Vec<bool>,
    /// Where the text that starts at the item and is printed as written stops, or 0.
    pub held: Vec<u32>,
}

const NONE: u32 = u32::MAX;

/// The comment that keeps the text of the statement or the declaration under it.
const HOLD: &str = "// fmt: skip";

/// Which bracket an item is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Opens,
    Closes,
    Neither,
}

struct Lay<'a> {
    text: &'a Text<'a>,
    items: &'a [Item],
    style: &'a Style,
    /// The width of each item, and of the space before it.
    width: Vec<u32>,
    space: &'a [bool],
    side: Vec<Side>,
    /// The bracket each bracket pairs with, and the bracket each item is in.
    pair: Vec<u32>,
    within: Vec<u32>,
    /// Whether the item starts an element of the list it is in.
    starts: Vec<bool>,
    /// Whether the item starts an item of a `many`.
    whole: Vec<bool>,
    /// Whether the item starts one of a `many` with no brace of its own, whose items share
    /// a line where they fit.
    soft: Vec<bool>,
    /// Whether the item is in the `<..>` of a type, whose commas break no line.
    angled: &'a [bool],
    /// Whether the item starts a link of a chain.
    link: Vec<bool>,
    /// Whether the item starts a clause of a head: a `where`, or one the grammar names.
    clause: Vec<bool>,
    /// The opener of a list that takes a `,` after its last element.
    listed: Vec<bool>,
    /// The list an opener opens.
    group: Vec<Option<Group>>,
    /// The opener of a body, a brace whose items each take a line.
    body: Vec<Option<Group>>,
    /// The depth of the line each opener stands on.
    sits: Vec<u16>,
    /// Whether the text was left unread, so its lines stay.
    unread: Vec<bool>,
    out: Layout,
}

/// Lays out `items`, whose tokens are `tokens`. `space` says whether a space goes before
/// an item on the line of the one before it, and `kept` which `;` stay.
pub fn layout(
    text: &Text,
    space: &[bool],
    dropped: &[bool],
    angled: &[bool],
    style: &Style,
) -> Layout {
    let items = &text.items[..];
    let n = items.len();
    let mut lay = Lay {
        text,
        items,
        style,
        width: (0..n).map(|i| chars(text.text(i))).collect(),
        space,
        side: (0..n)
            .map(|i| match text.tok(i) {
                Some(Tok::LParen | Tok::LBracket | Tok::LBrace) => Side::Opens,
                Some(Tok::RParen | Tok::RBracket | Tok::RBrace) => Side::Closes,
                _ => Side::Neither,
            })
            .collect(),
        pair: vec![NONE; n],
        within: vec![NONE; n],
        starts: vec![false; n],
        whole: vec![false; n],
        soft: vec![false; n],
        angled,
        link: vec![false; n],
        clause: (0..n).map(|i| text.tok(i) == Some(&Tok::Where)).collect(),
        listed: vec![false; n],
        group: vec![None; n],
        body: vec![None; n],
        sits: vec![0; n],
        unread: vec![false; n],
        out: Layout {
            nl: vec![0; n],
            depth: vec![0; n],
            comma: vec![false; n],
            gone: vec![false; n],
            held: vec![0; n],
        },
    };
    for (i, d) in dropped.iter().enumerate() {
        if *d {
            lay.width[i] = 0;
        }
    }
    lay.brackets();
    lay.author();
    lay.grammar(dropped);
    lay.hold();
    lay.tidy();
    // A break moves the lines beside it, which may then need one. Each round only adds
    // breaks, so the last one adds none.
    loop {
        let broken = |lay: &Lay| lay.out.nl.iter().filter(|nl| **nl > 0).count();
        let before = broken(&lay);
        lay.operators();
        lay.wrap();
        if broken(&lay) == before {
            break;
        }
    }
    lay.apart();
    lay.out
}

fn chars(s: &str) -> u32 {
    match s.is_ascii() {
        true => s.len() as u32,
        false => s.chars().count() as u32,
    }
}

impl Lay<'_> {
    /// The token the item `i` is; a comment and a doc line are none.
    fn tok(&self, i: usize) -> Option<&Tok> {
        self.text.tok(i)
    }

    fn opens(&self, i: usize) -> bool {
        self.side[i] == Side::Opens
    }

    fn closes(&self, i: usize) -> bool {
        self.side[i] == Side::Closes
    }

    fn is(&self, i: usize, t: &Tok) -> bool {
        self.tok(i) == Some(t)
    }

    fn brackets(&mut self) {
        let mut open: Vec<u32> = Vec::new();
        for i in 0..self.items.len() {
            if self.closes(i) {
                if let Some(o) = open.pop() {
                    self.pair[o as usize] = i as u32;
                    self.pair[i] = o;
                }
            }
            self.within[i] = open.last().copied().unwrap_or(NONE);
            if self.opens(i) {
                open.push(i as u32);
            }
        }
    }

    /// The source's own line breaks. A comment ends its line in every style.
    fn author(&mut self) {
        for i in 1..self.items.len() {
            let gap = self.items[i]
                .line
                .saturating_sub(self.items[i - 1].end_line)
                .min(2) as u8;
            // A string on the line of the name before it may be a tagged template.
            let tag = matches!(self.tok(i - 1), Some(Tok::Ident(_)))
                && matches!(self.tok(i), Some(Tok::Str(_) | Tok::TemplateStr { .. }));
            let own = self.tok(i - 1).is_none() || self.tok(i).is_none() || tag;
            self.out.nl[i] = match self.style.breaks {
                Breaks::Keep => gap,
                // A blank line stays; a line break is laid out again.
                Breaks::Fit if gap == 2 => 2,
                Breaks::Fit => u8::from(own && gap > 0),
            };
            if self.tok(i - 1).is_none() && self.out.nl[i] == 0 {
                self.out.nl[i] = 1;
            }
        }
    }

    fn prev(&self, i: usize) -> Option<usize> {
        (0..i).rev().find(|&j| self.tok(j).is_some())
    }

    /// Marks what the grammar's lists say, and breaks each body that holds more than a
    /// line may.
    fn grammar(&mut self, dropped: &[bool]) {
        let text = self.text;
        let n = self.items.len() as u32;
        let item = |t: u32| text.at.get(t as usize).copied().unwrap_or(n) as usize;
        // The items each `many` holds, taken from the end: an inner list closes first.
        let mut firsts: Vec<(Group, usize)> = Vec::new();
        // The items of each brace so far, and where its last `many` stopped: a brace may
        // hold more than one.
        let mut bodies: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        let (mut elements, mut after) = (Vec::new(), Vec::new());
        for l in &text.laid {
            let (from, to) = (item(l.from), item(l.to));
            match l.form {
                Form::Item => {
                    firsts.push((l.group, from));
                    // The comments before the next item are no part of this one.
                    let last = text.at.get((l.to as usize).wrapping_sub(1));
                    self.held(from, last.map_or(to, |&i| i as usize + 1));
                }
                Form::Unread => (from..to).for_each(|i| self.unread[i] = true),
                Form::Whole => {
                    if from < self.items.len() {
                        match l.group.called() {
                            "clauses" => self.clause[from] = true,
                            _ => self.step(from, l.group),
                        }
                    }
                }
                Form::Element => elements.push(from),
                Form::After => after.push((from + 1, l.group)),
                Form::Link => {
                    if from < self.items.len() {
                        self.link[from] = true;
                    }
                }
                Form::List => {
                    if from < to {
                        if let Some(o) = self.prev(from) {
                            if self.pair[o] as usize == to {
                                // `(a, b,) -> x` is no lambda.
                                self.listed[o] = l.group != Group::Lambda;
                                self.group[o] = Some(l.group);
                            }
                        }
                    }
                }
                Form::Lines => {
                    let cut = (firsts.iter())
                        .rposition(|&(g, f)| g != l.group || f < from)
                        .map_or(0, |p| p + 1);
                    let mine: Vec<usize> = (firsts.drain(cut..))
                        .map(|(_, f)| f)
                        .filter(|&f| !dropped.get(f).copied().unwrap_or(false))
                        .collect();
                    while bodies.last().is_some_and(|b| b.0 > from || b.1 < from) {
                        bodies.pop();
                    }
                    let goes_on = bodies.last().is_some_and(|b| b.1 == from);
                    let opens = self.prev(from).filter(|&o| self.is(o, &Tok::LBrace));
                    for &f in &mine {
                        self.starts[f] = true;
                        self.whole[f] = true;
                    }
                    if goes_on || opens.is_some_and(|o| self.pair[o] != NONE) {
                        let (o, mut all) = match goes_on {
                            true => bodies.pop().map(|b| (b.0, b.2)).unwrap_or_default(),
                            false => (opens.unwrap_or_default(), Vec::new()),
                        };
                        all.extend(mine);
                        if !all.is_empty() {
                            self.body[o] = Some(l.group);
                            self.fill_body(o, &all);
                        }
                        bodies.push((o, to, all));
                    } else if !declares(l.group) {
                        mine.iter().for_each(|&f| self.soft[f] = true);
                    } else {
                        for &f in &mine {
                            self.out.nl[f] = self.out.nl[f].max(u8::from(f > 0));
                        }
                    }
                }
            }
        }
        self.out.nl[0] = 0;
        // A `,` and an opener start an element.
        let mut parted = vec![false; self.items.len()];
        for f in elements.into_iter().filter(|&f| f < self.items.len()) {
            parted[f] = !self.angled[f];
        }
        for (mut f, group) in after {
            while f < self.items.len() && self.items[f].kind == Kind::Comment {
                f += 1;
            }
            // A `,` in a bracket whose list has its own is no part of that list.
            if f < self.items.len() && self.within[f] != NONE && !self.closes(f) {
                let o = self.within[f] as usize;
                if !self.listed[o] && !self.angled[f] {
                    parted[f] = true;
                    self.group[o].get_or_insert(group);
                }
            }
        }
        let mut noted = vec![false; self.items.len() + 1];
        let mut before = None;
        for i in 1..self.items.len() {
            if self.tok(i - 1).is_some() {
                before = Some(i - 1);
            }
            let Some(p) = before else { continue };
            let after = self.opens(p) || parted[i] || self.unread[i] && self.is(p, &Tok::Comma);
            // A doc or an annotation stands before what it is about.
            let doc = self.items[i - 1].kind == Kind::Doc;
            if (after || doc) && !self.closes(i) {
                self.starts[i] = true;
            }
            if self.starts[p] && self.is(p, &Tok::At) {
                noted[self.within[p].wrapping_add(1) as usize] = true;
            } else if self.starts[i] {
                noted[self.within[i].wrapping_add(1) as usize] = false;
            }
            if noted[self.within[i].wrapping_add(1) as usize]
                && self.out.nl[i] > 0
                && !self.closes(i)
            {
                self.starts[i] = true;
                noted[self.within[i].wrapping_add(1) as usize] = self.is(i, &Tok::At);
            }
        }
        // The last arm of a `match` takes one where its value is no body.
        for o in 0..self.items.len() {
            if self.body[o].is_some_and(|g| g.called() == "arms") && self.pair[o] != NONE {
                let last = self.prev(self.pair[o] as usize);
                let body = |l: usize| {
                    self.is(l, &Tok::RBrace) && self.body[self.pair[l] as usize].is_some()
                };
                self.listed[o] = last.is_some_and(|l| l > o && !body(l) && !dropped[l]);
            }
        }
        // An array literal takes a `,` after its last element; an index does not.
        for o in 0..self.items.len() {
            let literal = self.space[o] || self.prev(o).is_some_and(|p| self.opens(p));
            let empty = self.pair[o] as usize == o + 2 && self.is(o + 1, &Tok::Colon);
            if self.is(o, &Tok::LBracket) && literal && !empty {
                self.listed[o] = true;
            }
        }
        // Fields on lines of their own leave the lines of the braces.
        for i in 1..self.items.len() {
            let o = self.within[i];
            let field = self.starts[i] && self.out.nl[i] > 0 && o != NONE;
            if field && self.is(o as usize, &Tok::LBrace) && !self.unread[i] {
                self.open_up(o as usize);
            }
        }
        self.most(&parted);
        // A body inside a body, and a second body of one statement, break them all.
        let mut stack: Vec<(usize, Option<usize>)> = vec![(usize::MAX, None)];
        for i in 0..self.items.len() {
            if self.starts[i] {
                if let Some(top) = stack.last_mut() {
                    top.1 = None;
                }
            }
            if self.opens(i) {
                if self.body[i].is_some() {
                    for &(o, _) in &stack {
                        if o != usize::MAX && self.body[o].is_some() {
                            self.open_up(o);
                        }
                    }
                    if let Some(top) = stack.last_mut() {
                        if let Some(first) = top.1.replace(i) {
                            self.open_up(first);
                            self.open_up(i);
                        }
                    }
                }
                stack.push((i, None));
            } else if self.closes(i) && stack.len() > 1 {
                stack.pop();
            }
        }
    }

    /// Gives each of the items `firsts` of the body `o` opens a line, where the body holds
    /// more than one line may or the author opened it.
    fn fill_body(&mut self, o: usize, firsts: &[usize]) {
        let docs = firsts.iter().any(|&f| self.tok(f).is_none());
        // A body the author opened stays open in every style.
        let open = (self.items.get(o + 1)).is_some_and(|i| i.line > self.items[o].end_line);
        if firsts.len() > usize::from(self.style.short_bodies) || docs || open {
            self.explode(o, firsts);
        }
    }

    /// Starts one of the steps a brace holds in a fixed order at `i`.
    fn step(&mut self, i: usize, group: Group) {
        let o = self.within[i];
        if o != NONE {
            self.starts[i] = true;
            self.body[o as usize] = Some(group);
            self.explode(o as usize, &[i]);
        }
    }

    /// Keeps the text of the item from `from` to `to` where [`HOLD`] stands above it.
    fn held(&mut self, from: usize, to: usize) {
        let held = from > 0
            && from < to
            && self.items[from - 1].kind == Kind::Comment
            && self.text.text(from - 1) == HOLD;
        // A doc line is an item of its own in a body, and belongs to the next one.
        let docs = from > 0 && self.items[from - 1].kind == Kind::Doc;
        let top = docs.then(|| {
            (0..from)
                .rev()
                .take_while(|&i| self.items[i].kind == Kind::Doc)
                .last()
        });
        if held {
            self.out.held[from] = to as u32;
        } else if let Some(top) = top.flatten().filter(|&t| self.out.held[t] as usize == from) {
            self.out.held[top] = to as u32;
        }
    }

    /// Takes the breaks out of the text that is kept as written.
    fn hold(&mut self) {
        let mut i = 0;
        while i < self.items.len() {
            let end = self.out.held[i] as usize;
            for j in i + 1..end {
                self.out.nl[j] = 0;
                self.out.held[j] = 0;
                self.starts[j] = false;
                self.listed[j] = false;
            }
            i = end.max(i + 1);
        }
    }

    /// Breaks each list that holds more items than the style has on one line.
    fn most(&mut self, parted: &[bool]) {
        if self.style.most.is_empty() {
            return;
        }
        for o in 0..self.items.len() {
            let Some(g) = self.group[o] else { continue };
            let Some((_, most)) = self.style.most.iter().find(|(l, _)| l == g.called()) else {
                continue;
            };
            let c = (self.pair[o] as usize).min(self.items.len());
            let rest: Vec<usize> = (o + 2..c)
                .filter(|&i| parted[i] && self.within[i] as usize == o)
                .collect();
            if rest.len() < *most as usize {
                continue;
            }
            self.open_up(o);
            let fills = self.fills(o as u32);
            let mut row = 1;
            for i in rest {
                if self.out.nl[i] > 0 || !fills || row >= *most {
                    self.brk(i);
                    row = 0;
                }
                row += 1;
            }
        }
    }

    /// Breaks after the opener `o` and before its closer.
    fn open_up(&mut self, o: usize) {
        let c = self.pair[o];
        if c == NONE || c as usize == o + 1 {
            return;
        }
        let first = o + 1;
        if self.tok(first).is_some() {
            self.brk(first);
        }
        self.brk(c as usize);
        if self.listed[o] {
            self.trail(o);
        }
    }

    fn explode(&mut self, o: usize, firsts: &[usize]) {
        self.open_up(o);
        for &f in firsts {
            // A comment before the item, on its own line, already starts one.
            self.brk(f);
        }
    }

    fn brk(&mut self, i: usize) {
        self.out.nl[i] = self.out.nl[i].max(1);
    }

    /// Settles the breaks the brackets ask for: a closer breaks where its opener does, a
    /// body's `{` and an `else` join the line before, and no blank line touches a bracket.
    fn tidy(&mut self) {
        for i in 1..self.items.len() {
            if self.unread[i] {
                continue;
            }
            let after_comment = self.tok(i - 1).is_none();
            if self.opens(i - 1) && self.out.nl[i] > 1 {
                self.out.nl[i] = 1;
            }
            if self.closes(i) {
                let o = self.pair[i];
                let opened = o != NONE && o as usize + 1 < i && self.broken(o as usize);
                self.out.nl[i] = u8::from(opened || after_comment);
            } else if !after_comment
                && (self.is(i, &Tok::Else) || self.body[i].is_some() && !self.starts[i])
            {
                self.out.nl[i] = 0;
            }
        }
        for o in 0..self.items.len() {
            if self.listed[o] {
                self.trail(o);
            }
        }
    }

    /// Whether the opener `o` ends its line.
    fn broken(&self, o: usize) -> bool {
        let mut i = o + 1;
        while i < self.items.len() && self.tok(i).is_none() && self.out.nl[i] == 0 {
            i += 1;
        }
        i < self.items.len() && self.out.nl[i] > 0
    }

    /// Sets the `,` after the last element of the list `o` opens.
    fn trail(&mut self, o: usize) {
        let c = self.pair[o];
        if c == NONE {
            return;
        }
        let c = c as usize;
        let Some(last) = self.prev(c).filter(|&l| l > o) else {
            return;
        };
        if self.unread[last] {
            return;
        }
        let has = self.is(last, &Tok::Comma);
        let broken = self.out.nl[c] > 0;
        if has {
            let stays = broken && self.style.trailing_comma;
            self.out.gone[last] = !stays;
            self.width[last] = u32::from(stays);
        } else if !has && broken && self.style.trailing_comma {
            self.out.comma[last] = true;
        }
    }

    /// Goes through the lines in order, sets how deep each one sits and breaks a line that
    /// is too long at its outermost place, until it fits or has none.
    fn wrap(&mut self) {
        let n = self.items.len();
        let mut s = 0;
        while s < n {
            let (depth, hang) = self.depth_of(s);
            self.out.depth[s] = depth;
            let mut e = self.line_end(s);
            let mut tries = 0;
            while self.too_wide(s, e, depth) && tries < 64 {
                if self.unread[s] || self.out.held[s] > 0 || !self.split(s, e, depth) {
                    break;
                }
                e = self.line_end(s);
                tries += 1;
            }
            // The `{` of a head that took more than one line stands alone where the style
            // says it does.
            if self.style.brace_alone && hang && e - s > 1 && !self.unread[s] {
                let last = (s..e).rev().find(|&i| self.tok(i).is_some());
                if let Some(b) = last.filter(|&b| b > s && self.heads(b)) {
                    if self.within[b] == self.within[s] && self.tok(b - 1).is_some() {
                        self.brk(b);
                        e = b;
                    }
                }
            }
            for i in s..e {
                if self.opens(i) {
                    // A body belongs to its statement, not to the last line of the head.
                    // The branch after a `}` stands where that one does.
                    let branch = self.is(s, &Tok::RBrace) && self.within[s] == self.within[i];
                    let body = self.is(i, &Tok::LBrace) && !branch && self.leads(i, s);
                    self.sits[i] = if body { self.base(i) } else { depth };
                }
            }
            s = e;
        }
    }

    /// Whether `b` opens the body of a statement or a declaration, not an expression's.
    fn heads(&self, b: usize) -> bool {
        matches!(self.body[b], Some(g) if g != Group::Match)
            && self
                .prev(b)
                .is_some_and(|p| !matches!(self.tok(p), Some(Tok::Arrow | Tok::FatArrow)))
    }

    /// How deep the line that starts at `s` sits, and whether it goes on from the line
    /// before.
    fn depth_of(&self, s: usize) -> (u16, bool) {
        let mut first = s;
        while first < self.items.len() && self.tok(first).is_none() && self.out.held[first] == 0 {
            first += 1;
        }
        let base = self.base(s);
        if first >= self.items.len() || self.closes(first) {
            return match first == s {
                true => (
                    self.pair
                        .get(s)
                        .map_or(0, |&o| self.sits.get(o as usize).copied().unwrap_or(0)),
                    false,
                ),
                false => (base, false),
            };
        }
        let fresh = self.starts[first] || self.starts[s] || self.unread[first] || self.heads(first);
        let hang = (!fresh || self.soft[first]) && first > 0 && self.prev(first).is_some();
        if !hang {
            return (base, false);
        }
        (self.hung(first), true)
    }

    /// The depth of a line in the bracket the item `i` is in, one that starts an item.
    fn base(&self, i: usize) -> u16 {
        match self.within[i] {
            NONE => 0,
            o => self.sits[o as usize] + 1,
        }
    }

    /// The depth of a line that goes on with `i` from the line before.
    fn hung(&self, i: usize) -> u16 {
        let o = self.within[i];
        // A bracket that does not end its line adds no step of its own.
        if o != NONE && !self.broken(o as usize) {
            return self.hung(o as usize) + self.nested(i);
        }
        let head = !self.style.brace_alone && self.in_head(i);
        self.base(i) + 1 + u16::from(head) + self.nested(i)
    }

    /// The level of the binary operator the item `i` is, loosest first.
    fn level(&self, i: usize) -> Option<usize> {
        let level = recognizer::operator_level(self.tok(i)?)?;
        let binary = self.space[i]
            && !self.starts[i]
            && !self.angled[i]
            && self
                .prev(i)
                .and_then(|p| self.tok(p))
                .is_some_and(super::is_value_end);
        binary.then_some(level)
    }

    /// Whether the expression `i` is in ends before `i`, a token of the same bracket.
    fn ends(&self, i: usize) -> bool {
        use Tok::*;
        self.starts[i]
            || self.clause[i]
            || match self.tok(i) {
                // The `,` of a list, not the one after what a `forall` binds.
                Some(Comma) => self.starts.get(i + 1).copied().unwrap_or(true),
                Some(
                    Eq | Arrow | FatArrow | Else | If | While | For | In | Match | Return | Semi
                    | RParen | RBracket | RBrace,
                ) => !self.closes(i) || (self.pair[i] as usize) > i || self.pair[i] == NONE,
                Some(LBrace) => self.group[i].is_none(),
                _ => false,
            }
    }

    /// The items of the expression around `i` that stand in no bracket of it, before `i`
    /// from the nearest on, or after it.
    fn around(&self, i: usize, after: bool) -> Vec<usize> {
        let home = self.within[i];
        let mut out = Vec::new();
        let mut j = i;
        loop {
            if after {
                j = match self.opens(j) && self.pair[j] != NONE {
                    true => self.pair[j] as usize + 1,
                    false => j + 1,
                };
                if j >= self.items.len() || self.within[j] != home || self.closes(j) || self.ends(j)
                {
                    return out;
                }
            } else {
                // The item `j` starts the expression.
                if self.starts[j] || j == 0 {
                    return out;
                }
                j -= 1;
                if self.closes(j) && self.pair[j] != NONE {
                    j = self.pair[j] as usize;
                }
                if self.within[j] != home || self.opens(j) && self.pair[j] as usize > i {
                    return out;
                }
                if self.ends(j) && !self.starts[j] {
                    return out;
                }
            }
            out.push(j);
        }
    }

    /// The operators of the groups around `i`, an item of level `level`: those of its own
    /// group and of each looser one it is in.
    fn groups(&self, i: usize, level: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for after in [false, true] {
            let mut at = level;
            for j in self.around(i, after) {
                if let Some(l) = self.level(j).filter(|&l| l <= at) {
                    at = l;
                    out.push((j, l));
                }
            }
        }
        out
    }

    /// Breaks the line before the operator `i`, and before each other one of its group and
    /// of the groups around it.
    fn spread(&mut self, i: usize, level: usize) {
        self.brk(i);
        for (j, _) in self.groups(i, level) {
            if !self.shares(j) {
                self.brk(j);
            }
        }
    }

    /// Whether the operator `i` shares a line with the one before it where both
    /// fit. Sums and joined text do.
    fn shares(&self, i: usize) -> bool {
        matches!(
            self.tok(i),
            Some(Tok::Plus | Tok::Minus | Tok::Star | Tok::Slash | Tok::Percent)
        )
    }

    /// Gives a group of operators that breaks anywhere a break at each, and a `where` whose
    /// statement takes several lines one of its own.
    fn operators(&mut self) {
        // An operator at the end of a line starts the next one.
        for i in 1..self.items.len() - 1 {
            let ends = self.out.nl[i + 1] > 0 && self.tok(i + 1).is_some() && !self.unread[i];
            if ends && self.level(i).is_some() && self.tok(i - 1).is_some() {
                self.brk(i);
                self.out.nl[i + 1] = 0;
            }
        }
        for i in 1..self.items.len() {
            if self.out.nl[i] > 0 && !self.unread[i] {
                if let Some(l) = self.level(i) {
                    self.spread(i, l);
                }
            }
        }
        for w in 1..self.items.len() {
            if self.clause[w] && self.out.nl[w] == 0 && !self.unread[w] && self.head_breaks(w) {
                self.brk(w);
            }
        }
    }

    /// Whether the head that holds the clause at `w` breaks outside its brackets, or in one
    /// after `w`. The `)` of parameters on lines of their own starts a short line, where a
    /// clause that fits stays.
    fn head_breaks(&self, w: usize) -> bool {
        let breaks = |i: usize| self.out.nl[i] > 0 && !self.starts[i] && self.tok(i - 1).is_some();
        let mut i = w;
        while i > 0 && !self.starts[i] {
            i -= 1;
            if self.closes(i) && self.pair[i] != NONE {
                i = self.pair[i] as usize;
            }
            if self.within[i] != self.within[w] {
                break;
            }
            if i > 0 && breaks(i) {
                return true;
            }
        }
        let mut i = w + 1;
        while i < self.items.len() && self.within[i] == self.within[w] {
            let over = self.starts[i] || self.closes(i) || self.is(i, &Tok::Eq);
            if over || self.body[i].is_some() {
                break;
            }
            if breaks(i) || self.opens(i) && self.broken(i) {
                return true;
            }
            i = match self.opens(i) && self.pair[i] != NONE {
                true => self.pair[i] as usize + 1,
                false => i + 1,
            };
        }
        false
    }

    /// How many steps deeper than the first line after its statement's the item `i` sits:
    /// one for the `where` or the value it is part of, where that has a line of its own, and
    /// one for each looser group of operators around it that is broken.
    fn nested(&self, i: usize) -> u16 {
        let value = |j: usize| {
            self.prev(j)
                .and_then(|p| self.tok(p))
                .is_some_and(|t| matches!(t, Tok::Eq | Tok::FatArrow | Tok::Arrow))
        };
        // The clause whose `=>` stands at `a`, after what it asks of a type parameter.
        let guarded = |a: usize| {
            (self.is(a, &Tok::FatArrow))
                .then(|| (0..a).rev().take_while(|&j| !self.starts[j]))
                .and_then(|mut back| {
                    back.find(|&j| self.within[j] == self.within[i] && self.clause[j])
                })
        };
        if self.clause[i] {
            return 0;
        }
        if value(i) {
            let clause = self.prev(i).and_then(guarded);
            return u16::from(clause.is_some_and(|w| self.out.nl[w] > 0));
        }
        let own = self.level(i).unwrap_or(usize::MAX);
        let mut looser: Vec<usize> = (self.groups(i, own).into_iter())
            .filter(|&(j, l)| l < own && self.out.nl[j] > 0)
            .map(|(_, l)| l)
            .collect();
        looser.sort_unstable();
        looser.dedup();
        // What the expression follows: its first item, and the token before that.
        let first = self.around(i, false).last().copied().unwrap_or(i);
        let mut lead = self.prev(first);
        lead = lead.and_then(guarded).or(lead);
        let under = match lead {
            Some(p) if self.clause[p] => self.out.nl[p] > 0,
            _ => value(first) && self.out.nl[first] > 0,
        };
        looser.len() as u16 + u16::from(under)
    }

    /// Whether the line that starts at `s` goes on from the head of a body. It sits two
    /// steps deep, so it does not line up with the body.
    fn in_head(&self, s: usize) -> bool {
        let home = self.within[s];
        let mut i = s;
        while i < self.items.len() && self.within[i] == home {
            let end = self.starts[i] && i > s || self.closes(i);
            if end || self.is(i, &Tok::Else) {
                return false;
            }
            if self.is(i, &Tok::LBrace) && self.leads(i, s) {
                return self.pair[i] as usize > i + 1;
            }
            // Past what the bracket holds.
            i = match self.opens(i) && self.pair[i] != NONE {
                true => self.pair[i] as usize + 1,
                false => i + 1,
            };
        }
        false
    }

    /// Whether the head of the body that `b` opens starts before `s`.
    fn leads(&self, b: usize, s: usize) -> bool {
        let home = self.within[b];
        let arrow = self
            .prev(b)
            .is_some_and(|p| matches!(self.tok(p), Some(Tok::Arrow | Tok::FatArrow)));
        if arrow {
            return false;
        }
        for i in (0..b).rev().filter(|&i| self.within[i] == home) {
            let word = matches!(
                self.tok(i),
                Some(Tok::If | Tok::While | Tok::For | Tok::Match | Tok::Region)
            );
            if word || self.starts[i] {
                return i < s && (word || self.heads(b));
            }
        }
        false
    }

    fn line_end(&self, s: usize) -> usize {
        (s + 1..self.items.len())
            .find(|&i| self.out.nl[i] > 0)
            .unwrap_or(self.items.len())
    }

    fn many_lines(&self, s: usize, e: usize) -> bool {
        (s..e).any(|i| self.items[i].line != self.items[i].end_line)
    }

    fn too_wide(&self, s: usize, e: usize, depth: u16) -> bool {
        !self.many_lines(s, e) && self.measure(s, e, depth) > self.style.width
    }

    /// The width of the line from `s` to `e`, without a comment at its end.
    fn measure(&self, s: usize, e: usize, depth: u16) -> u32 {
        let mut w = u32::from(depth) * self.style.indent;
        for i in s..e {
            if i > s && self.items[i].kind == Kind::Comment {
                break;
            }
            w += self.cost(i, i > s);
        }
        w
    }

    /// The last of `ends`, in order, that the line from `s` may end before.
    fn last_fit(&self, s: usize, ends: &[usize], depth: u16) -> Option<usize> {
        let (mut w, mut at, mut fit) = (u32::from(depth) * self.style.indent, s, None);
        for &e in ends {
            while at < e && !(at > s && self.items[at].kind == Kind::Comment) {
                w += self.cost(at, at > s);
                at += 1;
            }
            if w > self.style.width {
                break;
            }
            fit = Some(e);
        }
        fit
    }

    fn cost(&self, i: usize, spaced: bool) -> u32 {
        self.width[i]
            + u32::from(spaced && self.space[i] && self.width[i] > 0)
            + u32::from(self.out.comma[i])
    }

    /// Breaks the line from `s` to `e` at its outermost place. Returns whether it had one.
    fn split(&mut self, s: usize, e: usize, depth: u16) -> bool {
        // Each closer of a bracket an earlier line opened leads one bracket out.
        let mut homes = vec![self.within[s]];
        for i in s + 1..e {
            if self.closes(i) && (self.pair[i] == NONE || (self.pair[i] as usize) < s) {
                homes.push(self.within[i]);
            }
        }
        homes
            .into_iter()
            .rev()
            .any(|home| self.split_in(home, s, e, depth))
    }

    /// Breaks the line from `s` to `e` at a place in the bracket `home` and in none inside
    /// it. Returns whether it had one.
    fn split_in(&mut self, home: u32, s: usize, e: usize, depth: u16) -> bool {
        // A list that broke already: its elements.
        let at = |lay: &Self, i: usize| lay.within[i] == home;
        let elements: Vec<usize> = (s + 1..e)
            .filter(|&i| at(self, i) && self.starts[i] && !self.opens(i - 1))
            .collect();
        if !elements.is_empty() {
            if self.fills(home) {
                let fit = self.last_fit(s, &elements, depth);
                self.brk(fit.unwrap_or(elements[0]));
            } else {
                elements.iter().for_each(|&i| self.brk(i));
                if home != NONE {
                    self.elements(home as usize);
                }
            }
            return true;
        }
        let mut here: Vec<usize> = (s..e).filter(|&i| at(self, i)).collect();
        // An arm breaks in its value, and in its pattern only where that is too long alone.
        // The `=>` of a clause follows what the clause asks of a type parameter.
        let arrow = (here.iter()).position(|&i| self.is(i, &Tok::FatArrow) || self.clause[i]);
        if let Some(f) = arrow.filter(|&f| self.is(here[f], &Tok::FatArrow)) {
            if here[f] + 1 < e && self.measure(s, here[f] + 1, depth) <= self.style.width {
                here.drain(..=f);
            }
        }
        // A body leaves the line before its head breaks.
        let bodies: Vec<usize> = (here.iter().copied())
            .filter(|&i| i > s && self.opens(i) && self.heads(i) && self.pair[i] != NONE)
            .filter(|&i| self.pair[i] as usize > i + 1 && !self.broken(i))
            .collect();
        if !bodies.is_empty() {
            bodies.iter().for_each(|&b| self.open_up(b));
            return true;
        }
        // The clauses of a declaration or a loop.
        let clauses: Vec<usize> = (here.iter().copied())
            .filter(|&i| i > s && self.clause[i])
            .collect();
        // A record before the first one breaks instead, and the clause stays at its `}`.
        let record = clauses.first().and_then(|&w| self.prev(w));
        let record = (record.filter(|&b| self.is(b, &Tok::RBrace)))
            .map(|b| self.pair[b] as usize)
            .filter(|&o| (s..e).contains(&o) && !self.broken(o) && self.pair[o] as usize > o + 1);
        if let Some(o) = record {
            self.break_group(o);
            return true;
        }
        if !clauses.is_empty() {
            clauses.iter().for_each(|&i| self.brk(i));
            return true;
        }
        let groups: Vec<usize> = (here.iter().copied())
            .filter(|&i| !self.angled[i] && self.opens(i) && self.pair[i] != NONE)
            // A bracket around one short word gains nothing from lines of its own.
            .filter(|&i| match self.pair[i] as usize - i {
                1 => false,
                2 => self.width[i + 1] > 2 * self.style.indent,
                _ => true,
            })
            .filter(|&i| !self.broken(i))
            .collect();
        // The branches of an `if` that is a value.
        let els = here.iter().any(|&i| self.is(i, &Tok::Else));
        let chain: Vec<usize> = (here.iter().copied())
            .filter(|&g| self.is(g, &Tok::LBrace) && self.group[g].is_none())
            .filter(|&g| self.pair[g] != NONE && !self.broken(g))
            .collect();
        let head = |lay: &Self, i: usize| {
            els && chain.iter().any(|&b| {
                let from = (s..b).rev().find(|&j| lay.is(j, &Tok::If));
                from.is_some_and(|f| f < i && i < b)
            })
        };
        // The loosest operators.
        let loose: Option<(usize, usize)> = (here.iter())
            .filter(|&&i| i > s && !head(self, i))
            .filter_map(|&i| Some((self.level(i)?, i)))
            .min();
        // A comparison breaks only where its sides hold operators of their own.
        let compares = |l: usize| (3..=4).contains(&l);
        let sums = here
            .iter()
            .any(|&i| i > s && self.level(i).is_some_and(|l| l > 4));
        // The ends of a range stay on one line.
        let ranged =
            (here.iter()).any(|&i| matches!(self.tok(i), Some(Tok::DotDot | Tok::DotDotEq)));
        let loose = loose.filter(|&(l, _)| !compares(l) || sums);
        let loose = loose.filter(|&(l, i)| l < 3 || !ranged || self.is(i, &Tok::Pipe));
        let whole = self.measure(s, e, 0);
        let size = |lay: &Self, g: usize| lay.measure(g, (lay.pair[g] as usize).min(e), 0);
        let big = (groups.iter().copied()).max_by_key(|&g| size(self, g));
        let most = big.is_some_and(|g| size(self, g) * 2 > whole);
        if let Some((l, _)) = loose.filter(|&(l, _)| l <= 2 || !most) {
            let ops: Vec<usize> = (here.iter().copied())
                .filter(|&j| j > s && self.level(j) == Some(l) && !head(self, j))
                .collect();
            if let Some(i) = ops.iter().copied().find(|&j| !self.shares(j)) {
                self.spread(i, l);
            } else {
                let fit = self.last_fit(s, &ops, depth);
                self.spread(fit.unwrap_or(ops[0]), l);
            }
            return true;
        }
        if els && !chain.is_empty() {
            chain.iter().for_each(|&b| self.open_up(b));
            return true;
        }
        // A chain of calls.
        let mut links: Vec<usize> = (here.iter().copied())
            .filter(|&i| {
                i > s
                    && self.link[i]
                    && self.is(i, &Tok::Dot)
                    && i + 2 < e
                    && self.is(i + 2, &Tok::LParen)
            })
            .collect();
        if links.len() >= 2 && !(most && links.len() < 3) {
            // The first call of a lone name stays beside it: `Response.text(..)`.
            let head = links[0] - 1;
            let named = head == s || self.space[head] || self.opens(head - 1);
            if named && matches!(self.tok(head), Some(Tok::Ident(_) | Tok::Vself)) {
                links.remove(0);
            }
            links.iter().for_each(|&i| self.brk(i));
            return true;
        }
        // What a `forall` binds, then what it says of it.
        let bound: Vec<usize> = (here.iter().copied())
            .filter(|&i| {
                i > s
                    && self.is(i - 1, &Tok::Comma)
                    && !self.starts[i]
                    && !self.angled[i]
                    && !self.closes(i)
                    // The modules of an `export to` stay on its line.
                    && !matches!(self.tok(i), Some(Tok::Str(_)))
            })
            .collect();
        if !bound.is_empty() {
            let fit = self.last_fit(s, &bound, depth);
            self.brk(fit.unwrap_or(bound[0]));
            return true;
        }
        let group = match most {
            true => big,
            false => groups.last().copied(),
        };
        if let Some(mut g) = group {
            // A list whose last element is a list: that one breaks, and the two brackets
            // stay together, where its head fits.
            loop {
                let c = (self.pair[g] as usize).min(e);
                let inner = self.hugged(g, c);
                match inner {
                    Some(h) if self.measure(s, h + 1, depth) <= self.style.width => g = h,
                    _ => break,
                }
            }
            self.break_group(g);
            return true;
        }
        // The value of a binding.
        let eq = (s + 1..e)
            .filter(|&i| at(self, i))
            .find(|&i| self.is(i, &Tok::Eq) || self.is(i, &Tok::FatArrow));
        if let Some(v) = eq.map(|q| q + 1).filter(|&v| v < e && !self.opens(v)) {
            if self.measure(v, e, depth + 1) <= self.style.width {
                self.brk(v);
                return true;
            }
        }
        false
    }

    /// Whether the elements of the list in `o` share lines: names an import lists, or
    /// short literals and names in an array.
    fn fills(&self, o: u32) -> bool {
        if o == NONE {
            return false;
        }
        if self.group[o as usize].is_some_and(|g| g.called() == "names") {
            return true;
        }
        let (o, c) = (o as usize, self.pair[o as usize]);
        if c == NONE || !self.is(o, &Tok::LBracket) {
            return false;
        }
        (o + 1..c as usize).all(|i| self.width[i] <= 16 && self.within[i] as usize == o)
    }

    /// The bracket that ends the list `g` opens and closes at `c`, where the two may
    /// break as one: it is the only element, or a body.
    fn hugged(&self, g: usize, c: usize) -> Option<usize> {
        let end = self.prev(c).filter(|&l| l > g && self.closes(l));
        let h = match end {
            Some(l) => self.pair[l] as usize,
            None => return None,
        };
        if self.is(g, &Tok::LBrace)
            || self.within[h] as usize != g
            || h + 1 == self.pair[h] as usize
        {
            return None;
        }
        let alone = !(g + 1..h).any(|i| {
            self.within[i] as usize == g
                && (self.is(i, &Tok::Comma)
                    || self.space[i]
                        && self
                            .tok(i)
                            .is_some_and(|t| recognizer::operator_level(t).is_some()))
        });
        // A call on the way to the last list is work of its own, so it keeps its line.
        let plain = !(g + 1..h).any(|i| self.opens(i));
        (alone && plain || self.body[h].is_some()).then_some(h)
    }

    /// Gives each element of the list `g` opens a line.
    fn elements(&mut self, g: usize) {
        let c = (self.pair[g] as usize).min(self.items.len());
        for i in g + 2..c {
            if self.within[i] as usize == g && self.starts[i] && !self.soft[i] {
                self.brk(i);
                // A row above the line at hand is laid out already.
                self.out.depth[i] = self.out.depth[g + 1];
            }
        }
    }

    fn break_group(&mut self, g: usize) {
        // A `(` around one expression stays beside it.
        let called = !self.space[g]
            && self
                .prev(g)
                .and_then(|p| self.tok(p))
                .is_some_and(super::is_value_end);
        if self.is(g, &Tok::LParen) && !called && self.group[g].is_none() {
            let c = (self.pair[g] as usize).min(self.items.len());
            // An `if` in brackets breaks in its branches, not in what it asks.
            let branches: Vec<usize> = match self.is(g + 1, &Tok::If) {
                true => (g + 2..c)
                    .filter(|&i| self.within[i] as usize == g && self.is(i, &Tok::LBrace))
                    .collect(),
                false => Vec::new(),
            };
            if !branches.is_empty() {
                branches.iter().for_each(|&b| self.open_up(b));
                return;
            }
            let loosest = (g + 2..c)
                .filter(|&i| self.within[i] as usize == g)
                .filter_map(|i| Some((self.level(i)?, i)))
                .min();
            if let Some((l, i)) = loosest {
                self.spread(i, l);
                return;
            }
        }
        self.open_up(g);
        if !self.fills(g as u32) {
            self.elements(g);
        }
        if self.listed[g] {
            self.trail(g);
        }
    }

    /// Sets a blank line around each declaration that takes more than one line.
    fn apart(&mut self) {
        if !self.style.blank_lines {
            return;
        }
        let n = self.items.len();
        // The starts of each list of declarations, in order.
        let mut last: Vec<(u32, usize)> = Vec::new();
        let tall = |lay: &Self, from: usize, to: usize| {
            let mut lines = false;
            let mut body = false;
            for i in from..to {
                lines |= lay.out.held[i] > 0
                    || i > from && lay.out.nl[i] > 0 && lay.tok(i - 1).is_some();
                body |= lay.body[i].is_some();
            }
            lines && body
        };
        for i in 0..n {
            let home = self.within[i];
            let declares = match home {
                NONE => true,
                o => matches!(self.body[o as usize], Some(g) if declares(g)),
            };
            if !declares || !self.whole[i] || self.unread[i] || self.tok(i) == Some(&Tok::Semi) {
                continue;
            }
            // The comments just above belong to it.
            let mut top = i;
            while top > 0
                && self.items[top - 1].kind == Kind::Comment
                && self.out.nl[top] == 1
                && self.out.nl[top - 1] > 0
            {
                top -= 1;
            }
            while last.last().is_some_and(|&(h, _)| {
                h != NONE && h != home && (self.pair[h as usize] as usize) < i
            }) {
                last.pop();
            }
            if let Some(l) = last.last_mut().filter(|l| l.0 == home) {
                let from = std::mem::replace(&mut l.1, i);
                let end = self.element_end(i);
                if self.out.nl[top] == 1 && (tall(self, from, top) || tall(self, i, end)) {
                    self.out.nl[top] = 2;
                }
            } else {
                last.push((home, i));
            }
        }
    }

    fn element_end(&self, i: usize) -> usize {
        let home = self.within[i];
        (i + 1..self.items.len())
            .find(|&j| {
                self.within[j] == home && self.whole[j] || home != NONE && self.pair[j] == home
            })
            .unwrap_or(self.items.len())
    }
}

/// Whether a list of `g` holds declarations.
fn declares(g: Group) -> bool {
    g.called() == "declarations"
}
