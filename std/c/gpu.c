/* Runs a SPIR-V kernel on a Vulkan device: the C of `std/gpu`. The module's side of the
   contract is `std/spirv`. The machine's Vulkan loader is opened at run time, so a machine
   without one builds and runs every program. Each failure is an answer of 0, and the caller
   computes the result on the CPU. */
#include "gpu.h"
#include "gpu_vk.h"

#ifdef _WIN32
/* Without it `windows.h` brings the sockets of Windows, whose `send` is not the one below. */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <dlfcn.h>
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The functions of a loaded instance, and those of an open device. */
#define INSTANCE_FUNCTIONS \
    X(vkEnumeratePhysicalDevices) X(vkGetPhysicalDeviceProperties2) \
    X(vkGetPhysicalDeviceFeatures2) X(vkGetPhysicalDeviceQueueFamilyProperties) \
    X(vkGetPhysicalDeviceMemoryProperties) X(vkCreateDevice) X(vkGetDeviceProcAddr) \
    X(vkEnumerateDeviceExtensionProperties)
#define DEVICE_FUNCTIONS \
    X(vkGetDeviceQueue) X(vkCreateBuffer) X(vkDestroyBuffer) \
    X(vkGetBufferMemoryRequirements) X(vkAllocateMemory) X(vkFreeMemory) \
    X(vkBindBufferMemory) X(vkMapMemory) X(vkCreateDescriptorSetLayout) \
    X(vkCreatePipelineLayout) X(vkCreateShaderModule) X(vkDestroyShaderModule) \
    X(vkCreateComputePipelines) X(vkCreateDescriptorPool) X(vkResetDescriptorPool) \
    X(vkAllocateDescriptorSets) X(vkUpdateDescriptorSets) X(vkCreateCommandPool) \
    X(vkAllocateCommandBuffers) X(vkResetCommandPool) X(vkBeginCommandBuffer) \
    X(vkCmdBindPipeline) X(vkCmdBindDescriptorSets) X(vkCmdDispatch) \
    X(vkCmdCopyBuffer) X(vkCmdPipelineBarrier) X(vkEndCommandBuffer) X(vkQueueSubmit) X(vkQueueWaitIdle)

#define X(f) static PFN_##f f;
INSTANCE_FUNCTIONS
#undef X

#define VULKAN_1_2 ((1u << 22) | (2u << 12))
#define MOST_DEVICES 16
#define MOST_KERNELS 64

/* A kernel made ready on a device, by the bytes it was made from. */
struct kernel {
    uint8_t* code;
    size_t len;
    uint32_t buffers;
    VkDescriptorSetLayout set;
    VkPipelineLayout layout;
    VkPipeline pipeline;
};

struct gpu {
    VkPhysicalDevice physical;
    VkPhysicalDeviceProperties of;
    VkPhysicalDeviceMemoryProperties memory;
    struct vyrn_gpu_floats floats;
    uint32_t family;
    /* 0 unopened, 1 open, -1 refused or lost. */
    int state;
    VkDevice device;
    VkQueue queue;
    VkDescriptorPool sets;
    VkCommandPool commands;
    VkCommandBuffer run;
    struct kernel kernels[MOST_KERNELS];
    uint32_t made;
#define X(f) PFN_##f f;
    DEVICE_FUNCTIONS
#undef X
};

static struct gpu g_gpus[MOST_DEVICES];
static uint32_t g_gpu_count;

static PFN_vkGetInstanceProcAddr loader(void) {
#ifdef _WIN32
    HMODULE lib = LoadLibraryA("vulkan-1.dll");
    return lib ? (PFN_vkGetInstanceProcAddr)(void*)GetProcAddress(lib, "vkGetInstanceProcAddr") : NULL;
#else
    static const char* const names[] = {"libvulkan.so.1", "libvulkan.1.dylib", "libMoltenVK.dylib"};
    for (size_t i = 0; i < sizeof names / sizeof *names; i++) {
        void* lib = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
        if (lib) return (PFN_vkGetInstanceProcAddr)dlsym(lib, "vkGetInstanceProcAddr");
    }
    return NULL;
#endif
}

