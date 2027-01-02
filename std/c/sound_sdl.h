/* The part of SDL 3.4 `sound.c` calls, taken from SDL's headers, so a build needs no SDL.
   Copyright (C) 1997-2026 Sam Lantinga <slouken@libsdl.org>
   SPDX-License-Identifier: Zlib */
#include <stdbool.h>
#include <stdint.h>
#ifdef _WIN32
#define SDLCALL __cdecl
#else
#define SDLCALL
#endif

typedef struct SDL_AudioStream SDL_AudioStream;
typedef struct SDL_Semaphore SDL_Semaphore;
typedef struct SDL_AudioSpec { int format, channels, freq; } SDL_AudioSpec;
typedef void(SDLCALL* SDL_AudioStreamCallback)(void*, SDL_AudioStream*, int, int);

#define SDL_INIT_AUDIO 0x10u
#define SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK 0xffffffffu
#define SDL_THREAD_PRIORITY_TIME_CRITICAL 3
/* `SDL_AUDIO_F32`: little-endian, as every machine Vyrn runs on. */
#define SDL_AUDIO_F32LE 0x8120

#define SDL_FUNCTIONS \
    X(bool, SDL_InitSubSystem, (uint32_t)) \
    X(const char*, SDL_GetError, (void)) \
    X(uint64_t, SDL_GetTicksNS, (void)) \
    X(SDL_AudioStream*, SDL_OpenAudioDeviceStream, (uint32_t, const SDL_AudioSpec*, SDL_AudioStreamCallback, void*)) \
    X(bool, SDL_ResumeAudioStreamDevice, (SDL_AudioStream*)) \
    X(void, SDL_DestroyAudioStream, (SDL_AudioStream*)) \
    X(bool, SDL_PutAudioStreamData, (SDL_AudioStream*, const void*, int)) \
    X(bool, SDL_LockAudioStream, (SDL_AudioStream*)) \
    X(bool, SDL_UnlockAudioStream, (SDL_AudioStream*)) \
    X(SDL_Semaphore*, SDL_CreateSemaphore, (uint32_t)) \
    X(void, SDL_SignalSemaphore, (SDL_Semaphore*)) \
    X(bool, SDL_WaitSemaphoreTimeout, (SDL_Semaphore*, int32_t)) \
    X(bool, SDL_SetCurrentThreadPriority, (int))
