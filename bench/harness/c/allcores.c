/* A transcription of examples/allcores.vyrn: a thread per core, each taking the
   next row that none has. N is the first argument. */
#ifdef _WIN32
#include <windows.h>
#else
#define _DEFAULT_SOURCE /* _SC_NPROCESSORS_ONLN */
#include <pthread.h>
#include <unistd.h>
#endif
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>

static int size;
static atomic_int next;
static atomic_llong total;

static int steps_at(double x, double y) {
    double a = 0, b = 0;
    for (int step = 0; step < 500; step++) {
        double aa = a * a, bb = b * b;
        if (aa + bb > 4.0) return step;
        b = 2.0 * a * b + y;
        a = aa - bb + x;
    }
    return 500;
}

static void rows(void) {
    long long sum = 0;
    for (int y; (y = atomic_fetch_add(&next, 1)) < size;)
        for (int x = 0; x < size; x++) sum += steps_at(3.0 * x / size - 2.0, 2.0 * y / size - 1.0);
    atomic_fetch_add(&total, sum);
}

#ifdef _WIN32
static DWORD WINAPI work(void *unused) {
    (void)unused;
    rows();
    return 0;
}
#else
static void *work(void *unused) {
    (void)unused;
    rows();
    return NULL;
}
#endif

int main(int argc, char **argv) {
    size = argc > 1 ? atoi(argv[1]) : 100;
#ifdef _WIN32
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    HANDLE threads[64];
    int cores = info.dwNumberOfProcessors < 64 ? (int)info.dwNumberOfProcessors : 64;
    for (int i = 0; i < cores; i++)
        if (!(threads[i] = CreateThread(NULL, 0, work, NULL, 0, NULL))) return 1;
    WaitForMultipleObjects(cores, threads, TRUE, INFINITE);
#else
    pthread_t threads[64];
    long online = sysconf(_SC_NPROCESSORS_ONLN);
    int cores = online < 64 ? (int)online : 64;
    for (int i = 0; i < cores; i++)
        if (pthread_create(&threads[i], NULL, work, NULL)) return 1;
    for (int i = 0; i < cores; i++) pthread_join(threads[i], NULL);
#endif
    printf("steps %lld\n", (long long)total);
    return 0;
}
