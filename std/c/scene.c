/* Draws with shaders: the C of `std/scene`. The device and its queue are those of `gpu.c`, so a
   draw and a kernel share one. The module's side of the contract is `std/spirv`. Each failure is
   an answer of 0 or -1 with a reason in `g_why`. */
#include "scene.h"
#include "gpu.h"
#include "gpu_vk.h"
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <time.h>
#endif

#define INSTANCE_FUNCTIONS \
    X(vkGetDeviceProcAddr) X(vkGetPhysicalDeviceMemoryProperties) X(vkGetPhysicalDeviceProperties) \
    X(vkGetPhysicalDeviceFormatProperties)
/* These are NULL where the instance shows no window. */
#define SURFACE_FUNCTIONS \
    X(vkGetPhysicalDeviceSurfaceSupportKHR) X(vkGetPhysicalDeviceSurfaceCapabilitiesKHR) \
    X(vkGetPhysicalDeviceSurfaceFormatsKHR) X(vkGetPhysicalDeviceSurfacePresentModesKHR) X(vkDestroySurfaceKHR)
#define DEVICE_FUNCTIONS \
    X(vkCreateBuffer) X(vkDestroyBuffer) X(vkGetBufferMemoryRequirements) X(vkAllocateMemory) X(vkFreeMemory) \
    X(vkBindBufferMemory) X(vkMapMemory) X(vkCreateImage) X(vkDestroyImage) X(vkGetImageMemoryRequirements) \
    X(vkBindImageMemory) X(vkCreateImageView) X(vkDestroyImageView) X(vkCreateSampler) X(vkDestroySampler) \
    X(vkCreateDescriptorSetLayout) X(vkDestroyDescriptorSetLayout) X(vkCreatePipelineLayout) X(vkDestroyPipelineLayout) \
    X(vkCreateDescriptorPool) X(vkDestroyDescriptorPool) X(vkResetDescriptorPool) X(vkAllocateDescriptorSets) \
    X(vkUpdateDescriptorSets) X(vkCreateShaderModule) X(vkDestroyShaderModule) X(vkCreateGraphicsPipelines) \
    X(vkDestroyPipeline) X(vkCreateCommandPool) X(vkDestroyCommandPool) X(vkResetCommandPool) \
    X(vkAllocateCommandBuffers) X(vkBeginCommandBuffer) X(vkEndCommandBuffer) X(vkCreateFence) X(vkDestroyFence) \
    X(vkResetFences) X(vkWaitForFences) X(vkCreateSemaphore) X(vkDestroySemaphore) X(vkQueueSubmit) X(vkDeviceWaitIdle) \
    X(vkCmdBeginRenderingKHR) X(vkCmdEndRenderingKHR) X(vkCmdSetViewport) X(vkCmdSetScissor) X(vkCmdBindPipeline) \
    X(vkCmdBindDescriptorSets) X(vkCmdDraw) X(vkCmdPipelineBarrier) X(vkCmdBlitImage) X(vkCmdCopyImageToBuffer)
#define WINDOW_FUNCTIONS \
    X(vkCreateSwapchainKHR) X(vkDestroySwapchainKHR) X(vkGetSwapchainImagesKHR) X(vkAcquireNextImageKHR) X(vkQueuePresentKHR)

#define X(f) static PFN_##f f;
INSTANCE_FUNCTIONS SURFACE_FUNCTIONS DEVICE_FUNCTIONS WINDOW_FUNCTIONS
#undef X
static PFN_vkCmdDrawMeshTasksEXT vkCmdDrawMeshTasksEXT;

/* Every picture holds linear light in half floats, so a shader needs no knowledge of the screen. */
#define COLOR VK_FORMAT_R16G16B16A16_SFLOAT
#define DEPTH VK_FORMAT_D32_SFLOAT
/* The frames the program is ahead of the device. */
#define AHEAD 2
#define MOST_SHOWN 16
/* The bindings a shader has: the slots and arrays, and then the list of pictures (`std/spirv`). */
#define MOST_ARRAYS 15
#define PICTURES 16
#define MOST_PICTURES 8
#define MOST_PIPELINES 1024
#define SETS 256
/* The least room for the values of a frame's draws. */
#define ROOM ((VkDeviceSize)4 << 20)

struct image {
    VkImage image;
    VkDeviceMemory memory;
    VkImageView view;
};

/* `many` has the samples and `color` their mean. With one sample there is no `many`. */
struct picture {
    struct image color, many, depth;
    uint32_t wide, high;
    bool drawn;
};

/* Memory the program writes and the device reads, or the other way. */
struct room {
    struct room* next;
    VkBuffer buffer;
    VkDeviceMemory memory;
    uint8_t* at;
    VkDeviceSize size, used;
};

struct sets {
    struct sets* next;
    VkDescriptorPool pool;
    uint32_t used;
};

struct frame {
    VkCommandPool pool;
    VkCommandBuffer commands;
    VkFence done;
    VkSemaphore taken;
    struct room* rooms;
    struct sets* sets;
};

struct scene {
    struct scene* next;
    int64_t id;
    uint32_t samples;
    int32_t sync, got_sync;
    VkPhysicalDeviceMemoryProperties memory;
    VkDescriptorSetLayout layout_of_set;
    VkPipelineLayout layout;
    VkSampler sampler;
    VkPipeline pipelines[MOST_PIPELINES];
    int32_t styles[MOST_PIPELINES];
    int32_t pipeline_count;
    /* The pictures a program draws into, and the one that is shown. */
    struct picture pictures[MOST_PICTURES], screen;
    int32_t picture_count;
    struct frame frames[AHEAD];
    uint32_t turn;
    /* The window's own pictures, where there is a window. */
    VkSurfaceKHR surface;
    VkSwapchainKHR chain;
    VkImage shown[MOST_SHOWN];
    VkSemaphore finished[MOST_SHOWN];
    uint32_t shown_count, at, wide, high;
    bool stale, open, broken;
    /* Where the last frame of a renderer with no window is copied to. */
    struct room* back;
    /* When it opened, the frame before began, and the one now. */
    double opened, before, now;
    /* The picture being drawn into, -1 for the screen and -2 for none, and what is drawn next. */
    int32_t into, pipeline;
    int64_t count;
};

