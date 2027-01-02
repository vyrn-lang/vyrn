// A system that refuses one call: the library `tests/all/refused_calls.rs` puts in front of the C
// library (`LD_PRELOAD`). REFUSED_CALL names the call and REFUSED_TURN says which one fails, from 1
// on. The program says when the count begins and ends, with the lines `begin` and `end` on
// standard error. Each counted call adds its name as a line to the file REFUSED_AT, if REFUSED_CALL
// is empty.
#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <unistd.h>

static atomic_int g_counts;
static atomic_int g_turn;

// Writes `name` as a line to the file REFUSED_AT.
static void noted(const char* name) {
    char line[32];
    int n = snprintf(line, sizeof line, "%s\n", name);
    long fd = syscall(SYS_openat, AT_FDCWD, getenv("REFUSED_AT"),
                      O_CREAT | O_APPEND | O_WRONLY | O_CLOEXEC, 0600);
    syscall(SYS_write, fd, line, n);
    syscall(SYS_close, fd);
}

// Whether this call named `name` is the one to refuse.
static int refused(const char* name) {
    if (!atomic_load(&g_counts)) return 0;
    const char* call = getenv("REFUSED_CALL");
    const char* turn = getenv("REFUSED_TURN");
    if (!call || !turn) return 0;
    if (!*call) noted(name);
    return !strcmp(call, name) && atomic_fetch_add(&g_turn, 1) + 1 == atoi(turn);
}

