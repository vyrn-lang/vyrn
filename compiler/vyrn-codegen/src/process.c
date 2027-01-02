/* A child process and a stop signal, as operations of `vyrn_wait.process`
   (process.h). Requests and replies are packed fields; `std/process` writes and
   reads them.

   `run`, the program, its folder or "", "1" where it shares this program's
   standard streams, the argument count, the arguments, the variable count, each
   variable's name and value, and the bytes of its standard input. The reply is
   `ok`, the exit code, standard output and standard error; or `notFound`,
   `denied`, or `failed` and the reason.

   `signal` and the number of the last stop signal the module got, 0 for none. The
   reply is `interrupt` or `terminate`, and its number. A signal that came for a
   wait that was cancelled has a number the module never got, so the next wait
   gets it. */
#ifdef _WIN32
typedef SRWLOCK lock_t;
#define LOCK_INIT SRWLOCK_INIT
#define lock_take AcquireSRWLockExclusive
#define lock_give ReleaseSRWLockExclusive
static CONDITION_VARIABLE g_asked = CONDITION_VARIABLE_INIT;
#define asked_wait(l) SleepConditionVariableSRW(&g_asked, l, INFINITE, 0)
#define asked_wake() WakeAllConditionVariable(&g_asked)
#else
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <spawn.h>
#include <sys/stat.h>
#include <sys/wait.h>
extern char** environ;
typedef pthread_mutex_t lock_t;
#define LOCK_INIT PTHREAD_MUTEX_INITIALIZER
#define lock_take pthread_mutex_lock
#define lock_give pthread_mutex_unlock
static pthread_cond_t g_asked = PTHREAD_COND_INITIALIZER;
#define asked_wait(l) pthread_cond_wait(&g_asked, l)
#define asked_wake() pthread_cond_broadcast(&g_asked)
#endif

/* What a `run` request asks for. */
struct ask {
    struct span program, folder, *args, *vars, input;
    size_t nargs, nvars;
    int shares;
};

struct job {
    int waits; /* whether it waits for a signal, not for a child */
    int stopped;
    uint64_t seen; /* the last signal the module got before it */
    struct span input;
#ifdef _WIN32
    HANDLE child;
    HANDLE in, out, err;
    HANDLE asked; /* set once the job is stopped */
#else
    pid_t child;
    int in, out, err; /* this program's ends of the pipes, -1 for none */
    int wake[2];      /* a pipe that holds a byte once the job is stopped */
#endif
};

static void says(struct buf* reply, const char* s) {
    field(reply, s, strlen(s));
}

static void fails(struct buf* reply, const char* why) {
    says(reply, "failed");
    says(reply, why);
}

static struct job* new_job(void) {
    struct job* j = calloc(1, sizeof *j);
    if (!j) oom();
    return j;
}

static size_t number(struct span s) {
    size_t n = 0;
    for (size_t i = 0; i < s.n && n < SIZE_MAX / 20; i++) n = n * 10 + (size_t)(s.p[i] - '0');
    return n;
}

/* Reads `f`, the `n` fields of a `run` request, into `*a`. */
static int read_ask(struct span* f, size_t n, struct ask* a) {
    if (n < 7) return 0;
    a->program = f[1];
    a->folder = f[2];
    a->shares = f[3].n == 1 && f[3].p[0] == '1';
    a->nargs = number(f[4]);
    if (a->nargs > n - 7) return 0;
    a->args = f + 5;
    a->nvars = number(f[5 + a->nargs]);
    if (a->nvars > n || n != 7 + a->nargs + 2 * a->nvars) return 0;
    a->vars = f + 6 + a->nargs;
    a->input = f[n - 1];
    for (size_t i = 1; i + 1 < n; i++)
        if (memchr(f[i].p, 0, f[i].n)) return 0;
    return 1;
}

/* The first variable name that is empty or holds a `=`, where a child would read
   another name, or NULL. */
static const struct span* no_name(const struct ask* a) {
    for (size_t i = 0; i < a->nvars; i++) {
        const struct span* name = &a->vars[2 * i];
        if (!name->n || memchr(name->p, '=', name->n)) return name;
    }
    return NULL;
}

