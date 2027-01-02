/* The Vulkan loader at REAL_VULKAN, but each device after the first that runs a kernel has room
   for the first FULL_AFTER kernels only, as a GPU whose memory other programs take. What the
   first device runs beside another ends after a device was refused room, so which device gets
   how many lanes does not depend on their speed. With ALL_FULL set, the first device has no more
   room than the others. With SUBMITS set, a device takes that much work and no more. */
#define _GNU_SOURCE
#include "../../../std/c/gpu_vk.h"
#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>

/* `gpu_vk.h` declares only what `gpu.c` reads. */
static const VkResult OUT_OF_DEVICE_MEMORY = (VkResult)-2;

static PFN_vkGetInstanceProcAddr real;
static PFN_vkGetDeviceProcAddr device_function;
static PFN_vkAllocateDescriptorSets allocate;
static PFN_vkGetSemaphoreCounterValue jobs_done;
static PFN_vkQueueSubmit submit;
static VkDevice first;
static int refused;

static VkResult VKAPI_PTR allocate_until_full(VkDevice device, const VkDescriptorSetAllocateInfo* info, VkDescriptorSet* sets) {
    static int ran;
    if (!first) first = device;
    if ((device != first || getenv("ALL_FULL")) && ran++ >= atoi(getenv("FULL_AFTER"))) {
        refused = 1;
        return OUT_OF_DEVICE_MEMORY;
    }
    return allocate(device, info, sets);
}

static VkResult VKAPI_PTR submit_until_full(VkQueue queue, uint32_t n, const VkSubmitInfo* all, VkFence fence) {
    static int took;
    return took++ >= atoi(getenv("SUBMITS")) ? OUT_OF_DEVICE_MEMORY : submit(queue, n, all, fence);
}

/* `gpu.c` asks this only where two devices run. */
static VkResult VKAPI_PTR done_after_a_refusal(VkDevice device, VkSemaphore semaphore, uint64_t* count) {
    *count = 0;
    return device == first && !refused ? VK_SUCCESS : jobs_done(device, semaphore, count);
}

static PFN_vkVoidFunction VKAPI_PTR of_device(VkDevice device, const char* name) {
    PFN_vkVoidFunction f = device_function(device, name);
    if (!strcmp(name, "vkGetSemaphoreCounterValue")) {
        jobs_done = (PFN_vkGetSemaphoreCounterValue)f;
        return (PFN_vkVoidFunction)done_after_a_refusal;
    }
    if (!strcmp(name, "vkQueueSubmit") && getenv("SUBMITS")) {
        submit = (PFN_vkQueueSubmit)f;
        return (PFN_vkVoidFunction)submit_until_full;
    }
    if (strcmp(name, "vkAllocateDescriptorSets")) return f;
    allocate = (PFN_vkAllocateDescriptorSets)f;
    return (PFN_vkVoidFunction)allocate_until_full;
}

PFN_vkVoidFunction vkGetInstanceProcAddr(VkInstance instance, const char* name) {
    if (!real) real = (PFN_vkGetInstanceProcAddr)dlsym(dlopen(getenv("REAL_VULKAN"), RTLD_NOW | RTLD_LOCAL), "vkGetInstanceProcAddr");
    PFN_vkVoidFunction f = real(instance, name);
    if (strcmp(name, "vkGetDeviceProcAddr")) return f;
    device_function = (PFN_vkGetDeviceProcAddr)f;
    return (PFN_vkVoidFunction)of_device;
}
