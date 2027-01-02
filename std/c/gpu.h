#ifndef VYRN_GPU_H
#define VYRN_GPU_H
/* Before any header of Windows' C library, which else warns of `getenv`. */
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
/* What `std/gpu` passes `gpu.c`, and the numbers `std/gpu/spirv` writes its modules by. A test
   holds the two to one another. */
#include <stddef.h>
#include <stdint.h>

/* The entry point of a kernel's module. */
#define VYRN_ENTRY "main"
/* The entry point of a kernel whose every turn is a group of lanes. */
#define VYRN_ENTRY_TURNS "turns"
/* Those of the module of a pipeline (`scene.c`): for a corner or a patch, and for a pixel. */
#define VYRN_ENTRY_CORNER "corner"
#define VYRN_ENTRY_PIXEL "pixel"
#define VYRN_ENTRY_SIEVE "sieve"
/* What a module built with `--set std/gpu/spirv.nativeFloat=true` names in its OpModuleProcessed. */
#define VYRN_NATIVE "native-float"
/* The bindings of the slots, which hold whether a lane failed, and of the results. */
#define VYRN_SLOTS 0
#define VYRN_RESULTS 1
/* How a kernel runs: the program stands still until its results are back; or it goes on, and the
   results stay on the device, or come back once it asks for them (`VYRN_ASKED_NEXT`). The arrays
   of `LATER` and `LENT` are lent: nothing writes or frees them until the kernel ends. `TRY` asks
   whether the device runs such a kernel, and nobody reads its results. A page cannot stand still, so
   it answers that with no run, and a kernel with `BACK` does not run there. */
enum { VYRN_HOW_BACK, VYRN_HOW_KEEP, VYRN_HOW_LATER, VYRN_HOW_LENT, VYRN_HOW_TRY };
/* What a kernel does with a span, in the low four bits of its third word: reads it, answers it,
   or changes it in place. A kernel that changes one answers none. Of one whose elements are
   totals the next four bits name the operator that joins two updates, and the next eight the
   bytes of an element. `VYRN_SPAN_PARTS` is set where a kernel stores an element in parts. */
enum { VYRN_SPAN_READ, VYRN_SPAN_RESULTS, VYRN_SPAN_CHANGED };
#define VYRN_SPAN_PARTS (1u << 16)
/* Set where other code of the program may write the array while the kernel runs. */
#define VYRN_SPAN_LOOSE (1u << 17)
/* What the host adds to an array a loop changes that a device held: the device alone has it once
   the loop is done, or the program's memory does and no device. */
#define VYRN_SPAN_STAYS (1u << 18)
#define VYRN_SPAN_HERE (1u << 19)
enum { VYRN_JOIN_NONE, VYRN_JOIN_PLUS, VYRN_JOIN_AND, VYRN_JOIN_OR, VYRN_JOIN_XOR };
/* The most buffers one kernel binds: what every Vulkan device allows a stage. */
#define VYRN_MOST_SPANS 16
/* The lanes of one group. */
#define VYRN_GROUP 64u
/* The groups in one row of a dispatch: the most every device allows. */
#define VYRN_ROW 65535u
/* The capabilities a device may lack: integers of 64 bits, and arrays of 16 and of 8. */
#define VYRN_INT64 11
#define VYRN_STORAGE_16 4433
#define VYRN_STORAGE_8 4448
/* The products of a matrix unit. A module with them has three constants, 0 to 2: the rows and
   the columns of a tile of the product, and the products of a sum that one step adds. The
   sizes of its matrices are multiples of the numbers below. */
#define VYRN_MATRICES 6022
#define VYRN_TILE_SIDE 16u
#define VYRN_TILE_DEPTH 32u
/* Each float control's capability and execution mode. */
#define VYRN_FLOAT16 9
#define VYRN_DENORM_PRESERVE 4464
#define VYRN_DENORM_PRESERVE_MODE 4459
#define VYRN_SIGNED_ZERO 4466
#define VYRN_SIGNED_ZERO_MODE 4461
#define VYRN_ROUND_RTE 4467
#define VYRN_ROUND_RTE_MODE 4462

/* The float controls a device offers for a float of one width. */
struct vyrn_gpu_floats {
    uint32_t subnormals, round_to_even, signed_zero_inf_nan;
};

/* The bytes of one binding. `key` names them where the device may hold an array of them: the
   number of the program's memory, from 1, and their address there. */
struct vyrn_gpu_key {
    uint64_t memory, at;
};
struct vyrn_gpu_span {
    uint8_t* at;
    uint32_t len;
    uint32_t role;
    struct vyrn_gpu_key key;
};

/* The words, of 64 bits, of the table that says what a device is asked (`std/gpu/kernels`): where the table
   is in the program's memory, what is asked, the devices, a bit for each, the lanes, how they
   run, where the module is and its size, and where the memory's number is, 0 until this file
   gives it one. Then three words for each span: where its bytes are, how many, and its role. */
enum {
    VYRN_WORK_AT,
    VYRN_WORK_ASKED,
    VYRN_WORK_DEVICE,
    VYRN_WORK_LANES,
    VYRN_WORK_HOW,
    VYRN_WORK_CODE,
    VYRN_WORK_SIZE,
    VYRN_WORK_NUMBER,
    VYRN_WORK_SPANS
};
/* The most devices. */
#define VYRN_MOST_DEVICES 16
/* The words of a table that asks for a text: which one, then the answer: whether there is one,
   and 2 if it is what a failed check prints,
   its bytes, and the text, eight bytes to a word (`std/gpu/device-table`, `textOf`). */