/* ---- stop signals ---- */

/* The signals that came and the last one's name, how many jobs wait for the
   next, and what guards them. */
static lock_t g_signals = LOCK_INIT;
static uint64_t g_came;
static const char* g_last;
static uint32_t g_waiting;

/* A signal came. Wakes every job that waits for one, or returns 0 when none
   does: the signal then does what it does to a program that waits for none. */
static int came(const char* name) {
    lock_take(&g_signals);
    int taken = g_waiting > 0;
    if (taken) {
        g_came++;
        g_last = name;
        g_waiting = 0;
        asked_wake();
    }
    lock_give(&g_signals);
    return taken;
}

#ifdef _WIN32
/* Windows calls it on a thread of its own, and ends the program when it returns
   from a close, a logoff or a shutdown: the program ends itself instead, within
   the seconds Windows leaves it. */
static BOOL WINAPI on_signal(DWORD what) {
    int interrupts = what == CTRL_C_EVENT || what == CTRL_BREAK_EVENT;
    if (!came(interrupts ? "interrupt" : "terminate")) return FALSE;
    if (!interrupts) Sleep(INFINITE);
    return TRUE;
}

static int listens(void) {
    return SetConsoleCtrlHandler(on_signal, TRUE);
}
#else
/* A handler may do little, so it hands the signal to a thread. */
static int g_pipe[2];

static void on_signal(int sig) {
    int was = errno;
    unsigned char b = (unsigned char)sig;
    ssize_t n = write(g_pipe[1], &b, 1);
    (void)n;
    errno = was;
}

static void* listener(void* arg) {
    (void)arg;
    unsigned char b;
    for (;;) {
        if (read(g_pipe[0], &b, 1) != 1) continue;
        if (came(b == SIGINT ? "interrupt" : "terminate")) continue;
        signal(b, SIG_DFL);
        kill(getpid(), b);
    }
    return NULL;
}

/* Marks `fd` closed in every child. */
static int own(int fd) {
    return fcntl(fd, F_SETFD, FD_CLOEXEC);
}

static int listens(void) {
    if (pipe(g_pipe)) return 0;
    own(g_pipe[0]);
    own(g_pipe[1]);
    fcntl(g_pipe[1], F_SETFL, O_NONBLOCK);
    pthread_t t;
    if (pthread_create(&t, NULL, listener, NULL)) {
        close(g_pipe[0]);
        close(g_pipe[1]);
        return 0;
    }
    pthread_detach(t);
    struct sigaction a;
    memset(&a, 0, sizeof a);
    a.sa_handler = on_signal;
    a.sa_flags = SA_RESTART;
    return !sigaction(SIGINT, &a, NULL) && !sigaction(SIGTERM, &a, NULL);
}
#endif

/* Where the system gives no file or thread to listen with, the job waits and a
   signal ends the program, as it would without the job. The next job tries again. */
static struct job* start_signal(struct span got) {
    static int listening;
    lock_take(&g_signals);
    if (!listening) listening = listens();
    struct job* j = new_job();
    j->waits = 1;
    j->seen = number(got);
    if (g_came == j->seen) g_waiting++;
    lock_give(&g_signals);
    return j;
}

/* Answers the last signal and its number. */
static void signalled(struct buf* reply) {
    char digits[24];
    snprintf(digits, sizeof digits, "%llu", (unsigned long long)g_came);
    says(reply, g_last);
    says(reply, digits);
}

static void wait_signal(struct job* j, struct buf* reply) {
    lock_take(&g_signals);
    while (g_came == j->seen && !j->stopped) asked_wait(&g_signals);
    if (g_came == j->seen)
        g_waiting--;
    else
        signalled(reply);
    lock_give(&g_signals);
}

static void stop_signal(struct job* j) {
    lock_take(&g_signals);
    j->stopped = 1;
    asked_wake();
    lock_give(&g_signals);
}

/* ---- a child process ---- */

/* How many bytes a child may write to one stream. One that writes more is killed:
   without a limit it would use up the memory of the program that waits. */
