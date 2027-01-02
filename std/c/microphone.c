/* The microphone: the C of `std/sound/microphone`. It is a library apart from `sound.c`, whose lock
   the thread that mixes holds while it waits. SDL counts who started its audio, so both may. */
#include "sdl.h"
#include "microphone_sdl.h"
#include "microphone.h"

#define X(result, name, takes) static result(SDLCALL* name) takes;
SDL_FUNCTIONS
#undef X

static SDL_AudioStream* g_stream;
static const char* g_why = "";
static int64_t g_id, g_most; /* the bytes of ten seconds */

static int64_t refused(void) {
    g_why = SDL_GetError();
    return -1;
}

int64_t vyrn_microphone_open(int32_t rate) {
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
    if (!started && !SDL_InitSubSystem(SDL_INIT_AUDIO)) return refused();
    started = true;
    const SDL_AudioSpec spec = {SDL_AUDIO_F32LE, 1, rate};
    g_most = (int64_t)rate * 10 * 4;
    g_stream = SDL_OpenAudioDeviceStream(SDL_AUDIO_DEVICE_DEFAULT_RECORDING, &spec, NULL, NULL);
    if (!g_stream) return refused();
    SDL_ResumeAudioStreamDevice(g_stream);
    return g_id = ++last;
}

static bool open(int64_t id) { return g_stream && id == g_id; }

int64_t vyrn_microphone_state(int64_t id) { return open(id) ? 1 : -1; }

int64_t vyrn_microphone_error(uint8_t* text, int64_t n) {
    const int64_t all = (int64_t)strlen(g_why);
    if (n > all) n = all;
    memcpy(text, g_why, (size_t)n);
    return n;
}

int64_t vyrn_microphone_ready(int64_t id) {
    if (!open(id)) return 0;
    int64_t have = SDL_GetAudioStreamAvailable(g_stream);
    while (have > g_most) {
        char old[4096];
        const int64_t more = have - g_most;
        const int got = SDL_GetAudioStreamData(g_stream, old, more < 4096 ? (int)more : 4096);
        if (got <= 0) break;
        have -= got;
    }
    return have > 0 ? have / 4 : 0;
}

int64_t vyrn_microphone_take(int64_t id, float* samples, int64_t n) {
    if (!open(id)) return 0;
    const int got = SDL_GetAudioStreamData(g_stream, samples, (int)n * 4);
    return got > 0 ? got / 4 : 0;
}

void vyrn_microphone_close(int64_t id) {
    if (!open(id)) return;
    SDL_DestroyAudioStream(g_stream);
    g_stream = NULL;
}
