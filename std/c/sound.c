/* The speakers: the C of `std/sound/speakers`. SDL's own thread takes frames from a ring, which
   the thread that mixes fills. As `window.c` does, it finds SDL 3 while the program runs.

   SDL starts and ends its audio on the main thread only, so the first call starts it and it stays.
   A stream may open and close on any thread. */
#include "sdl.h"
#include "sound_sdl.h"
#include "sound.h"
#include <stdlib.h>
#include <string.h>

#define X(result, name, takes) static result(SDLCALL* name) takes;
SDL_FUNCTIONS
#undef X

/* Frames of the ring, a power of two: 2.7 s at 48,000 a second. */
#define RING 131072

static float g_ring[RING * 2];
static SDL_AudioStream* g_stream;
static SDL_Semaphore* g_asks; /* signalled when SDL took frames */
static const char* g_why = "";
static int64_t g_id, g_rate, g_since;
/* All below is under the stream's lock. Frames up to `g_played` are SDL's, and up to `g_filled`
   mixed. */
static int64_t g_played, g_filled, g_block;
static uint64_t g_asked; /* when SDL took frames last, in ns */
static bool g_gap;
/* When a mix in the program's own thread began, and how many frames such a mix may take. */
static uint64_t g_began;
static int64_t g_takes;

static void SDLCALL give(void* none, SDL_AudioStream* stream, int more, int total) {
    (void)none;
    (void)total;
    int64_t n = more / 8;
    if (n <= 0) return;
    g_asked = SDL_GetTicksNS();
    g_block = n;
    while (n > 0) {
        static const float silence[512];
        int64_t k = n;
        if (g_played < g_filled) {
            const int64_t at = g_played & (RING - 1);
            if (k > RING - at) k = RING - at;
            if (k > g_filled - g_played) k = g_filled - g_played;
            SDL_PutAudioStreamData(stream, g_ring + at * 2, (int)k * 8);
        } else {
            if (k > 256) k = 256;
            SDL_PutAudioStreamData(stream, silence, (int)k * 8);
            g_gap = true;
        }
        g_played += k;
        n -= k;
    }
    SDL_SignalSemaphore(g_asks);
}

static int64_t refused(void) {
    g_why = SDL_GetError();
    return -1;
}

int64_t vyrn_sound_open(int32_t rate) {
    static bool started;
    static int64_t last;
    if (g_stream) return -2;
    if (!SDL_InitSubSystem) {
        void* lib = sdl_library();
        if (!lib) return 0;
        bool all = true;
#define X(result, name, takes) all &= (*(void**)&name = sdl_symbol(lib, #name)) != NULL;
        SDL_FUNCTIONS
#undef X
        if (!all) {
            SDL_InitSubSystem = NULL;
            return 0;
        }
    }
    if (!started) {
        if (!SDL_InitSubSystem(SDL_INIT_AUDIO)) return refused();
        g_asks = SDL_CreateSemaphore(0);
        if (!g_asks) return refused();
        started = true;
    }
    const SDL_AudioSpec spec = {SDL_AUDIO_F32LE, 2, rate};
    g_rate = rate;
    g_played = g_filled = g_block = g_takes = g_since = 0;
    /* The first frames fade in, as after a gap. */
    g_gap = true;
    g_stream = SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, &spec, give, NULL);
    if (!g_stream) return refused();
    SDL_ResumeAudioStreamDevice(g_stream);
    return g_id = ++last;
}

int64_t vyrn_sound_error(uint8_t* text, int64_t n) {
    const int64_t all = (int64_t)strlen(g_why);
    if (n > all) n = all;
    memcpy(text, g_why, (size_t)n);
    return n;
}

static bool open(int64_t id) { return g_stream && id == g_id; }

void vyrn_sound_close(int64_t id) {
    if (!open(id)) return;
    SDL_DestroyAudioStream(g_stream);
    g_stream = NULL;
}

int32_t vyrn_sound_beside(int64_t id) {
    (void)id;
    return 0;
}

/* Where the frames that are not mixed yet begin. */
static int64_t end(void) { return g_filled > g_played ? g_filled : g_played; }

int64_t vyrn_sound_wait(int64_t id) {
    static int64_t urgent;
    if (!open(id)) return 0;
    if (urgent != id) {
        /* The system may refuse; the sound then has the program's own priority. */
        SDL_SetCurrentThreadPriority(SDL_THREAD_PRIORITY_TIME_CRITICAL);
        urgent = id;
    }
    for (;;) {
        SDL_LockAudioStream(g_stream);
        const int64_t want = g_played + (g_block ? g_block : 1024) * 2 - end();
        SDL_UnlockAudioStream(g_stream);
        if (want >= 64) return want / 64 * 64;
        if (!SDL_WaitSemaphoreTimeout(g_asks, 20)) return 0;
    }
}

bool vyrn_sound_gap(int64_t id) {
    if (!open(id)) return false;
    SDL_LockAudioStream(g_stream);
    const bool was = g_gap;
    g_gap = false;
    SDL_UnlockAudioStream(g_stream);
    return was;
}

/* Writes frames from `from` on, which is not before `g_played`. */
static void fill(int64_t from, const float* samples, int64_t frames) {
    while (frames > 0) {
        const int64_t at = from & (RING - 1);
        const int64_t k = frames < RING - at ? frames : RING - at;
        memcpy(g_ring + at * 2, samples, (size_t)k * 8);
        samples += k * 2;
        from += k;
        frames -= k;
    }
    g_filled = from;
}

void vyrn_sound_add(int64_t id, const float* samples, int64_t n) {
    if (!open(id)) return;
    SDL_LockAudioStream(g_stream);
    fill(end(), samples, n / 2);
    SDL_UnlockAudioStream(g_stream);
}

int64_t vyrn_sound_next(int64_t id) {
    if (!open(id)) return 0;
    SDL_LockAudioStream(g_stream);
    g_began = SDL_GetTicksNS();
    int64_t n = g_played + g_takes;
    /* Early in a block SDL asks again much later. Late in one, it may ask during the mix. */
    if ((int64_t)(g_began - g_asked) > g_block * 500000000 / g_rate) n += g_block;
    SDL_UnlockAudioStream(g_stream);
    return (n + 63) / 64 * 64;
}

int64_t vyrn_sound_since(int64_t id) { return open(id) ? g_since : 0; }

void vyrn_sound_put(int64_t id, int64_t from, const float* samples, int64_t n) {
    if (!open(id)) return;
    SDL_LockAudioStream(g_stream);
    g_since = from;
    int64_t frames = n / 2, late = g_played - from;
    if (late < 0) late = 0;
    if (late > frames) late = frames;
    fill(from + late, samples + late * 2, frames - late);
    /* The next mix may take twice as long as this one, and at most 50 ms. */
    const int64_t took = (int64_t)(SDL_GetTicksNS() - g_began) / 1000 * g_rate / 500000;
    g_takes = took > g_takes ? took : g_takes - g_takes / 32;
    if (g_takes > g_rate / 20) g_takes = g_rate / 20;
    SDL_UnlockAudioStream(g_stream);
}

int64_t vyrn_sound_end(int64_t id) {
    if (!open(id)) return 0;
    SDL_LockAudioStream(g_stream);
    const int64_t at = end();
    SDL_UnlockAudioStream(g_stream);
    return at;
}

int64_t vyrn_sound_heard(int64_t id) {
    if (!open(id)) return INT64_MAX;
    SDL_LockAudioStream(g_stream);
    /* The device still holds a block or two of what it took. */
    const int64_t at = g_played - g_block * 2;
    SDL_UnlockAudioStream(g_stream);
    return at;
}
