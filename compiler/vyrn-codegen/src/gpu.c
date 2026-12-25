/* Runs a SPIR-V kernel on a Vulkan device: the one GPU host, which `vyrn` links for
   `vyrn run` and the driver compiles for a native program (`toolchain::GPU_C`). The
   module's side of the contract is `spirv.rs`. The machine's Vulkan loader is opened at
   run time, so a machine without one builds and runs every program. Each failure is an
   answer of 0, and the caller computes the result on the CPU. */

#ifdef _WIN32
#define _CRT_SECURE_NO_WARNINGS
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
    X(vkCmdPipelineBarrier) X(vkEndCommandBuffer) X(vkQueueSubmit) X(vkQueueWaitIdle)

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
    const char* entry;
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
   `--native-float`, which no such device may run. */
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
static struct kernel* kernel(struct gpu* g, const uint8_t* code, size_t len, const char* entry, uint32_t buffers) {
    for (uint32_t i = 0; i < g->made; i++) {
        struct kernel* k = &g->kernels[i];
        if (k->len == len && k->buffers == buffers && !strcmp(k->entry, entry) && !memcmp(k->code, code, len))
            return k->pipeline ? k : NULL;
    }
    if (g->made == MOST_KERNELS) return NULL;
    struct kernel* k = &g->kernels[g->made];
    size_t named = strlen(entry) + 1;
    uint32_t* words = malloc(len);
    k->code = malloc(len + named);
    if (!words || !k->code) {
        free(words);
        free(k->code);
        return NULL;
    }
    memcpy(words, code, len);
    memcpy(k->code, code, len);
    k->entry = memcpy(k->code + len, entry, named);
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
        info.stage.pName = k->entry;
        info.layout = k->layout;
        if (g->vkCreateComputePipelines(g->device, VK_NULL_HANDLE, 1, &info, NULL, &k->pipeline) != VK_SUCCESS)
            k->pipeline = VK_NULL_HANDLE;
        g->vkDestroyShaderModule(g->device, module, NULL);
    }
    free(words);
    return k->pipeline ? k : NULL;
}

struct room {
    VkBuffer buffer;
    VkDeviceMemory memory;
    uint8_t* at;
};

/* A buffer of `len` bytes the host sees, in memory it reads fast where `back` says that it
   will. The caller releases what `r` holds, also after a 0. */
static int make_room(struct gpu* g, struct room* r, uint32_t len, int back) {
    VkBufferCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    /* Vulkan has no empty buffer; the slots carry each array's length. A storage buffer's
       size is whole words. */
    info.size = ((VkDeviceSize)(len ? len : 4) + 3) & ~(VkDeviceSize)3;
    info.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
    if (info.size > g->of.limits.maxStorageBufferRange) return 0;
    if (g->vkCreateBuffer(g->device, &info, NULL, &r->buffer) != VK_SUCCESS) return 0;
    VkMemoryRequirements needs;
    g->vkGetBufferMemoryRequirements(g->device, r->buffer, &needs);
    const VkMemoryPropertyFlags seen = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    const VkMemoryPropertyFlags likes = back ? VK_MEMORY_PROPERTY_HOST_CACHED_BIT : VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    /* The liked kind first; any visible one where it is missing or full. */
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
            void* at;
            if (g->vkBindBufferMemory(g->device, r->buffer, r->memory, 0) != VK_SUCCESS ||
                g->vkMapMemory(g->device, r->memory, 0, VK_WHOLE_SIZE, 0, &at) != VK_SUCCESS)
                return 0;
            r->at = at;
            return 1;
        }
    }
    return 0;
}