/* Fills `g` for `physical`; 0 for a device that lacks what every kernel may use. */
static int suits(struct gpu* g, VkPhysicalDevice physical) {
    g->physical = physical;
    VkPhysicalDeviceVulkan12Properties p12 = {0};
    p12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_PROPERTIES;
    VkPhysicalDeviceProperties2 props = {0};
    props.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
    vkGetPhysicalDeviceProperties2(physical, &props);
    g->of = props.properties;
    if (g->of.apiVersion < VULKAN_1_2) return 0;
    props.pNext = &p12;
    vkGetPhysicalDeviceProperties2(physical, &props);
    g->floats.subnormals = p12.shaderDenormPreserveFloat32;
    g->floats.round_to_even = p12.shaderRoundingModeRTEFloat32;
    g->floats.signed_zero_inf_nan = p12.shaderSignedZeroInfNanPreserveFloat32;

    VkPhysicalDeviceVulkan12Features v12 = {0};
    v12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    VkPhysicalDeviceVulkan11Features v11 = {0};
    v11.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
    v11.pNext = &v12;
    VkPhysicalDeviceFeatures2 has = {0};
    has.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    has.pNext = &v11;
    vkGetPhysicalDeviceFeatures2(physical, &has);
    if (!has.features.shaderInt64 || !v11.storageBuffer16BitAccess || !v12.storageBuffer8BitAccess)
        return 0;

    VkQueueFamilyProperties families[32];
    uint32_t n = 32;
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &n, families);
    for (g->family = 0; g->family < n; g->family++)
        if (families[g->family].queueFlags & VK_QUEUE_COMPUTE_BIT) break;
    if (g->family == n) return 0;
    vkGetPhysicalDeviceMemoryProperties(physical, &g->memory);
    return 1;
}

/* Finds the devices, once. */
static void find(void) {
    static int looked;
    if (looked) return;
    looked = 1;
    PFN_vkGetInstanceProcAddr get = loader();
    if (!get) return;
    PFN_vkCreateInstance create = (PFN_vkCreateInstance)get(NULL, "vkCreateInstance");
    if (!create) return;
    VkApplicationInfo app = {0};
    app.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    app.apiVersion = VULKAN_1_2;
    VkInstanceCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    info.pApplicationInfo = &app;
    VkInstance instance;
    if (create(&info, NULL, &instance) != VK_SUCCESS) return;
#define X(f) if (!(f = (PFN_##f)get(instance, #f))) return;
    INSTANCE_FUNCTIONS
#undef X
    VkPhysicalDevice all[MOST_DEVICES];
    uint32_t n = MOST_DEVICES;
    /* VK_INCOMPLETE still fills the array. */
    VkResult got = vkEnumeratePhysicalDevices(instance, &n, all);
    if (got != VK_SUCCESS && got != VK_INCOMPLETE) return;
    for (uint32_t i = 0; i < n; i++)
        if (suits(&g_gpus[g_gpu_count], all[i])) g_gpu_count++;
}

/* A device that must be told of a portability layer names its extension. */
static int portable(VkPhysicalDevice physical, const char* name) {
    VkExtensionProperties some[512];
    uint32_t n = 512;
    VkResult got = vkEnumerateDeviceExtensionProperties(physical, NULL, &n, some);
    if (got != VK_SUCCESS && got != VK_INCOMPLETE) return 0;
    for (uint32_t i = 0; i < n; i++)
        if (!strcmp(some[i].extensionName, name)) return 1;
    return 0;
}

