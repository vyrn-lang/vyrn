//! Child processes and stop signals for the embedded engine: `process.c`, which a native
//! program's host links too, called as an operation of [`crate::ops::Net`].

use crate::sockets::Step;
use std::ffi::c_void;

/// `struct buf` of `wasi_ops.h`.
#[repr(C)]
struct Buf {
    p: *mut u8,
    n: usize,
    cap: usize,
}

/// `struct job` of `process.h`.
#[repr(C)]
struct Job(c_void);

extern "C" {
    fn vyrn_job_start(bytes: *const u8, len: usize, locked: i32, reply: *mut Buf) -> *mut Job;
    fn vyrn_job_wait(job: *mut Job, reply: *mut Buf);
    fn vyrn_job_stop(job: *mut Job);
    fn vyrn_job_end(job: *mut Job);
    fn free(p: *mut c_void);
}

impl Buf {
    const EMPTY: Buf = Buf {
        p: std::ptr::null_mut(),
        n: 0,
        cap: 0,
    };

    /// Its bytes, and frees it.
    fn take(self) -> Vec<u8> {
        if self.p.is_null() {
            return Vec::new();
        }
        // SAFETY: C filled the buffer: `n` bytes at `p`, which its `realloc` gave.
        unsafe {
            let out = std::slice::from_raw_parts(self.p, self.n).to_vec();
            free(self.p.cast());
            out
        }
    }
}

/// A job, on whichever thread waits for it or stops it.
#[derive(Clone, Copy)]
struct At(*mut Job);

// SAFETY: `process.c` guards what its functions share between threads.
unsafe impl Send for At {}

impl At {
    fn stop(self) {
        // SAFETY: `start`'s operation ends the job only after its `Abort` dropped this.
        unsafe { vyrn_job_stop(self.0) }
    }

    /// The reply once the job is over, which ends it.
    fn wait(self, abort: &crate::ops::Abort) -> Vec<u8> {
        let mut reply = Buf::EMPTY;
        // SAFETY: the job started and is ended once, here, when no cancellation reaches it.
        unsafe {
            vyrn_job_wait(self.0, &mut reply);
            abort.runs();
            vyrn_job_end(self.0);
        }
        reply.take()
    }
}

/// Starts the operation the packed `request` names. It starts before this returns, so a
/// signal that comes right after a task waits for one finds it waiting.
pub fn start(request: Vec<u8>, locked: bool) -> Step {
    let mut reply = Buf::EMPTY;
    // SAFETY: the operation keeps `request`, whose bytes the job reads, until the job ended.
    let job =
        At(unsafe { vyrn_job_start(request.as_ptr(), request.len(), locked.into(), &mut reply) });
    if job.0.is_null() {
        return Step::done(reply.take());
    }
    Step::Runs(Box::new(move |abort| {
        abort.blocks(Box::new(move || job.stop()));
        let reply = job.wait(abort);
        drop(request);
        reply
    }))
}