#define MOST_OUTPUT ((size_t)256 << 20)
#define TOO_LONG "it wrote more than 256 MiB to one stream"

/* Pipes are made and handed to a child under this: a child another thread
   starts between the two would keep an end open. */
static lock_t g_starts = LOCK_INIT;

#ifdef _WIN32
/* `s` as UTF-16 the caller frees. */
static WCHAR* wide(struct span s) {
    int n = s.n ? MultiByteToWideChar(CP_UTF8, 0, (const char*)s.p, (int)s.n, NULL, 0) : 0;
    WCHAR* out = malloc(((size_t)n + 1) * sizeof *out);
    if (!out) oom();
    if (n) MultiByteToWideChar(CP_UTF8, 0, (const char*)s.p, (int)s.n, out, n);
    out[n] = 0;
    return out;
}

static void put_w(struct buf* b, WCHAR c) {
    put(b, &c, sizeof c);
}

/* Appends `s` to the command line so that the C runtime's rules read it back:
   in quotes where a blank would split it, a quote escaped, and the backslashes
   before a quote doubled. */
static void quoted(struct buf* line, const WCHAR* s) {
    size_t slashes = 0;
    int quotes = !*s || wcspbrk(s, L" \t\n\v");
    if (line->n) put_w(line, L' ');
    if (quotes) put_w(line, L'"');
    for (;; s++) {
        if (*s == L'\\') {
            slashes++;
            continue;
        }
        size_t n = *s == L'"' || (!*s && quotes) ? 2 * slashes : slashes;
        for (; n; n--) put_w(line, L'\\');
        slashes = 0;
        if (!*s) break;
        if (*s == L'"') put_w(line, L'\\');
        put_w(line, *s);
    }
    if (quotes) put_w(line, L'"');
}

/* Whether the entry `e`, `NAME=value`, sets one of `names`. */
static int sets(const WCHAR* e, WCHAR** names, size_t n) {
    for (size_t i = 0; i < n; i++) {
        size_t len = wcslen(names[i]);
        if (!_wcsnicmp(e, names[i], len) && e[len] == L'=') return 1;
    }
    return 0;
}

/* The child's environment block: the request's variables, then this program's
   other ones. */
static void environment(const struct ask* a, struct buf* block) {
    WCHAR** names = calloc(a->nvars + 1, sizeof *names);
    if (!names) oom();
    for (size_t i = 0; i < a->nvars; i++) {
        WCHAR* value = wide(a->vars[2 * i + 1]);
        names[i] = wide(a->vars[2 * i]);
        put(block, names[i], wcslen(names[i]) * sizeof(WCHAR));
        put_w(block, L'=');
        put(block, value, (wcslen(value) + 1) * sizeof(WCHAR));
        free(value);
    }
    WCHAR* all = GetEnvironmentStringsW();
    for (WCHAR* e = all; e && *e; e += wcslen(e) + 1)
        if (!sets(e, names, a->nvars)) put(block, e, (wcslen(e) + 1) * sizeof(WCHAR));
    if (all) FreeEnvironmentStringsW(all);
    if (!block->n) put_w(block, 0);
    put_w(block, 0);
    for (size_t i = 0; i < a->nvars; i++) free(names[i]);
    free(names);
}

/* The path of the program `name`, which the caller frees: `name` itself where it
   holds a separator, else the first match on PATH. NULL where there is none. */
static WCHAR* found(const WCHAR* name) {
    enum { MOST = 32768 };
    WCHAR *at = calloc(MOST, sizeof *at), *out = calloc(MOST, sizeof *out);
    if (!at || !out) oom();
    DWORD n;
    if (wcspbrk(name, L"\\/:")) {
        n = GetFullPathNameW(name, MOST - 4, out, NULL);
        if (n && n < MOST - 4 && GetFileAttributesW(out) == INVALID_FILE_ATTRIBUTES)
            wcscat(out, L".exe");
    } else {
        n = GetEnvironmentVariableW(L"PATH", at, MOST);
        if (n && n < MOST) n = SearchPathW(at, name, L".exe", MOST - 4, out, NULL);
    }
    free(at);
    if (n && n < MOST - 4) {
        DWORD kind = GetFileAttributesW(out);
        if (kind != INVALID_FILE_ATTRIBUTES && !(kind & FILE_ATTRIBUTE_DIRECTORY)) return out;
    }
    free(out);
    return NULL;
}