static int open_device(struct gpu* g) {
    if (g->state) return g->state > 0;
    g->state = -1;
    float priority = 1;
    VkDeviceQueueCreateInfo queue = {0};
    queue.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
    queue.queueFamilyIndex = g->family;
    queue.queueCount = 1;
    queue.pQueuePriorities = &priority;
    VkPhysicalDeviceVulkan12Features v12 = {0};
    v12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    v12.storageBuffer8BitAccess = VK_TRUE;
    VkPhysicalDeviceVulkan11Features v11 = {0};
    v11.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
    v11.pNext = &v12;
    v11.storageBuffer16BitAccess = VK_TRUE;
    VkPhysicalDeviceFeatures base = {0};
    base.shaderInt64 = VK_TRUE;
    const char* subset = "VK_KHR_portability_subset";
    VkDeviceCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    info.pNext = &v11;
    info.queueCreateInfoCount = 1;
    info.pQueueCreateInfos = &queue;
    info.pEnabledFeatures = &base;
    info.enabledExtensionCount = (uint32_t)portable(g->physical, subset);
    info.ppEnabledExtensionNames = &subset;
    if (vkCreateDevice(g->physical, &info, NULL, &g->device) != VK_SUCCESS) return 0;
#define X(f) if (!(g->f = (PFN_##f)vkGetDeviceProcAddr(g->device, #f))) return 0;
    DEVICE_FUNCTIONS
#undef X
    g->vkGetDeviceQueue(g->device, g->family, 0, &g->queue);

    VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, VYRN_MOST_SPANS};
    VkDescriptorPoolCreateInfo sets = {0};
    sets.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO;
    sets.maxSets = 1;
    sets.poolSizeCount = 1;
    sets.pPoolSizes = &size;
    if (g->vkCreateDescriptorPool(g->device, &sets, NULL, &g->sets) != VK_SUCCESS) return 0;
    VkCommandPoolCreateInfo commands = {0};
    commands.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
    commands.queueFamilyIndex = g->family;
    if (g->vkCreateCommandPool(g->device, &commands, NULL, &g->commands) != VK_SUCCESS) return 0;
    VkCommandBufferAllocateInfo one = {0};
    one.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
    one.commandPool = g->commands;
    one.commandBufferCount = 1;
    if (g->vkAllocateCommandBuffers(g->device, &one, &g->run) != VK_SUCCESS) return 0;
    g->state = 1;
    return 1;
}

/* The numbers of the SPIR-V specification `vyrn_gpu_adapt` reads. */
enum { OP_CAPABILITY = 17, OP_EXECUTION_MODE = 16, OP_MODULE_PROCESSED = 330 };

/* Where the device `floats` tells of lacks a float control the module `code` of `*words`
   words asks for, removes the request; 0 where the module was not built with
   `--set native-float`, which no such device may run. */
int vyrn_gpu_adapt(uint32_t* code, size_t* words, const struct vyrn_gpu_floats* floats) {
    const struct {
        uint32_t capability, mode, has;
    } controls[] = {
        {VYRN_DENORM_PRESERVE, VYRN_DENORM_PRESERVE_MODE, floats->subnormals},
        {VYRN_ROUND_RTE, VYRN_ROUND_RTE_MODE, floats->round_to_even},
        {VYRN_SIGNED_ZERO, VYRN_SIGNED_ZERO_MODE, floats->signed_zero_inf_nan},
    };
    int native = 0, dropped = 0;
    size_t to = 5;
    for (size_t at = 5; at < *words;) {
        uint32_t op = code[at] & 0xffff, len = code[at] >> 16;
        if (!len || at + len > *words) return 0;
        int keep = 1;
        for (size_t c = 0; c < 3; c++)
            if (!controls[c].has &&
                ((op == OP_CAPABILITY && code[at + 1] == controls[c].capability) ||
                 (op == OP_EXECUTION_MODE && code[at + 2] == controls[c].mode)))
                keep = 0;
        if (op == OP_MODULE_PROCESSED && !strcmp((const char*)&code[at + 1], VYRN_NATIVE)) native = 1;
        if (keep) {
            memmove(&code[to], &code[at], len * sizeof *code);
            to += len;
        }
        dropped |= !keep;
        at += len;
    }
    *words = to;
    return native || !dropped;
}