static struct scene* g_scenes;
static struct vyrn_gpu_shared g_gpu;
static VkInstance g_instance;
static VkPhysicalDevice g_physical;
static VkDevice g_device;
static VkQueue g_queue;
static char g_why[256];

/* Keeps the reason of a failure; 0. */
#ifdef __GNUC__
__attribute__((format(printf, 1, 2)))
#endif
static int because(const char* says, ...) {
    va_list with;
    va_start(with, says);
    vsnprintf(g_why, sizeof g_why, says, with);
    va_end(with);
    return 0;
}

const char* vyrn_scene_error(void) { return g_why; }

/* Whether `got` is no error, keeping what failed. */
static bool good(VkResult got, const char* what) {
    if (got >= 0) return true;
    return because(got == VK_ERROR_DEVICE_LOST ? "the GPU was lost (%s)" : got == VK_ERROR_OUT_OF_DEVICE_MEMORY ? "the GPU has no memory left (%s)" : "the GPU's driver failed (%s, %d)", what, (int)got);
}

static double seconds(void) {
#ifdef _WIN32
    LARGE_INTEGER at, per;
    QueryPerformanceCounter(&at);
    QueryPerformanceFrequency(&per);
    return (double)at.QuadPart / (double)per.QuadPart;
#else
    struct timespec at;
    clock_gettime(CLOCK_MONOTONIC, &at);
    return (double)at.tv_sec + (double)at.tv_nsec / 1e9;
#endif
}

/* Waits about as long as a screen shows a frame, where no screen makes the program wait. */
static void rest(void) {
#ifdef _WIN32
    Sleep(16);
#else
    const struct timespec some = {0, 16000000};
    nanosleep(&some, NULL);
#endif
}

static struct scene* find(int64_t id) {
    struct scene* s = g_scenes;
    while (s && s->id != id) s = s->next;
    if (!s) because("the renderer is closed");
    return s;
}

/* Takes the device over from `gpu.c`, once. */
static bool take(const struct vyrn_gpu_shared* from) {
    if (g_device) return g_device == (VkDevice)from->device || because("a program draws on one GPU");
    if (!from->device) return because("the GPU could not be opened");
    if (!from->draws) return because("the GPU's driver cannot draw (Vulkan 1.2 with VK_KHR_dynamic_rendering)");
    const PFN_vkGetInstanceProcAddr get = (PFN_vkGetInstanceProcAddr)from->get;
    g_gpu = *from;
    g_instance = (VkInstance)from->instance;
#define X(f) if (!(f = (PFN_##f)get(g_instance, #f))) return because("the GPU's driver has no " #f);
    INSTANCE_FUNCTIONS
#undef X
#define X(f) f = (PFN_##f)get(g_instance, #f);
    SURFACE_FUNCTIONS
#undef X
    const VkDevice device = (VkDevice)from->device;
#define X(f) if (!(f = (PFN_##f)vkGetDeviceProcAddr(device, #f))) return because("the GPU's driver has no " #f);
    DEVICE_FUNCTIONS
#undef X
#define X(f) f = (PFN_##f)vkGetDeviceProcAddr(device, #f);
    WINDOW_FUNCTIONS
    X(vkCmdDrawMeshTasksEXT)
#undef X
    g_physical = (VkPhysicalDevice)from->physical;
    g_queue = (VkQueue)from->queue;
    g_device = device;
    return true;
}

/* Memory of a kind in `bits` with all of `want`, and with `like` too where there is some. */
static bool allocate(const struct scene* s, const VkMemoryRequirements* needs, VkMemoryPropertyFlags want, VkMemoryPropertyFlags like, VkDeviceMemory* out) {
    for (int turn = 0; turn < 2; turn++) {
        const VkMemoryPropertyFlags has = turn ? want : want | like;
        for (uint32_t i = 0; i < s->memory.memoryTypeCount; i++) {
            if (!(needs->memoryTypeBits >> i & 1) || (s->memory.memoryTypes[i].propertyFlags & has) != has) continue;
            const VkMemoryAllocateInfo info = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, NULL, needs->size, i};
            if (vkAllocateMemory(g_device, &info, NULL, out) == VK_SUCCESS) return true;
        }
    }
    return because("the GPU has no memory left");
}

static void drop_room(struct room* r) {
    if (r->buffer) vkDestroyBuffer(g_device, r->buffer, NULL);
    if (r->memory) vkFreeMemory(g_device, r->memory, NULL);
    free(r);
}

static struct room* new_room(const struct scene* s, VkDeviceSize size, VkBufferUsageFlags use, VkMemoryPropertyFlags like) {
    struct room* r = calloc(1, sizeof *r);
    if (!r) return NULL;
    r->size = size;
    VkBufferCreateInfo info = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
    info.size = size;
    info.usage = use;
    VkMemoryRequirements needs;
    if (good(vkCreateBuffer(g_device, &info, NULL, &r->buffer), "vkCreateBuffer")) {
        vkGetBufferMemoryRequirements(g_device, r->buffer, &needs);
        if (allocate(s, &needs, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT, like, &r->memory) &&
            good(vkBindBufferMemory(g_device, r->buffer, r->memory, 0), "vkBindBufferMemory") &&
            good(vkMapMemory(g_device, r->memory, 0, VK_WHOLE_SIZE, 0, (void**)&r->at), "vkMapMemory"))
            return r;
    }
    drop_room(r);
    return NULL;
}

static void drop_image(struct image* i) {
    if (i->view) vkDestroyImageView(g_device, i->view, NULL);
    if (i->image) vkDestroyImage(g_device, i->image, NULL);
    if (i->memory) vkFreeMemory(g_device, i->memory, NULL);
    memset(i, 0, sizeof *i);
}

