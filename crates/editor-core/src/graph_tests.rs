use super::*;

#[test]
fn hypot_follows_v8() {
    assert_eq!(js_hypot(3.0, 4.0), 5.0);
    assert_eq!(js_hypot(0.0, -0.0), 0.0);
    assert_eq!(js_hypot(-2.0, 0.0), 2.0);
}
