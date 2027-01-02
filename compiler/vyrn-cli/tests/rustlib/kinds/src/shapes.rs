#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub fn area_of(points: &[Point]) -> f32 {
    let next = points.iter().cycle().skip(1);
    points.iter().zip(next).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>() / 2.0
}

impl Point {
    pub fn moved(self, by: Point) -> Point {
        Point { x: self.x + by.x, y: self.y + by.y }
    }

    pub fn scale(&mut self, by: f32) {
        self.x *= by;
        self.y *= by;
    }
}

pub fn corner(points: &[Point], better: impl Fn(Point, &Point) -> bool) -> Point {
    let best = |a: Point, b: &Point| if better(a, b) { a } else { *b };
    points[1..].iter().fold(points[0], best)
}
