#ifndef VYRN_SCENE_H
#define VYRN_SCENE_H
/* Draws with shaders on the device of `std/gpu`: what `std/graphics/scene` calls in `scene.c`. */
#include <stdbool.h>
#include <stdint.h>

/* When a frame is shown: with the screen's next picture, the newest one with it, or at once. */
enum { VYRN_SYNC_ON, VYRN_SYNC_LATEST, VYRN_SYNC_OFF };
/* How a pipeline draws, a bit each: mixed with what is behind, added to it, both sides of a
   triangle, over everything, by a mesh shader, and with one before it that skips empty patches. `VYRN_STYLE_LAYER` is added for each picture
   that a draw goes into after the first. */
enum { VYRN_STYLE_MIXED = 1, VYRN_STYLE_ADDED = 2, VYRN_STYLE_BOTH = 4, VYRN_STYLE_TOP = 8, VYRN_STYLE_MESH = 16, VYRN_STYLE_SPARSE = 32, VYRN_STYLE_LAYER = 64 };
/* What `vyrn_scene_tell` answers. */
enum { VYRN_SCENE_WIDE, VYRN_SCENE_HIGH, VYRN_SCENE_SECONDS, VYRN_SCENE_STEP, VYRN_SCENE_SYNC, VYRN_SCENE_SAMPLES, VYRN_SCENE_MESH, VYRN_SCENE_FAILED, VYRN_SCENE_BRIGHT };

/* Why the last call failed. */
const char* vyrn_scene_error(void);
/* A renderer on the device `shared` (`vyrn_gpu_shared`), for the window that `vyrn_window_native`
   tells of, or for a picture of `wide` by `high` pixels where `system` is 0; 0 where it failed.
   `bright` asks for a window's picture that is brighter than white where a color is above 1. */
int64_t vyrn_scene_open(int64_t shared, int32_t system, int64_t display, int64_t window, int64_t wide, int64_t high, int32_t samples, int32_t sync, bool bright);
void vyrn_scene_close(int64_t scene);
double vyrn_scene_tell(int64_t scene, int32_t what);
/* The number of a pipeline of the module `code`, or -1. */
int32_t vyrn_scene_pipeline(int64_t scene, const uint8_t* code, int64_t n, int32_t style);
/* The number of a picture to draw into, or -1. */
int32_t vyrn_scene_picture(int64_t scene, int64_t wide, int64_t high);
/* The number of a picture of the `n` pixels `0xAARRGGBB`, in rows of `wide`, or -1. They are colors
   in sRGB, or numbers where `colors` is false. */
int32_t vyrn_scene_filled(int64_t scene, const uint32_t* pixels, int64_t n, int64_t wide, bool colors);
/* Begins a frame for a window of `wide` by `high` pixels, on a screen whose white is `white`; false
   where none can be drawn. */
bool vyrn_scene_next(int64_t scene, int32_t wide, int32_t high, double white);
/* The next draws go into the `n` pictures `pictures`, or on the screen where `n` is 0. The first
   starts with the color given, and the others with 0. */
bool vyrn_scene_into(int64_t scene, const int32_t* pictures, int64_t n, double red, double green, double blue);
/* The next draw is of `count` corners or patches with `pipeline`; false where its layers are not as
   many as the pictures being drawn into. */
bool vyrn_scene_draw(int64_t scene, int32_t pipeline, int64_t count);
/* Draws, with the values the table of `words` words holds (`gpu.h`). */
int32_t vyrn_scene_work(const int64_t* work, int64_t words);
/* Ends the frame and shows it. */
bool vyrn_scene_end(int64_t scene);
/* Copies the last frame of a renderer with no window, `0xRRGGBB` for each pixel. */
bool vyrn_scene_read(int64_t scene, uint32_t* pixels, int64_t n);
#endif
