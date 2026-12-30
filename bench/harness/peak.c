/* Runs a command and writes the most memory it held at once, in bytes, to a
   file: `peak OUT CMD ARGS...`. run.py uses it where the only answer the
   system gives is `ru_maxrss`.

   run.py can't read that number itself. A child starts out in the memory of
   the process that made it, and the system counts that memory as the child's
   peak, so every program under Python's own size would report Python's. This
   process is about a megabyte. The number covers the command and every
   process it waited for, so a build counts its compiler. */
#define _DEFAULT_SOURCE /* wait4, which C11 alone does not declare */
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 3) return 125;
    pid_t child = fork();
    if (child < 0) return 125;
    if (child == 0) {
        execvp(argv[2], argv + 2);
        _exit(127);
    }
    int status;
    struct rusage used;
    if (wait4(child, &status, 0, &used) != child) return 125;
#ifdef __APPLE__
    long long bytes = used.ru_maxrss;
#else
    long long bytes = used.ru_maxrss * 1024LL;
#endif
    FILE *out = fopen(argv[1], "w");
    if (!out) return 125;
    fprintf(out, "%lld\n", bytes);
    if (fclose(out) != 0) return 125;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 126;
}