/* A batch file runs in cmd.exe, which reads its arguments by rules of its own:
   one could start a second command. */
static int is_batch(const WCHAR* path) {
    size_t n = wcslen(path);
    return n > 4 && (!_wcsicmp(path + n - 4, L".bat") || !_wcsicmp(path + n - 4, L".cmd"));
}

/* A pipe whose end `theirs` a child inherits. */
static int piped(HANDLE* ours, HANDLE* theirs, int child_reads) {
    HANDLE r, w;
    if (!CreatePipe(&r, &w, NULL, 0)) return 0;
    *ours = child_reads ? w : r;
    *theirs = child_reads ? r : w;
    SetHandleInformation(*theirs, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    return 1;
}

static void shut_handle(HANDLE* h) {
    if (*h) CloseHandle(*h);
    *h = NULL;
}

static struct job* start_child(const struct ask* a, struct buf* reply) {
    WCHAR *name = wide(a->program), *folder = wide(a->folder), *path = found(name);
    if (!path || is_batch(path)) {
        if (path)
            fails(reply, "a batch file needs `cmd.exe` as the program");
        else
            says(reply, "notFound");
        free(path);
        free(folder);
        free(name);
        return NULL;
    }
    struct buf line = {0}, block = {0};
    quoted(&line, name);
    for (size_t i = 0; i < a->nargs; i++) {
        WCHAR* arg = wide(a->args[i]);
        quoted(&line, arg);
        free(arg);
    }
    put_w(&line, 0);
    environment(a, &block);
    struct job* j = new_job();
    j->input = a->input;
    j->asked = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!j->asked) oom();
    HANDLE theirs[3] = {NULL, NULL, NULL};
    lock_take(&g_starts);
    if (a->shares) {
        const DWORD std[3] = {STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE};
        HANDLE me = GetCurrentProcess();
        for (int i = 0; i < 3; i++) {
            HANDLE h = GetStdHandle(std[i]);
            if (!h || h == INVALID_HANDLE_VALUE ||
                !DuplicateHandle(me, h, me, &theirs[i], 0, TRUE, DUPLICATE_SAME_ACCESS))
                theirs[i] = NULL;
        }
    } else if (!piped(&j->in, &theirs[0], 1) || !piped(&j->out, &theirs[1], 0) ||
               !piped(&j->err, &theirs[2], 0)) {
        fails(reply, "the system gave no pipe");
    }
    if (!reply->n) {
        HANDLE given[3];
        DWORD n = 0;
        for (int i = 0; i < 3; i++)
            if (theirs[i]) given[n++] = theirs[i];
        STARTUPINFOEXW si;
        PROCESS_INFORMATION pi;
        memset(&si, 0, sizeof si);
        si.StartupInfo.cb = sizeof si;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = theirs[0];
        si.StartupInfo.hStdOutput = theirs[1];
        si.StartupInfo.hStdError = theirs[2];
        SIZE_T size = 0;
        InitializeProcThreadAttributeList(NULL, 1, 0, &size);
        si.lpAttributeList = malloc(size);
        if (!si.lpAttributeList) oom();
        InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &size);
        /* The child inherits these three handles and no other one. */
        if (n)
            UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                                      given, n * sizeof *given, NULL, NULL);
        if (CreateProcessW(path, (WCHAR*)line.p, NULL, NULL, n > 0,
                           CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT, block.p,
                           *folder ? folder : NULL, &si.StartupInfo, &pi)) {
            CloseHandle(pi.hThread);
            j->child = pi.hProcess;
        } else {
            DWORD e = GetLastError();
            char why[64];
            snprintf(why, sizeof why, "Windows error %lu", (unsigned long)e);
            if (e == ERROR_DIRECTORY)
                fails(reply, "the folder is not there");
            else if (e == ERROR_ACCESS_DENIED)
                says(reply, "denied");
            else
                fails(reply, why);
        }
        DeleteProcThreadAttributeList(si.lpAttributeList);
        free(si.lpAttributeList);
    }
    for (int i = 0; i < 3; i++) shut_handle(&theirs[i]);
    lock_give(&g_starts);
    free(line.p);
    free(block.p);
    free(path);
    free(folder);
    free(name);
    if (j->child) return j;
    vyrn_job_end(j);
    return NULL;
}

