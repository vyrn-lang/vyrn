/* Runs a SPIR-V kernel on a Vulkan device: the C of `std/gpu`. The module's side of the
   contract is `std/gpu/spirv`. The machine's Vulkan loader is opened at run time, so a machine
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
#include <time.h>
#endif
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The functions of a loaded instance, and those of an open device. */
#define INSTANCE_FUNCTIONS \
    X(vkEnumeratePhysicalDevices) X(vkGetPhysicalDeviceProperties2) \
    X(vkGetPhysicalDeviceFeatures2) X(vkGetPhysicalDeviceQueueFamilyProperties) \
    X(vkGetPhysicalDeviceMemoryProperties2) X(vkCreateDevice) X(vkGetDeviceProcAddr) \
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
    X(vkCmdCopyBuffer) X(vkCmdPipelineBarrier) X(vkEndCommandBuffer) X(vkQueueSubmit) X(vkQueueWaitIdle) \
    X(vkCreateSemaphore) X(vkGetSemaphoreCounterValue) X(vkWaitSemaphores)

#define X(f) static PFN_##f f;
INSTANCE_FUNCTIONS
#undef X
/* NULL where no device has a matrix unit. */
static PFN_vkGetPhysicalDeviceCooperativeMatrixPropertiesKHR matrix_sizes;

#define VULKAN_1_2 ((1u << 22) | (2u << 12))
#define MOST_KERNELS 64

/* A kernel made ready on a device, by the bytes it was made from. */
struct kernel {
    uint8_t* code;
    size_t len;
    uint32_t buffers;
    VkDescriptorSetLayout set;
    VkPipelineLayout layout;
    VkPipeline pipeline;
    int groups;
};

#define VK_EXT_LENT "VK_EXT_external_memory_host"
/* Gives another API a handle of a device's memory. */
#ifdef _WIN32
#define VK_EXT_GIVEN "VK_KHR_external_memory_win32"
#else
#define VK_EXT_GIVEN "VK_KHR_external_memory_fd"
#endif

struct host_asked;
struct given_asked;
struct gpu {
    VkPhysicalDevice physical;
    VkPhysicalDeviceProperties of;
    /* The bytes of the largest buffer a kernel can bind. */
    VkDeviceSize largest;
    char driver[VYRN_TEXT_BYTES], id[2 * VK_UUID_SIZE + 1];
    VkPhysicalDeviceMemoryProperties memory;
    /* Gives the kinds of memory that may be over memory of the program's; NULL where the device
       takes none, or is a card whose own memory is faster. Such memory begins at a multiple of
       `page`. */
    VkResult(VKAPI_PTR* lends)(VkDevice, VkFlags, const void*, struct host_asked*);
    VkDeviceSize page;
    /* Gives a handle of memory that was made to be given; NULL where the device has none. */
    VkResult(VKAPI_PTR* gives)(VkDevice, const struct given_asked*, void*);
    struct vyrn_gpu_floats floats[2];
    /* Whether it has integers of 64 bits, floats of 16, and arrays of 16 and 8. */
    VkBool32 int64, float16, small16, small8;
    /* The constants of a module for its matrix unit, 0 where it has none. */
    uint32_t tile[3];
    uint32_t family;
    /* Whether its queue draws, and what `vyrn_gpu_shared` says of the device. */
    int graphics;
    struct vyrn_gpu_shared shared;
    /* Counts the jobs that are done, and how many were submitted. */
    VkSemaphore done;
    uint64_t submitted;
    /* 0 unopened, 1 open, -1 refused or lost. */
    int state;
    VkDevice device;
    VkQueue queue;
    /* The jobs no one waits for, and how many run. */
    struct job* spare;
    uint32_t running;
    char name[VYRN_TEXT_BYTES];
    struct kernel kernels[MOST_KERNELS];
    uint32_t made;
#define X(f) PFN_##f f;
    DEVICE_FUNCTIONS
#undef X
};

static PFN_vkGetInstanceProcAddr g_get;
static VkInstance g_instance;
/* Whether the instance shows pictures in windows. */
static int g_windows;
static struct gpu g_gpus[VYRN_MOST_DEVICES];
static uint32_t g_gpu_count;

/* Why the last kernel did not run. */
static char g_why[VYRN_TEXT_BYTES];
/* Whether that is what a failed check prints. */
static int g_check;

/* Keeps the reason of a failure; 0. */
#ifdef __GNUC__
__attribute__((format(printf, 1, 2)))
#endif
static int because(const char* says, ...) {
    va_list with;
    va_start(with, says);
    vsnprintf(g_why, sizeof g_why, says, with);
    va_end(with);
    g_check = 0;
    return 0;
}

/* A driver that refuses a kernel's small objects is out of memory. */
static int is_full(const struct gpu* g) { return because("%s has no memory left for a kernel", g->name); }

static int is_lost(struct gpu* g) {
    /* It runs nothing again, and may still hold the buffers. */
    g->state = -1;
    return because("%s was lost", g->name);
}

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

