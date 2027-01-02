#ifndef VYRN_SDL_H
#define VYRN_SDL_H
/* Finds SDL 3 while the program runs: beside the program, then among the system's libraries. */
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#ifdef __APPLE__
#include <mach-o/dyld.h>
#endif
#endif
#include <string.h>

static void* sdl_symbol(void* lib, const char* name) {
#ifdef _WIN32
    return (void*)GetProcAddress((HMODULE)lib, name);
#else
    return dlsym(lib, name);
#endif
}

static void* sdl_library(void) {
#ifdef _WIN32
    /* Windows looks beside the program first. */
    return (void*)LoadLibraryA("SDL3.dll");
#else
#ifdef __APPLE__
    static const char* const names[] = {"libSDL3.0.dylib", "/opt/homebrew/lib/libSDL3.0.dylib", "/usr/local/lib/libSDL3.0.dylib"};
#else
    static const char* const names[] = {"libSDL3.so.0"};
#endif
    char path[4096 + 32];
#ifdef __APPLE__
    uint32_t room = 4096;
    ssize_t len = _NSGetExecutablePath(path, &room) ? -1 : (ssize_t)strlen(path);
#else
    ssize_t len = readlink("/proc/self/exe", path, 4096);
#endif
    while (len > 0 && path[len - 1] != '/') len--;
    void* lib = NULL;
    if (len > 0) {
        strcpy(path + len, names[0]);
        lib = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    }
    for (size_t i = 0; !lib && i < sizeof names / sizeof *names; i++) lib = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
    return lib;
#endif
}
#endif