static bool new_image(const struct scene* s, struct image* i, uint32_t wide, uint32_t high, uint32_t samples, VkFormat format, VkImageUsageFlags use) {
    const VkImageAspectFlags of = format == DEPTH ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT;
    VkImageCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
    info.imageType = VK_IMAGE_TYPE_2D;
    info.format = format;
    info.extent = (VkExtent3D){wide, high, 1};
    info.mipLevels = info.arrayLayers = 1;
    info.samples = (VkSampleCountFlagBits)samples;
    info.usage = use;
    if (!good(vkCreateImage(g_device, &info, NULL, &i->image), "vkCreateImage")) return false;
    VkMemoryRequirements needs;
    vkGetImageMemoryRequirements(g_device, i->image, &needs);
    VkImageViewCreateInfo view = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
    view.image = i->image;
    view.viewType = VK_IMAGE_VIEW_TYPE_2D;
    view.format = format;
    view.subresourceRange = (VkImageSubresourceRange){of, 0, 1, 0, 1};
    /* Memory of the device's own: a driver may list the system's first, which was 60 times slower. */
    return allocate(s, &needs, 0, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &i->memory) &&
           good(vkBindImageMemory(g_device, i->image, i->memory, 0), "vkBindImageMemory") &&
           good(vkCreateImageView(g_device, &view, NULL, &i->view), "vkCreateImageView");
}

static void drop_picture(struct picture* p) {
    drop_image(&p->color);
    drop_image(&p->many);
    drop_image(&p->depth);
    p->drawn = false;
}

static bool new_picture(const struct scene* s, struct picture* p, uint32_t wide, uint32_t high) {
    const VkImageUsageFlags use = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    p->wide = wide;
    p->high = high;
    if (new_image(s, &p->color, wide, high, 1, COLOR, use | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT) &&
        (s->samples == 1 || new_image(s, &p->many, wide, high, s->samples, COLOR, use)) &&
        new_image(s, &p->depth, wide, high, s->samples, DEPTH, VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT))
        return true;
    drop_picture(p);
    return false;
}

static void turn_image(VkCommandBuffer to, VkImage image, VkImageAspectFlags of, VkImageLayout from, VkImageLayout into) {
    const VkImageMemoryBarrier b = {
        VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, NULL, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT,
        from, into, VK_QUEUE_FAMILY_IGNORED, VK_QUEUE_FAMILY_IGNORED, image, {of, 0, 1, 0, 1}};
    vkCmdPipelineBarrier(to, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, NULL, 0, NULL, 1, &b);
}

/* The window. */

/* The surface of the window `window` of the system `system` (`vyrn_window_native`). */
static VkSurfaceKHR surface_of(int32_t system, int64_t display, int64_t window) {
    /* The four create infos have one form but for the place of `display`. */
    struct {
        VkStructureType type;
        const void* next;
        VkFlags flags;
        void* display;
        uint64_t window;
    } info = {0};
    static const struct {
        const char* name;
        VkStructureType type;
    } of[] = {{0},
              {"vkCreateWin32SurfaceKHR", VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR},
              {"vkCreateXlibSurfaceKHR", VK_STRUCTURE_TYPE_XLIB_SURFACE_CREATE_INFO_KHR},
              {"vkCreateWaylandSurfaceKHR", VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR},
              {"vkCreateMetalSurfaceEXT", VK_STRUCTURE_TYPE_METAL_SURFACE_CREATE_INFO_EXT}};
    VkSurfaceKHR made = VK_NULL_HANDLE;
    if (system < 1 || system > 4) return because("this window system shows no GPU's picture");
    const PFN_vkGetInstanceProcAddr get = (PFN_vkGetInstanceProcAddr)g_gpu.get;
    typedef VkResult(VKAPI_PTR * create)(VkInstance, const void*, const VkAllocationCallbacks*, VkSurfaceKHR*);
    const create make = (create)get(g_instance, of[system].name);
    if (!make) return because("the GPU's driver shows nothing in a window of this system");
    info.type = of[system].type;
    info.display = (void*)(intptr_t)display;
    info.window = (uint64_t)window;
    if (!good(make(g_instance, &info, NULL, &made), of[system].name)) return VK_NULL_HANDLE;
    return made;
}

static void drop_chain(struct scene* s) {
    for (uint32_t i = 0; i < s->shown_count; i++)
        if (s->finished[i]) vkDestroySemaphore(g_device, s->finished[i], NULL);
    memset(s->finished, 0, sizeof s->finished);
    s->shown_count = 0;
    if (s->chain) vkDestroySwapchainKHR(g_device, s->chain, NULL);
    s->chain = VK_NULL_HANDLE;
}

/* The way of showing a frame that is nearest to what the program asks. */
static VkPresentModeKHR mode_of(struct scene* s) {
    VkPresentModeKHR some[16];
    uint32_t n = 16;
    bool latest = false, off = false;
    vkGetPhysicalDeviceSurfacePresentModesKHR(g_physical, s->surface, &n, some);
    for (uint32_t i = 0; i < n; i++) {
        latest |= some[i] == VK_PRESENT_MODE_MAILBOX_KHR;
        off |= some[i] == VK_PRESENT_MODE_IMMEDIATE_KHR;
    }
    s->got_sync = s->sync == VYRN_SYNC_OFF && off ? VYRN_SYNC_OFF : s->sync != VYRN_SYNC_ON && latest ? VYRN_SYNC_LATEST : VYRN_SYNC_ON;
    return s->got_sync == VYRN_SYNC_OFF ? VK_PRESENT_MODE_IMMEDIATE_KHR : s->got_sync == VYRN_SYNC_LATEST ? VK_PRESENT_MODE_MAILBOX_KHR : VK_PRESENT_MODE_FIFO_KHR;
}

