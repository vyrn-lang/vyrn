/* `process.c` as the native host's operation `vyrn_wait.process`. A job starts
   before the operation's thread runs, so a signal that comes right after a task
   waits for one finds it waiting. */
static void job_stop(intptr_t j) {
    vyrn_job_stop((struct job*)j);
}

static void job_end(intptr_t j) {
    vyrn_job_end((struct job*)j);
}

int vyrn_process_now(struct op* q) {
    struct job* j = vyrn_job_start(q->bytes, q->len, vyrn_locked(), &q->reply);
    if (!j) return 1;
    vyrn_op_blocks(q, job_stop, job_end, (intptr_t)j);
    return 0;
}

void vyrn_process_run(struct op* q) {
    vyrn_job_wait((struct job*)q->on, &q->reply);
}
