/* The operations of `process.c`, which a native program's host and `vyrn run`
   both link: `run`, which starts another program, and `signal`, which waits to
   be asked to stop. The driver writes this text after `wasi_ops.h`. */
struct job;

/* Starts the operation the packed `bytes` name, which stay the caller's until
   `vyrn_job_end`. NULL where it did not start, and `reply` then says why: a program
   that is `locked` into a folder starts no other, which would not be. */
struct job* vyrn_job_start(const uint8_t* bytes, size_t len, int locked, struct buf* reply);
/* Blocks until the operation is over, and fills `reply`. */
void vyrn_job_wait(struct job* j, struct buf* reply);
/* Ends the operation early, from any thread: `vyrn_job_wait` then returns. */
void vyrn_job_stop(struct job* j);
/* Frees `j`, once `vyrn_job_wait` returned. It never overlaps `vyrn_job_stop`. */
void vyrn_job_end(struct job* j);