/* A format that turns linear light into the screen's as it is written. */
static bool format_of(const struct scene* s, VkSurfaceFormatKHR* out) {
    VkSurfaceFormatKHR some[256];
    uint32_t n = 256;
    vkGetPhysicalDeviceSurfaceFormatsKHR(g_physical, s->surface, &n, some);
    for (uint32_t i = 0; i < n; i++) {
        VkFormatProperties of;
        if (some[i].format != VK_FORMAT_B8G8R8A8_SRGB && some[i].format != VK_FORMAT_R8G8B8A8_SRGB) continue;
        vkGetPhysicalDeviceFormatProperties(g_physical, some[i].format, &of);
        if (!(of.optimalTilingFeatures & VK_FORMAT_FEATURE_BLIT_DST_BIT)) continue;
        *out = some[i];
        return true;
    }
    return because("the window takes no picture in sRGB");
}

/* Makes the window's pictures for its size, which is 0 where the user minimized it. */
static bool new_chain(struct scene* s, uint32_t wide, uint32_t high) {
    VkSurfaceCapabilitiesKHR can;
    VkSurfaceFormatKHR format;
    vkDeviceWaitIdle(g_device);
    if (!good(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(g_physical, s->surface, &can), "the window's size")) return false;
    if (can.currentExtent.width != UINT32_MAX) {
        wide = can.currentExtent.width;
        high = can.currentExtent.height;
    }
    s->wide = wide;
    s->high = high;
    drop_chain(s);
    s->stale = false;
    if (!wide || !high) return true;
    if (!(can.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_DST_BIT)) return because("the window takes no copy of a picture");
    if (!format_of(s, &format)) return false;
    VkSwapchainCreateInfoKHR info = {VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR};
    info.surface = s->surface;
    info.minImageCount = can.minImageCount + 1;
    if (can.maxImageCount && info.minImageCount > can.maxImageCount) info.minImageCount = can.maxImageCount;
    info.imageFormat = format.format;
    info.imageColorSpace = format.colorSpace;
    info.imageExtent = (VkExtent2D){wide, high};
    info.imageArrayLayers = 1;
    info.imageUsage = VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    info.preTransform = can.currentTransform;
    info.compositeAlpha = can.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR ? VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR : VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR;
    info.presentMode = mode_of(s);
    info.clipped = VK_TRUE;
    if (!good(vkCreateSwapchainKHR(g_device, &info, NULL, &s->chain), "vkCreateSwapchainKHR")) return false;
    s->shown_count = MOST_SHOWN;
    if (!good(vkGetSwapchainImagesKHR(g_device, s->chain, &s->shown_count, s->shown), "vkGetSwapchainImagesKHR")) return false;
    const VkSemaphoreCreateInfo semaphore = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    for (uint32_t i = 0; i < s->shown_count; i++)
        if (!good(vkCreateSemaphore(g_device, &semaphore, NULL, &s->finished[i]), "vkCreateSemaphore")) return false;
    if (s->screen.wide == wide && s->screen.high == high) return true;
    drop_picture(&s->screen);
    return new_picture(s, &s->screen, wide, high);
}

/* The renderer. */

static void close_scene(struct scene* s) {
    vkDeviceWaitIdle(g_device);
    for (int i = 0; i < AHEAD; i++) {
        struct frame* f = &s->frames[i];
        while (f->rooms) {
            struct room* next = f->rooms->next;
            drop_room(f->rooms);
            f->rooms = next;
        }
        while (f->sets) {
            struct sets* next = f->sets->next;
            vkDestroyDescriptorPool(g_device, f->sets->pool, NULL);
            free(f->sets);
            f->sets = next;
        }
        if (f->taken) vkDestroySemaphore(g_device, f->taken, NULL);
        if (f->done) vkDestroyFence(g_device, f->done, NULL);
        if (f->pool) vkDestroyCommandPool(g_device, f->pool, NULL);
    }
    for (int32_t i = 0; i < s->pipeline_count; i++) vkDestroyPipeline(g_device, s->pipelines[i], NULL);
    for (int32_t i = 0; i < s->picture_count; i++) drop_picture(&s->pictures[i]);
    drop_picture(&s->screen);
    if (s->back) drop_room(s->back);
    if (s->sampler) vkDestroySampler(g_device, s->sampler, NULL);
    if (s->layout) vkDestroyPipelineLayout(g_device, s->layout, NULL);
    if (s->layout_of_set) vkDestroyDescriptorSetLayout(g_device, s->layout_of_set, NULL);
    if (s->surface) {
        drop_chain(s);
        vkDestroySurfaceKHR(g_instance, s->surface, NULL);
    }
    free(s);
}

static bool new_frame(struct frame* f) {
    const VkCommandPoolCreateInfo pool = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, NULL, 0, g_gpu.family};
    const VkFenceCreateInfo fence = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, NULL, VK_FENCE_CREATE_SIGNALED_BIT};
    const VkSemaphoreCreateInfo semaphore = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    if (!good(vkCreateCommandPool(g_device, &pool, NULL, &f->pool), "vkCreateCommandPool")) return false;
    const VkCommandBufferAllocateInfo commands = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, NULL, f->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1};
    return good(vkAllocateCommandBuffers(g_device, &commands, &f->commands), "vkAllocateCommandBuffers") &&
           good(vkCreateFence(g_device, &fence, NULL, &f->done), "vkCreateFence") &&
           good(vkCreateSemaphore(g_device, &semaphore, NULL, &f->taken), "vkCreateSemaphore");
}