/* The kernel `code`, made on first use; NULL where the device refuses it. */
static struct kernel* kernel(struct gpu* g, const uint8_t* code, size_t len, uint32_t buffers) {
    for (uint32_t i = 0; i < g->made; i++) {
        struct kernel* k = &g->kernels[i];
        if (k->len == len && k->buffers == buffers && !memcmp(k->code, code, len))
            return k->pipeline ? k : NULL;
    }
    if (g->made == MOST_KERNELS) return NULL;
    struct kernel* k = &g->kernels[g->made];
    uint32_t* words = malloc(len);
    k->code = malloc(len);
    if (!words || !k->code) {
        free(words);
        free(k->code);
        return NULL;
    }
    memcpy(words, code, len);
    memcpy(k->code, code, len);
    k->len = len;
    k->buffers = buffers;
    k->pipeline = VK_NULL_HANDLE;
    g->made++;
    size_t count = len / 4;
    if (!vyrn_gpu_adapt(words, &count, &g->floats)) {
        free(words);
        return NULL;
    }
    VkDescriptorSetLayoutBinding bindings[VYRN_MOST_SPANS];
    memset(bindings, 0, sizeof bindings);
    for (uint32_t b = 0; b < buffers; b++) {
        bindings[b].binding = b;
        bindings[b].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        bindings[b].descriptorCount = 1;
        bindings[b].stageFlags = VK_SHADER_STAGE_COMPUTE_BIT;
    }
    VkDescriptorSetLayoutCreateInfo set = {0};
    set.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO;
    set.bindingCount = buffers;
    set.pBindings = bindings;
    VkPipelineLayoutCreateInfo layout = {0};
    layout.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO;
    layout.setLayoutCount = 1;
    layout.pSetLayouts = &k->set;
    VkShaderModuleCreateInfo shader = {0};
    shader.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO;
    shader.codeSize = count * 4;
    shader.pCode = words;
    VkShaderModule module = VK_NULL_HANDLE;
    if (g->vkCreateDescriptorSetLayout(g->device, &set, NULL, &k->set) == VK_SUCCESS &&
        g->vkCreatePipelineLayout(g->device, &layout, NULL, &k->layout) == VK_SUCCESS &&
        g->vkCreateShaderModule(g->device, &shader, NULL, &module) == VK_SUCCESS) {
        VkComputePipelineCreateInfo info = {0};
        info.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO;
        info.stage.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
        info.stage.stage = VK_SHADER_STAGE_COMPUTE_BIT;
        info.stage.module = module;
        info.stage.pName = VYRN_ENTRY;
        info.layout = k->layout;
        if (g->vkCreateComputePipelines(g->device, VK_NULL_HANDLE, 1, &info, NULL, &k->pipeline) != VK_SUCCESS)
            k->pipeline = VK_NULL_HANDLE;
        g->vkDestroyShaderModule(g->device, module, NULL);
    }
    free(words);
    return k->pipeline ? k : NULL;
}

/* What a buffer is for: the host writes it, the host reads it, or only the device uses it. */
enum use { SENT, BACK, KEPT };

struct room {
    VkBuffer buffer;
    VkDeviceMemory memory;
    uint8_t* at;
    /* The bytes of a buffer that is ready, else 0. */
    VkDeviceSize size;
    enum use use;
};

/* Released buffers, the oldest first. A driver takes longer to make a buffer and to destroy
   it than to run a small kernel, so the next run that needs one like it takes it over. */
#define MOST_IDLE 32
#define MOST_IDLE_BYTES ((VkDeviceSize)256 << 20)
static struct idle {
    struct gpu* on;
    struct room room;
} g_idle[MOST_IDLE];
static uint32_t g_idle_count;
static VkDeviceSize g_idle_bytes;

static void destroy_room(struct gpu* g, struct room* r) {
    /* A lost device may still use it. */
    if (g->state > 0) {
        g->vkDestroyBuffer(g->device, r->buffer, NULL);
        g->vkFreeMemory(g->device, r->memory, NULL);
    }
    memset(r, 0, sizeof *r);
}

/* Takes row `i` of the released buffers out. */
static struct idle unlist(uint32_t i) {
    struct idle was = g_idle[i];
    g_idle_bytes -= was.room.size;
    memmove(&g_idle[i], &g_idle[i + 1], (--g_idle_count - i) * sizeof *g_idle);
    return was;
}

static void destroy_oldest(void) {
    struct idle old = unlist(0);
    destroy_room(old.on, &old.room);
}

/* Releases what `r` holds, for a later run to take over. */
static void free_room(struct gpu* g, struct room* r) {
    if (g->state <= 0 || !r->size || r->size > MOST_IDLE_BYTES) {
        destroy_room(g, r);
        return;
    }
    while (g_idle_count == MOST_IDLE || g_idle_bytes + r->size > MOST_IDLE_BYTES) destroy_oldest();
    g_idle_bytes += r->size;
    g_idle[g_idle_count++] = (struct idle){g, *r};
    memset(r, 0, sizeof *r);
}

