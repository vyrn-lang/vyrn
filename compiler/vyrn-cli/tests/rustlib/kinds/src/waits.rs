//! What a call on another thread is tested with. Nothing here takes a time: a call waits until
//! another one comes.
use std::rc::Rc;
use std::sync::{Barrier, Condvar, Mutex};

static OPEN: Mutex<bool> = Mutex::new(false);
static OPENED: Condvar = Condvar::new();

/// Waits for `open_gate`, and shuts the gate behind it.
fn at_gate() {
    let mut open = OPEN.lock().unwrap();
    while !*open {
        open = OPENED.wait(open).unwrap();
    }
    *open = false;
}

pub fn open_gate() {
    *OPEN.lock().unwrap() = true;
    OPENED.notify_one();
}

pub fn gate_sum(items: &[i64]) -> i64 {
    at_gate();
    items.iter().sum()
}

pub fn gate_fill(items: &mut [u8]) {
    at_gate();
    items.fill(7);
}

/// Comes back once two calls are in it.
pub fn meet(n: i64) -> i64 {
    static BOTH: Barrier = Barrier::new(2);
    BOTH.wait();
    n
}

pub fn outlive(items: &mut [u8]) {
    std::thread::sleep(std::time::Duration::from_millis(150));
    items.fill(7);
}

/// A value of one thread.
pub struct Local(Rc<i64>);

impl Local {
    pub fn new(n: i64) -> Local {
        Local(Rc::new(n))
    }
    pub fn read(&self) -> i64 {
        *self.0
    }
}