#define VYRN_TEXT_BYTES 256
enum { VYRN_TEXT_WHICH = 3, VYRN_TEXT_KNOWN, VYRN_TEXT_LENGTH, VYRN_TEXT_AT, VYRN_TEXT_END = VYRN_TEXT_AT + VYRN_TEXT_BYTES / 8 };
/* The texts of a device: its name, its driver, and what names it after a restart. */
enum { VYRN_TEXT_NAME, VYRN_TEXT_DRIVER, VYRN_TEXT_ID };
/* What follows the text of a device: its `VkPhysicalDeviceType`, the number of its maker, and
   three counts of bytes: the largest array, its memory, and what the program may still take of
   it, below 0 if the driver does not say. */
enum { VYRN_TELL_KIND = VYRN_TEXT_END, VYRN_TELL_MAKER, VYRN_TELL_LARGEST, VYRN_TELL_MEMORY, VYRN_TELL_FREE, VYRN_TELL_WORDS };
/* To run a kernel; to hold a copy of the span; to copy what the device holds of the span into
   it; to forget each array whose bytes begin at the span or above, and below its second word;
   for the text that says why the last kernel did not run; to tell of a device; for the text
   `VYRN_GPU` holds; for the address of a `vyrn_gpu_shared`, in the word `VYRN_TEXT_AT`; to go one step towards having the span, on the device
   where the table's `VYRN_WORK_HOW` is `VYRN_HOW_KEEP` and else in the program's memory, or, if
   `VYRN_WORK_LANES` says how many elements it has, element `VYRN_WORK_CODE` of it there, where
   `VYRN_WORK_HOW` is whether the program waited for it before; to go
   one step towards having what the turns of a loop wrote in the program's memory, where
   `VYRN_WORK_HOW` is the loop's number, or 0 for the one started last; to end that loop, which
   then writes nothing; to give another API the memory of the span on its device. */
enum { VYRN_ASKED_RUN, VYRN_ASKED_SEND, VYRN_ASKED_HOME, VYRN_ASKED_DROP, VYRN_ASKED_WHY, VYRN_ASKED_TELL, VYRN_ASKED_NAMED, VYRN_ASKED_SHARED, VYRN_ASKED_NEXT, VYRN_ASKED_LAND, VYRN_ASKED_LEAVE, VYRN_ASKED_GIVE };
/* The answer to `VYRN_ASKED_NEXT`, after its one span: whether the device has the array and no
   lane that made it failed; then what to wait for before the next step:
   the address of a function that waits on any thread, and its two arguments (`hostForeign`). The
   address is 0 after the last step. About a loop the first word is a `VYRN_TURNS_*`, and the
   table's `VYRN_WORK_HOW` is the loop's number. */
enum { VYRN_NEXT_GOOD = VYRN_WORK_SPANS + 3, VYRN_NEXT_WAIT, VYRN_NEXT_WORDS = VYRN_NEXT_WAIT + 3 };
/* The answer to `VYRN_ASKED_GIVE`: whether there is a handle, a descriptor of a file or on Windows a
   `HANDLE`, which the caller owns, and the bytes of its memory. The text is the device's id. */
enum { VYRN_GIVEN_GOOD = VYRN_WORK_SPANS + 3, VYRN_GIVEN_HANDLE, VYRN_GIVEN_BYTES, VYRN_GIVEN_WORDS = VYRN_TEXT_END };
enum { VYRN_TURNS_DONE, VYRN_TURNS_RUN, VYRN_TURNS_FAILED };

/* The text `id` of a module of `words` words (`OpString`). */
static inline const char* vyrn_text_of(const uint32_t* module, size_t words, uint32_t id) {
    for (size_t at = 5; at < words;) {
        const uint32_t len = module[at] >> 16;
        if ((module[at] & 0xffff) == 7 && module[at + 1] == id) return (const char*)&module[at + 2];
        if (!len) break;
        at += len;
    }
    return "a check failed";
}

/* An open device, for another library of the program that uses it (`scene.c`): Vulkan's own
   handles, and `get`, its `vkGetInstanceProcAddr`. `draws` is whether the queue draws with
   VK_KHR_dynamic_rendering, `shows` whether it shows in a window, and `meshes` whether it has
   mesh shaders. `pick`, called with `gpu`, finds the form of a module that runs there, and `kept`
   the buffer of an array that a kernel left on the device. The library counts its
   `renderers`, and the frames that are `open`, which have no place on the queue yet. It calls
   `drawn` once the last of these has. */
struct vyrn_gpu_shared {
    void *get, *instance, *physical, *device, *queue;
    void* gpu;
    int (*pick)(const void* gpu, const uint8_t** code, size_t* len);
    uint32_t family;
    int32_t draws, shows, meshes;
    uint64_t (*kept)(void* gpu, uint64_t memory, uint64_t at, uint32_t len);
    void (*drawn)(void* gpu);
    int32_t open, renderers;
};
#define VYRN_KEPT_LOST UINT64_MAX

/* Does what the table of `words` words at `work` asks; 0 where no device could. One that tells
   writes its answer into the table. One thread at a time, here and below. */
int32_t vyrn_gpu_work(const int64_t* work, int32_t words);

/* The name of a device and what it offers for a 32-bit float and then for one of 16 bits; NULL
   past the last. */
const char* vyrn_gpu_device(uint32_t device, struct vyrn_gpu_floats floats[2]);

/* Removes from a module what a device with `floats`, the two above, lacks; 0 where it may not run there. */
int vyrn_gpu_adapt(uint32_t* code, size_t* words, const struct vyrn_gpu_floats floats[2]);
#endif