/* Gives `r` a released buffer for `use` with at least `size` bytes and at most twice as
   many; 0 where there is none. */
static int take_over(struct gpu* g, struct room* r, VkDeviceSize size, enum use use) {
    for (uint32_t i = g_idle_count; i-- > 0;) {
        const struct room* old = &g_idle[i].room;
        if (g_idle[i].on != g || old->use != use || old->size < size || old->size / 2 > size) continue;
        *r = unlist(i).room;
        return 1;
    }
    return 0;
}

/* A new buffer, as `make_room` gives it. */
static int new_room(struct gpu* g, struct room* r, VkDeviceSize size, enum use use) {
    VkBufferCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    info.size = size;
    info.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    if (g->vkCreateBuffer(g->device, &info, NULL, &r->buffer) != VK_SUCCESS) return 0;
    VkMemoryRequirements needs;
    g->vkGetBufferMemoryRequirements(g->device, r->buffer, &needs);
    const VkMemoryPropertyFlags seen = use == KEPT ? 0 : VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    const VkMemoryPropertyFlags likes = use == BACK ? VK_MEMORY_PROPERTY_HOST_CACHED_BIT : VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    /* The liked kind first; any that will do where it is missing or full. */
    for (int liked = 1; liked >= 0; liked--) {
        for (uint32_t k = 0; k < g->memory.memoryTypeCount; k++) {
            VkMemoryPropertyFlags has = g->memory.memoryTypes[k].propertyFlags;
            if (!(needs.memoryTypeBits >> k & 1) || (has & seen) != seen || ((has & likes) != 0) != liked) continue;
            VkMemoryAllocateInfo take = {0};
            take.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
            take.allocationSize = needs.size;
            take.memoryTypeIndex = k;
            if (g->vkAllocateMemory(g->device, &take, NULL, &r->memory) != VK_SUCCESS) {
                r->memory = VK_NULL_HANDLE;
                continue;
            }
            if (g->vkBindBufferMemory(g->device, r->buffer, r->memory, 0) != VK_SUCCESS) return 0;
            void* at = NULL;
            if (use != KEPT && g->vkMapMemory(g->device, r->memory, 0, VK_WHOLE_SIZE, 0, &at) != VK_SUCCESS) return 0;
            r->at = at;
            r->size = size;
            r->use = use;
            return 1;
        }
    }
    return 0;
}

/* A buffer of at least `len` bytes in the memory that serves `use` best. Its bytes are
   whatever was there. The caller releases what `r` holds, also after a 0. */
static int make_room(struct gpu* g, struct room* r, uint32_t len, enum use use) {
    /* Vulkan has no empty buffer; the slots carry each array's length. A storage buffer's
       size is whole words. */
    const VkDeviceSize size = ((VkDeviceSize)(len ? len : 4) + 3) & ~(VkDeviceSize)3;
    if (size > g->of.limits.maxStorageBufferRange) return 0;
    if (take_over(g, r, size, use) || new_room(g, r, size, use)) return 1;
    /* The device may be full of released buffers. */
    if (!g_idle_count) return 0;
    while (g_idle_count) destroy_oldest();
    destroy_room(g, r);
    return new_room(g, r, size, use);
}

/* Starts recording what `submit` runs. */
static int begin(struct gpu* g) {
    VkCommandBufferBeginInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    info.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    return g->vkResetCommandPool(g->device, g->commands, 0) == VK_SUCCESS &&
           g->vkBeginCommandBuffer(g->run, &info) == VK_SUCCESS;
}

/* Runs what was recorded, and shows what it wrote to the host and to each later run; 0 where
   the device failed. */
static int submit(struct gpu* g) {
    const VkPipelineStageFlags works = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT;
    VkMemoryBarrier wrote = {0};
    wrote.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
    wrote.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT;
    wrote.dstAccessMask = VK_ACCESS_HOST_READ_BIT | VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_TRANSFER_READ_BIT;
    g->vkCmdPipelineBarrier(g->run, works, works | VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &wrote, 0, NULL, 0, NULL);
    if (g->vkEndCommandBuffer(g->run) != VK_SUCCESS) return 0;
    VkSubmitInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
    info.commandBufferCount = 1;
    info.pCommandBuffers = &g->run;
    if (g->vkQueueSubmit(g->queue, 1, &info, VK_NULL_HANDLE) != VK_SUCCESS ||
        g->vkQueueWaitIdle(g->queue) != VK_SUCCESS) {
        /* A lost device runs nothing again, and may still hold the buffers. */
        g->state = -1;
        return 0;
    }
    return 1;
}