/* A thread that moves the bytes of one pipe. It ends once the job is stopped,
   whoever still holds the pipe's other end. */
struct moves {
    struct job* job;
    HANDLE from;
    struct buf to;
    int over;   /* whether it read more than MOST_OUTPUT */
    DWORD lost; /* the error for which the rest is lost */
};

static int stopped(struct job* j) {
    return WaitForSingleObject(j->asked, 0) == WAIT_OBJECT_0;
}

static DWORD WINAPI feed(LPVOID arg) {
    struct job* j = ((struct moves*)arg)->job;
    size_t at = 0;
    DWORD n;
    while (at < j->input.n && !stopped(j)) {
        size_t left = j->input.n - at;
        if (!WriteFile(j->in, j->input.p + at, left > 65536 ? 65536 : (DWORD)left, &n, NULL)) break;
        at += n;
    }
    shut_handle(&j->in);
    return 0;
}

static DWORD WINAPI reads(LPVOID arg) {
    struct moves* m = arg;
    uint8_t part[65536];
    DWORD n;
    while (!stopped(m->job) && ReadFile(m->from, part, sizeof part, &n, NULL) && n) {
        put(&m->to, part, n);
        if (m->to.n <= MOST_OUTPUT) continue;
        m->over = 1;
        TerminateProcess(m->job->child, 137);
        SetEvent(m->job->asked);
    }
    /* The end of a pipe is an error too, and so is a read that a cancellation ends. */
    if (n || stopped(m->job)) return 0;
    DWORD e = GetLastError();
    if (e != ERROR_BROKEN_PIPE && e != ERROR_SUCCESS && e != ERROR_OPERATION_ABORTED) m->lost = e;
    return 0;
}

static void wait_child(struct job* j, struct buf* reply) {
    struct moves in = {j, NULL, {0}, 0, 0}, out = {j, j->out, {0}, 0, 0}, err = {j, j->err, {0}, 0, 0};
    int threadless = 0;
    if (j->out) {
        HANDLE t[3];
        t[0] = CreateThread(NULL, 0, feed, &in, 0, NULL);
        t[1] = CreateThread(NULL, 0, reads, &out, 0, NULL);
        t[2] = CreateThread(NULL, 0, reads, &err, 0, NULL);
        if (!t[0] || !t[1] || !t[2]) {
            threadless = 1;
            vyrn_job_stop(j);
        }
        for (int i = 0; i < 3; i++) {
            if (!t[i]) continue;
            HANDLE either[2] = {j->asked, t[i]};
            /* A cancellation that comes before the thread's call finds nothing
               to cancel, so it is asked for until the thread ended. */
            while (WaitForMultipleObjects(2, either, FALSE, INFINITE) == WAIT_OBJECT_0 &&
                   WaitForSingleObject(t[i], 10) == WAIT_TIMEOUT)
                CancelSynchronousIo(t[i]);
            CloseHandle(t[i]);
        }
    }
    DWORD code = 0;
    WaitForSingleObject(j->child, INFINITE);
    GetExitCodeProcess(j->child, &code);
    char digits[16];
    snprintf(digits, sizeof digits, "%lu", (unsigned long)code);
    if (out.over || err.over) {
        fails(reply, TOO_LONG);
    } else if (threadless) {
        fails(reply, "the system gave no thread");
    } else if (out.lost || err.lost) {
        char why[64];
        snprintf(why, sizeof why, "Windows error %lu", (unsigned long)(out.lost ? out.lost : err.lost));
        fails(reply, why);
    } else {
        says(reply, "ok");
        says(reply, digits);
        field(reply, out.to.p, out.to.n);
        field(reply, err.to.p, err.to.n);
    }
    free(out.to.p);
    free(err.to.p);
}