// The C library's own `name`.
#define REAL(name) \
    static typeof(name)* real; \
    if (!real) real = (typeof(name)*)dlsym(RTLD_NEXT, #name)

// A function `name`, whose refusal counts as a call named `call` and runs `fail`.
#define WRAP(ret, name, call, params, args, fail) \
    ret name params { \
        REAL(name); \
        if (refused(call)) { fail; } \
        return real args; \
    }

#define FAIL(why, answer) errno = why; return answer

#define OPEN(name) \
    int name(const char* path, int flags, ...) { \
        REAL(name); \
        va_list more; \
        va_start(more, flags); \
        mode_t mode = flags & (O_CREAT | O_TMPFILE) ? va_arg(more, mode_t) : 0; \
        va_end(more); \
        if (refused("open")) { FAIL(EMFILE, -1); } \
        return real(path, flags, mode); \
    }
OPEN(open)
OPEN(open64)

#define OPENAT(name) \
    int name(int at, const char* path, int flags, ...) { \
        REAL(name); \
        va_list more; \
        va_start(more, flags); \
        mode_t mode = flags & (O_CREAT | O_TMPFILE) ? va_arg(more, mode_t) : 0; \
        va_end(more); \
        if (refused("open")) { FAIL(EMFILE, -1); } \
        return real(at, path, flags, mode); \
    }
OPENAT(openat)
OPENAT(openat64)

ssize_t write(int fd, const void* data, size_t n) {
    REAL(write);
    if (fd == 2 && n >= 5 && !memcmp(data, "begin", 5)) {
        atomic_store(&g_counts, 1);
        return n;
    }
    if (fd == 2 && n >= 3 && !memcmp(data, "end", 3)) {
        atomic_store(&g_counts, 0);
        return n;
    }
    if (fd > 2 && refused("write")) { FAIL(ENOSPC, -1); }
    if (fd > 2 && n > 1 && refused("write a part")) return real(fd, data, n / 2);
    if (fd > 2 && refused("write again")) { FAIL(EINTR, -1); }
    return real(fd, data, n);
}

WRAP(ssize_t, read, "read", (int fd, void* to, size_t n), (fd, to, n), FAIL(EIO, -1))
WRAP(int, fsync, "fsync", (int fd), (fd), FAIL(EIO, -1))
WRAP(int, rename, "rename", (const char* a, const char* b), (a, b), FAIL(ENOSPC, -1))
WRAP(int, unlink, "unlink", (const char* path), (path), FAIL(EACCES, -1))
WRAP(int, mkdir, "mkdir", (const char* path, mode_t mode), (path, mode), FAIL(ENOSPC, -1))
WRAP(int, fstat, "stat", (int fd, struct stat* to), (fd, to), FAIL(EIO, -1))
WRAP(int, stat, "stat", (const char* path, struct stat* to), (path, to), FAIL(EIO, -1))
WRAP(int, fstat64, "stat", (int fd, struct stat64* to), (fd, to), FAIL(EIO, -1))
WRAP(int, stat64, "stat", (const char* path, struct stat64* to), (path, to), FAIL(EIO, -1))
WRAP(int, statx, "stat",
     (int fd, const char* restrict path, int flags, unsigned mask, struct statx* restrict to),
     (fd, path, flags, mask, to), FAIL(EIO, -1))
WRAP(int, fchmod, "fchmod", (int fd, mode_t mode), (fd, mode), FAIL(EPERM, -1))
WRAP(DIR*, opendir, "opendir", (const char* path), (path), FAIL(EMFILE, 0))
WRAP(struct dirent*, readdir, "readdir", (DIR* d), (d), FAIL(EIO, 0))
WRAP(struct dirent64*, readdir64, "readdir", (DIR* d), (d), FAIL(EIO, 0))

// A close that fails has closed all the same.
int close(int fd) {
    REAL(close);
    int refuse = fd > 2 && refused("close");
    int closed = real(fd);
    if (refuse) { FAIL(EIO, -1); }
    return closed;
}

WRAP(int, pipe, "pipe", (int fds[2]), (fds), FAIL(EMFILE, -1))
WRAP(int, pipe2, "pipe", (int fds[2], int flags), (fds, flags), FAIL(EMFILE, -1))
WRAP(pid_t, fork, "spawn", (void), (), FAIL(EAGAIN, -1))
WRAP(int, posix_spawn, "spawn",
     (pid_t* restrict pid, const char* restrict path, const posix_spawn_file_actions_t* acts,
      const posix_spawnattr_t* restrict attr, char* const* restrict argv,
      char* const* restrict envp),
     (pid, path, acts, attr, argv, envp), return EAGAIN)
WRAP(int, posix_spawnp, "spawn",
     (pid_t* restrict pid, const char* restrict path, const posix_spawn_file_actions_t* acts,
      const posix_spawnattr_t* restrict attr, char* const* restrict argv,
      char* const* restrict envp),
     (pid, path, acts, attr, argv, envp), return EAGAIN)
WRAP(int, pthread_create, "thread",
     (pthread_t* restrict t, const pthread_attr_t* restrict a, void* (*f)(void*),
      void* restrict of),
     (t, a, f, of), return EAGAIN)

WRAP(int, socket, "socket", (int family, int kind, int proto), (family, kind, proto),
     FAIL(EMFILE, -1))
WRAP(int, listen, "listen", (int fd, int most), (fd, most), FAIL(EADDRINUSE, -1))
WRAP(int, accept, "accept", (int fd, struct sockaddr* restrict a, socklen_t* restrict n),
     (fd, a, n), FAIL(EMFILE, -1))
WRAP(int, accept4, "accept",
     (int fd, struct sockaddr* restrict a, socklen_t* restrict n, int flags), (fd, a, n, flags),
     FAIL(EMFILE, -1))
WRAP(int, connect, "connect", (int fd, const struct sockaddr* a, socklen_t n), (fd, a, n),
     FAIL(ECONNREFUSED, -1))
WRAP(ssize_t, send, "send", (int fd, const void* data, size_t n, int flags),
     (fd, data, n, flags), FAIL(ECONNRESET, -1))
WRAP(ssize_t, recv, "recv", (int fd, void* to, size_t n, int flags), (fd, to, n, flags),
     FAIL(ECONNRESET, -1))
WRAP(int, epoll_create1, "epoll", (int flags), (flags), FAIL(EMFILE, -1))
WRAP(int, epoll_ctl, "epoll_ctl", (int ep, int op, int fd, struct epoll_event* e),
     (ep, op, fd, e), FAIL(ENOMEM, -1))
WRAP(int, epoll_wait, "wait again", (int ep, struct epoll_event* to, int most, int ms),
     (ep, to, most, ms), FAIL(EINTR, -1))
WRAP(int, poll, "wait again", (struct pollfd* fds, nfds_t n, int ms), (fds, n, ms),
     FAIL(EINTR, -1))