/* Fills `g` for `physical`; 0 for a device that runs no kernel. */
static int suits(struct gpu* g, VkPhysicalDevice physical) {
    g->physical = physical;
    VkPhysicalDeviceVulkan12Properties p12 = {0};
    p12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_PROPERTIES;
    VkPhysicalDeviceProperties2 props = {0};
    props.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
    vkGetPhysicalDeviceProperties2(physical, &props);
    g->of = props.properties;
    if (g->of.apiVersion < VULKAN_1_2) return 0;
    VkPhysicalDeviceMaintenance3Properties p3 = {0};
    p3.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_3_PROPERTIES;
    VkPhysicalDeviceIDProperties ids = {0};
    ids.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES;
    props.pNext = &p12;
    p12.pNext = &p3;
    p3.pNext = &ids;
    vkGetPhysicalDeviceProperties2(physical, &props);
    g->largest = g->of.limits.maxStorageBufferRange;
    if (p3.maxMemoryAllocationSize < g->largest) g->largest = p3.maxMemoryAllocationSize;
    snprintf(g->driver, sizeof g->driver, p12.driverInfo[0] ? "%.120s %.120s" : "%.120s", p12.driverName, p12.driverInfo);
    for (size_t i = 0; i < VK_UUID_SIZE; i++) snprintf(g->id + 2 * i, 3, "%02x", ids.deviceUUID[i]);
    g->floats[0].subnormals = p12.shaderDenormPreserveFloat32;
    g->floats[0].round_to_even = p12.shaderRoundingModeRTEFloat32;
    g->floats[0].signed_zero_inf_nan = p12.shaderSignedZeroInfNanPreserveFloat32;
    g->floats[1].subnormals = p12.shaderDenormPreserveFloat16;
    g->floats[1].round_to_even = p12.shaderRoundingModeRTEFloat16;
    g->floats[1].signed_zero_inf_nan = p12.shaderSignedZeroInfNanPreserveFloat16;

    VkPhysicalDeviceVulkan12Features v12 = {0};
    v12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    VkPhysicalDeviceVulkan11Features v11 = {0};
    v11.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
    v11.pNext = &v12;
    VkPhysicalDeviceFeatures2 has = {0};
    has.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    has.pNext = &v11;
    vkGetPhysicalDeviceFeatures2(physical, &has);
    g->int64 = has.features.shaderInt64;
    g->float16 = v12.shaderFloat16;
    g->small16 = v11.storageBuffer16BitAccess;
    g->small8 = v12.storageBuffer8BitAccess;

    VkQueueFamilyProperties families[32];
    uint32_t n = 32;
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &n, families);
    g->family = n;
    for (uint32_t i = n; i-- > 0;) {
        const int draws = (families[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0;
        if (!(families[i].queueFlags & VK_QUEUE_COMPUTE_BIT) || (g->graphics && !draws)) continue;
        g->family = i;
        g->graphics = draws;
    }
    if (g->family == n) return 0;
    VkPhysicalDeviceMemoryProperties2 memory = {0};
    memory.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2;
    vkGetPhysicalDeviceMemoryProperties2(physical, &memory);
    g->memory = memory.memoryProperties;
    return 1;
}

/* Names device `i`: as its driver does, and with a number from the second of one name on. */
static void name_device(uint32_t i) {
    uint32_t same = 1;
    for (uint32_t k = 0; k < i; k++) same += !strcmp(g_gpus[k].of.deviceName, g_gpus[i].of.deviceName);
    struct gpu* g = &g_gpus[i];
    snprintf(g->name, sizeof g->name, same > 1 ? "%.*s (%u)" : "%.*s", (int)sizeof g->name - 16, g->of.deviceName, same);
}

/* Whether `some` has the extension `name`. */
static int among(const VkExtensionProperties* some, uint32_t n, const char* name) {
    for (uint32_t i = 0; i < n; i++)
        if (!strcmp(some[i].extensionName, name)) return 1;
    return 0;
}

/* The extensions that show a picture in a window, of those the loader has; the first is what the
   others build on. */
static uint32_t window_extensions(PFN_vkGetInstanceProcAddr get, const char** out) {
    static const char* const names[] = {"VK_KHR_surface", "VK_KHR_win32_surface", "VK_KHR_xlib_surface", "VK_KHR_wayland_surface", "VK_EXT_metal_surface", "VK_EXT_swapchain_colorspace"};
    static VkExtensionProperties some[256];
    uint32_t n = 256, kept = 0;
    PFN_vkEnumerateInstanceExtensionProperties all = (PFN_vkEnumerateInstanceExtensionProperties)get(NULL, "vkEnumerateInstanceExtensionProperties");
    if (!all) return 0;
    const VkResult got = all(NULL, &n, some);
    if ((got != VK_SUCCESS && got != VK_INCOMPLETE) || !among(some, n, names[0])) return 0;
    for (size_t i = 0; i < sizeof names / sizeof *names; i++)
        if (among(some, n, names[i])) out[kept++] = names[i];
    return kept;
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
    const char* windows[8];
    info.enabledExtensionCount = window_extensions(get, windows);
    info.ppEnabledExtensionNames = windows;
    VkInstance instance;
    if (create(&info, NULL, &instance) != VK_SUCCESS) return;
    g_get = get;
    g_instance = instance;
    g_windows = info.enabledExtensionCount > 0;
#define X(f) if (!(f = (PFN_##f)get(instance, #f))) return;
    INSTANCE_FUNCTIONS
#undef X
    matrix_sizes = (PFN_vkGetPhysicalDeviceCooperativeMatrixPropertiesKHR)get(instance, "vkGetPhysicalDeviceCooperativeMatrixPropertiesKHR");
    VkPhysicalDevice all[VYRN_MOST_DEVICES];
    uint32_t n = VYRN_MOST_DEVICES;
    /* VK_INCOMPLETE still fills the array. */
    VkResult got = vkEnumeratePhysicalDevices(instance, &n, all);
    if (got != VK_SUCCESS && got != VK_INCOMPLETE) return;
    for (uint32_t i = 0; i < n; i++)
        if (suits(&g_gpus[g_gpu_count], all[i])) name_device(g_gpu_count++);
}

/* Whether a device has the extension `name`. */
static int offers(VkPhysicalDevice physical, const char* name) {
    VkExtensionProperties some[512];
    uint32_t n = 512;
    VkResult got = vkEnumerateDeviceExtensionProperties(physical, NULL, &n, some);
    return (got == VK_SUCCESS || got == VK_INCOMPLETE) && among(some, n, name);
}

/* Fills the sizes of the tile that the matrix unit of `g` multiplies, if it has one for `Int8`
   whose sums wrap as the CPU's do. */
static void find_tile(struct gpu* g) {
    if (!matrix_sizes || !g->small8 || !offers(g->physical, VK_KHR_COOPERATIVE_MATRIX_EXTENSION_NAME) || !offers(g->physical, VK_EXT_SUBGROUP_SIZE_CONTROL_EXTENSION_NAME)) return;
    VkPhysicalDeviceCooperativeMatrixFeaturesKHR matrices = {0};
    matrices.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_COOPERATIVE_MATRIX_FEATURES_KHR;
    VkPhysicalDeviceSubgroupSizeControlFeatures full = {0};
    full.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES;
    full.pNext = &matrices;
    VkPhysicalDeviceVulkan12Features v12 = {0};
    v12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    v12.pNext = &full;
    VkPhysicalDeviceFeatures2 has = {0};
    has.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    has.pNext = &v12;
    vkGetPhysicalDeviceFeatures2(g->physical, &has);
    VkPhysicalDeviceSubgroupProperties subgroup = {0};
    subgroup.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES;
    VkPhysicalDeviceProperties2 props = {0};
    props.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
    props.pNext = &subgroup;
    vkGetPhysicalDeviceProperties2(g->physical, &props);
    if (!matrices.cooperativeMatrix || !full.computeFullSubgroups || !v12.vulkanMemoryModel || !v12.shaderInt8) return;
    if (!subgroup.subgroupSize || VYRN_GROUP % subgroup.subgroupSize) return;
    VkCooperativeMatrixPropertiesKHR some[64];
    uint32_t n = 64;
    memset(some, 0, sizeof some);
    for (uint32_t i = 0; i < n; i++) some[i].sType = VK_STRUCTURE_TYPE_COOPERATIVE_MATRIX_PROPERTIES_KHR;
    VkResult got = matrix_sizes(g->physical, &n, some);
    if (got != VK_SUCCESS && got != VK_INCOMPLETE) return;
    for (uint32_t i = 0; i < n; i++) {
        const VkCooperativeMatrixPropertiesKHR* m = &some[i];
        if (m->AType != VK_COMPONENT_TYPE_SINT8_KHR || m->BType != VK_COMPONENT_TYPE_SINT8_KHR || m->CType != VK_COMPONENT_TYPE_SINT32_KHR || m->ResultType != VK_COMPONENT_TYPE_SINT32_KHR) continue;
        if (m->saturatingAccumulation || m->scope != VK_SCOPE_SUBGROUP_KHR || !m->MSize || !m->NSize || !m->KSize) continue;
        if (VYRN_TILE_SIDE % m->MSize || VYRN_TILE_SIDE % m->NSize || VYRN_TILE_DEPTH % m->KSize) continue;
        /* A subgroup computes one tile, and there is one for each `subgroupSize` elements. */
        if (m->MSize * m->NSize < subgroup.subgroupSize) continue;
        g->tile[0] = m->MSize;
        g->tile[1] = m->NSize;
        g->tile[2] = m->KSize;
        return;
    }
}

/* Makes the device of `g`, with what `scene.c` draws with if `draws` is not 0. */
static VkResult make_device(struct gpu* g, int draws) {
    float priority = 1;
    VkDeviceQueueCreateInfo queue = {0};
    queue.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
    queue.queueFamilyIndex = g->family;
    queue.queueCount = 1;
    queue.pQueuePriorities = &priority;
    VkPhysicalDeviceVulkan12Features v12 = {0};
    v12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    v12.storageBuffer8BitAccess = g->small8;
    v12.shaderFloat16 = g->float16;
    /* Each device of Vulkan 1.2 has it. */
    v12.timelineSemaphore = VK_TRUE;
    find_tile(g);
    VkPhysicalDeviceCooperativeMatrixFeaturesKHR matrices = {0};
    matrices.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_COOPERATIVE_MATRIX_FEATURES_KHR;
    matrices.cooperativeMatrix = VK_TRUE;
    VkPhysicalDeviceSubgroupSizeControlFeatures full = {0};
    full.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_SIZE_CONTROL_FEATURES;
    full.pNext = &matrices;
    full.computeFullSubgroups = VK_TRUE;
    if (g->tile[0]) {
        v12.pNext = &full;
        v12.shaderInt8 = VK_TRUE;
        v12.vulkanMemoryModel = VK_TRUE;
    }
    VkPhysicalDeviceVulkan11Features v11 = {0};
    v11.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
    v11.pNext = &v12;
    v11.storageBuffer16BitAccess = g->small16;
    VkPhysicalDeviceFeatures base = {0};
    base.shaderInt64 = g->int64;
    /* A module that reads past an array then reads a value of this program or 0. */
    base.robustBufferAccess = VK_TRUE;
    /* A device on another API than Vulkan must be asked for the first of these. The next two are for
       its matrix unit, and the others for `scene.c`. */
    const char* with[8];
    uint32_t extensions = 0;
    if (offers(g->physical, "VK_KHR_portability_subset")) with[extensions++] = "VK_KHR_portability_subset";
    if (offers(g->physical, VK_EXT_LENT)) with[extensions++] = VK_EXT_LENT;
    if (offers(g->physical, VK_EXT_GIVEN)) with[extensions++] = VK_EXT_GIVEN;
    if (g->tile[0]) {
        with[extensions++] = VK_KHR_COOPERATIVE_MATRIX_EXTENSION_NAME;
        with[extensions++] = VK_EXT_SUBGROUP_SIZE_CONTROL_EXTENSION_NAME;
    }
    VkPhysicalDeviceVulkan12Features has12 = {0};
    has12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    VkPhysicalDeviceFeatures2 has = {0};
    has.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    has.pNext = &has12;
    VkPhysicalDeviceMeshShaderFeaturesEXT meshes = {0};
    meshes.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_FEATURES_EXT;
    VkPhysicalDeviceDynamicRenderingFeatures rendering = {0};
    rendering.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES;
    struct vyrn_gpu_shared* shared = &g->shared;
    shared->shows = shared->meshes = 0;
    shared->draws = draws && offers(g->physical, "VK_KHR_dynamic_rendering");
    const int mesh = shared->draws && offers(g->physical, "VK_EXT_mesh_shader");
    if (shared->draws) {
        if (mesh) has12.pNext = &meshes;
        vkGetPhysicalDeviceFeatures2(g->physical, &has);
        /* The pixels of one draw read any picture, and each shader says what check failed. */
        shared->draws = has12.shaderSampledImageArrayNonUniformIndexing && has12.runtimeDescriptorArray && has12.descriptorBindingPartiallyBound && has.features.fragmentStoresAndAtomics && has.features.vertexPipelineStoresAndAtomics;
    }
    if (shared->draws) {
        with[extensions++] = "VK_KHR_dynamic_rendering";
        shared->shows = g_windows && offers(g->physical, "VK_KHR_swapchain");
        if (shared->shows) with[extensions++] = "VK_KHR_swapchain";
        shared->meshes = mesh && meshes.meshShader && meshes.taskShader;
        if (shared->meshes) with[extensions++] = "VK_EXT_mesh_shader";
        meshes = (VkPhysicalDeviceMeshShaderFeaturesEXT){0};
        meshes.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_FEATURES_EXT;
        meshes.meshShader = meshes.taskShader = VK_TRUE;
        rendering.dynamicRendering = VK_TRUE;
        meshes.pNext = v12.pNext;
        rendering.pNext = shared->meshes ? &meshes : v12.pNext;
        v12.pNext = &rendering;
        v12.descriptorIndexing = has12.descriptorIndexing;
        v12.shaderSampledImageArrayNonUniformIndexing = v12.runtimeDescriptorArray = v12.descriptorBindingPartiallyBound = VK_TRUE;
        base.fragmentStoresAndAtomics = VK_TRUE;
        base.vertexPipelineStoresAndAtomics = VK_TRUE;
    }
    VkDeviceCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    info.pNext = &v11;
    info.queueCreateInfoCount = 1;
    info.pQueueCreateInfos = &queue;
    info.pEnabledFeatures = &base;
    info.enabledExtensionCount = extensions;
    info.ppEnabledExtensionNames = with;
    return vkCreateDevice(g->physical, &info, NULL, &g->device);
}

static void find_lends(struct gpu* g);
static void find_gives(struct gpu* g);

static int open_device(struct gpu* g) {
    if (g->state) return g->state > 0;
    g->state = -1;
    because("%s could not be opened", g->name);
    /* A driver may refuse to draw and still compute. */
    if ((!g->graphics || make_device(g, 1) != VK_SUCCESS) && make_device(g, 0) != VK_SUCCESS) return 0;
#define X(f) if (!(g->f = (PFN_##f)vkGetDeviceProcAddr(g->device, #f))) return 0;
    DEVICE_FUNCTIONS
#undef X
    g->vkGetDeviceQueue(g->device, g->family, 0, &g->queue);
    VkSemaphoreTypeCreateInfo counts = {0};
    counts.sType = VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO;
    counts.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
    VkSemaphoreCreateInfo done = {0};
    done.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO;
    done.pNext = &counts;
    if (g->vkCreateSemaphore(g->device, &done, NULL, &g->done) != VK_SUCCESS) return 0;
    find_lends(g);
    find_gives(g);
    struct vyrn_gpu_shared* shared = &g->shared;
    shared->get = (void*)g_get;
    shared->instance = g_instance;
    shared->physical = g->physical;
    shared->device = g->device;
    shared->queue = g->queue;
    shared->family = g->family;
    g->state = 1;
    return 1;
}

/* The numbers of the SPIR-V specification `vyrn_gpu_adapt` reads. */
enum { OP_CAPABILITY = 17, OP_EXECUTION_MODE = 16, OP_MODULE_PROCESSED = 330 };

/* Whether a device with `floats` may be asked for the execution mode `mode` for floats of
   `width` bits. One that is no float control it may. */
static int has_mode(const struct vyrn_gpu_floats floats[2], uint32_t mode, uint32_t width) {
    const struct vyrn_gpu_floats* f = &floats[width == 16];
    if (mode == VYRN_DENORM_PRESERVE_MODE) return f->subnormals != 0;
    if (mode == VYRN_ROUND_RTE_MODE) return f->round_to_even != 0;
    return mode != VYRN_SIGNED_ZERO_MODE || f->signed_zero_inf_nan;
}

/* Whether it has the capability `c`, which is for floats of any width. */
static int has_control(const struct vyrn_gpu_floats floats[2], uint32_t c) {
    uint32_t mode = c == VYRN_DENORM_PRESERVE ? VYRN_DENORM_PRESERVE_MODE
                    : c == VYRN_ROUND_RTE     ? VYRN_ROUND_RTE_MODE
                    : c == VYRN_SIGNED_ZERO   ? VYRN_SIGNED_ZERO_MODE
                                              : 0;
    return has_mode(floats, mode, 32) || has_mode(floats, mode, 16);
}

/* Where the device `floats` tells of lacks a float control the module `code` of `*words`
   words asks for, removes the request; 0 where the module was not built with
   `--set std/gpu/spirv.nativeFloat=true`, which no such device may run. */
int vyrn_gpu_adapt(uint32_t* code, size_t* words, const struct vyrn_gpu_floats floats[2]) {
    int native = 0, dropped = 0;
    size_t to = 5;
    for (size_t at = 5; at < *words;) {
        uint32_t op = code[at] & 0xffff, len = code[at] >> 16;
        if (!len || at + len > *words) return 0;
        int keep = 1;
        if (op == OP_CAPABILITY) keep = has_control(floats, code[at + 1]);
        /* The mode for the size of a group has other operands and a number of its own. */
        if (op == OP_EXECUTION_MODE) keep = has_mode(floats, code[at + 2], code[at + 3]);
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

/* Whether the module `code` of `words` words names the capability `c`. */
static int asks_for(const uint8_t* code, size_t words, uint32_t c) {
    /* The capabilities come first. */
    for (size_t at = 5; at + 2 <= words; at += 2) {
        uint32_t op[2];
        memcpy(op, code + 4 * at, sizeof op);
        if (op[0] != (2u << 16 | OP_CAPABILITY)) return 0;
        if (op[1] == c) return 1;
    }
    return 0;
}

/* Whether each turn of the module `code` of `words` words is a group of lanes, as the name of its
   entry point says. */
static int has_groups(const uint8_t* code, size_t words) {
    const uint32_t entry = 15;
    for (size_t at = 5; at + 3 < words;) {
        uint32_t word;
        memcpy(&word, code + 4 * at, sizeof word);
        const size_t len = word >> 16;
        if (!len || at + len > words) return 0;
        if ((word & 0xffff) == entry)
            return (len - 3) * 4 >= sizeof VYRN_ENTRY_TURNS && !memcmp(code + 4 * (at + 3), VYRN_ENTRY_TURNS, sizeof VYRN_ENTRY_TURNS);
        at += len;
    }
    return 0;
}

/* Whether `g` has each capability the module `code` of `words` words names. */
static int is_able(const struct gpu* g, const uint8_t* code, size_t words) {
    const struct {
        uint32_t capability, has;
    } needs[] = {{VYRN_INT64, g->int64}, {VYRN_FLOAT16, g->float16}, {VYRN_STORAGE_16, g->small16}, {VYRN_STORAGE_8, g->small8}, {VYRN_MATRICES, g->tile[0]}};
    for (size_t n = 0; n < sizeof needs / sizeof *needs; n++)
        if (!needs[n].has && asks_for(code, words, needs[n].capability)) return 0;
    return 1;
}

/* Whether `g` offers each float control the module `code` of `words` words asks for, or the
   module takes any device. */
static int is_exact(const struct gpu* g, const uint8_t* code, size_t words) {
    int lacks = 0;
    for (size_t at = 5; at + 4 <= words;) {
        uint32_t word[4];
        memcpy(word, code + 4 * at, sizeof word);
        uint32_t op = word[0] & 0xffff, len = word[0] >> 16;
        /* What follows is no longer about the whole module. */
        if (!len || (op > OP_CAPABILITY && op != OP_MODULE_PROCESSED)) break;
        if (op == OP_EXECUTION_MODE) lacks |= !has_mode(g->floats, word[2], word[3]);
        if (op == OP_MODULE_PROCESSED && !strcmp((const char*)code + 4 * at + 4, VYRN_NATIVE)) return 1;
        at += len;
    }
    return !lacks || because("%s does not promise exact floats", g->name);
}

/* The first form of the kernel `*code` that `g` runs with the CPU's results, and its bytes in `*len`; 0 if
   there is none. Each form is a module after its number of words (`std/gpu/spirv`). */
static int pick_form(const struct gpu* g, const uint8_t** code, size_t* len) {
    const uint8_t* at = *code;
    because("%s has no form of it to run", g->name);
    for (size_t left = *len; left >= 4;) {
        uint32_t words;
        memcpy(&words, at, sizeof words);
        at += 4;
        left -= 4;
        if (words > left / 4) break;
        if (is_able(g, at, words) && is_exact(g, at, words)) {
            *code = at;
            *len = 4 * (size_t)words;
            return 1;
        }
        at += 4 * (size_t)words;
        left -= 4 * (size_t)words;
    }
    return 0;
}

/* The kernel `code`, made on first use; NULL where the device refuses it. */
static struct kernel* kernel(struct gpu* g, const uint8_t* code, size_t len, uint32_t buffers) {
    if (!pick_form(g, &code, &len)) return NULL;
    for (uint32_t i = 0; i < g->made; i++) {
        struct kernel* k = &g->kernels[i];
        if (k->len == len && k->buffers == buffers && !memcmp(k->code, code, len))
            return k->pipeline || because("%s refused it", g->name) ? k : NULL;
    }
    if (g->made == MOST_KERNELS) {
        because("%s has its most kernels, %d", g->name, MOST_KERNELS);
        return NULL;
    }
    struct kernel* k = &g->kernels[g->made];
    uint32_t* words = malloc(len);
    k->code = malloc(len);
    if (!words || !k->code) {
        free(words);
        free(k->code);
        because("the program has no memory left");
        return NULL;
    }
    memcpy(words, code, len);
    memcpy(k->code, code, len);
    k->len = len;
    k->buffers = buffers;
    k->pipeline = VK_NULL_HANDLE;
    k->groups = has_groups(code, len / 4);
    g->made++;
    size_t count = len / 4;
    vyrn_gpu_adapt(words, &count, g->floats);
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
        info.stage.pName = k->groups ? VYRN_ENTRY_TURNS : VYRN_ENTRY;
        info.layout = k->layout;
        VkSpecializationMapEntry constants[3];
        for (uint32_t i = 0; i < 3; i++) constants[i] = (VkSpecializationMapEntry){i, 4 * i, 4};
        const VkSpecializationInfo tile = {3, constants, sizeof g->tile, g->tile};
        if (asks_for(code, len / 4, VYRN_MATRICES)) {
            info.stage.flags = VK_PIPELINE_SHADER_STAGE_CREATE_REQUIRE_FULL_SUBGROUPS_BIT;
            info.stage.pSpecializationInfo = &tile;
        }
        if (g->vkCreateComputePipelines(g->device, VK_NULL_HANDLE, 1, &info, NULL, &k->pipeline) != VK_SUCCESS)
            k->pipeline = VK_NULL_HANDLE;
        g->vkDestroyShaderModule(g->device, module, NULL);
    }
    free(words);
    return k->pipeline || because("%s refused it", g->name) ? k : NULL;
}

/* What a buffer is for: the host writes it, the host reads it, or only the device uses it. One over
   the program's own memory is lent, and one whose memory another API may have open is given. */
enum use { SENT, BACK, KEPT, LENT, GIVEN };

struct room {
    VkBuffer buffer;
    VkDeviceMemory memory;
    uint8_t* at;
    /* The bytes of a buffer that is ready, else 0. */
    VkDeviceSize size;
    enum use use;
    /* Where the array begins in a buffer over the program's own memory. */
    VkDeviceSize from;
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
        /* A job that runs may read a buffer no one else holds. */
        if (g->running || g->shared.renderers) g->vkQueueWaitIdle(g->queue);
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
    if (r->use == LENT && g->state > 0) {
        /* The one job that uses it is done. */
        g->vkDestroyBuffer(g->device, r->buffer, NULL);
        g->vkFreeMemory(g->device, r->memory, NULL);
        memset(r, 0, sizeof *r);
        return;
    }
    /* What another API may still write is no buffer for a later run. */
    if (g->state <= 0 || !r->size || r->size > MOST_IDLE_BYTES || r->use == GIVEN) {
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

/* What a buffer of an array is for. */
enum { USES = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT };

/* Of VK_KHR_external_memory and the extension that gives a handle of the system. */
enum { OUTSIDE_BUFFER = 1000072000, GIVEN_MEMORY = 1000072002 };
#ifdef _WIN32
enum { GIVEN_ASKED = 1000073003, GIVEN_HANDLE = 2 };
#else
enum { GIVEN_ASKED = 1000074002, GIVEN_HANDLE = 1 };
#endif
struct outside { VkStructureType sType; const void* pNext; VkFlags handles; };
struct given_asked { VkStructureType sType; const void* pNext; VkDeviceMemory memory; VkFlags handle; };

struct outside_asks { VkStructureType sType; const void* pNext; VkFlags flags, usage, handle; };
struct outside_says { VkStructureType sType; void* pNext; VkFlags features, from, with; };
enum { OUTSIDE_ASKS = 1000071002, OUTSIDE_SAYS = 1000071003, NEEDS_OWN = 1, CAN_GIVE = 2 };

/* Finds out whether `g` gives memory. One that gives only a buffer's own allocation does not:
   whoever opens the memory would have to know. */
static void find_gives(struct gpu* g) {
    void(VKAPI_PTR * ask)(VkPhysicalDevice, const struct outside_asks*, struct outside_says*);
    const PFN_vkVoidFunction asks = g_get(g_instance, "vkGetPhysicalDeviceExternalBufferProperties");
    memcpy(&ask, &asks, sizeof asks);
    if (!ask) return;
    const struct outside_asks of = {(VkStructureType)OUTSIDE_ASKS, NULL, 0, USES, GIVEN_HANDLE};
    struct outside_says says = {(VkStructureType)OUTSIDE_SAYS, NULL, 0, 0, 0};
    ask(g->physical, &of, &says);
    if ((says.features & (NEEDS_OWN | CAN_GIVE)) != CAN_GIVE) return;
    const char* name = GIVEN_HANDLE == 1 ? "vkGetMemoryFdKHR" : "vkGetMemoryWin32HandleKHR";
    const PFN_vkVoidFunction f = offers(g->physical, VK_EXT_GIVEN) ? vkGetDeviceProcAddr(g->device, name) : NULL;
    memcpy(&g->gives, &f, sizeof f);
}

/* A new buffer, as `make_room` gives it. */
static int new_room(struct gpu* g, struct room* r, VkDeviceSize size, enum use use) {
    VkBufferCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    info.size = size;
    info.usage = USES;
    const struct outside outside = {(VkStructureType)OUTSIDE_BUFFER, NULL, GIVEN_HANDLE};
    const struct outside given = {(VkStructureType)GIVEN_MEMORY, NULL, GIVEN_HANDLE};
    if (use == GIVEN) info.pNext = &outside;
    if (g->vkCreateBuffer(g->device, &info, NULL, &r->buffer) != VK_SUCCESS) return 0;
    VkMemoryRequirements needs;
    g->vkGetBufferMemoryRequirements(g->device, r->buffer, &needs);
    const VkMemoryPropertyFlags seen = use == KEPT || use == GIVEN ? 0 : VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    const VkMemoryPropertyFlags likes = use == BACK ? VK_MEMORY_PROPERTY_HOST_CACHED_BIT : VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    /* The liked kind first; any that will do where it is missing or full. */
    for (int liked = 1; liked >= 0; liked--) {
        for (uint32_t k = 0; k < g->memory.memoryTypeCount; k++) {
            VkMemoryPropertyFlags has = g->memory.memoryTypes[k].propertyFlags;
            if (!(needs.memoryTypeBits >> k & 1) || (has & seen) != seen || ((has & likes) != 0) != liked) continue;
            VkMemoryAllocateInfo take = {0};
            take.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
            take.pNext = use == GIVEN ? &given : NULL;
            take.allocationSize = needs.size;
            take.memoryTypeIndex = k;
            if (g->vkAllocateMemory(g->device, &take, NULL, &r->memory) != VK_SUCCESS) {
                r->memory = VK_NULL_HANDLE;
                continue;
            }
            if (g->vkBindBufferMemory(g->device, r->buffer, r->memory, 0) != VK_SUCCESS) return 0;
            void* at = NULL;
            if (use != KEPT && use != GIVEN && g->vkMapMemory(g->device, r->memory, 0, VK_WHOLE_SIZE, 0, &at) != VK_SUCCESS) return 0;
            r->at = at;
            r->size = size;
            r->use = use;
            return 1;
        }
    }
    return 0;
}

/* Of VK_EXT_external_memory_host. */
enum { HOST_BUFFER = 1000072000, HOST_IMPORT = 1000178000, HOST_ASKED = 1000178001, HOST_LIMITS = 1000178002, HOST_POINTER = 0x80 };
struct host_buffer { VkStructureType sType; const void* pNext; VkFlags handles; };
struct host_import { VkStructureType sType; const void* pNext; VkFlags handle; void* at; };
struct host_asked { VkStructureType sType; void* pNext; uint32_t types; };
struct host_limits { VkStructureType sType; void* pNext; VkDeviceSize page; };
/* A smaller array is copied sooner than lent: a driver takes up to 0.7 ms to lend one
   (docs/design/devices.md). */
#define LEAST_LENT (1u << 23)

/* Finds out whether `g` takes the program's memory. `VYRN_GPU_SHARE` at 1 lends any device each
   array, and at 0 none. */
static void find_lends(struct gpu* g) {
    const char* asks = getenv("VYRN_GPU_SHARE");
    const int shares = asks ? !strcmp(asks, "1") : g->of.deviceType != 2 /* discrete */;
    if (!shares || !offers(g->physical, VK_EXT_LENT)) return;
    struct host_limits limits = {(VkStructureType)HOST_LIMITS, NULL, 0};
    VkPhysicalDeviceProperties2 all = {0};
    all.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
    all.pNext = &limits;
    vkGetPhysicalDeviceProperties2(g->physical, &all);
    g->page = limits.page;
    const PFN_vkVoidFunction f = g->page ? vkGetDeviceProcAddr(g->device, "vkGetMemoryHostPointerPropertiesEXT") : NULL;
    memcpy(&g->lends, &f, sizeof f);
}

/* Gives `r` a buffer over the `len` bytes of the program's own memory at `at`, which nothing
   writes or frees until the job that uses it is done. 0 where the device takes none. */
static int lend(struct gpu* g, struct room* r, uint8_t* at, uint32_t len) {
    if (!g->lends || len < (getenv("VYRN_GPU_SHARE") ? 1 : LEAST_LENT)) return 0;
    const uintptr_t edge = (uintptr_t)g->page - 1, first = (uintptr_t)at & ~edge, end = ((uintptr_t)at + len + edge) & ~edge;
    const VkDeviceSize from = (uintptr_t)at - first, size = end - first;
    if (from % g->of.limits.minStorageBufferOffsetAlignment || size > g->largest) return 0;
    struct host_asked asked = {(VkStructureType)HOST_ASKED, NULL, 0};
    if (g->lends(g->device, HOST_POINTER, (void*)first, &asked) != VK_SUCCESS) return 0;
    const struct host_buffer outside = {(VkStructureType)HOST_BUFFER, NULL, HOST_POINTER};
    VkBufferCreateInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    info.pNext = &outside;
    info.size = size;
    info.usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
    struct room made = {0};
    if (g->vkCreateBuffer(g->device, &info, NULL, &made.buffer) != VK_SUCCESS) return 0;
    VkMemoryRequirements needs;
    g->vkGetBufferMemoryRequirements(g->device, made.buffer, &needs);
    const struct host_import host = {(VkStructureType)HOST_IMPORT, NULL, HOST_POINTER, (void*)first};
    VkMemoryAllocateInfo take = {0};
    take.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    take.pNext = &host;
    take.allocationSize = size;
    const VkMemoryPropertyFlags seen = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    for (uint32_t k = 0; needs.size <= size && k < g->memory.memoryTypeCount; k++) {
        if (!(needs.memoryTypeBits & asked.types & 1u << k) || (g->memory.memoryTypes[k].propertyFlags & seen) != seen) continue;
        take.memoryTypeIndex = k;
        if (g->vkAllocateMemory(g->device, &take, NULL, &made.memory) != VK_SUCCESS) break;
        if (g->vkBindBufferMemory(g->device, made.buffer, made.memory, 0) != VK_SUCCESS) break;
        *r = (struct room){made.buffer, made.memory, at, size, LENT, from};
        return 1;
    }
    g->vkDestroyBuffer(g->device, made.buffer, NULL);
    g->vkFreeMemory(g->device, made.memory, NULL);
    return 0;
}

/* A buffer of at least `len` bytes in the memory that serves `use` best. Its bytes are
   whatever was there. The caller releases what `r` holds, also after a 0. */
static int make_room(struct gpu* g, struct room* r, uint32_t len, enum use use) {
    /* Vulkan has no empty buffer; the slots carry each array's length. A storage buffer's
       size is whole words. */
    const VkDeviceSize size = ((VkDeviceSize)(len ? len : 4) + 3) & ~(VkDeviceSize)3;
    if (size > g->largest)
        return because("an array takes %llu bytes, and %s allows %llu in one array", (unsigned long long)size, g->name, (unsigned long long)g->largest);
    if (take_over(g, r, size, use) || new_room(g, r, size, use)) return 1;
    /* The device may be full of released buffers. */
    if (g_idle_count) {
        while (g_idle_count) destroy_oldest();
        destroy_room(g, r);
        if (new_room(g, r, size, use)) return 1;
    }
    return because("%s has no memory left for %llu bytes", g->name, (unsigned long long)size);
}

/* Work a device has been given, and what it needs until it is done. */
struct job {
    struct job* next;
    struct gpu* on;
    VkCommandPool commands;
    VkCommandBuffer run;
    VkDescriptorPool sets;
    /* What the device's count of jobs is once this one is done. */
    uint64_t number;
    /* The buffers the job alone uses, by binding, and how many bytes the slots have. */
    struct room rooms[VYRN_MOST_SPANS];
    /* Where the device makes results it stores in parts, if it does. */
    struct room made;
    uint32_t slots;
    uint64_t began;
    /* What it runs, with which buffers, and on which lanes. */
    const struct kernel* kernel;
    VkDescriptorSet set;
    VkBuffer bound[VYRN_MOST_SPANS];
    uint32_t from, lanes;
    /* The loop whose turns it runs, if it runs some. */
    struct loop* loop;
};

/* Microseconds. */
static uint64_t now(void) {
#ifdef _WIN32
    LARGE_INTEGER at, per;
    QueryPerformanceCounter(&at);
    QueryPerformanceFrequency(&per);
    return (uint64_t)(at.QuadPart / per.QuadPart * 1000000 + at.QuadPart % per.QuadPart * 1000000 / per.QuadPart);
#else
    struct timespec at;
    clock_gettime(CLOCK_MONOTONIC, &at);
    return (uint64_t)at.tv_sec * 1000000 + (uint64_t)at.tv_nsec / 1000;
#endif
}

/* Lets another thread run while a device works. */
static void rest(void) {
#ifdef _WIN32
    Sleep(0);
#else
    const struct timespec some = {0, 20000};
    nanosleep(&some, NULL);
#endif
}

/* Begins to record what `j`, which does not run, does next. */
static int record(struct job* j) {
    const struct gpu* g = j->on;
    VkCommandBufferBeginInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    info.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    return (g->vkResetCommandPool(g->device, j->commands, 0) == VK_SUCCESS &&
            g->vkBeginCommandBuffer(j->run, &info) == VK_SUCCESS) ||
           is_full(g);
}

/* A job of `g` that records; NULL where the device refuses one. */
static struct job* begin(struct gpu* g) {
    struct job* j = g->spare;
    if (j) {
        g->spare = j->next;
    } else {
        j = calloc(1, sizeof *j);
        if (!j) {
            because("the program has no memory left");
            return NULL;
        }
        j->on = g;
        VkDescriptorPoolSize size = {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, VYRN_MOST_SPANS};
        VkDescriptorPoolCreateInfo sets = {0};
        sets.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO;
        sets.maxSets = 1;
        sets.poolSizeCount = 1;
        sets.pPoolSizes = &size;
        VkCommandPoolCreateInfo commands = {0};
        commands.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
        commands.queueFamilyIndex = g->family;
        VkCommandBufferAllocateInfo one = {0};
        one.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
        one.commandBufferCount = 1;
        /* What a full device leaves half made is its loss: it runs nothing more. */
        if (g->vkCreateDescriptorPool(g->device, &sets, NULL, &j->sets) != VK_SUCCESS ||
            g->vkCreateCommandPool(g->device, &commands, NULL, &j->commands) != VK_SUCCESS ||
            (one.commandPool = j->commands, g->vkAllocateCommandBuffers(g->device, &one, &j->run) != VK_SUCCESS)) {
            free(j);
            is_full(g);
            return NULL;
        }
    }
    if (record(j)) return j;
    j->next = g->spare;
    g->spare = j;
    return NULL;
}

static void let_go(struct gpu* g, struct room* r);

/* Releases a job that does not run, and its buffers. */
static void end(struct job* j) {
    struct gpu* g = j->on;
    for (uint32_t b = 0; b < VYRN_MOST_SPANS; b++)
        if (j->rooms[b].buffer) let_go(g, &j->rooms[b]);
    if (j->made.buffer) free_room(g, &j->made);
    memset(j->bound, 0, sizeof j->bound);
    j->loop = NULL;
    j->next = g->spare;
    g->spare = j;
}

/* What is recorded next, a later job and the host see what was written before. */
static void order(struct job* j) {
    const VkPipelineStageFlags works = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT;
    VkMemoryBarrier wrote = {0};
    wrote.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER;
    wrote.srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT;
    wrote.dstAccessMask = VK_ACCESS_HOST_READ_BIT | VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT;
    j->on->vkCmdPipelineBarrier(j->run, works, works | VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &wrote, 0, NULL, 0, NULL);
}

/* Records a copy of `len` bytes. */
static void copy(struct job* j, VkBuffer from, VkBuffer to, uint32_t len) {
    const VkBufferCopy all = {0, 0, ((VkDeviceSize)(len ? len : 4) + 3) & ~(VkDeviceSize)3};
    j->on->vkCmdCopyBuffer(j->run, from, to, 1, &all);
}

/* Runs what was recorded; 0 where the device failed. */
static int submit(struct job* j) {
    struct gpu* g = j->on;
    order(j);
    if (g->vkEndCommandBuffer(j->run) != VK_SUCCESS) return is_full(g);
    j->number = g->submitted + 1;
    VkTimelineSemaphoreSubmitInfo counts = {0};
    counts.sType = VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO;
    counts.signalSemaphoreValueCount = 1;
    counts.pSignalSemaphoreValues = &j->number;
    VkSubmitInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO;
    info.commandBufferCount = 1;
    info.pCommandBuffers = &j->run;
    info.pNext = &counts;
    info.signalSemaphoreCount = 1;
    info.pSignalSemaphores = &g->done;
    j->began = now();
    if (g->vkQueueSubmit(g->queue, 1, &info, VK_NULL_HANDLE) != VK_SUCCESS) return is_lost(g);
    g->submitted = j->number;
    g->running++;
    return 1;
}

/* Waits until the jobs up to `number` are done, but no longer than `nanoseconds`. Any thread may:
   it uses no state that changes. */
static VkResult wait_for(const struct gpu* g, uint64_t number, uint64_t nanoseconds) {
    VkSemaphoreWaitInfo info = {0};
    info.sType = VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO;
    info.semaphoreCount = 1;
    info.pSemaphores = &g->done;
    info.pValues = &number;
    return g->vkWaitSemaphores(g->device, &info, nanoseconds);
}

/* Whether a job that was submitted is done, which it waits for with `wait`: 1, or 0 while it
   runs, or -1 where the device was lost. */
static int is_done(struct job* j, int wait) {
    struct gpu* g = j->on;
    uint64_t count = j->number;
    VkResult is = wait ? wait_for(g, count, UINT64_MAX) : g->vkGetSemaphoreCounterValue(g->device, g->done, &count);
    if (is == VK_SUCCESS && count < j->number) return 0;
    g->running--;
    if (is == VK_SUCCESS) return 1;
    is_lost(g);
    return -1;
}

/* Copies `len` bytes between `host` and the kept buffer of `r`, to the host where `back`. */
static int carry(struct gpu* g, struct room* r, uint8_t* host, uint32_t len, int back) {
    struct job* j = begin(g);
    if (!j) return 0;
    struct room* seen = &j->rooms[0];
    int done = make_room(g, seen, len, back ? BACK : SENT);
    if (done) {
        if (!back) memcpy(seen->at, host, len);
        copy(j, back ? r->buffer : seen->buffer, back ? seen->buffer : r->buffer, len);
        done = submit(j) && is_done(j, 1) > 0;
    }
    if (done && back) memcpy(host, seen->at, len);
    end(j);
    return done;
}

/* The arrays the devices hold, each under the key of the bytes it stands for. Two devices may
   hold one array, and hold the same elements: a loop that changes it leaves one (`stay`). */
static struct held {
    struct vyrn_gpu_key key;
    uint32_t len;
    struct gpu* on;
    struct room room;
    /* The job that makes the elements, until someone waited for it, and the one that brings them
       to memory the program sees. */
    struct job *made_by, *comes_by;
}* g_held;
/* How many there are, have room, and have a job that makes them. */
static uint32_t g_held_count, g_held_room, g_made_count;

/* What `on` holds under `key`, or with NULL what any device does; NULL if nothing. */
static struct held* held(struct vyrn_gpu_key key, const struct gpu* on) {
    for (uint32_t i = g_held_count; key.memory && i-- > 0;)
        if (g_held[i].key.memory == key.memory && g_held[i].key.at == key.at && (!on || g_held[i].on == on)) return &g_held[i];
    return NULL;
}

/* Whether a lane of `j` failed a check. */
static int failed(const struct job* j) {
    uint32_t word;
    memcpy(&word, j->rooms[VYRN_SLOTS].at + j->slots - 16, sizeof word);
    return word != 0;
}

/* Says in the slots of `j` which lanes run, and that none failed. */
static void fill_slots(struct job* j, uint32_t from, uint32_t lanes) {
    const uint64_t says[4] = {from, lanes, 0, 0};
    memcpy(j->rooms[VYRN_SLOTS].at + j->slots - sizeof says, says, sizeof says);
}

/* Records the lanes of `j`. */
static void dispatch(struct job* j, uint32_t lanes) {
    struct gpu* g = j->on;
    g->vkCmdBindPipeline(j->run, VK_PIPELINE_BIND_POINT_COMPUTE, j->kernel->pipeline);
    g->vkCmdBindDescriptorSets(j->run, VK_PIPELINE_BIND_POINT_COMPUTE, j->kernel->layout, 0, 1, &j->set, 0, NULL);
    /* A row of groups is as long as every device allows; the kernel counts the rows. */
    const uint32_t each = j->kernel->groups ? 1 : VYRN_GROUP;
    const uint32_t groups = lanes / each + (lanes % each != 0);
    g->vkCmdDispatch(j->run, groups < VYRN_ROW ? groups : VYRN_ROW, (groups + VYRN_ROW - 1) / VYRN_ROW, 1);
}

static uint32_t does(const struct vyrn_gpu_span* span) { return span->role & 15; }

/* The turns of a loop that a device runs, until the program has what they wrote. */
static struct loop {
    struct loop* next;
    struct job* job;
    /* What the table's spans are. Each is at its address in the memory `memory`. */
    struct vyrn_gpu_span spans[VYRN_MOST_SPANS];
    uint32_t count, number, memory;
    /* Where the device changes an array in its own memory, if it does (`struct part`). */
    struct room inner[VYRN_MOST_SPANS];
}* g_loops;

/* Gives the turns of `l` the arrays they change as they were: the program's own have not
   changed. */
static void restore(const struct loop* l) {
    const struct job* j = l->job;
    for (uint32_t b = VYRN_SLOTS + 1; b < l->count; b++) {
        if (does(&l->spans[b]) != VYRN_SPAN_CHANGED) continue;
        if (l->spans[b].role & VYRN_SPAN_STAYS) {
            const struct held* h = held(l->spans[b].key, j->on);
            if (h) copy(l->job, h->room.buffer, l->inner[b].buffer, l->spans[b].len);
            continue;
        }
        memcpy(j->rooms[b].at, l->spans[b].at, l->spans[b].len);
        if (l->inner[b].buffer) copy(l->job, j->rooms[b].buffer, l->inner[b].buffer, l->spans[b].len);
    }
    order(l->job);
}

/* Runs some lanes of `j`, which is done, again: 1 where one fails, 0 where none does, and -1
   where the device could not. */
static int fails_again(struct job* j, uint32_t from, uint32_t lanes) {
    fill_slots(j, from, lanes);
    if (!record(j)) return -1;
    if (j->loop) restore(j->loop);
    dispatch(j, lanes);
    return submit(j) && is_done(j, 1) > 0 ? failed(j) : -1;
}

/* Keeps what the first lane of `j` that fails a check prints, and answers the lane. Any lane may
   have written the text, so fewer and fewer run again, up to one alone. What they read has not
   changed: an array is the job's own, or the program waits to change it, or `restore` undid it. */
static uint32_t name_check(struct job* j) {
    uint32_t from = j->from, lanes = j->lanes;
    int fails = 1;
    while (lanes > 1 && fails >= 0) {
        const uint32_t half = lanes / 2;
        fails = fails_again(j, from, half);
        if (fails) {
            lanes = half;
        } else {
            from += half;
            lanes -= half;
        }
    }
    if (fails < 0 || fails_again(j, from, 1) <= 0) return from;
    uint32_t text;
    int64_t number;
    const uint8_t* at = j->rooms[VYRN_SLOTS].at + j->slots;
    memcpy(&text, at - 16, sizeof text);
    memcpy(&number, at - 8, sizeof number);
    /* A 1 stands where the number goes. */
    const char* says = vyrn_text_of((const uint32_t*)(const void*)j->kernel->code, j->kernel->len / 4, text);
    const char* rest = strchr(says, 1);
    if (rest) because("%.*s%lld%s", (int)(rest - says), says, (long long)number, rest + 1);
    else because("%s", says);
    g_check = 1;
    return from;
}

/* Waits for the job that makes `h`; 0 where it made nothing. */
static int settle(struct held* h) {
    struct job* j = h->made_by;
    if (!j) return 1;
    h->made_by = NULL;
    g_made_count--;
    int made = is_done(j, 1) > 0;
    if (made && failed(j)) {
        name_check(j);
        made = 0;
    }
    end(j);
    /* No one takes an array of another length for this one. */
    if (!made) h->len = UINT32_MAX;
    return made;
}

/* Whether `j` reads the buffer of `r`, and then it releases it at its end. */
static int hands_over(struct job* j, struct room* r) {
    for (uint32_t b = VYRN_RESULTS; j && r->buffer && b < VYRN_MOST_SPANS; b++) {
        if (j->bound[b] != r->buffer || j->rooms[b].buffer) continue;
        j->rooms[b] = *r;
        memset(r, 0, sizeof *r);
        return 1;
    }
    return 0;
}

/* Releases what `r` holds. A job whose lanes may run again to name a check takes over a buffer it
   reads, and releases it at its end. */
static void let_go(struct gpu* g, struct room* r) {
    for (uint32_t i = g_made_count ? g_held_count : 0; i-- > 0;)
        if (hands_over(g_held[i].made_by, r)) return;
    for (struct loop* l = g_loops; l; l = l->next)
        if (hands_over(l->job, r)) return;
    free_room(g, r);
}

/* Ends the job that brings `h` to memory the program sees, if one runs. */
static void end_coming(struct held* h) {
    if (!h->comes_by) return;
    is_done(h->comes_by, 1);
    end(h->comes_by);
    h->comes_by = NULL;
}

static void forget(struct held* h) {
    settle(h);
    end_coming(h);
    /* A frame that is not on the queue yet may draw with it. `drawn` forgets it then. */
    if (h->on->shared.open) {
        h->key = (struct vyrn_gpu_key){0, 0};
        return;
    }
    /* A job that runs may still read the buffer. What takes it next writes it from the same
       queue, after that job. */
    struct held was = *h;
    *h = g_held[--g_held_count];
    let_go(was.on, &was.room);
}

/* Holds `r` under `span`'s key, and takes it; 0 where the host has no memory for the row. */
static int hold(struct gpu* g, const struct vyrn_gpu_span* span, struct room* r, struct job* made_by) {
    if (g_held_count == g_held_room) {
        uint32_t room = g_held_room ? g_held_room * 2 : 16;
        struct held* more = realloc(g_held, room * sizeof *more);
        if (!more) return 0;
        g_held = more;
        g_held_room = room;
    }
    g_held[g_held_count++] = (struct held){span->key, span->len, g, *r, made_by, NULL};
    g_made_count += made_by != NULL;
    memset(r, 0, sizeof *r);
    return 1;
}

/* Whether `VYRN_GPU_LOG` asks for a line per call. */
static int logs(void) {
    const char* log = getenv("VYRN_GPU_LOG");
    return log && !strcmp(log, "1");
}

/* Holds a copy of `span`, which another device holds as `h`, on `g`. The copy goes through this
   program's memory: two devices share none. */
static int cross(struct gpu* g, const struct vyrn_gpu_span* span, struct held* h) {
    struct gpu* from = h->on;
    uint8_t* bytes = malloc(span->len ? span->len : 1);
    struct room kept = {0};
    int crossed = bytes && carry(from, &h->room, bytes, span->len, 1) && make_room(g, &kept, span->len, KEPT) &&
                  carry(g, &kept, bytes, span->len, 0) && hold(g, span, &kept, NULL);
    free(bytes);
    if (kept.buffer) free_room(g, &kept);
    if (logs()) fprintf(stderr, "gpu: %s %s %u bytes from %s\n", g->name, crossed ? "took" : "did not take", span->len, from->name);
    return crossed;
}

/* What one device does of a run. */
struct part {
    struct gpu* on;
    struct kernel* kernel;
    /* The buffers all its jobs share, by binding, and those the kernel gets. */
    struct room rooms[VYRN_MOST_SPANS];
    VkBuffer bound[VYRN_MOST_SPANS];
    VkDeviceSize from_at[VYRN_MOST_SPANS];
    /* Where the device keeps an array of totals, or one of elements it stores in parts, while
       it runs: each store to memory the host sees crosses to the host by itself. */
    struct room inner[VYRN_MOST_SPANS];
    struct job* job;
    /* The lanes of the job, and of all jobs; how long all took, in microseconds. */
    uint32_t from, lanes, done;
    uint64_t took;
    /* The bytes copied to the device and back. */
    uint64_t in, out;
    int bound_all;
    /* Whether only `inner` holds what the lanes made, and `rooms` what was there before. */
    int away;
    /* What the device holds of an array that stays there. The lanes change `inner`, a copy. */
    VkBuffer held[VYRN_MOST_SPANS];
};

/* What a run is. */
struct run {
    const uint8_t* code;
    size_t len;
    struct vyrn_gpu_span* spans;
    uint32_t count, lanes, how;
};

/* Whether nothing but the kernel touches `span` until it ends. A kernel changes only a copy of an
   array, because one that fails a check changes none. */
static int may_lend(const struct run* r, const struct vyrn_gpu_span* span) {
    if (does(span) == VYRN_SPAN_CHANGED || r->how == VYRN_HOW_LATER) return 0;
    return r->how == VYRN_HOW_BACK || !(span->role & VYRN_SPAN_LOOSE);
}

/* Records the copies of the `inner` arrays of `p` to the device, or `back`. */
static void move_inner(struct part* p, struct job* j, const struct run* r, int back) {
    for (uint32_t b = 0; b < r->count; b++) {
        const VkBuffer here = p->held[b] ? p->held[b] : p->rooms[b].buffer, there = p->inner[b].buffer;
        if (there && !(back && p->held[b])) copy(j, back ? there : here, back ? here : there, r->spans[b].len);
    }
}

/* Copies the `inner` arrays of `p` back, after its last job; 0 where the device failed. */
static int fetch_inner(struct part* p, const struct run* r) {
    struct job* j = begin(p->on);
    if (!j) return 0;
    move_inner(p, j, r, 1);
    const int done = submit(j) && is_done(j, 1) > 0;
    end(j);
    return done;
}

/* Gives `p` the arrays each of its jobs reads or changes; 0 where the device could not. */
static int bind(struct part* p, const struct run* r) {
    struct gpu* g = p->on;
    for (uint32_t b = VYRN_SLOTS + 1; b < r->count; b++) {
        const struct vyrn_gpu_span* span = &r->spans[b];
        if (does(span) == VYRN_SPAN_RESULTS) continue;
        const int stays = (span->role & VYRN_SPAN_STAYS) != 0;
        if (does(span) == VYRN_SPAN_READ || stays) {
            struct held* h = held(span->key, g);
            struct held* there = h ? h : held(span->key, NULL);
            if (there) {
                /* An array's length is part of its value, so one of another length is no array held. */
                if (!settle(there) || there->len != span->len) return because("no GPU has an array it reads");
                if (!h && (!cross(g, span, there) || !(h = held(span->key, g)))) return 0;
                p->bound[b] = h->room.buffer;
                if (!stays) continue;
                if (!make_room(g, &p->inner[b], span->len, KEPT)) return 0;
                p->held[b] = h->room.buffer;
                p->bound[b] = p->inner[b].buffer;
                continue;
            }
        }
        if (may_lend(r, span) && lend(g, &p->rooms[b], span->at, span->len)) {
            p->bound[b] = p->rooms[b].buffer;
            p->from_at[b] = p->rooms[b].from;
            continue;
        }
        if (!make_room(g, &p->rooms[b], span->len, does(span) == VYRN_SPAN_READ ? SENT : BACK)) return 0;
        memcpy(p->rooms[b].at, span->at, span->len);
        p->in += span->len;
        p->bound[b] = p->rooms[b].buffer;
        if (span->role >> 4 & 15 || span->role & VYRN_SPAN_PARTS) {
            if (!make_room(g, &p->inner[b], span->len, KEPT)) return 0;
            p->bound[b] = p->inner[b].buffer;
            p->away = 1;
        }
    }
    return 1;
}

/* Starts the lanes of `r` from `from` on, `lanes` of them; 0 where the device could not. */
static int start(struct part* p, const struct run* r, uint32_t from, uint32_t lanes) {
    struct gpu* g = p->on;
    const int first_job = !p->bound_all;
    if (first_job && !bind(p, r)) return 0;
    p->bound_all = 1;
    struct job* j = begin(g);
    if (!j) return 0;
    const struct vyrn_gpu_span* slots = &r->spans[VYRN_SLOTS];
    /* The bytes of the results, if there are any. */
    const uint32_t made = r->count > VYRN_RESULTS ? r->spans[VYRN_RESULTS].len / r->lanes * lanes : 0;
    int ready = make_room(g, &j->rooms[VYRN_SLOTS], slots->len, BACK);
    if (ready) {
        memcpy(j->rooms[VYRN_SLOTS].at, slots->at, slots->len);
        j->slots = slots->len;
        fill_slots(j, from, lanes);
        p->in += slots->len;
        p->bound[VYRN_SLOTS] = j->rooms[VYRN_SLOTS].buffer;
    }
    if (ready && r->count > VYRN_RESULTS && does(&r->spans[VYRN_RESULTS]) == VYRN_SPAN_RESULTS) {
        struct room* results = &j->rooms[VYRN_RESULTS];
        const struct vyrn_gpu_span* to = &r->spans[VYRN_RESULTS];
        /* A kernel that stores an element in parts is faster in the device's own memory. */
        const int lent = r->how != VYRN_HOW_KEEP && lanes == r->lanes && !(to->role & VYRN_SPAN_PARTS) && may_lend(r, to) && lend(g, results, to->at, made);
        ready = lent || make_room(g, results, made, r->how == VYRN_HOW_KEEP ? KEPT : BACK);
        p->from_at[VYRN_RESULTS] = results->from;
        if (ready && r->how != VYRN_HOW_KEEP && r->spans[VYRN_RESULTS].role & VYRN_SPAN_PARTS) {
            ready = make_room(g, &j->made, made, KEPT);
            results = &j->made;
        }
        p->bound[VYRN_RESULTS] = results->buffer;
    }
    j->kernel = p->kernel;
    j->from = from;
    j->lanes = lanes;
    if (ready) {
        VkDescriptorSetAllocateInfo info = {0};
        info.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO;
        info.descriptorPool = j->sets;
        info.descriptorSetCount = 1;
        info.pSetLayouts = &p->kernel->set;
        ready = (g->vkResetDescriptorPool(g->device, j->sets, 0) == VK_SUCCESS &&
                 g->vkAllocateDescriptorSets(g->device, &info, &j->set) == VK_SUCCESS) || is_full(g);
    }
    if (!ready) {
        end(j);
        return 0;
    }
    VkDescriptorBufferInfo whole[VYRN_MOST_SPANS];
    VkWriteDescriptorSet writes[VYRN_MOST_SPANS];
    memset(writes, 0, sizeof writes);
    for (uint32_t b = 0; b < r->count; b++) {
        whole[b].buffer = p->bound[b];
        whole[b].offset = p->from_at[b];
        whole[b].range = VK_WHOLE_SIZE;
        writes[b].sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;
        writes[b].dstSet = j->set;
        writes[b].dstBinding = b;
        writes[b].descriptorCount = 1;
        writes[b].descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
        writes[b].pBufferInfo = &whole[b];
    }
    g->vkUpdateDescriptorSets(g->device, r->count, writes, 0, NULL);
    memcpy(j->bound, p->bound, sizeof j->bound);
    if (first_job) {
        move_inner(p, j, r, 0);
        order(j);
    }
    dispatch(j, lanes);
    const int last = lanes == r->lanes;
    if (last || j->made.size) order(j);
    if (last) move_inner(p, j, r, 1);
    if (j->made.size) copy(j, j->made.buffer, j->rooms[VYRN_RESULTS].buffer, made);
    if (!submit(j)) {
        end(j);
        return 0;
    }
    if (last) p->away = 0;
    p->job = j;
    p->from = from;
    p->lanes = lanes;
    return 1;
}

/* How many of the `left` lanes `p`, one of `of` parts, starts with now. A part alone takes all.
   Otherwise it first takes a few, to find out how fast it is, and then half of its share of
   the lanes left, so that all end at about the same time. */
static uint32_t share(const struct part* p, const struct part* parts, uint32_t of, uint32_t lanes, uint32_t left) {
    if (of == 1) return left;
    double all = 0;
    for (uint32_t i = 0; i < of; i++)
        if (parts[i].done) all += (double)parts[i].done / (double)(parts[i].took + 1);
    double take = (double)lanes / (32.0 * of);
    if (p->done) {
        const double speed = (double)p->done / (double)(p->took + 1);
        /* A job too short costs more to start than to run. */
        const double least = speed * 200;
        take = left * (speed / all) / 2;
        if (take < least) take = least;
    }
    if (take >= left) return left;
    const uint32_t groups = (uint32_t)take / VYRN_GROUP + 1;
    return groups < left / VYRN_GROUP ? groups * VYRN_GROUP : left;
}

/* Gives each element of `span` what the lanes of the `of` devices made of it. A device changed
   its own copy of the whole array, and only the elements of its lanes. */
static void merge(const struct vyrn_gpu_span* span, uint32_t b, struct part* parts, uint32_t of) {
    const uint8_t* made[VYRN_MOST_DEVICES];
    uint32_t n = 0;
    for (uint32_t i = 0; i < of; i++) {
        if (!parts[i].done) continue;
        made[n++] = parts[i].rooms[b].at;
        parts[i].out += span->len;
    }
    if (n == 1) {
        memcpy(span->at, made[0], span->len);
        return;
    }
    const uint32_t join = span->role >> 4 & 15, bytes = join == VYRN_JOIN_PLUS ? span->role >> 8 & 255 : 1;
    const uint32_t step = join == VYRN_JOIN_PLUS ? bytes : 8;
    for (uint64_t at = 0; at < span->len; at += step) {
        const size_t size = span->len - at < step ? span->len - at : step;
        uint64_t was = 0, is;
        memcpy(&was, span->at + at, size);
        is = was;
        for (uint32_t k = 0; k < n; k++) {
            uint64_t one = 0;
            memcpy(&one, made[k] + at, size);
            switch (join) {
            case VYRN_JOIN_PLUS: is += one - was; break;
            case VYRN_JOIN_AND: is &= one; break;
            case VYRN_JOIN_OR: is |= one; break;
            /* The bits a device changed: no two changed one element. */
            default: is ^= one ^ was;
            }
        }
        memcpy(span->at + at, &is, size);
    }
}

/* Takes in what the job of `p` made; 0 where a lane failed or the device was lost. */
static int take_in(struct part* p, struct job* j, const struct run* r, uint32_t from, uint32_t lanes) {
    const struct vyrn_gpu_span* slots = &r->spans[VYRN_SLOTS];
    p->out += slots->len;
    int good = !failed(j);
    if (!good) memcpy(slots->at + slots->len - 16, j->rooms[VYRN_SLOTS].at + slots->len - 16, 8);
    if (good && r->count > VYRN_RESULTS && does(&r->spans[VYRN_RESULTS]) == VYRN_SPAN_RESULTS) {
        const struct vyrn_gpu_span* results = &r->spans[VYRN_RESULTS];
        const uint32_t size = results->len / r->lanes;
        if (j->rooms[VYRN_RESULTS].use != LENT) {
            memcpy(results->at + (size_t)from * size, j->rooms[VYRN_RESULTS].at, (size_t)lanes * size);
            p->out += (uint64_t)lanes * size;
        }
    }
    return good;
}

/* Whether `r` runs the turns of a loop, which give no results. */
static int is_loop(const struct run* r) { return r->count <= VYRN_RESULTS || does(&r->spans[VYRN_RESULTS]) != VYRN_SPAN_RESULTS; }

/* Keeps the loop whose turns `j` runs until the program asks for what they wrote. */
static int keep_turns(struct part* p, struct job* j, const struct run* r) {
    static uint32_t numbers;
    struct loop* l = calloc(1, sizeof *l);
    if (!l) {
        is_done(j, 1);
        end(j);
        return because("the program has no memory left");
    }
    memcpy(l->spans, r->spans, r->count * sizeof *l->spans);
    l->count = r->count;
    l->memory = (uint32_t)r->spans[0].key.memory;
    /* 0 is no loop, and the program reads the number as an Int32. */
    numbers = numbers % INT32_MAX + 1;
    l->number = numbers;
    memcpy(l->inner, p->inner, sizeof l->inner);
    memset(p->inner, 0, sizeof p->inner);
    l->job = j;
    j->loop = l;
    l->next = g_loops;
    g_loops = l;
    return 1;
}

static int answer(int64_t* work, int32_t words, const char* text);

/* Copies the `len` bytes of `from` to `to`, two buffers of `g`, and waits for it. */
static int move(struct gpu* g, const struct room* from, const struct room* to, uint32_t len) {
    /* A job that reads `to` may have to run again to name a check. */
    for (uint32_t i = g_held_count; i-- > 0;)
        for (uint32_t b = 0; g_held[i].made_by && b < VYRN_MOST_SPANS; b++)
            if (g_held[i].made_by->bound[b] == to->buffer) {
                settle(&g_held[i]);
                break;
            }
    struct job* j = begin(g);
    if (!j) return 0;
    copy(j, from->buffer, to->buffer, len);
    const int done = submit(j) && is_done(j, 1) > 0;
    end(j);
    return done;
}

/* Gives another API a handle of the memory that holds `span`, which a device keeps. The array moves
   once to memory that can be given, and stays there. */
static int give(int64_t* work, int32_t words, const struct vyrn_gpu_span* span) {
    struct held* h = held(span->key, NULL);
    if (words < VYRN_GIVEN_WORDS) return 0;
    if (!h || !settle(h) || h->len != span->len) return because("no GPU holds the array");
    struct gpu* g = h->on;
    if (!g->gives) return because("%s gives no other API its memory", g->name);
    if (h->room.use != GIVEN) {
        struct room made = {0};
        if (!make_room(g, &made, span->len, GIVEN) || !move(g, &h->room, &made, span->len)) {
            free_room(g, &made);
            return 0;
        }
        end_coming(h);
        struct room was = h->room;
        h->room = made;
        let_go(g, &was);
    }
    VkMemoryRequirements needs;
    g->vkGetBufferMemoryRequirements(g->device, h->room.buffer, &needs);
    const struct given_asked asked = {(VkStructureType)GIVEN_ASKED, NULL, h->room.memory, GIVEN_HANDLE};
#ifdef _WIN32
    void* handle = NULL;
#else
    int handle = -1;
#endif
    if (g->gives(g->device, &asked, &handle) != VK_SUCCESS) return because("%s did not give its memory", g->name);
    answer(work, words, g->id);
    work[VYRN_GIVEN_GOOD] = 1;
    work[VYRN_GIVEN_HANDLE] = (int64_t)(intptr_t)handle;
    work[VYRN_GIVEN_BYTES] = (int64_t)needs.size;
    return 1;
}

/* Lets the device of `l` hold what its turns made of `span`, for `made`, and no other device what
   the array was. */
static void stay(struct gpu* on, const struct vyrn_gpu_span* span, struct room* made) {
    for (uint32_t i = g_held_count; i-- > 0;)
        if (g_held[i].key.memory == span->key.memory && g_held[i].key.at == span->key.at && g_held[i].on != on) forget(&g_held[i]);
    struct held* h = held(span->key, on);
    if (!h) return;
    end_coming(h);
    /* Another API reads this memory, so the elements move and not the array. */
    if (h->room.use == GIVEN) {
        if (!move(on, made, &h->room, span->len)) forget(h);
        return;
    }
    struct room was = h->room;
    h->room = *made;
    memset(made, 0, sizeof *made);
    /* A frame that is not on the queue yet may draw with it (`forget`). */
    const struct vyrn_gpu_span none = {NULL, span->len, 0, {0, 0}};
    if (!on->shared.open || !hold(on, &none, &was, NULL)) let_go(on, &was);
}

/* Ends the loop at `at`, whose job is done. */
static void end_turns(struct loop** at) {
    struct loop* l = *at;
    *at = l->next;
    for (uint32_t b = 0; b < l->count; b++)
        if (l->inner[b].buffer) free_room(l->job->on, &l->inner[b]);
    end(l->job);
    free(l);
}

/* Runs `r` on the devices of `parts`, `of` of them, and writes the results back, or holds them;
   0 where no device could or a lane failed a check, and then no array the program sees has
   changed. Such a lane leaves the last slot but one set, and what the check of the first one
   prints is kept, unless the kernel changes arrays in place. */
static int run(struct part* parts, uint32_t of, const struct run* r) {
    uint32_t next = 0, busy = 0, first = UINT32_MAX;
    int good = 1;
    for (;;) {
        for (uint32_t i = 0; i < of && good && next < r->lanes; i++) {
            struct part* p = &parts[i];
            if (p->job || !p->on) continue;
            const uint32_t lanes = share(p, parts, of, r->lanes, r->lanes - next);
            if (start(p, r, next, lanes)) {
                next += lanes;
                busy++;
            } else if (p->done) {
                good = 0;
            } else {
                p->on = NULL;
            }
        }
        if (!busy) break;
        if (r->how != VYRN_HOW_BACK && of == 1) {
            struct job* j = parts[0].job;
            /* The buffers of the arrays it reads are its own from here on. */
            for (uint32_t b = VYRN_RESULTS; b < r->count; b++) {
                if (!parts[0].rooms[b].buffer) continue;
                j->rooms[b] = parts[0].rooms[b];
                memset(&parts[0].rooms[b], 0, sizeof parts[0].rooms[b]);
            }
            if (is_loop(r)) return keep_turns(&parts[0], j, r);
            if (hold(parts[0].on, &r->spans[VYRN_RESULTS], &j->rooms[VYRN_RESULTS], j)) return 1;
            is_done(j, 1);
            end(j);
            return 0;
        }
        struct part* p = NULL;
        int is = 0;
        for (uint64_t since = now(); !p;) {
            for (uint32_t i = 0; i < of && !p; i++)
                if (parts[i].job && (is = is_done(parts[i].job, busy == 1))) p = &parts[i];
            /* A short job ends before a sleep would. */
            if (!p && now() - since > 200) rest();
        }
        struct job* j = p->job;
        const uint32_t from = p->from, lanes = p->lanes;
        p->job = NULL;
        busy--;
        p->took += now() - j->began;
        if (is < 0) {
            good = 0;
        } else {
            p->done += lanes;
            /* The device goes on while this copies. */
            if (of > 1 && good && next < r->lanes && !failed(j)) {
                const uint32_t more = share(p, parts, of, r->lanes, r->lanes - next);
                if (start(p, r, next, more)) {
                    next += more;
                    busy++;
                }
            }
            good = take_in(p, j, r, from, lanes) && good;
            /* Every lane before one that runs was given to a device, so the least is the first. */
            if (from < first && failed(j) && r->count > VYRN_RESULTS && does(&r->spans[VYRN_RESULTS]) == VYRN_SPAN_RESULTS) first = name_check(j);
        }
        end(j);
    }
    if (next < r->lanes) good = 0;
    for (uint32_t i = 0; good && i < of; i++)
        if (parts[i].done && parts[i].away) good = fetch_inner(&parts[i], r);
    for (uint32_t b = VYRN_SLOTS + 1; good && b < r->count; b++)
        if (does(&r->spans[b]) == VYRN_SPAN_CHANGED) merge(&r->spans[b], b, parts, of);
    return good;
}

const char* vyrn_gpu_device(uint32_t device, struct vyrn_gpu_floats floats[2]) {
    find();
    if (device >= g_gpu_count) return NULL;
    memcpy(floats, g_gpus[device].floats, sizeof g_gpus[device].floats);
    return g_gpus[device].name;
}

static int bring_home(const struct vyrn_gpu_span* span) {
    struct held* h = held(span->key, NULL);
    int back = h && settle(h) && h->len == span->len;
    struct job* comes = h ? h->comes_by : NULL;
    if (comes) {
        h->comes_by = NULL;
        back = back && is_done(comes, 1) > 0;
        if (back) memcpy(span->at, comes->rooms[0].at, span->len);
        end(comes);
    } else if (back && h->room.use != LENT) {
        if (h->room.at) memcpy(span->at, h->room.at, span->len);
        else back = carry(h->on, &h->room, span->at, span->len, 1);
    }
    if (logs()) fprintf(stderr, "gpu: %s %s %u bytes back\n", h ? h->on->name : "no device", back ? "gave" : "did not give", span->len);
    return back;
}

static void drop(struct vyrn_gpu_key from, uint64_t end) {
    for (uint32_t i = g_held_count; i-- > 0;) {
        const struct vyrn_gpu_key key = g_held[i].key;
        if (key.memory == from.memory && key.at >= from.at && key.at < end) forget(&g_held[i]);
    }
}

/* Whether a part of the devices of `mask` runs the kernel, and how much each did of it. */
static int run_kernel(uint32_t mask, const struct run* r) {
    struct part parts[VYRN_MOST_DEVICES];
    uint32_t of = 0;
    memset(parts, 0, sizeof parts);
    find();
    if (!r->lanes) return 1;
    because("there is no GPU");
    for (uint32_t i = 0; i < g_gpu_count; i++) {
        struct gpu* g = &g_gpus[i];
        if (!(mask >> i & 1) || !open_device(g)) continue;
        if (r->count > g->of.limits.maxPerStageDescriptorStorageBuffers) {
            because("it uses %u buffers, and %s allows %u", r->count, g->name, g->of.limits.maxPerStageDescriptorStorageBuffers);
            continue;
        }
        struct kernel* k = kernel(g, r->code, r->len, r->count);
        if (!k) continue;
        parts[of].on = g;
        parts[of++].kernel = k;
    }
    struct gpu* on[VYRN_MOST_DEVICES];
    for (uint32_t i = 0; i < of; i++) on[i] = parts[i].on;
    int later = r->how != VYRN_HOW_BACK;
    /* Only a device by itself holds what it makes. */
    const int alone = of == 1 || is_loop(r);
    int ready = of > 0;
    for (uint32_t b = VYRN_SLOTS + 1; ready && is_loop(r) && b < r->count; b++) {
        struct vyrn_gpu_span* span = &r->spans[b];
        if (does(span) != VYRN_SPAN_CHANGED || !held(span->key, NULL)) continue;
        /* Several devices each change a part, and the program's memory joins them. */
        span->role |= later && of == 1 ? VYRN_SPAN_STAYS : VYRN_SPAN_HERE;
        if (span->role & VYRN_SPAN_HERE && !bring_home(span)) ready = because("no GPU has an array it changes");
    }
    int ran = ready && (alone || !r->how) && run(parts, of, r);
    if (!ran || of > 1) later = 0;
    /* A device that found a failed check ran the kernel; the caller looks at the slot. */
    uint64_t check = 0;
    if (of) memcpy(&check, r->spans[VYRN_SLOTS].at + r->spans[VYRN_SLOTS].len - 16, sizeof check);
    for (uint32_t b = 0; b < r->count; b++) {
        if (!ran || check) r->spans[b].role &= ~(VYRN_SPAN_STAYS | VYRN_SPAN_HERE);
        if (r->spans[b].role & VYRN_SPAN_HERE) drop(r->spans[b].key, r->spans[b].key.at + 1);
    }
    if (check) ran = 1;
    for (uint32_t i = 0; i < of; i++)
        for (uint32_t b = 0; b < r->count; b++) {
            if (parts[i].rooms[b].buffer) free_room(on[i], &parts[i].rooms[b]);
            if (parts[i].inner[b].buffer) free_room(on[i], &parts[i].inner[b]);
        }
    if (!logs()) return ran;
    if (!of) fprintf(stderr, "gpu: no device did not run %u lanes, copied 0 bytes in and 0 out\n", r->lanes);
    for (uint32_t i = 0; i < of; i++)
        if (!ran || parts[i].done || later) fprintf(stderr, "gpu: %s %s %u lanes, copied %llu bytes in and %llu out\n", on[i]->name, !ran ? "did not run" : later ? "started" : "ran",
                                                    ran && !later ? parts[i].done : r->lanes, (unsigned long long)parts[i].in, (unsigned long long)parts[i].out);
    return ran;
}

/* Holds a copy of `span` on each device of `mask`; 0 where one could not. */
static int send(uint32_t mask, const struct vyrn_gpu_span* span) {
    int all = 1;
    find();
    for (uint32_t i = 0; i < g_gpu_count; i++) {
        struct gpu* g = &g_gpus[i];
        if (!(mask >> i & 1)) continue;
        struct room kept = {0};
        int sent = open_device(g) && make_room(g, &kept, span->len, KEPT) && carry(g, &kept, span->at, span->len, 0) && hold(g, span, &kept, NULL);
        if (kept.buffer) free_room(g, &kept);
        if (logs()) fprintf(stderr, "gpu: %s %s %u bytes\n", g->name, sent ? "took" : "did not take", span->len);
        all &= sent;
    }
    return all;
}

/* Answers a table that asks for `text`; NULL if there is none. */
static int answer(int64_t* work, int32_t words, const char* text) {
    if (words < VYRN_TEXT_END) return 0;
    work[VYRN_TEXT_KNOWN] = text ? 1 + (text == g_why && g_check) : 0;
    const size_t len = text ? strlen(text) : 0;
    work[VYRN_TEXT_LENGTH] = len < VYRN_TEXT_BYTES ? (int64_t)len : VYRN_TEXT_BYTES;
    if (len) memcpy(&work[VYRN_TEXT_AT], text, (size_t)work[VYRN_TEXT_LENGTH]);
    return 1;
}

/* The number of the largest heap `g` calls its own; the count of heaps if it has none. */
static uint32_t own_heap(const struct gpu* g) {
    uint32_t best = g->memory.memoryHeapCount;
    for (uint32_t i = 0; i < g->memory.memoryHeapCount; i++)
        if (g->memory.memoryHeaps[i].flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT && (best == g->memory.memoryHeapCount || g->memory.memoryHeaps[i].size > g->memory.memoryHeaps[best].size)) best = i;
    return best;
}

/* What the program may still take of heap `heap`; -1 if the driver does not say. */
static int64_t free_bytes(const struct gpu* g, uint32_t heap) {
    if (heap == g->memory.memoryHeapCount || !offers(g->physical, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME)) return -1;
    VkPhysicalDeviceMemoryBudgetPropertiesEXT budget = {0};
    budget.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT;
    VkPhysicalDeviceMemoryProperties2 memory = {0};
    memory.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2;
    memory.pNext = &budget;
    vkGetPhysicalDeviceMemoryProperties2(g->physical, &memory);
    const VkDeviceSize all = budget.heapBudget[heap], used = budget.heapUsage[heap];
    return all > used ? (int64_t)(all - used) : 0;
}

static int tell_device(int64_t* work, int32_t words) {
    const uint64_t i = (uint64_t)work[VYRN_WORK_DEVICE];
    find();
    if (words < VYRN_TELL_WORDS) return 0;
    if (i >= g_gpu_count) return answer(work, words, NULL);
    const struct gpu* g = &g_gpus[i];
    const int64_t which = work[VYRN_TEXT_WHICH];
    const uint32_t heap = own_heap(g);
    work[VYRN_TELL_KIND] = g->of.deviceType;
    work[VYRN_TELL_MAKER] = (int64_t)g->of.vendorID;
    work[VYRN_TELL_LARGEST] = (int64_t)g->largest;
    work[VYRN_TELL_MEMORY] = heap < g->memory.memoryHeapCount ? (int64_t)g->memory.memoryHeaps[heap].size : 0;
    work[VYRN_TELL_FREE] = free_bytes(g, heap);
    return answer(work, words, which == VYRN_TEXT_DRIVER ? g->driver : which == VYRN_TEXT_ID ? g->id : g->name);
}

/* The buffer in which `gpu` holds the `len` bytes at `at` of the memory numbered `memory`, after the job that makes them; 0 where no
   device holds them, and `VYRN_KEPT_LOST` where they are gone. */
static uint64_t kept_shared(void* gpu, uint64_t memory, uint64_t at, uint32_t len) {
    struct gpu* g = gpu;
    const struct vyrn_gpu_key key = {memory, at};
    const struct vyrn_gpu_span span = {NULL, len, 0, key};
    struct held* h = held(key, g);
    struct held* there = h ? h : held(key, NULL);
    if (!there) return 0;
    if (!settle(there) || there->len != len) return VYRN_KEPT_LOST;
    if (!h && (!cross(g, &span, there) || !(h = held(key, g)))) return VYRN_KEPT_LOST;
    return (uint64_t)h->room.buffer;
}

/* Releases the arrays of `gpu` that a program let go of while a frame was open. */
static void drawn_shared(void* gpu) {
    for (uint32_t i = g_held_count; i-- > 0;)
        if (!g_held[i].key.memory && g_held[i].on == gpu) forget(&g_held[i]);
}

static int pick_shared(const void* gpu, const uint8_t** code, size_t* len) { return pick_form(gpu, code, len); }

/* What `hostForeign` calls. The jobs of a device that is lost are done. */
static void wait_shared(void* gpu, uint64_t number) { wait_for(gpu, number, UINT64_MAX); }

/* Whether `j` still runs after a wait as short as what a thread of the host costs. */
static int is_slow(const struct job* j) { return wait_for(j->on, j->number, 100000) == VK_TIMEOUT; }

/* Copies the `len` bytes from `from` on of the kept buffer of `h` to `at`. */
static int fetch_part(const struct held* h, uint8_t* at, uint32_t from, uint32_t len) {
    if (h->room.use == LENT) return 1;
    if (h->room.at) {
        memcpy(at, h->room.at + from, len);
        return 1;
    }
    struct job* j = begin(h->on);
    if (!j) return 0;
    const uint32_t skip = from & 3, size = (skip + len + 3) & ~3u;
    const VkBufferCopy part = {from - skip, 0, size};
    int done = make_room(h->on, &j->rooms[0], size, BACK);
    if (done) {
        h->on->vkCmdCopyBuffer(j->run, h->room.buffer, j->rooms[0].buffer, 1, &part);
        done = submit(j) && is_done(j, 1) > 0;
    }
    if (done) memcpy(at, j->rooms[0].at + skip, len);
    end(j);
    return done;
}

/* Goes one step towards having one element of `span` in the program's memory. The copy waits for
   what the device was given before, so the program first waits for that, once. */
static int next_element(int64_t* work, int32_t words, const struct vyrn_gpu_span* span) {
    struct held* h = held(span->key, NULL);
    const uint32_t count = (uint32_t)work[VYRN_WORK_LANES], i = (uint32_t)work[VYRN_WORK_CODE];
    if (!h || words < VYRN_NEXT_WORDS || (uint64_t)work[VYRN_WORK_CODE] >= count) return 0;
    struct gpu* g = h->on;
    const int ahead = !h->room.at && (h->made_by || g->running) && !work[VYRN_WORK_HOW];
    const uint64_t number = h->made_by ? h->made_by->number : g->submitted;
    if ((h->made_by || ahead) && wait_for(g, ahead ? g->submitted : number, 100000) == VK_TIMEOUT) {
        const uint64_t says[3] = {(uintptr_t)wait_shared, (uintptr_t)g, ahead ? g->submitted : number};
        work[VYRN_NEXT_GOOD] = 1;
        memcpy(&work[VYRN_NEXT_WAIT], says, sizeof says);
        return 1;
    }
    const uint32_t size = span->len / count;
    if (!settle(h) || h->len != span->len || !fetch_part(h, span->at + i * size, i * size, size)) return 0;
    if (logs()) fprintf(stderr, "gpu: %s gave %u bytes back\n", g->name, size);
    work[VYRN_NEXT_GOOD] = 1;
    return 1;
}

/* Goes one step towards having `span` on its device, or with `back` in the program's memory, and
   answers what the next step waits for. */
static int next_step(int64_t* work, int32_t words, const struct vyrn_gpu_span* span, int back) {
    struct held* h = held(span->key, NULL);
    if (!h || words < VYRN_NEXT_WORDS) return 0;
    struct job* j = h->made_by;
    if (!j || !is_slow(j)) {
        if (!settle(h) || h->len != span->len) return 0;
        /* The buffer of what a kernel keeps is the device's alone. */
        if (back && !h->room.at && !h->comes_by && (j = begin(h->on))) {
            if (make_room(h->on, &j->rooms[0], span->len, BACK)) copy(j, h->room.buffer, j->rooms[0].buffer, span->len);
            if (j->rooms[0].size && submit(j)) h->comes_by = j;
            else end(j);
        }
        j = back ? h->comes_by : NULL;
        if (j && !is_slow(j)) j = NULL;
    }
    const uint64_t says[3] = {(uintptr_t)wait_shared, (uintptr_t)h->on, j ? j->number : 0};
    work[VYRN_NEXT_GOOD] = 1;
    if (j) memcpy(&work[VYRN_NEXT_WAIT], says, sizeof says);
    return 1;
}

/* Goes one step towards having what the turns of a loop wrote in `memory`, or ends them. */
static int land(int64_t* work, int32_t words, uint8_t* memory, uint32_t number) {
    const uint32_t which = (uint32_t)work[VYRN_WORK_HOW];
    struct loop** at = &g_loops;
    while (*at && ((*at)->memory != number || (which && (*at)->number != which))) at = &(*at)->next;
    struct loop* l = *at;
    if (!l || words < VYRN_NEXT_WORDS) return 0;
    struct job* j = l->job;
    if (work[VYRN_WORK_ASKED] == VYRN_ASKED_LEAVE) {
        is_done(j, 1);
        end_turns(at);
        return 1;
    }
    work[VYRN_WORK_HOW] = l->number;
    if (is_slow(j)) {
        const uint64_t says[3] = {(uintptr_t)wait_shared, (uintptr_t)j->on, j->number};
        work[VYRN_NEXT_GOOD] = VYRN_TURNS_RUN;
        memcpy(&work[VYRN_NEXT_WAIT], says, sizeof says);
        return 1;
    }
    /* The program's memory may have moved as it grew. */
    for (uint32_t b = 0; b < l->count; b++) l->spans[b].at = memory + l->spans[b].key.at;
    int good = is_done(j, 1) > 0;
    if (good && failed(j)) {
        name_check(j);
        good = 0;
    }
    for (uint32_t b = VYRN_SLOTS + 1; good && b < l->count; b++)
        if (l->spans[b].role & VYRN_SPAN_STAYS) stay(j->on, &l->spans[b], &l->inner[b]);
        else if (does(&l->spans[b]) == VYRN_SPAN_CHANGED) memcpy(l->spans[b].at, j->rooms[b].at, l->spans[b].len);
    end_turns(at);
    work[VYRN_NEXT_GOOD] = good ? VYRN_TURNS_DONE : VYRN_TURNS_FAILED;
    return 1;
}

static int share_device(int64_t* work, int32_t words) {
    const uint64_t i = (uint64_t)work[VYRN_WORK_DEVICE];
    find();
    if (words < VYRN_TEXT_END || i >= g_gpu_count || !open_device(&g_gpus[i])) return 0;
    g_gpus[i].shared.gpu = &g_gpus[i];
    g_gpus[i].shared.pick = pick_shared;
    g_gpus[i].shared.kept = kept_shared;
    g_gpus[i].shared.drawn = drawn_shared;
    work[VYRN_TEXT_AT] = (int64_t)(intptr_t)&g_gpus[i].shared;
    return 1;
}

int32_t vyrn_gpu_work(const int64_t* table, int32_t words) {
    /* A table that asks for an answer is the program's to change. */
    int64_t* work = (int64_t*)(uintptr_t)table;
    if (words <= VYRN_WORK_DEVICE) return 0;
    if (work[VYRN_WORK_ASKED] == VYRN_ASKED_TELL) return tell_device(work, words);
    if (work[VYRN_WORK_ASKED] == VYRN_ASKED_NAMED) return answer(work, words, getenv("VYRN_GPU"));
    if (work[VYRN_WORK_ASKED] == VYRN_ASKED_SHARED) return share_device(work, words);
    if (work[VYRN_WORK_ASKED] == VYRN_ASKED_WHY) return answer(work, words, g_why);
    if (words < VYRN_WORK_SPANS + 3) return 0;
    uint8_t* memory = (uint8_t*)work - (size_t)work[VYRN_WORK_AT];
    /* An array is held by its address, so each memory needs a number of its own. */
    static uint32_t numbers;
    uint32_t number;
    memcpy(&number, memory + (size_t)work[VYRN_WORK_NUMBER], sizeof number);
    if (!number) {
        number = ++numbers;
        memcpy(memory + (size_t)work[VYRN_WORK_NUMBER], &number, sizeof number);
    }
    const uint32_t count = work[VYRN_WORK_ASKED] >= VYRN_ASKED_NEXT ? 1 : ((uint32_t)words - VYRN_WORK_SPANS) / 3;
    if (count > VYRN_MOST_SPANS) return 0;
    struct vyrn_gpu_span spans[VYRN_MOST_SPANS];
    for (uint32_t k = 0; k < count; k++) {
        const uint64_t* of = (const uint64_t*)&work[VYRN_WORK_SPANS + 3 * k];
        /* The second word of this one is where the addresses to forget end. */
        if (work[VYRN_WORK_ASKED] == VYRN_ASKED_DROP) {
            drop((struct vyrn_gpu_key){number, of[0]}, of[1]);
            return 1;
        }
        /* No buffer of a device holds more. */
        if (of[1] > UINT32_MAX) return 0;
        spans[k] = (struct vyrn_gpu_span){memory + of[0], (uint32_t)of[1], (uint32_t)of[2], {number, of[0]}};
    }
    if ((uint64_t)work[VYRN_WORK_LANES] > UINT32_MAX) return 0;
    const uint32_t mask = (uint32_t)work[VYRN_WORK_DEVICE];
    switch (work[VYRN_WORK_ASKED]) {
    case VYRN_ASKED_RUN: {
        const uint32_t how = (uint32_t)work[VYRN_WORK_HOW];
        const struct run r = {memory + (size_t)work[VYRN_WORK_CODE], (uint32_t)work[VYRN_WORK_SIZE], spans, count, (uint32_t)work[VYRN_WORK_LANES], how == VYRN_HOW_TRY ? VYRN_HOW_BACK : how};
        const int ran = run_kernel(mask, &r);
        for (uint32_t k = 0; k < count; k++) work[VYRN_WORK_SPANS + 3 * k + 2] = spans[k].role;
        return ran;
    }
    case VYRN_ASKED_SEND: return send(mask, &spans[0]);
    case VYRN_ASKED_GIVE: return give(work, words, &spans[0]);
    case VYRN_ASKED_HOME: return bring_home(&spans[0]);
    case VYRN_ASKED_LAND:
    case VYRN_ASKED_LEAVE: return land(work, words, memory, number);
    case VYRN_ASKED_NEXT:
        if (work[VYRN_WORK_LANES]) return next_element(work, words, &spans[0]);
        return next_step(work, words, &spans[0], work[VYRN_WORK_HOW] != VYRN_HOW_KEEP);
    default: return 0;
    }
}
