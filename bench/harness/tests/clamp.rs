// site/guide/tests.vyrn in Rust, for tools.py.
fn clamp(x: i64, lo: i64, hi: i64) -> i64 {
    if x < lo {
        return lo;
    }
    if x > hi {
        return hi;
    }
    x
}

#[test]
fn clamp_holds_the_bounds() {
    assert_eq!(clamp(5, 0, 10), 5);
    assert_eq!(clamp(-3, 0, 10), 0);
    assert_eq!(clamp(99, 0, 10), 10);
}

#[test]
fn clamp_leaves_a_value_inside_them_alone() {
    assert!(clamp(7, 0, 10) == 7);
}