static void stop_child(struct job* j) {
    TerminateProcess(j->child, 137);
    SetEvent(j->asked);
}

static void end_child(struct job* j) {
    shut_handle(&j->in);
    shut_handle(&j->out);
    shut_handle(&j->err);
    shut_handle(&j->child);
    shut_handle(&j->asked);
}
#else
/* `s` as a C string the caller frees. */
static char* text(struct span s) {
    char* out = malloc(s.n + 1);
    if (!out) oom();
    memcpy(out, s.p, s.n);
    out[s.n] = 0;
    return out;
}

/* A path of `a` and `b` with a separator between them, which the caller frees. */
static char* joined(const char* a, size_t n, const char* b) {
    struct buf p = {0};
    put(&p, a, n);
    put_s(&p, "/");
    put(&p, b, strlen(b) + 1);
    return (char*)p.p;
}

/* `path`, which it takes, from this program's folder where it starts from none: a
   child that starts in another folder would read it from there. The caller frees
   it. */
static char* whole(char* path) {
    char here[4096];
    if (*path == '/' || !getcwd(here, sizeof here)) return path;
    char* out = joined(here, strlen(here), path);
    free(path);
    return out;
}

/* 0 where `path` is a file this program may run, else why not. */
static int runs(const char* path) {
    struct stat st;
    if (stat(path, &st)) return errno;
    if (!S_ISREG(st.st_mode)) return EACCES;
    return access(path, X_OK) ? errno : 0;
}

/* The path of the program `name`, which the caller frees: `name` from this
   program's folder where it holds a separator, else the first match on PATH that
   may run. NULL where there is none, and `*why` is the reason. */
static char* found(const char* name, int* why) {
    *why = ENOENT;
    if (!*name) return NULL;
    if (strchr(name, '/')) {
        char* path = whole(text((struct span){(const uint8_t*)name, strlen(name)}));
        if (!(*why = runs(path))) return path;
        free(path);
        return NULL;
    }
    const char* at = getenv("PATH");
    if (!at) at = "/usr/bin:/bin";
    for (;;) {
        size_t n = strcspn(at, ":");
        /* An empty entry names the current folder, which is never searched. */
        if (n) {
            char* path = whole(joined(at, n, name));
            int e = runs(path);
            if (!e) return *why = 0, path;
            if (e == EACCES) *why = e;
            free(path);
        }
        if (!at[n]) return NULL;
        at += n + 1;
    }
}

/* The child's environment: the request's variables, then this program's other
   ones. The caller frees the first `nvars` entries and the array. */
static char** environment(const struct ask* a) {
    size_t n = 0, k = a->nvars;
    while (environ && environ[n]) n++;
    char** out = calloc(n + k + 1, sizeof *out);
    if (!out) oom();
    for (size_t i = 0; i < k; i++) {
        struct span name = a->vars[2 * i], value = a->vars[2 * i + 1];
        struct buf e = {0};
        put(&e, name.p, name.n);
        put_s(&e, "=");
        put(&e, value.p, value.n);
        put(&e, "", 1);
        out[i] = (char*)e.p;
    }
    for (size_t i = 0; i < n; i++) {
        size_t set = 0;
        while (set < a->nvars) {
            struct span name = a->vars[2 * set];
            if (!strncmp(environ[i], (const char*)name.p, name.n) && environ[i][name.n] == '=') break;
            set++;
        }
        if (set == a->nvars) out[k++] = environ[i];
    }
    return out;
}

static void shut_fd(int* fd) {
    if (*fd >= 0) close(*fd);
    *fd = -1;
}

/* A pipe, neither end of which a child inherits by itself. */
static int piped(int* reads, int* writes) {
    int p[2];
    if (pipe(p)) return 0;
    own(p[0]);
    own(p[1]);
    *reads = p[0];
    *writes = p[1];
    return 1;
}