/* Copies `len` bytes between `host` and the kept buffer of `r`, to the host where `back`. */
static int carry(struct gpu* g, struct room* r, uint8_t* host, uint32_t len, int back) {
    struct room seen = {0};
    int done = make_room(g, &seen, len, back ? BACK : SENT);
    if (done && !back) memcpy(seen.at, host, len);
    if (done) done = begin(g);
    if (done) {
        VkBufferCopy all = {0, 0, ((VkDeviceSize)len + 3) & ~(VkDeviceSize)3};
        g->vkCmdCopyBuffer(g->run, back ? r->buffer : seen.buffer, back ? seen.buffer : r->buffer, 1, &all);
        done = submit(g);
    }
    if (done && back) memcpy(host, seen.at, len);
    free_room(g, &seen);
    return done;
}

/* The arrays the device holds, each under the key of the bytes it stands for. */
static struct held {
    uint64_t key;
    uint32_t len;
    struct gpu* on;
    struct room room;
}* g_held;
static uint32_t g_held_count, g_held_room;

/* What the device holds under `key`; NULL if nothing. */
static struct held* held(uint64_t key) {
    for (uint32_t i = g_held_count; key && i-- > 0;)
        if (g_held[i].key == key) return &g_held[i];
    return NULL;
}

static void forget(struct held* h) {
    free_room(h->on, &h->room);
    *h = g_held[--g_held_count];
}

/* Holds `r` under `span`'s key, and takes it; 0 where the host has no memory for the row. */
static int hold(struct gpu* g, const struct vyrn_gpu_span* span, struct room* r) {
    if (g_held_count == g_held_room) {
        uint32_t room = g_held_room ? g_held_room * 2 : 16;
        struct held* more = realloc(g_held, room * sizeof *more);
        if (!more) return 0;
        g_held = more;
        g_held_room = room;
    }
    g_held[g_held_count++] = (struct held){span->key, span->len, g, *r};
    memset(r, 0, sizeof *r);
    return 1;
}

/* Records and runs `k` over the buffers of `rooms`; 0 where the device failed. */
static int dispatch(struct gpu* g, struct kernel* k, struct room* const* rooms, uint32_t groups) {
    if (g->vkResetDescriptorPool(g->device, g->sets, 0) != VK_SUCCESS || !begin(g)) return 0;
    VkDescriptorSetAllocateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO;
    info.descriptorPool = g->sets;
    info.descriptorSetCount = 1;
    info.pSetLayouts = &k->set;
    VkDescriptorSet set;
    if (g->vkAllocateDescriptorSets(g->device, &info, &set) != VK_SUCCESS) return 0;
    VkDescriptorBufferInfo whole[VYRN_MOST_SPANS];
    VkWriteDescriptorSet writes[VYRN_MOST_SPANS];
    memset(writes, 0, sizeof writes);
    for (uint32_t b = 0; b < k->buffers; b++) {
        whole[b].buffer = rooms[b]->buffer;
        whole[b].offset = 0;
        whole[b].range = VK_WHOLE_SIZE;
        writes[b].sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;
        writes[b].dstSet = set;
        writes[b].dstBinding = b;
        writes[b].descriptorCount = 1;
        writes[b].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        writes[b].pBufferInfo = &whole[b];
    }
    g->vkUpdateDescriptorSets(g->device, k->buffers, writes, 0, NULL);

    g->vkCmdBindPipeline(g->run, VK_PIPELINE_BIND_POINT_COMPUTE, k->pipeline);
    g->vkCmdBindDescriptorSets(g->run, VK_PIPELINE_BIND_POINT_COMPUTE, k->layout, 0, 1, &set, 0, NULL);
    /* A row of groups is as long as every device allows; the kernel counts the rows. */
    uint32_t row = groups < VYRN_ROW ? groups : VYRN_ROW;
    g->vkCmdDispatch(g->run, row, (groups + VYRN_ROW - 1) / VYRN_ROW, 1);
    return submit(g);
}

