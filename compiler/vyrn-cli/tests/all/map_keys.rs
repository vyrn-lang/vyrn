//! Who picks the keys of a map cannot make it slow: `tests/maps/chosen_keys.vyrn` holds keys
//! that a hash with no secret, or a weak use of one, puts in one run of buckets.

use crate::common;
use common::*;
use std::path::Path;

/// Three runs, because each draws another secret. The program compares two times a hundredfold
/// apart where the keys collide, so a loaded machine changes no answer.
#[test]
fn chosen_keys_take_a_map_no_longer_than_plain_ones() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/maps");
    for _ in 0..3 {
        let out = vyrn()
            .args(["run", "chosen_keys.vyrn"])
            .current_dir(&dir)
            .output()
            .expect("run vyrn");
        assert_eq!(
            (norm(&out.stdout), norm(&out.stderr)),
            (
                "integers: held\nwords that take a step back: held\n\
                 words that differ in top bits: held\nrecords with a text: held\n\
                 records with a hash of their own: held\n"
                    .to_string(),
                String::new()
            )
        );
    }
}
