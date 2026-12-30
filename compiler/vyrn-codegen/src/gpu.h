#ifndef VYRN_GPU_H
#define VYRN_GPU_H
/* Before any header of Windows' C library, which else warns of `getenv`. */
#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
/* What a host passes the GPU host `gpu.c`, and the numbers `spirv.rs` writes its modules
   by. A test of `spirv.rs` holds the two to one another. */
#include <stddef.h>
#include <stdint.h>

/* The entry point of a kernel's module. */
#define VYRN_ENTRY "main"
/* What a module built with `--native-float` names in its OpModuleProcessed. */
#define VYRN_NATIVE "native-float"
/* The bindings of the slots, which hold whether a lane failed, and of the results. */
#define VYRN_SLOTS 0
#define VYRN_RESULTS 1
/* How a kernel runs: with this bit its results stay on the device. Bit `b` above it says that
   the kernel changes the array of binding `b` in place; one with such an array has no results. */
#define VYRN_KEEP 1
/* The most buffers one kernel binds: what every Vulkan device allows a stage. */
#define VYRN_MOST_SPANS 16
/* The groups in one row of a dispatch: the most every device allows. */
#define VYRN_ROW 65535u
/* Each float control's capability and execution mode. */
#define VYRN_DENORM_PRESERVE 4464
#define VYRN_DENORM_PRESERVE_MODE 4459
#define VYRN_SIGNED_ZERO 4466
#define VYRN_SIGNED_ZERO_MODE 4461
#define VYRN_ROUND_RTE 4467
#define VYRN_ROUND_RTE_MODE 4462

/* The float controls a device offers for a 32-bit float. */
struct vyrn_gpu_floats {
    uint32_t subnormals, round_to_even, signed_zero_inf_nan;
};

/* The bytes of one binding. `key` names them where the device may hold an array of them: the
   program's memory in its high half and their address there in its low one. */
struct vyrn_gpu_span {
    uint8_t* at;
    uint32_t len;
    uint64_t key;
};

/* Runs `groups` groups of the module `code` with `spans` bound in order, and writes the
   results back, or with VYRN_KEEP in `how` holds them on the device under their key; 0 where
   no device could, and then nothing is written. An array changed in place is written back
   unless a lane failed. A span the device holds is not copied. One thread at a time, here and
   below. */
int vyrn_gpu_run(const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups, uint32_t how);

/* Holds a copy of `span` on the device, under its key; 0 where no device could. */
int vyrn_gpu_send(const struct vyrn_gpu_span* span);

/* Copies what the device holds under `span`'s key into it; 0 where it could not. */
int vyrn_gpu_home(const struct vyrn_gpu_span* span);

/* Forgets what the device holds under `key`, if anything. */
void vyrn_gpu_drop(uint64_t from, uint64_t end);

/* Forgets what the device holds of the memory `memory`, the high half of its keys. */
void vyrn_gpu_leave(uint32_t memory);

/* The same for the entry point `entry` on one device, for the tests, which run every one. A result
   no lane writes keeps its bytes. */
int vyrn_gpu_run_on(uint32_t device, const char* entry, const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups);

/* The name of a device and what it offers; NULL past the last. */
const char* vyrn_gpu_device(uint32_t device, struct vyrn_gpu_floats* floats);

/* Removes from a module what a device with `floats` lacks; 0 where it may not run there. */
int vyrn_gpu_adapt(uint32_t* code, size_t* words, const struct vyrn_gpu_floats* floats);
#endif
