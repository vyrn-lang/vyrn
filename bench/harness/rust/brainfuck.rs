// Brainfuck::Array, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/brainfuck.vyrn. N is the first argument.

struct Tape {
    cells: Vec<u8>,
    at: usize,
}

struct Program {
    ops: Vec<u8>,
    jumps: Vec<usize>,
}

fn source(depth: usize) -> String {
    let alphabet = ">++[<+++++++++++++>-]<[[>+>+<<-]>[<+>-]++++++++[>++++++++<-]>.[-]<<>++++++++++";
    format!("{alphabet}{}[-]<-]{}<-]++++++++++.", "[>++++++++++".repeat(depth), "<-]".repeat(depth - 1))
}

fn compile(text: &str) -> Program {
    let mut p = Program { ops: Vec::new(), jumps: Vec::new() };
    let mut open = Vec::new();
    for op in text.bytes() {
        let at = p.ops.len();
        p.ops.push(op);
        p.jumps.push(0);
        if op == b'[' {
            open.push(at);
        } else if op == b']' {
            if let Some(start) = open.pop() {
                p.jumps[start] = at;
                p.jumps[at] = start;
            }
        }
    }
    p
}

fn run(p: &Program) -> u32 {
    let mut tape = Tape { cells: vec![0; 30000], at: 0 };
    let mut result = 0u32;
    let mut pc = 0;
    while pc < p.ops.len() {
        match p.ops[pc] {
            b'+' => tape.cells[tape.at] = tape.cells[tape.at].wrapping_add(1),
            b'-' => tape.cells[tape.at] = tape.cells[tape.at].wrapping_sub(1),
            b'>' => {
                tape.at += 1;
                if tape.at == tape.cells.len() {
                    tape.cells.push(0);
                }
            }
            b'<' => {
                if tape.at > 0 {
                    tape.at -= 1;
                }
            }
            b'[' => {
                if tape.cells[tape.at] == 0 {
                    pc = p.jumps[pc];
                }
            }
            b']' => {
                if tape.cells[tape.at] != 0 {
                    pc = p.jumps[pc];
                }
            }
            b'.' => result = (result << 2).wrapping_add(tape.cells[tape.at] as u32),
            _ => {}
        }
        pc += 1;
    }
    result
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    println!("checksum {}", run(&compile(&source(order as usize))));
}
