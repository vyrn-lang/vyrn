#include "outside.h"

#include <dlfcn.h>
#include <stdio.h>
#include <string.h>

#include "../../../../../std/c/gpu_vk.h"

enum { OPAQUE_FD = 1, OUTSIDE_BUFFER = 1000072000, IMPORT_FD = 1000074000 };
struct outside { VkStructureType sType; const void* pNext; VkFlags handles; };
struct import { VkStructureType sType; const void* pNext; VkFlags handle; int fd; };

static PFN_vkGetInstanceProcAddr get;
static VkInstance instance;
static VkPhysicalDevice physical;
static VkDevice device;
static PFN_vkGetDeviceProcAddr of_device;
#define OF_INSTANCE(f) ((PFN_##f)get(instance, #f))
#define OF_DEVICE(f) ((PFN_##f)of_device(device, #f))
#define TRY(x) do { if ((x) != VK_SUCCESS) return 0; } while (0)

static int open_device(const char* id) {
    if (device) return 1;
    void* lib = dlopen("libvulkan.so.1", RTLD_NOW);
    if (!lib) return 0;
    *(void**)&get = dlsym(lib, "vkGetInstanceProcAddr");
    VkApplicationInfo app = {0};
    app.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    app.apiVersion = (1u << 22) | (2u << 12);
    VkInstanceCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    info.pApplicationInfo = &app;
    TRY(OF_INSTANCE(vkCreateInstance)(&info, NULL, &instance));
    VkPhysicalDevice all[16];
    uint32_t count = 16;
    OF_INSTANCE(vkEnumeratePhysicalDevices)(instance, &count, all);
    for (uint32_t i = 0; i < count; i++) {
        VkPhysicalDeviceIDProperties ids = {0};
        ids.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES;
        VkPhysicalDeviceProperties2 props = {0};
        props.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        props.pNext = &ids;
        OF_INSTANCE(vkGetPhysicalDeviceProperties2)(all[i], &props);
        char hex[2 * VK_UUID_SIZE + 1];
        for (int k = 0; k < VK_UUID_SIZE; k++) snprintf(hex + 2 * k, 3, "%02x", ids.deviceUUID[k]);
        if (!strcmp(hex, id)) physical = all[i];
    }
    if (!physical) return 0;
    const float first = 1;
    const char* with[] = {"VK_KHR_external_memory_fd"};
    VkDeviceQueueCreateInfo queue = {0};
    queue.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
    queue.queueCount = 1;
    queue.pQueuePriorities = &first;
    VkDeviceCreateInfo make = {0};
    make.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    make.queueCreateInfoCount = 1;
    make.pQueueCreateInfos = &queue;
    make.enabledExtensionCount = 1;
    make.ppEnabledExtensionNames = with;
    of_device = OF_INSTANCE(vkGetDeviceProcAddr);
    TRY(OF_INSTANCE(vkCreateDevice)(physical, &make, NULL, &device));
    return 1;
}

/* A buffer of `bytes` over the memory of `fd`, or over new memory the program sees if it is -1. */
static int buffer(VkDeviceSize bytes, int fd, VkBuffer* out, VkDeviceMemory* memory) {
    const struct outside outside = {(VkStructureType)OUTSIDE_BUFFER, NULL, OPAQUE_FD};
    const struct import import = {(VkStructureType)IMPORT_FD, NULL, OPAQUE_FD, fd};
    VkBufferCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    info.pNext = fd < 0 ? NULL : &outside;
    info.size = bytes;
    info.usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
    TRY(OF_DEVICE(vkCreateBuffer)(device, &info, NULL, out));
    VkMemoryRequirements needs;
    OF_DEVICE(vkGetBufferMemoryRequirements)(device, *out, &needs);
    VkPhysicalDeviceMemoryProperties kinds;
    OF_INSTANCE(vkGetPhysicalDeviceMemoryProperties)(physical, &kinds);
    const VkFlags wants = fd < 0 ? VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT : VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    uint32_t k = 0;
    while (k < kinds.memoryTypeCount && (!(needs.memoryTypeBits >> k & 1) || (kinds.memoryTypes[k].propertyFlags & wants) != wants)) k++;
    VkMemoryAllocateInfo take = {0};
    take.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    take.pNext = fd < 0 ? NULL : &import;
    take.allocationSize = needs.size;
    take.memoryTypeIndex = k;
    TRY(OF_DEVICE(vkAllocateMemory)(device, &take, NULL, memory));
    TRY(OF_DEVICE(vkBindBufferMemory)(device, *out, *memory, 0));
    return 1;
}

static int copy(VkBuffer from, VkBuffer to, VkDeviceSize bytes) {
    VkCommandPool pool;
    VkCommandPoolCreateInfo pools = {0};
    pools.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
    TRY(OF_DEVICE(vkCreateCommandPool)(device, &pools, NULL, &pool));
    VkCommandBufferAllocateInfo one = {0};
    one.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
    one.commandPool = pool;
    one.commandBufferCount = 1;
    VkCommandBuffer run;
    TRY(OF_DEVICE(vkAllocateCommandBuffers)(device, &one, &run));
    VkCommandBufferBeginInfo begin = {0};
    begin.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    TRY(OF_DEVICE(vkBeginCommandBuffer)(run, &begin));
    const VkBufferCopy all = {0, 0, bytes};
    OF_DEVICE(vkCmdCopyBuffer)(run, from, to, 1, &all);
    TRY(OF_DEVICE(vkEndCommandBuffer)(run));
    VkSubmitInfo work = {0};
    work.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
    work.commandBufferCount = 1;
    work.pCommandBuffers = &run;
    VkQueue queue;
    OF_DEVICE(vkGetDeviceQueue)(device, 0, 0, &queue);
    TRY(OF_DEVICE(vkQueueSubmit)(queue, 1, &work, VK_NULL_HANDLE));
    TRY(OF_DEVICE(vkQueueWaitIdle)(queue));
    OF_DEVICE(vkDestroyCommandPool)(device, pool, NULL);
    return 1;
}

int32_t outside_add(int64_t handle, int64_t bytes, const char* id, int64_t n, int32_t by) {
    VkBuffer there, here;
    VkDeviceMemory memory, seen;
    void* at;
    const VkDeviceSize size = (VkDeviceSize)n * 4;
    if ((VkDeviceSize)bytes < size || !open_device(id)) return 0;
    if (!buffer(size, (int)handle, &there, &memory) || !buffer(size, -1, &here, &seen)) return 0;
    if (!copy(there, here, size)) return 0;
    TRY(OF_DEVICE(vkMapMemory)(device, seen, 0, VK_WHOLE_SIZE, 0, &at));
    for (int64_t i = 0; i < n; i++) ((int32_t*)at)[i] += by;
    return copy(here, there, size);
}