/* Records and runs `k` over the buffers of `rooms`; 0 where the device failed. */
static int dispatch(struct gpu* g, struct kernel* k, struct room* rooms, uint32_t groups) {
    if (g->vkResetDescriptorPool(g->device, g->sets, 0) != VK_SUCCESS ||
        g->vkResetCommandPool(g->device, g->commands, 0) != VK_SUCCESS)
        return 0;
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
        whole[b].buffer = rooms[b].buffer;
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

    VkCommandBufferBeginInfo begin = {0};
    begin.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    begin.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    if (g->vkBeginCommandBuffer(g->run, &begin) != VK_SUCCESS) return 0;
    g->vkCmdBindPipeline(g->run, VK_PIPELINE_BIND_POINT_COMPUTE, k->pipeline);
    g->vkCmdBindDescriptorSets(g->run, VK_PIPELINE_BIND_POINT_COMPUTE, k->layout, 0, 1, &set, 0, NULL);
    /* A row of groups is as long as every device allows; the kernel counts the rows. */
    uint32_t row = groups < VYRN_ROW ? groups : VYRN_ROW;
    g->vkCmdDispatch(g->run, row, (groups + VYRN_ROW - 1) / VYRN_ROW, 1);
    VkMemoryBarrier back = {0};
    back.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
    back.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT;
    back.dstAccessMask = VK_ACCESS_HOST_READ_BIT;
    g->vkCmdPipelineBarrier(g->run, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &back, 0, NULL, 0, NULL);
    if (g->vkEndCommandBuffer(g->run) != VK_SUCCESS) return 0;
    VkSubmitInfo submit = {0};
    submit.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
    submit.commandBufferCount = 1;
    submit.pCommandBuffers = &g->run;
    if (g->vkQueueSubmit(g->queue, 1, &submit, VK_NULL_HANDLE) != VK_SUCCESS ||
        g->vkQueueWaitIdle(g->queue) != VK_SUCCESS) {
        /* A lost device runs nothing again, and may still hold the buffers. */
        g->state = -1;
        return 0;
    }
    return 1;
}

/* `seen` gives the kernel the results' bytes too, so one it leaves shows. */
static int run(uint32_t device, const char* entry, const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups, int seen) {
    find();
    if (device >= g_gpu_count || count > VYRN_MOST_SPANS || count > g_gpus[device].of.limits.maxPerStageDescriptorStorageBuffers) return 0;
    struct gpu* g = &g_gpus[device];
    if (!groups) return 1;
    if (!open_device(g)) return 0;
    struct kernel* k = kernel(g, code, len, entry, count);
    if (!k) return 0;
    struct room rooms[VYRN_MOST_SPANS];
    memset(rooms, 0, sizeof rooms);
    int ran = 1;
    for (uint32_t b = 0; ran && b < count; b++) {
        ran = make_room(g, &rooms[b], spans[b].len, b == VYRN_RESULTS);
        if (ran && (seen || b != VYRN_RESULTS)) memcpy(rooms[b].at, spans[b].at, spans[b].len);
    }
    ran = ran && dispatch(g, k, rooms, groups);
    if (ran) memcpy(spans[VYRN_RESULTS].at, rooms[VYRN_RESULTS].at, spans[VYRN_RESULTS].len);
    if (g->state > 0) {
        for (uint32_t b = 0; b < count; b++) {
            g->vkDestroyBuffer(g->device, rooms[b].buffer, NULL);
            g->vkFreeMemory(g->device, rooms[b].memory, NULL);
        }
    }
    return ran;
}

int vyrn_gpu_run_on(uint32_t device, const char* entry, const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups) {
    return run(device, entry, code, len, spans, count, groups, 1);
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

int vyrn_gpu_run(const uint8_t* code, size_t len, const struct vyrn_gpu_span* spans, uint32_t count, uint32_t groups) {
    uint32_t device = chosen();
    int ran = run(device, VYRN_ENTRY, code, len, spans, count, groups, 0);
    const char* log = getenv("VYRN_GPU_LOG");
    if (log && !strcmp(log, "1"))
        fprintf(stderr, "gpu: %s %s %u groups\n", device < g_gpu_count ? g_gpus[device].of.deviceName : "no device", ran ? "ran" : "did not run", groups);
    return ran;
}
