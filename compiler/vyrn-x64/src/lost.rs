//! The code that only runs when the program is about to end: a failed check with its
//! message. It is left out of the way, and it does not decide where values live.

use wasmparser::Operator;

/// How many operations [`Lost::reads`] looks through for one call.
const FAR: usize = 64;

/// For each place of a function whether all ways from there end the program.
pub struct Lost {
    at: Vec<bool>,
    /// Where each `br` and `br_if` leads, if that is no loop.
    to: Vec<Option<u32>>,
}

impl Lost {
    /// Looks at `ops`, where `ends` gives for a block the place of its `else` or `end`.
    pub fn of(ops: &[Operator], ends: &[u32]) -> Lost {
        let mut lost = Lost {
            at: vec![false; ops.len() + 1],
            to: vec![None; ops.len()],
        };
        let mut loops = vec![false; ops.len()];
        for (at, op) in ops.iter().enumerate() {
            if matches!(op, Operator::Loop { .. }) {
                loops[ends[at] as usize] = true;
            }
        }
        // The ends of the open blocks, the function's among them.
        let mut open: Vec<usize> = Vec::new();
        for (at, op) in ops.iter().enumerate().rev() {
            let target = |depth: u32| {
                let end = open[open.len() - 1 - depth as usize];
                (!loops[end]).then_some(end as u32 + 1)
            };
            let next = lost.at[at + 1];
            lost.at[at] = match op {
                Operator::Unreachable => true,
                Operator::Return => false,
                Operator::Br { relative_depth } => {
                    lost.to[at] = target(*relative_depth);
                    lost.to[at].is_some_and(|to| lost.at[to as usize])
                }
                Operator::BrIf { relative_depth } => {
                    lost.to[at] = target(*relative_depth);
                    next && lost.to[at].is_some_and(|to| lost.at[to as usize])
                }
                Operator::BrTable { targets } => (targets.targets().flatten())
                    .chain([targets.default()])
                    .all(|d| target(d).is_some_and(|to| lost.at[to as usize])),
                Operator::If { .. } => {
                    open.pop();
                    next && lost.at[ends[at] as usize + 1]
                }
                Operator::Block { .. } | Operator::Loop { .. } => {
                    open.pop();
                    next
                }
                Operator::Else => lost.at[ends[at] as usize + 1],
                Operator::End => {
                    open.push(at);
                    next
                }
                _ => next,
            };
        }
        lost
    }

    /// Whether the program ends whatever happens from `at` on.
    pub fn is(&self, at: usize) -> bool {
        self.at[at]
    }

    /// The locals that may be read after the call at `at`, if the program ends after it, and
    /// if that is not far.
    pub fn reads(&self, ops: &[Operator], at: usize) -> Option<Vec<u32>> {
        let (mut read, mut from, mut seen) = (Vec::new(), vec![at + 1], 0);
        let mut next = 0;
        while let Some(&start) = from.get(next) {
            next += 1;
            for p in (start..ops.len()).take_while(|p| self.at[*p]) {
                seen += 1;
                if seen > FAR {
                    return None;
                }
                if let Operator::LocalGet { local_index } = ops[p] {
                    read.push(local_index);
                }
                if let Some(to) = self.to[p] {
                    if !from.contains(&(to as usize)) {
                        from.push(to as usize);
                    }
                }
            }
        }
        (self.at[at + 1]).then_some(read)
    }
}
