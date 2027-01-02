/* An SDL 3 whose speakers write what they play to the file $HEARD. They take 1024 frames every
   60 ms, which is a third of the real speed, so a busy machine does not miss one. Its microphone has
   heard 600,000 samples as it opens, and sample n is n % 1024 / 1024. */
#include <pthread.h>
#include <semaphore.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

typedef void (*Callback)(void*, void*, int, int);

static Callback g_give;
static FILE* g_heard;
static pthread_t g_plays;
static volatile bool g_open;
static pthread_mutex_t g_lock;
static sem_t g_semaphore;
static int g_taken;

static void* plays(void* stream) {
    while (g_open) {
        usleep(60000);
        pthread_mutex_lock(&g_lock);
        g_give(NULL, stream, 1024 * 8, 1024 * 8);
        pthread_mutex_unlock(&g_lock);
    }
    return NULL;
}

bool SDL_InitSubSystem(uint32_t flags) { return flags == 0x10 && !getenv("REFUSE"); }
const char* SDL_GetError(void) { return "the fake refuses"; }
uint64_t SDL_GetTicksNS(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000 + (uint64_t)t.tv_nsec;
}
void* SDL_OpenAudioDeviceStream(uint32_t device, const int* spec, Callback give, void* none) {
    (void)none;
    if (device == 0xfffffffeu) return spec[0] == 0x8120 && spec[1] == 1 && spec[2] == 48000 ? &g_taken : NULL;
    if (device != 0xffffffffu || spec[0] != 0x8120 || spec[1] != 2 || spec[2] != 48000) return NULL;
    pthread_mutexattr_t again;
    pthread_mutexattr_init(&again);
    pthread_mutexattr_settype(&again, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&g_lock, &again);
    g_give = give;
    g_heard = fopen(getenv("HEARD"), "wb");
    return &g_lock;
}
bool SDL_ResumeAudioStreamDevice(void* stream) {
    if (stream == &g_taken) return true;
    g_open = true;
    return pthread_create(&g_plays, NULL, plays, stream) == 0;
}
void SDL_DestroyAudioStream(void* stream) {
    if (stream == &g_taken) return;
    g_open = false;
    pthread_join(g_plays, NULL);
    fclose(g_heard);
}
bool SDL_PutAudioStreamData(void* stream, const void* samples, int n) {
    (void)stream;
    return fwrite(samples, 1, (size_t)n, g_heard) == (size_t)n;
}
int SDL_GetAudioStreamAvailable(void* stream) {
    (void)stream;
    return (600000 - g_taken) * 4;
}
int SDL_GetAudioStreamData(void* stream, float* samples, int n) {
    (void)stream;
    for (int i = 0; i < n / 4; i++) samples[i] = (float)(g_taken++ % 1024) / 1024;
    return n;
}
bool SDL_LockAudioStream(void* stream) { return pthread_mutex_lock(stream) == 0; }
bool SDL_UnlockAudioStream(void* stream) { return pthread_mutex_unlock(stream) == 0; }
void* SDL_CreateSemaphore(uint32_t n) { return sem_init(&g_semaphore, 0, n) ? NULL : &g_semaphore; }
void SDL_SignalSemaphore(void* s) { sem_post(s); }
bool SDL_WaitSemaphoreTimeout(void* s, int32_t ms) {
    struct timespec t;
    clock_gettime(CLOCK_REALTIME, &t);
    t.tv_nsec += (long)ms * 1000000;
    t.tv_sec += t.tv_nsec / 1000000000;
    t.tv_nsec %= 1000000000;
    return sem_timedwait(s, &t) == 0;
}
bool SDL_SetCurrentThreadPriority(int priority) { return priority == 3; }
