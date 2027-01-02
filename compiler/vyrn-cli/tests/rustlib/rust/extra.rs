use crate::{Line, Mark};
use kinds::shapes::Point;

/// The records `Line` and `Mark` are declared in `kinds.vyrn` alone.
pub fn corners(size: f32) -> Vec<Point> {
    let p = |x, y| Point { x, y };
    vec![p(0.0, 0.0), p(size, 0.0), p(size, size), p(0.0, size)]
}

pub fn marked(line: Line, mark: Option<u32>) -> Option<Mark> {
    let on = [true, false, line.from.x > 0.0];
    Some(Mark { line, code_point: mark?, on })
}

pub fn turn(mark: &mut Mark) {
    std::mem::swap(&mut mark.line.from, &mut mark.line.to);
}