static bool new_layout(struct scene* s) {
    VkDescriptorSetLayoutBinding some[MOST_ARRAYS + 1] = {0};
    for (uint32_t i = 0; i < MOST_ARRAYS; i++)
        some[i] = (VkDescriptorSetLayoutBinding){i, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_ALL, NULL};
    some[MOST_ARRAYS] = (VkDescriptorSetLayoutBinding){PICTURES, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, MOST_PICTURES, VK_SHADER_STAGE_ALL, NULL};
    VkDescriptorSetLayoutCreateInfo set = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    set.bindingCount = MOST_ARRAYS + 1;
    set.pBindings = some;
    if (!good(vkCreateDescriptorSetLayout(g_device, &set, NULL, &s->layout_of_set), "vkCreateDescriptorSetLayout")) return false;
    VkPipelineLayoutCreateInfo layout = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    layout.setLayoutCount = 1;
    layout.pSetLayouts = &s->layout_of_set;
    VkSamplerCreateInfo sampler = {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
    sampler.magFilter = sampler.minFilter = VK_FILTER_LINEAR;
    sampler.addressModeU = sampler.addressModeV = sampler.addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
    return good(vkCreatePipelineLayout(g_device, &layout, NULL, &s->layout), "vkCreatePipelineLayout") &&
           good(vkCreateSampler(g_device, &sampler, NULL, &s->sampler), "vkCreateSampler");
}

int64_t vyrn_scene_open(int64_t shared, int32_t system, int64_t display, int64_t window, int32_t wide, int32_t high, int32_t samples, int32_t sync) {
    static int64_t last;
    if (!shared || wide < 0 || high < 0 || !take((const struct vyrn_gpu_shared*)(intptr_t)shared)) return 0;
    struct scene* s = calloc(1, sizeof *s);
    if (!s) return 0;
    VkPhysicalDeviceProperties of;
    vkGetPhysicalDeviceProperties(g_physical, &of);
    vkGetPhysicalDeviceMemoryProperties(g_physical, &s->memory);
    /* The device's own most, where the program asks for more. */
    const VkSampleCountFlags can = of.limits.framebufferColorSampleCounts & of.limits.framebufferDepthSampleCounts;
    for (s->samples = (uint32_t)samples; s->samples > 1 && !(can & s->samples);) s->samples >>= 1;
    s->sync = sync;
    s->into = -2;
    bool made = new_layout(s);
    for (int i = 0; made && i < AHEAD; i++) made = new_frame(&s->frames[i]);
    if (made && system && !g_gpu.shows) {
        made = because("the GPU's driver shows nothing in a window");
    } else if (made && system) {
        VkBool32 shows = VK_FALSE;
        s->surface = surface_of(system, display, window);
        made = s->surface && good(vkGetPhysicalDeviceSurfaceSupportKHR(g_physical, g_gpu.family, s->surface, &shows), "the window");
        if (made && !shows) made = because("the GPU shows nothing on this screen");
        made = made && new_chain(s, (uint32_t)wide, (uint32_t)high);
    } else if (made) {
        s->wide = (uint32_t)wide;
        s->high = (uint32_t)high;
        s->back = new_room(s, (VkDeviceSize)wide * high * 8, VK_BUFFER_USAGE_TRANSFER_DST_BIT, VK_MEMORY_PROPERTY_HOST_CACHED_BIT);
        made = s->back && new_picture(s, &s->screen, s->wide, s->high);
    }
    if (!made) {
        close_scene(s);
        return 0;
    }
    s->id = ++last;
    s->next = g_scenes;
    g_scenes = s;
    return s->id;
}

void vyrn_scene_close(int64_t id) {
    for (struct scene** at = &g_scenes; *at; at = &(*at)->next)
        if ((*at)->id == id) {
            struct scene* s = *at;
            *at = s->next;
            close_scene(s);
            return;
        }
}

double vyrn_scene_tell(int64_t id, int32_t what) {
    const struct scene* s = find(id);
    if (!s) return 0;
    switch (what) {
    case VYRN_SCENE_WIDE: return s->screen.wide;
    case VYRN_SCENE_HIGH: return s->screen.high;
    case VYRN_SCENE_SECONDS: return s->now - s->opened;
    case VYRN_SCENE_STEP: return s->now - s->before;
    case VYRN_SCENE_SYNC: return s->got_sync;
    case VYRN_SCENE_SAMPLES: return s->samples;
    case VYRN_SCENE_MESH: return g_gpu.meshes && vkCmdDrawMeshTasksEXT != NULL;
    }
    return 0;
}

int32_t vyrn_scene_pipeline(int64_t id, const uint8_t* code, int64_t n, int32_t style) {
    struct scene* s = find(id);
    if (!s) return -1;
    if (s->pipeline_count == MOST_PIPELINES) return because("a renderer has at most %d pipelines", MOST_PIPELINES) - 1;
    VkShaderModuleCreateInfo info = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
    size_t len = (size_t)n;
    if (!g_gpu.pick(g_gpu.gpu, &code, &len)) return because("the GPU has no form of the shaders to run") - 1;
    /* A module is words, and the program's bytes may lie anywhere. */
    uint32_t* words = malloc(len);
    if (!words) return -1;
    memcpy(words, code, len);
    info.codeSize = len;
    info.pCode = words;
    VkShaderModule module;
    const bool loaded = good(vkCreateShaderModule(g_device, &info, NULL, &module), "vkCreateShaderModule");
    free(words);
    if (!loaded) return -1;
    const bool mesh = style & VYRN_STYLE_MESH, blend = style & (VYRN_STYLE_MIXED | VYRN_STYLE_ADDED);
    const VkPipelineShaderStageCreateInfo stages[2] = {
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, mesh ? VK_SHADER_STAGE_MESH_BIT_EXT : VK_SHADER_STAGE_VERTEX_BIT, module, VYRN_ENTRY_CORNER, NULL},
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, VK_SHADER_STAGE_FRAGMENT_BIT, module, VYRN_ENTRY_PIXEL, NULL}};
    /* No corner is read for a shader: it reads the program's arrays itself. */
    const VkPipelineVertexInputStateCreateInfo inputs = {VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    VkPipelineInputAssemblyStateCreateInfo triangles = {VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
    triangles.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    VkPipelineViewportStateCreateInfo view = {VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
    view.viewportCount = view.scissorCount = 1;
    const VkDynamicState late[2] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
    VkPipelineDynamicStateCreateInfo dynamic = {VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
    dynamic.dynamicStateCount = 2;
    dynamic.pDynamicStates = late;
    VkPipelineRasterizationStateCreateInfo fill = {VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
    fill.lineWidth = 1;
    fill.cullMode = style & VYRN_STYLE_BOTH ? VK_CULL_MODE_NONE : VK_CULL_MODE_BACK_BIT;
    fill.frontFace = VK_FRONT_FACE_COUNTER_CLOCKWISE;
    VkPipelineMultisampleStateCreateInfo samples = {VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
    samples.rasterizationSamples = (VkSampleCountFlagBits)s->samples;
    /* A nearer place has a greater depth, which keeps far places apart in a float. */
    VkPipelineDepthStencilStateCreateInfo depth = {VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO};
    depth.depthTestEnable = !(style & VYRN_STYLE_TOP);
    depth.depthWriteEnable = !blend && !(style & VYRN_STYLE_TOP);
    depth.depthCompareOp = VK_COMPARE_OP_GREATER;
    VkPipelineColorBlendAttachmentState mix = {0};
    mix.colorWriteMask = 15;
    mix.blendEnable = blend;
    mix.srcColorBlendFactor = VK_BLEND_FACTOR_SRC_ALPHA;
    mix.dstColorBlendFactor = style & VYRN_STYLE_ADDED ? VK_BLEND_FACTOR_ONE : VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA;
    mix.srcAlphaBlendFactor = VK_BLEND_FACTOR_ONE;
    mix.dstAlphaBlendFactor = VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA;
    VkPipelineColorBlendStateCreateInfo mixes = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    mixes.attachmentCount = 1;
    mixes.pAttachments = &mix;
    const VkFormat color = COLOR;
    const VkPipelineRenderingCreateInfo into = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, NULL, 0, 1, &color, DEPTH, VK_FORMAT_UNDEFINED};
    VkGraphicsPipelineCreateInfo all = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    all.pNext = &into;
    all.stageCount = 2;
    all.pStages = stages;
    all.pVertexInputState = mesh ? NULL : &inputs;
    all.pInputAssemblyState = mesh ? NULL : &triangles;
    all.pViewportState = &view;
    all.pRasterizationState = &fill;
    all.pMultisampleState = &samples;
    all.pDepthStencilState = &depth;
    all.pColorBlendState = &mixes;
    all.pDynamicState = &dynamic;
    all.layout = s->layout;
    const bool made = good(vkCreateGraphicsPipelines(g_device, VK_NULL_HANDLE, 1, &all, NULL, &s->pipelines[s->pipeline_count]), "vkCreateGraphicsPipelines");
    vkDestroyShaderModule(g_device, module, NULL);
    if (!made) return -1;
    s->styles[s->pipeline_count] = style;
    return s->pipeline_count++;
}

int32_t vyrn_scene_picture(int64_t id, int32_t wide, int32_t high) {
    struct scene* s = find(id);
    if (!s) return -1;
    if (s->picture_count == MOST_PICTURES) return because("a renderer has at most %d pictures", MOST_PICTURES) - 1;
    if (!new_picture(s, &s->pictures[s->picture_count], (uint32_t)wide, (uint32_t)high)) return -1;
    return s->picture_count++;
}

/* A frame. */

bool vyrn_scene_next(int64_t id, int32_t wide, int32_t high) {
    struct scene* s = find(id);
    if (!s) return false;
    if (s->broken) return false;
    if (s->open) return because("the frame before is still open");
    /* From here on a failure leaves the frame half done, so there is no other. */
    s->broken = true;
    struct frame* f = &s->frames[s->turn % AHEAD];
    if (!good(vkWaitForFences(g_device, 1, &f->done, VK_TRUE, UINT64_MAX), "vkWaitForFences")) return false;
    if (s->surface) {
        if (s->stale || (uint32_t)wide != s->wide || (uint32_t)high != s->high) {
            if (!new_chain(s, (uint32_t)wide, (uint32_t)high)) return false;
        }
        for (int turn = 0; s->chain && turn < 4; turn++) {
            const VkResult got = vkAcquireNextImageKHR(g_device, s->chain, UINT64_MAX, f->taken, VK_NULL_HANDLE, &s->at);
            if (got != VK_ERROR_OUT_OF_DATE_KHR) {
                if (!good(got, "vkAcquireNextImageKHR")) return false;
                break;
            }
            if (turn == 3) return because("the window changes too fast");
            if (!new_chain(s, (uint32_t)wide, (uint32_t)high)) return false;
        }
        /* Minimized, the frame is drawn for no one, and a picture must be there to draw on. */
        if (!s->chain && !s->screen.wide && !new_picture(s, &s->screen, 1, 1)) return false;
    }
    for (struct room* r = f->rooms; r; r = r->next) r->used = 0;
    for (struct sets* d = f->sets; d; d = d->next) {
        vkResetDescriptorPool(g_device, d->pool, 0);
        d->used = 0;
    }
    vkResetCommandPool(g_device, f->pool, 0);
    const VkCommandBufferBeginInfo once = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, NULL, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, NULL};
    if (!good(vkBeginCommandBuffer(f->commands, &once), "vkBeginCommandBuffer")) return false;
    s->screen.drawn = false;
    s->into = -2;
    s->open = true;
    s->before = s->now;
    s->now = seconds();
    s->broken = false;
    if (!s->turn) s->opened = s->before = s->now;
    return true;
}

static struct picture* picture_of(struct scene* s, int32_t i) { return i < 0 ? &s->screen : &s->pictures[i]; }

/* Ends what is being drawn. What comes later reads the picture. */
static void leave(struct scene* s) {
    if (s->into == -2) return;
    const VkCommandBuffer to = s->frames[s->turn % AHEAD].commands;
    vkCmdEndRenderingKHR(to);
    turn_image(to, picture_of(s, s->into)->color.image, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
               s->into < 0 ? VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
    s->into = -2;
}

/* Begins to draw into `p` over the color `rgb`. */
static void enter(VkCommandBuffer to, struct picture* p, const float* rgb) {
    const VkImageLayout colors = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, depths = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    turn_image(to, p->color.image, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_UNDEFINED, colors);
    if (p->many.image) turn_image(to, p->many.image, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_UNDEFINED, colors);
    turn_image(to, p->depth.image, VK_IMAGE_ASPECT_DEPTH_BIT, VK_IMAGE_LAYOUT_UNDEFINED, depths);
    VkRenderingAttachmentInfo color = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
    color.imageView = p->many.image ? p->many.view : p->color.view;
    color.imageLayout = colors;
    color.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    color.storeOp = p->many.image ? VK_ATTACHMENT_STORE_OP_DONT_CARE : VK_ATTACHMENT_STORE_OP_STORE;
    color.clearValue.color = (VkClearColorValue){{rgb[0], rgb[1], rgb[2], 1}};
    if (p->many.image) {
        color.resolveMode = VK_RESOLVE_MODE_AVERAGE_BIT;
        color.resolveImageView = p->color.view;
        color.resolveImageLayout = colors;
    }
    VkRenderingAttachmentInfo depth = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
    depth.imageView = p->depth.view;
    depth.imageLayout = depths;
    depth.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    depth.storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    const VkRect2D whole = {{0, 0}, {p->wide, p->high}};
    VkRenderingInfo info = {VK_STRUCTURE_TYPE_RENDERING_INFO};
    info.renderArea = whole;
    info.layerCount = 1;
    info.colorAttachmentCount = 1;
    info.pColorAttachments = &color;
    info.pDepthAttachment = &depth;
    vkCmdBeginRenderingKHR(to, &info);
    /* A greater `y` is higher, so the rows count from the last. */
    const VkViewport view = {0, (float)p->high, (float)p->wide, -(float)p->high, 0, 1};
    vkCmdSetViewport(to, 0, 1, &view);
    vkCmdSetScissor(to, 0, 1, &whole);
    p->drawn = true;
}

bool vyrn_scene_into(int64_t id, int32_t picture, double red, double green, double blue) {
    struct scene* s = find(id);
    if (!s || !s->open || picture < -1 || picture >= s->picture_count) return because("there is no open frame");
    const float rgb[3] = {(float)red, (float)green, (float)blue};
    leave(s);
    enter(s->frames[s->turn % AHEAD].commands, picture_of(s, picture), rgb);
    s->into = picture;
    return true;
}

bool vyrn_scene_draw(int64_t id, int32_t pipeline, int64_t count) {
    struct scene* s = find(id);
    if (!s || !s->open || pipeline < 0 || pipeline >= s->pipeline_count || count < 0 || count > UINT32_MAX) return because("there is no open frame");
    static const float black[3];
    if (s->into == -2) {
        enter(s->frames[s->turn % AHEAD].commands, &s->screen, black);
        s->into = -1;
    }
    s->pipeline = pipeline;
    s->count = count;
    return true;
}

/* Room for `len` bytes of a frame's values. */
static struct room* room_for(struct scene* s, struct frame* f, VkDeviceSize len) {
    for (struct room* r = f->rooms; r; r = r->next)
        if (r->size - r->used >= len) return r;
    struct room* r = new_room(s, len > ROOM ? len : ROOM, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    if (!r) return NULL;
    r->next = f->rooms;
    return f->rooms = r;
}

static VkDescriptorSet new_set(struct scene* s, struct frame* f) {
    if (!f->sets || f->sets->used == SETS) {
        /* One with room is behind the first where an earlier frame drew more. */
        struct sets** at = &f->sets;
        while (*at && (*at)->used == SETS) at = &(*at)->next;
        struct sets* d = *at;
        if (d) {
            *at = d->next;
        } else {
            d = calloc(1, sizeof *d);
            if (!d) return VK_NULL_HANDLE;
            const VkDescriptorPoolSize sizes[2] = {{VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, SETS * MOST_ARRAYS}, {VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, SETS * MOST_PICTURES}};
            const VkDescriptorPoolCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, NULL, 0, SETS, 2, sizes};
            if (!good(vkCreateDescriptorPool(g_device, &info, NULL, &d->pool), "vkCreateDescriptorPool")) {
                free(d);
                return VK_NULL_HANDLE;
            }
        }
        d->next = f->sets;
        f->sets = d;
    }
    VkDescriptorSet set;
    const VkDescriptorSetAllocateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, NULL, f->sets->pool, 1, &s->layout_of_set};
    if (!good(vkAllocateDescriptorSets(g_device, &info, &set), "vkAllocateDescriptorSets")) return VK_NULL_HANDLE;
    f->sets->used++;
    return set;
}

int32_t vyrn_scene_work(const int32_t* work, int64_t words) {
    struct scene* s = find(work[VYRN_WORK_DEVICE]);
    if (!s || s->into == -2) return 0;
    struct frame* f = &s->frames[s->turn % AHEAD];
    const uint8_t* memory = (const uint8_t*)work - (uint32_t)work[VYRN_WORK_AT];
    const VkDescriptorSet set = new_set(s, f);
    if (!set) return 0;
    VkDescriptorBufferInfo arrays[MOST_ARRAYS];
    uint32_t n = 0;
    for (int64_t at = VYRN_WORK_SPANS; at + 3 <= words; at += 3) {
        const uint32_t *span = (const uint32_t*)&work[at], len = span[1];
        if ((span[2] & 15) == VYRN_SPAN_RESULTS) continue;
        if (n == MOST_ARRAYS) return because("a shader reads at most %d arrays", MOST_ARRAYS - 1);
        struct room* r = room_for(s, f, len + 4);
        if (!r) return 0;
        memcpy(r->at + r->used, memory + span[0], len);
        /* A device with no arrays of 8 or 16 bits reads whole words. */
        arrays[n++] = (VkDescriptorBufferInfo){r->buffer, r->used, ((VkDeviceSize)(len ? len : 4) + 3) & ~(VkDeviceSize)3};
        r->used += (len + 4 + 255) & ~(VkDeviceSize)255;
        if (r->used > r->size) r->used = r->size;
    }
    VkWriteDescriptorSet writes[MOST_ARRAYS + 1];
    for (uint32_t i = 0; i < MOST_ARRAYS; i++) {
        if (i >= n) arrays[i] = arrays[0];
        writes[i] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, i, 0, 1, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, NULL, &arrays[i], NULL};
    }
    /* A place with no picture holds the first that has one. */
    VkDescriptorImageInfo pictures[MOST_PICTURES];
    const struct picture* any = NULL;
    for (int32_t i = 0; i < s->picture_count && !any; i++)
        if (s->pictures[i].drawn && i != s->into) any = &s->pictures[i];
    for (int32_t i = 0; any && i < MOST_PICTURES; i++) {
        const struct picture* p = i < s->picture_count && s->pictures[i].drawn && i != s->into ? &s->pictures[i] : any;
        pictures[i] = (VkDescriptorImageInfo){s->sampler, p->color.view, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
    }
    writes[MOST_ARRAYS] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, PICTURES, 0, MOST_PICTURES, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, pictures, NULL, NULL};
    vkUpdateDescriptorSets(g_device, MOST_ARRAYS + (any != NULL), writes, 0, NULL);
    vkCmdBindPipeline(f->commands, VK_PIPELINE_BIND_POINT_GRAPHICS, s->pipelines[s->pipeline]);
    vkCmdBindDescriptorSets(f->commands, VK_PIPELINE_BIND_POINT_GRAPHICS, s->layout, 0, 1, &set, 0, NULL);
    if (s->styles[s->pipeline] & VYRN_STYLE_MESH) vkCmdDrawMeshTasksEXT(f->commands, (uint32_t)s->count, 1, 1);
    else vkCmdDraw(f->commands, (uint32_t)s->count, 1, 0, 0);
    return 1;
}

bool vyrn_scene_end(int64_t id) {
    struct scene* s = find(id);
    if (!s || !s->open) return because("there is no open frame");
    static const float black[3];
    struct frame* f = &s->frames[s->turn % AHEAD];
    leave(s);
    if (!s->screen.drawn) {
        enter(f->commands, &s->screen, black);
        s->into = -1;
        leave(s);
    }
    s->open = false;
    s->turn++;
    s->broken = true;
    if (s->chain) {
        const VkImage to = s->shown[s->at];
        const VkOffset3D end = {(int32_t)s->wide, (int32_t)s->high, 1};
        VkImageBlit copy = {0};
        copy.srcSubresource = copy.dstSubresource = (VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
        copy.srcOffsets[1] = copy.dstOffsets[1] = end;
        turn_image(f->commands, to, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        /* This turns linear light into the screen's. */
        vkCmdBlitImage(f->commands, s->screen.color.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, to, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy, VK_FILTER_NEAREST);
        turn_image(f->commands, to, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR);
    }
    if (s->back) {
        VkBufferImageCopy all = {0};
        all.imageSubresource = (VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
        all.imageExtent = (VkExtent3D){s->screen.wide, s->screen.high, 1};
        vkCmdCopyImageToBuffer(f->commands, s->screen.color.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, s->back->buffer, 1, &all);
        const VkMemoryBarrier host = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, NULL, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_HOST_READ_BIT};
        vkCmdPipelineBarrier(f->commands, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &host, 0, NULL, 0, NULL);
    }
    if (!good(vkEndCommandBuffer(f->commands), "vkEndCommandBuffer")) return false;
    const VkPipelineStageFlags all = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    VkSubmitInfo info = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
    info.commandBufferCount = 1;
    info.pCommandBuffers = &f->commands;
    if (s->chain) {
        info.waitSemaphoreCount = info.signalSemaphoreCount = 1;
        info.pWaitSemaphores = &f->taken;
        info.pWaitDstStageMask = &all;
        info.pSignalSemaphores = &s->finished[s->at];
    }
    vkResetFences(g_device, 1, &f->done);
    if (!good(vkQueueSubmit(g_queue, 1, &info, f->done), "vkQueueSubmit")) return false;
    s->broken = false;
    if (s->surface && !s->chain) rest();
    if (!s->chain) return true;
    const VkPresentInfoKHR show = {VK_STRUCTURE_TYPE_PRESENT_INFO_KHR, NULL, 1, &s->finished[s->at], 1, &s->chain, &s->at, NULL};
    const VkResult got = vkQueuePresentKHR(g_queue, &show);
    s->stale = got == VK_SUBOPTIMAL_KHR || got == VK_ERROR_OUT_OF_DATE_KHR;
    s->broken = !s->stale && !good(got, "vkQueuePresentKHR");
    return !s->broken;
}

/* The value of a half float, from 0 to 1, as eight bits of sRGB. */
static uint32_t shown(uint16_t half) {
    const uint32_t power = half >> 10 & 31, part = half & 1023;
    if (half >> 15 || (power == 31 && part)) return 0;
    double v = power ? ldexp(1 + part / 1024.0, (int)power - 15) : ldexp(part / 1024.0, -14);
    if (v > 1) v = 1;
    v = v <= 0.0031308 ? v * 12.92 : 1.055 * pow(v, 1 / 2.4) - 0.055;
    return (uint32_t)(v * 255 + 0.5);
}

bool vyrn_scene_read(int64_t id, uint32_t* pixels, int64_t n) {
    struct scene* s = find(id);
    if (!s || !s->back || !s->turn || s->open || n < (int64_t)s->screen.wide * s->screen.high) return because("there is no picture to read");
    if (!good(vkWaitForFences(g_device, 1, &s->frames[(s->turn - 1) % AHEAD].done, VK_TRUE, UINT64_MAX), "vkWaitForFences")) return false;
    const uint16_t* from = (const uint16_t*)s->back->at;
    for (int64_t i = 0; i < (int64_t)s->screen.wide * s->screen.high; i++, from += 4) pixels[i] = shown(from[0]) << 16 | shown(from[1]) << 8 | shown(from[2]);
    return true;
}
