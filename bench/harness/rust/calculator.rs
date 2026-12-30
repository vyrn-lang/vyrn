// Calculator::Ast and Calculator::Interpreter, from LangArena by Konstantin Makarchev (MIT, see THIRD-PARTY-NOTICES.md).
//
// A transcription of examples/calculator.vyrn. N is the first argument.

use std::collections::HashMap;

struct Random {
    last: i64,
}

impl Random {
    fn below(&mut self, max: i64) -> i64 {
        self.last = (self.last * 3877 + 29573) % 139968;
        self.last * max / 139968
    }
}

fn sample_program(lines: i64) -> String {
    let mut random = Random { last: 42 };
    let mut out = String::from("v0 = 1\n");
    for i in 0..10 {
        out += &format!("v{} = v{} + {}\n", i + 1, i, i + 1);
    }
    for i in 0..lines {
        let v = i + 10;
        let term = match random.below(10) {
            0 => format!(
                "(v{} / 3) * 4 - {} / (3 + (18 - v{})) % v{} + 2 * ((9 - v{}) * (v{} + 7))",
                v - 1,
                i,
                v - 2,
                v - 3,
                v - 6,
                v - 5
            ),
            1 => format!("v{} + (v{} + v{}) * v{} - (v{} / v{})", v - 1, v - 2, v - 3, v - 4, v - 5, v - 6),
            2 => format!("(3789 - (((v{})))) + 1", v - 7),
            3 => format!("4/2 * (1-3) + v{}/v{}", v - 9, v - 5),
            4 => format!("1+2+3+4+5+6+v{}", v - 1),
            5 => format!("(99999 / v{})", v - 3),
            6 => format!("0 + 0 - v{}", v - 8),
            7 => format!("((((((((((v{})))))))))) * 2", v - 6),
            8 => format!("{} * (v{}%6)%7", i, v - 1),
            _ => format!("(1)/(0-v{}) + (v{})", v - 5, v - 7),
        };
        out += &format!("v{} = v{} + {}\n", v, v - 1, term);
    }
    out
}

enum Expr {
    Number(i64),
    Variable(String),
    Binary(u8, Box<Expr>, Box<Expr>),
    Assign(String, Box<Expr>),
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> u8 {
        self.text.as_bytes().get(self.at).copied().unwrap_or(0)
    }

    fn next(&mut self) -> u8 {
        while self.peek() == b' ' || self.peek() == b'\n' {
            self.at += 1;
        }
        self.peek()
    }

    fn expression(&mut self) -> Expr {
        let mut e = self.term();
        while self.next() == b'+' || self.next() == b'-' {
            let op = self.peek();
            self.at += 1;
            e = Expr::Binary(op, Box::new(e), Box::new(self.term()));
        }
        e
    }

    fn term(&mut self) -> Expr {
        let mut e = self.factor();
        while self.next() == b'*' || self.next() == b'/' || self.next() == b'%' {
            let op = self.peek();
            self.at += 1;
            e = Expr::Binary(op, Box::new(e), Box::new(self.factor()));
        }
        e
    }

    fn factor(&mut self) -> Expr {
        let b = self.next();
        if b.is_ascii_digit() {
            return self.number();
        }
        if b.is_ascii_alphabetic() {
            return self.variable();
        }
        self.at += 1;
        if b != b'(' {
            return Expr::Number(0);
        }
        let e = self.expression();
        if self.next() == b')' {
            self.at += 1;
        }
        e
    }

    fn number(&mut self) -> Expr {
        let mut value = 0i64;
        while self.peek().is_ascii_digit() {
            value = value * 10 + (self.peek() - b'0') as i64;
            self.at += 1;
        }
        Expr::Number(value)
    }

    fn variable(&mut self) -> Expr {
        let start = self.at;
        while self.peek().is_ascii_alphabetic() || self.peek().is_ascii_digit() {
            self.at += 1;
        }
        let name = self.text[start..self.at].to_string();
        if self.next() == b'=' {
            self.at += 1;
            return Expr::Assign(name, Box::new(self.expression()));
        }
        Expr::Variable(name)
    }
}

fn parse(text: &str) -> Vec<Expr> {
    let mut p = Parser { text, at: 0 };
    let mut out = Vec::new();
    while p.next() != 0 {
        out.push(p.expression());
    }
    out
}

fn evaluate(e: &Expr, vars: &mut HashMap<String, i64>) -> i64 {
    match e {
        Expr::Number(value) => *value,
        Expr::Variable(name) => vars.get(name).copied().unwrap_or(0),
        Expr::Binary(op, left, right) => {
            let (a, b) = (evaluate(left, vars), evaluate(right, vars));
            match op {
                b'+' => a.wrapping_add(b),
                b'-' => a.wrapping_sub(b),
                b'*' => a.wrapping_mul(b),
                _ if b == 0 => 0,
                b'/' => a / b,
                _ => a % b,
            }
        }
        Expr::Assign(name, value) => {
            let v = evaluate(value, vars);
            vars.insert(name.clone(), v);
            v
        }
    }
}

fn run_all(lines: &[Expr]) -> i64 {
    let mut vars = HashMap::new();
    let mut last = 0;
    for e in lines {
        last = evaluate(e, &mut vars);
    }
    last
}

fn main() {
    let order: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).expect("N");
    let text = sample_program(11_000);
    let mut parsed = 0;
    let mut sum = 0u32;
    for _ in 0..order {
        let lines = parse(&text);
        parsed += lines.len();
        sum = sum.wrapping_add(run_all(&lines) as u32);
    }
    println!("lines {parsed} checksum {sum}");
}