/* What one run did beside its lanes: the bytes it copied to the device and back. */
struct copied {
    uint64_t in, out;
};

/* What a kernel run as `how` does with binding `b`. */
enum role { READ, RESULTS, CHANGED };
static enum role role(uint32_t how, uint32_t b) {
    if (b && how >> b & 1) return CHANGED;
    return b == VYRN_RESULTS && how <= VYRN_KEEP ? RESULTS : READ;
}

/* Runs `lanes` lanes of the module `code` with `spans` bound in order, and writes the
   results back, or with VYRN_KEEP in `how` holds them on the device under their key; 0 where
   no device could, and then nothing is written. An array changed in place is written back
   unless a lane failed. A span the device holds is not copied. */
static int run(uint32_t device, const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t lanes, uint32_t how, struct copied* copied) {
    const int keep = how & VYRN_KEEP;
    find();
    if (device >= g_gpu_count || count > VYRN_MOST_SPANS || count > g_gpus[device].of.limits.maxPerStageDescriptorStorageBuffers) return 0;
    struct gpu* g = &g_gpus[device];
    uint32_t groups = lanes / VYRN_GROUP + (lanes % VYRN_GROUP != 0);
    if (!groups) return 1;
    if (!open_device(g)) return 0;
    struct kernel* k = kernel(g, code, len, count);
    if (!k) return 0;
    struct room rooms[VYRN_MOST_SPANS];
    struct room* bound[VYRN_MOST_SPANS];
    memset(rooms, 0, sizeof rooms);
    int ran = 1;
    for (uint32_t b = 0; ran && b < count; b++) {
        const enum role is = role(how, b);
        struct held* h = b != VYRN_SLOTS && is == READ ? held(spans[b].key) : NULL;
        bound[b] = h ? &h->room : &rooms[b];
        /* An array's length is part of its value, so one of another length is no array held. */
        if (h && h->len != spans[b].len) ran = 0;
        if (h || !ran) continue;
        ran = make_room(g, &rooms[b], spans[b].len, is == READ ? SENT : keep ? KEPT : BACK);
        if (ran && is != RESULTS) {
            memcpy(rooms[b].at, spans[b].at, spans[b].len);
            copied->in += spans[b].len;
        }
    }
    ran = ran && dispatch(g, k, bound, groups);
    if (ran) {
        const struct vyrn_gpu_span* slots = &spans[VYRN_SLOTS];
        memcpy(slots->at, rooms[VYRN_SLOTS].at, slots->len);
        copied->out += slots->len;
        uint32_t failed = 0;
        if (how) memcpy(&failed, slots->at + slots->len - 8, sizeof failed);
        if (keep) {
            ran = failed || hold(g, &spans[VYRN_RESULTS], &rooms[VYRN_RESULTS]);
        } else {
            for (uint32_t b = 0; !failed && b < count; b++) {
                if (role(how, b) == READ) continue;
                memcpy(spans[b].at, rooms[b].at, spans[b].len);
                copied->out += spans[b].len;
            }
        }
    }
    for (uint32_t b = 0; b < count; b++) free_room(g, &rooms[b]);
    return ran;
}

const char* vyrn_gpu_device(uint32_t device, struct vyrn_gpu_floats* floats) {
    find();
    if (device >= g_gpu_count) return NULL;
    *floats = g_gpus[device].floats;
    return g_gpus[device].of.deviceName;
}

/* The device `VYRN_GPU` names by a part of its name, or else the best one that is no CPU
   in disguise: a discrete GPU, then any other. */
static uint32_t chosen(void) {
    static int looked;
    static uint32_t best;
    if (looked) return best;
    looked = 1;
    best = MOST_DEVICES;
    const char* named = getenv("VYRN_GPU");
    if (named && !strcmp(named, "off")) return best;
    find();
    int score = 0;
    for (uint32_t i = 0; i < g_gpu_count; i++) {
        VkPhysicalDeviceType type = g_gpus[i].of.deviceType;
        int s = type == VK_PHYSICAL_DEVICE_TYPE_CPU ? 0 : type == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU ? 2 : 1;
        if (named && *named) s = strstr(g_gpus[i].of.deviceName, named) != NULL;
        if (s > score) {
            score = s;
            best = i;
        }
    }
    return best;
}

