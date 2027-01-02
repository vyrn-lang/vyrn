/* The wait for the work of a foreign library, `vyrn_wait.foreign`, as `foreign::wait` of
   `vyrn-cli` does it for the embedded engine. The request is 24 bytes: the address of
   a function of the library and its two arguments. The reply is empty, once the
   function returned. It runs on a thread, and goes on there after a cancellation, so
   what it reads must last as long as the process. */
int vyrn_foreign_now(struct op* q) {
    (void)q;
    return OP_BLOCKS;
}

void vyrn_foreign_run(struct op* q) {
    uint64_t asked[3];
    if (q->len != sizeof asked) return;
    memcpy(asked, q->bytes, sizeof asked);
    ((void (*)(void*, uint64_t))(uintptr_t)asked[0])((void*)(uintptr_t)asked[1], asked[2]);
}
