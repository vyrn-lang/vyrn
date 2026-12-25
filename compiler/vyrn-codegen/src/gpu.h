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
/* The bindings a kernel writes; it reads every other. The slots hold whether a lane failed. */
#define VYRN_SLOTS 0
#define VYRN_RESULTS 1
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

/* The bytes of one binding. */
struct vyrn_gpu_span {
    uint8_t* at;
    uint32_t len;
};

/* Runs `groups` groups of the module `code` with `spans` bound in order, and writes the
   results back; 0 where no device could, and then nothing is written. One thread at a time. */
int vyrn_gpu_run(const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups);

/* The same for the entry point `entry` on one device, for the tests, which run every one. A result
   no lane writes keeps its bytes. */
int vyrn_gpu_run_on(uint32_t device, const char* entry, const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups);

/* The name of a device and what it offers; NULL past the last. */
const char* vyrn_gpu_device(uint32_t device, struct vyrn_gpu_floats* floats);

/* Removes from a module what a device with `floats` lacks; 0 where it may not run there. */
int vyrn_gpu_adapt(uint32_t* code, size_t* words, const struct vyrn_gpu_floats* floats);
#endif