/* Starts `path` with its ends of the pipes `theirs`. Returns 0 or an errno. */
static int spawn(struct job* j, const char* path, char** argv, char** env, const char* folder,
                 const int theirs[3]) {
    posix_spawn_file_actions_t acts;
    posix_spawnattr_t attr;
    posix_spawn_file_actions_init(&acts);
    posix_spawnattr_init(&attr);
    int e = 0;
    if (*folder) e = posix_spawn_file_actions_addchdir_np(&acts, folder);
    for (int i = 0; i < 3 && !e; i++)
        if (theirs[i] >= 0) e = posix_spawn_file_actions_adddup2(&acts, theirs[i], i);
    /* The child starts with SIGPIPE as a shell gives it: this thread blocks it,
       and `vyrn run` ignores it. */
    sigset_t set;
    pthread_sigmask(SIG_SETMASK, NULL, &set);
    sigdelset(&set, SIGPIPE);
    posix_spawnattr_setsigmask(&attr, &set);
    sigemptyset(&set);
    sigaddset(&set, SIGPIPE);
    posix_spawnattr_setsigdefault(&attr, &set);
    posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF);
    if (!e) e = posix_spawn(&j->child, path, &acts, &attr, argv, env);
    posix_spawnattr_destroy(&attr);
    posix_spawn_file_actions_destroy(&acts);
    return e;
}

static struct job* start_child(const struct ask* a, struct buf* reply) {
    int why;
    char *name = text(a->program), *folder = text(a->folder), *path = found(name, &why);
    struct stat st;
    struct job* j = NULL;
    if (!path) {
        if (why == EACCES)
            says(reply, "denied");
        else
            says(reply, "notFound");
    } else if (*folder && (stat(folder, &st) || !S_ISDIR(st.st_mode))) {
        fails(reply, "the folder is not there");
    } else {
        char** argv = calloc(a->nargs + 2, sizeof *argv);
        if (!argv) oom();
        argv[0] = name;
        for (size_t i = 0; i < a->nargs; i++) argv[i + 1] = text(a->args[i]);
        char** env = environment(a);
        int theirs[3] = {-1, -1, -1};
        j = new_job();
        j->input = a->input;
        j->in = j->out = j->err = j->wake[0] = j->wake[1] = -1;
        lock_take(&g_starts);
        int e = 0;
        if (!piped(&j->wake[0], &j->wake[1]))
            e = errno;
        else if (!a->shares && (!piped(&theirs[0], &j->in) || !piped(&j->out, &theirs[1]) ||
                                !piped(&j->err, &theirs[2])))
            e = errno;
        if (!e) e = spawn(j, path, argv, env, folder, theirs);
        for (int i = 0; i < 3; i++) shut_fd(&theirs[i]);
        lock_give(&g_starts);
        for (size_t i = 0; i < a->nargs; i++) free(argv[i + 1]);
        for (size_t i = 0; i < a->nvars; i++) free(env[i]);
        free(argv);
        free(env);
        if (e) {
            if (e == EACCES)
                says(reply, "denied");
            else
                fails(reply, strerror(e));
            j->child = 0;
            vyrn_job_end(j);
            j = NULL;
        }
    }
    free(path);
    free(folder);
    free(name);
    return j;
}

/* Reads what `*fd` holds into `b`, and closes it at its end. Returns 0, or the error for which
   the rest is lost. */
static int take(int* fd, struct buf* b) {
    uint8_t part[65536];
    ssize_t n = read(*fd, part, sizeof part);
    int e = n < 0 && errno != EINTR && errno != EAGAIN ? errno : 0;
    if (n > 0) put(b, part, (size_t)n);
    if (!n || e) shut_fd(fd);
    return e;
}

