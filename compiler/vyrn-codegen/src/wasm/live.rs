//! Which locals a body may read before it writes them, from its start on.
//!
//! A waiting body starts again at its top with a fresh set of locals, so these are the ones
//! its frame has to keep while it waits: any other is written before it is read, whichever
//! point the body goes on from, since each is reached from the top.

use wasm_encoder::{Catch, Instruction};

/// A set of locals, a bit each.
type Set = Vec<u64>;

/// Adds `from` to `to`. Returns whether `to` grew.
fn join(to: &mut Set, from: &Set) -> bool {
    let mut grew = false;
    for (a, b) in to.iter_mut().zip(from) {
        grew |= b & !*a != 0;
        *a |= b;
    }
    grew
}

/// A block the walk from the end is inside of.
struct Inside {
    /// Where it opens; `None` for the body itself.
    open: Option<usize>,
    /// What is read after it.
    after: Set,
    /// What is read from where a branch to it lands.
    lands: Set,
    /// What the `else` reads, once the walk passed it.
    other: Option<Set>,
    /// What its handlers read, for a `try_table`.
    caught: Option<Set>,
}

/// Returns, for each of `n` locals, whether `body` may read it before it writes it. A block
/// `body` leaves open goes on to its end, where `last` are read.
pub fn first_read(body: &[Instruction], n: usize, last: &[u32]) -> Vec<bool> {
    let none: Set = vec![0; n.div_ceil(64)];
    let mut end = none.clone();
    for l in last {
        end[*l as usize / 64] |= 1 << (l % 64);
    }
    // The opening instruction of each `end`, and the blocks left open.
    let (mut open, mut opens) = (Vec::new(), vec![0; body.len()]);
    for (i, ins) in body.iter().enumerate() {
        match ins {
            Instruction::Block(_)
            | Instruction::Loop(_)
            | Instruction::If(_)
            | Instruction::TryTable(..) => open.push(i),
            Instruction::End => opens[i] = open.pop().expect("an `end` of a block"),
            _ => {}
        }
    }
    // What each loop reads from its top on, which its own branches back read too: the walk
    // repeats until none grows.
    let mut tops: std::collections::BTreeMap<usize, Set> = Default::default();
    loop {
        let mut grew = false;
        let mut live = end.clone();
        let inside = |open: Option<usize>, live: &Set, around: &[Inside], tops: &_| {
            let tops: &std::collections::BTreeMap<usize, Set> = tops;
            let (mut lands, mut caught) = (live.clone(), None);
            match open.map(|i| &body[i]) {
                Some(Instruction::Loop(_)) => {
                    let top = open.and_then(|i| tops.get(&i));
                    lands = top.cloned().unwrap_or_else(|| none.clone());
                }
                Some(Instruction::TryTable(_, catches)) => {
                    let mut all = none.clone();
                    for c in catches.iter() {
                        let (Catch::One { label, .. }
                        | Catch::OneRef { label, .. }
                        | Catch::All { label }
                        | Catch::AllRef { label }) = c;
                        join(&mut all, &around[around.len() - 1 - *label as usize].lands);
                    }
                    caught = Some(all);
                }
                _ => {}
            }
            Inside {
                open,
                after: live.clone(),
                lands,
                other: None,
                caught,
            }
        };
        let mut around = vec![inside(None, &live, &[], &tops)];
        for &i in &open {
            let one = inside(Some(i), &live, &around, &tops);
            around.push(one);
        }
        for (i, ins) in body.iter().enumerate().rev() {
            match ins {
                Instruction::End => {
                    let one = inside(Some(opens[i]), &live, &around, &tops);
                    around.push(one);
                }
                Instruction::Else => {
                    let one = around.last_mut().expect("an `else` of an `if`");
                    one.other = Some(std::mem::replace(&mut live, one.after.clone()));
                }
                Instruction::If(_) => {
                    let one = around.pop().expect("an `if` with an `end`");
                    join(&mut live, one.other.as_ref().unwrap_or(&one.after));
                }
                Instruction::Loop(_) => {
                    let one = around.pop().expect("a loop with an `end`");
                    let at = one.open.expect("a loop is no body");
                    grew |= join(tops.entry(at).or_insert_with(|| none.clone()), &live);
                }
                Instruction::Block(_) | Instruction::TryTable(..) => {
                    around.pop();
                }
                Instruction::Br(to) => {
                    live.clone_from(&around[around.len() - 1 - *to as usize].lands);
                }
                Instruction::BrIf(to) => {
                    join(&mut live, &around[around.len() - 1 - *to as usize].lands);
                }
                Instruction::BrTable(to, other) => {
                    live.clone_from(&none);
                    for to in to.iter().chain([other]) {
                        join(&mut live, &around[around.len() - 1 - *to as usize].lands);
                    }
                }
                Instruction::Return | Instruction::Unreachable | Instruction::Throw(_) => {
                    live.clone_from(&none);
                }
                Instruction::LocalGet(l) => live[*l as usize / 64] |= 1 << (l % 64),
                Instruction::LocalSet(l) | Instruction::LocalTee(l) => {
                    live[*l as usize / 64] &= !(1 << (l % 64));
                }
                _ => {}
            }
            // Any instruction of a `try_table` may be the last before its handler.
            for one in &around {
                if let Some(caught) = &one.caught {
                    join(&mut live, caught);
                }
            }
        }
        if !grew {
            return (0..n).map(|l| live[l / 64] >> (l % 64) & 1 == 1).collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{BlockType, Instruction as I};

    /// The locals of four that `body` may read first.
    fn read(body: &[I], last: &[u32]) -> Vec<usize> {
        let all = first_read(body, 4, last);
        (0..4).filter(|&l| all[l]).collect()
    }

    #[test]
    fn a_write_on_every_way_hides_a_read() {
        let get = [I::LocalGet(0), I::Drop];
        assert_eq!(read(&get, &[]), [0]);
        assert!(read(&[&[I::I32Const(1), I::LocalSet(0)], &get[..]].concat(), &[]).is_empty());
        let one_arm = [
            I::LocalGet(1),
            I::If(BlockType::Empty),
            I::I32Const(1),
            I::LocalSet(0),
            I::End,
        ];
        assert_eq!(read(&[&one_arm, &get[..]].concat(), &[]), [0, 1]);
        let both = [
            &one_arm[..4],
            &[I::Else, I::I32Const(2), I::LocalSet(0), I::End],
            &get,
        ];
        assert_eq!(read(&both.concat(), &[]), [1]);
    }

    #[test]
    fn a_loop_reads_what_its_next_turn_reads() {
        let body = [
            I::Loop(BlockType::Empty),
            I::LocalGet(0),
            I::Drop,
            I::I32Const(1),
            I::LocalSet(1),
            I::LocalGet(2),
            I::BrIf(0),
            I::End,
            I::LocalGet(1),
            I::Drop,
        ];
        assert_eq!(read(&body, &[]), [0, 2]);
        // The read stands before the write in the loop's text, and after it in time.
        let inner = [
            I::Loop(BlockType::Empty),
            I::Block(BlockType::Empty),
            I::LocalGet(0),
            I::BrIf(0),
            I::I32Const(1),
            I::LocalSet(3),
            I::Br(1),
            I::End,
            I::LocalGet(3),
            I::Drop,
            I::End,
        ];
        assert_eq!(read(&inner, &[]), [0, 3]);
    }

    /// A start jumps over the write, as a resumed body jumps over the start of a wait.
    #[test]
    fn a_jump_over_a_write_keeps_the_read() {
        let body = [
            I::Block(BlockType::Empty),
            I::Block(BlockType::Empty),
            I::LocalGet(3),
            I::BrTable(vec![0, 1].into(), 0),
            I::End,
            I::I32Const(1),
            I::LocalTee(0),
            I::LocalSet(1),
            I::LocalGet(1),
            I::Drop,
            I::End,
            I::LocalGet(0),
            I::Drop,
        ];
        assert_eq!(read(&body, &[]), [0, 3]);
    }

    #[test]
    fn a_handler_reads_what_was_there_before_the_write() {
        let body = [
            I::Block(BlockType::Empty),
            I::TryTable(BlockType::Empty, vec![Catch::All { label: 0 }].into()),
            I::I32Const(1),
            I::LocalSet(0),
            I::Call(0),
            I::End,
            I::Return,
            I::End,
            I::LocalGet(0),
            I::Drop,
        ];
        assert_eq!(read(&body, &[]), [0]);
    }

    #[test]
    fn a_block_left_open_goes_on_to_the_end() {
        let body = [
            I::Block(BlockType::Empty),
            I::LocalGet(0),
            I::BrIf(0),
            I::Unreachable,
        ];
        assert_eq!(read(&body, &[2]), [0, 2]);
        assert_eq!(read(&body, &[]), [0]);
    }
}