/* Whether `VYRN_GPU_LOG` asks for a line per call. */
static int logs(void) {
    const char* log = getenv("VYRN_GPU_LOG");
    return log && !strcmp(log, "1");
}

static const char* name_of(uint32_t device) {
    return device < g_gpu_count ? g_gpus[device].of.deviceName : "no device";
}

static int run_kernel(const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t lanes, uint32_t how) {
    uint32_t device = chosen();
    struct copied copied = {0};
    int ran = run(device, code, len, spans, count, lanes, how, &copied);
    if (logs())
        fprintf(stderr, "gpu: %s %s %u lanes, copied %llu bytes in and %llu out\n", name_of(device), ran ? "ran" : "did not run", lanes, (unsigned long long)copied.in, (unsigned long long)copied.out);
    return ran;
}

static int send(const struct vyrn_gpu_span* span) {
    uint32_t device = chosen();
    struct gpu* g = &g_gpus[device];
    if (device >= g_gpu_count || !open_device(g)) return 0;
    struct room kept = {0};
    int sent = make_room(g, &kept, span->len, KEPT) && carry(g, &kept, span->at, span->len, 0) && hold(g, span, &kept);
    free_room(g, &kept);
    if (logs()) fprintf(stderr, "gpu: %s %s %u bytes\n", name_of(device), sent ? "took" : "did not take", span->len);
    return sent;
}

static int bring_home(const struct vyrn_gpu_span* span) {
    struct held* h = held(span->key);
    int back = h && h->len == span->len && carry(h->on, &h->room, span->at, span->len, 1);
    if (logs()) fprintf(stderr, "gpu: %s %s %u bytes back\n", h ? h->on->of.deviceName : "no device", back ? "gave" : "did not give", span->len);
    return back;
}

static void drop(uint64_t from, uint64_t end) {
    for (uint32_t i = g_held_count; i-- > 0;)
        if (g_held[i].key >= from && g_held[i].key < end) forget(&g_held[i]);
}

/* The bytes of span `k` of `work`, in the memory that starts at `memory` and has the number
   `number`. */
static struct vyrn_gpu_span span_of(uint8_t* memory, uint32_t number, const int32_t* work, uint32_t k) {
    const uint32_t at = (uint32_t)work[VYRN_WORK_SPANS + 2 * k];
    return (struct vyrn_gpu_span){memory + at, (uint32_t)work[VYRN_WORK_SPANS + 2 * k + 1], (uint64_t)number << 32 | at};
}

int32_t vyrn_gpu_work(const int32_t* work, int32_t words) {
    uint8_t* memory = (uint8_t*)(uintptr_t)work - (uint32_t)work[VYRN_WORK_AT];
    /* An array is held by its address, so each memory needs a number of its own. */
    static uint32_t numbers;
    uint32_t number;
    memcpy(&number, memory + (uint32_t)work[VYRN_WORK_NUMBER], sizeof number);
    if (!number) {
        number = ++numbers;
        memcpy(memory + (uint32_t)work[VYRN_WORK_NUMBER], &number, sizeof number);
    }
    const uint32_t count = ((uint32_t)words - VYRN_WORK_SPANS) / 2;
    if (!count || count > VYRN_MOST_SPANS) return 0;
    struct vyrn_gpu_span spans[VYRN_MOST_SPANS];
    for (uint32_t k = 0; k < count; k++) spans[k] = span_of(memory, number, work, k);
    switch (work[VYRN_WORK_ASKED]) {
    case VYRN_ASKED_RUN:
        return run_kernel(memory + (uint32_t)work[VYRN_WORK_CODE], (uint32_t)work[VYRN_WORK_SIZE], spans, count,
                          (uint32_t)work[VYRN_WORK_LANES], (uint32_t)work[VYRN_WORK_HOW]);
    case VYRN_ASKED_SEND: return send(&spans[0]);
    case VYRN_ASKED_HOME: return bring_home(&spans[0]);
    /* The second word of this one is where the addresses to forget end. */
    case VYRN_ASKED_DROP: drop(spans[0].key, (uint64_t)number << 32 | spans[0].len); return 1;
    default: return 0;
    }
}