static void wait_child(struct job* j, struct buf* reply) {
    struct buf out = {0}, err = {0};
    size_t fed = 0;
    int over = 0, lost = 0;
    /* A child that closed its input answers a write with EPIPE, not a signal. */
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGPIPE);
    pthread_sigmask(SIG_BLOCK, &set, NULL);
    if (j->in >= 0) fcntl(j->in, F_SETFL, O_NONBLOCK);
    for (;;) {
        if (fed == j->input.n) shut_fd(&j->in);
        if (j->in < 0 && j->out < 0 && j->err < 0) break;
        struct pollfd p[4] = {
            {j->in, POLLOUT, 0}, {j->out, POLLIN, 0}, {j->err, POLLIN, 0}, {j->wake[0], POLLIN, 0}};
        if (poll(p, 4, -1) < 0) {
            if (errno == EINTR || errno == EAGAIN) continue;
            lost = errno;
            kill(j->child, SIGKILL);
            break;
        }
        /* Stopped: a program the child started may hold the pipes for longer. */
        if (p[3].revents) break;
        if (p[1].revents) lost = take(&j->out, &out);
        if (p[2].revents && !lost) lost = take(&j->err, &err);
        if (lost) {
            kill(j->child, SIGKILL);
            break;
        }
        if (out.n > MOST_OUTPUT || err.n > MOST_OUTPUT) {
            over = 1;
            kill(j->child, SIGKILL);
            break;
        }
        if (p[0].revents) {
            ssize_t n = write(j->in, j->input.p + fed, j->input.n - fed);
            if (n > 0)
                fed += (size_t)n;
            else if (n < 0 && errno != EINTR && errno != EAGAIN)
                fed = j->input.n;
        }
    }
    /* The child stays unreaped until `end_child`, so its number is no other
       process's while a cancellation may kill it. */
    siginfo_t si;
    int got;
    memset(&si, 0, sizeof si);
    do got = waitid(P_PID, (id_t)j->child, &si, WEXITED | WNOWAIT);
    while (got && errno == EINTR);
    if (got) {
        fails(reply, "the system did not say how the program ended");
    } else if (lost) {
        fails(reply, strerror(lost));
    } else if (over) {
        fails(reply, TOO_LONG);
    } else {
        char digits[16];
        snprintf(digits, sizeof digits, "%d", si.si_code == CLD_EXITED ? si.si_status : 128 + si.si_status);
        says(reply, "ok");
        says(reply, digits);
        field(reply, out.p, out.n);
        field(reply, err.p, err.n);
    }
    free(out.p);
    free(err.p);
}

static void stop_child(struct job* j) {
    kill(j->child, SIGKILL);
    ssize_t n = write(j->wake[1], "", 1);
    (void)n;
}

static void end_child(struct job* j) {
    shut_fd(&j->in);
    shut_fd(&j->out);
    shut_fd(&j->err);
    shut_fd(&j->wake[0]);
    shut_fd(&j->wake[1]);
    if (j->child)
        while (waitpid(j->child, NULL, 0) < 0 && errno == EINTR) {
        }
}
#endif

struct job* vyrn_job_start(const uint8_t* bytes, size_t len, int locked, struct buf* reply) {
    struct span* f;
    size_t n = fields(bytes, len, &f);
    struct job* j = NULL;
    struct ask a;
    if (n == 2 && f[0].n == 6 && !memcmp(f[0].p, "signal", 6)) {
        j = start_signal(f[1]);
    } else if (locked) {
        fails(reply, "this program is locked into a folder, and another would not be");
    } else if (!read_ask(f, n, &a)) {
        fails(reply, "a name, an argument or a variable holds a NUL byte");
    } else {
        const struct span* bad = no_name(&a);
        if (bad) {
            struct buf why = {0};
            put_s(&why, "`");
            put(&why, bad->p, bad->n);
            put_s(&why, "` is no name of a variable");
            says(reply, "failed");
            field(reply, why.p, why.n);
            free(why.p);
        } else {
            j = start_child(&a, reply);
        }
    }
    free(f);
    return j;
}

void vyrn_job_wait(struct job* j, struct buf* reply) {
    if (j->waits)
        wait_signal(j, reply);
    else
        wait_child(j, reply);
}

void vyrn_job_stop(struct job* j) {
    if (j->waits)
        stop_signal(j);
    else
        stop_child(j);
}

void vyrn_job_end(struct job* j) {
    if (!j->waits) end_child(j);
    free(j);
}
