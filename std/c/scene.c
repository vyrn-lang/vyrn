/* Draws with shaders: the C of `std/graphics/scene`. The device and its queue are those of `gpu.c`, so a
   draw and a kernel share one. The module's side of the contract is `std/gpu/spirv`. Each failure is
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
    X(vkCmdBindDescriptorSets) X(vkCmdDraw) X(vkCmdPipelineBarrier) X(vkCmdBlitImage) X(vkCmdCopyImageToBuffer) \
    X(vkCmdCopyBufferToImage) X(vkQueueWaitIdle) X(vkCmdPushConstants)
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
/* The bindings a shader has (`std/gpu/spirv`): in set 0 the slots and arrays, and in set 1 the list of
   pictures and the ways to read one. From its low bits up a `Picture` is its way (2 bits),
   its place in the list (10) and the renderer (20). */
#define MOST_ARRAYS 15
/* The binding of set 0 where a shader leaves the number of a text for a check that failed. Each
   pipeline has its own word, as far from the next as any device asks. */
#define REPORTS 15
#define APART 256
/* The most groups of mesh or task shaders of one command that every device takes. */
#define MOST_GROUPS 65535
/* A picture takes up to three pieces of memory, and some devices give a program no more than 4096. */
#define MOST_PICTURES 1023
#define MOST_PIPELINES 1024
/* The most pictures one draw goes into, which every device takes. */
#define MOST_LAYERS 4
#define SETS 256
#define LISTS 16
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
    /* Whether it has something to read. */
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
    struct room *rooms, *reports;
    struct sets *sets, *lists;
};

struct scene {
    struct scene* next;
    int64_t id;
    uint32_t samples;
    int32_t sync, got_sync;
    VkPhysicalDeviceMemoryProperties memory;
    /* The most bytes of one array that a shader reads. */
    uint32_t largest;
    VkDescriptorSetLayout layout_of_set, layout_of_list;
    VkPipelineLayout layout;
    VkSampler samplers[4];
    VkPipeline pipelines[MOST_PIPELINES];
    int32_t styles[MOST_PIPELINES];
    /* The modules, for the texts of their checks, with their words first. */
    uint32_t* modules[MOST_PIPELINES];
    int32_t pipeline_count;
    /* The pictures a program draws into, and the one that is shown. */
    struct picture pictures[MOST_PICTURES], screen;
    int32_t picture_count, most_pictures;
    /* The list a shader reads, one longer than the pictures. */
    VkDescriptorImageInfo listed[MOST_PICTURES + 1];
    /* One black pixel, in the place of a picture with nothing in it yet, of the one being drawn and of
       every number past the last. */
    struct picture blank;
    /* The set of the pictures, NULL where one of them changed since. */
    VkDescriptorSet list;
    struct frame frames[AHEAD];
    uint32_t turn;
    /* The window's own pictures, where there is a window. */
    VkSurfaceKHR surface;
    VkSwapchainKHR chain;
    VkImage shown[MOST_SHOWN];
    VkSemaphore finished[MOST_SHOWN];
    uint32_t shown_count, at, wide, high;
    bool stale, open, broken, failed;
    /* Whether the program asks for a picture brighter than white, whether the window takes one, and how
       bright white is in it. */
    bool bright, got_bright;
    float white;
    /* Where the last frame of a renderer with no window is copied to. */
    struct room* back;
    /* When it opened, the frame before began, and the one now. */
    double opened, before, now;
    /* The pictures being drawn into, -1 for the screen, and what is drawn next. */
    int32_t into[MOST_LAYERS], layers, pipeline;
    int64_t count;
};

static struct scene* g_scenes;
static struct vyrn_gpu_shared* g_gpu;
static VkInstance g_instance;
static VkPhysicalDevice g_physical;
static VkDevice g_device;
static VkQueue g_queue;
static char g_why[256];
#define NO_MEMORY "the program has no memory left"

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
static bool take(struct vyrn_gpu_shared* from) {
    if (g_device) return g_device == (VkDevice)from->device || because("a program draws on one GPU");
    if (!from->device) return because("the GPU could not be opened");
    if (!from->draws) return because("the GPU's driver cannot draw (Vulkan 1.2 with VK_KHR_dynamic_rendering)");
    const PFN_vkGetInstanceProcAddr get = (PFN_vkGetInstanceProcAddr)from->get;
    g_gpu = from;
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
    if (!r) return because(NO_MEMORY), NULL;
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

static bool new_image(const struct scene* s, struct image* i, uint32_t wide, uint32_t high, uint32_t samples, uint32_t levels, VkFormat format, VkImageUsageFlags use) {
    const VkImageAspectFlags of = format == DEPTH ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT;
    VkImageCreateInfo info = {VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
    info.imageType = VK_IMAGE_TYPE_2D;
    info.format = format;
    info.extent = (VkExtent3D){wide, high, 1};
    info.mipLevels = levels;
    info.arrayLayers = 1;
    info.samples = (VkSampleCountFlagBits)samples;
    info.usage = use;
    if (!good(vkCreateImage(g_device, &info, NULL, &i->image), "vkCreateImage")) return false;
    VkMemoryRequirements needs;
    vkGetImageMemoryRequirements(g_device, i->image, &needs);
    VkImageViewCreateInfo view = {VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
    view.image = i->image;
    view.viewType = VK_IMAGE_VIEW_TYPE_2D;
    view.format = format;
    view.subresourceRange = (VkImageSubresourceRange){of, 0, levels, 0, 1};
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
    if (new_image(s, &p->color, wide, high, 1, 1, COLOR, use | VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT) &&
        (s->samples == 1 || new_image(s, &p->many, wide, high, s->samples, 1, COLOR, use)) &&
        new_image(s, &p->depth, wide, high, s->samples, 1, DEPTH, VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT))
        return true;
    drop_picture(p);
    return false;
}

static void turn_level(VkCommandBuffer to, VkImage image, VkImageAspectFlags of, uint32_t level, uint32_t levels, VkImageLayout from, VkImageLayout into) {
    const VkImageMemoryBarrier b = {
        VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, NULL, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT,
        from, into, VK_QUEUE_FAMILY_IGNORED, VK_QUEUE_FAMILY_IGNORED, image, {of, level, levels, 0, 1}};
    vkCmdPipelineBarrier(to, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0, NULL, 0, NULL, 1, &b);
}

static void turn_image(VkCommandBuffer to, VkImage image, VkImageAspectFlags of, VkImageLayout from, VkImageLayout into) {
    turn_level(to, image, of, 0, 1, from, into);
}

/* A picture of the program's pixels `0xAARRGGBB`, each level of which has half the sides of the one
   before. It waits for the GPU, as a program does before its first frame. */
static bool filled_picture(const struct scene* s, struct picture* p, const uint32_t* pixels, uint32_t wide, uint32_t high, bool colors) {
    const VkImageAspectFlags color = VK_IMAGE_ASPECT_COLOR_BIT;
    const VkImageLayout from = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, to = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    uint32_t levels = 1;
    while ((wide | high) >> levels) levels++;
    p->wide = wide;
    p->high = high;
    const VkDeviceSize size = (VkDeviceSize)wide * high * 4;
    struct room* r = new_room(s, size, VK_BUFFER_USAGE_TRANSFER_SRC_BIT, 0);
    if (!r) return false;
    memcpy(r->at, pixels, size);
    VkCommandPool pool = VK_NULL_HANDLE;
    VkCommandBuffer c;
    const VkCommandPoolCreateInfo pools = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, NULL, 0, g_gpu->family};
    const VkCommandBufferBeginInfo once = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, NULL, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, NULL};
    bool made = new_image(s, &p->color, wide, high, 1, levels, colors ? VK_FORMAT_B8G8R8A8_SRGB : VK_FORMAT_B8G8R8A8_UNORM,
                          VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT) &&
                good(vkCreateCommandPool(g_device, &pools, NULL, &pool), "vkCreateCommandPool");
    const VkCommandBufferAllocateInfo commands = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, NULL, pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1};
    made = made && good(vkAllocateCommandBuffers(g_device, &commands, &c), "vkAllocateCommandBuffers") && good(vkBeginCommandBuffer(c, &once), "vkBeginCommandBuffer");
    if (made) {
        turn_level(c, p->color.image, color, 0, levels, VK_IMAGE_LAYOUT_UNDEFINED, to);
        VkBufferImageCopy all = {0};
        all.imageSubresource = (VkImageSubresourceLayers){color, 0, 0, 1};
        all.imageExtent = (VkExtent3D){wide, high, 1};
        vkCmdCopyBufferToImage(c, r->buffer, p->color.image, to, 1, &all);
        for (uint32_t i = 1; i < levels; i++) {
            turn_level(c, p->color.image, color, i - 1, 1, to, from);
            const int32_t w = (int32_t)wide >> (i - 1), h = (int32_t)high >> (i - 1);
            const VkImageBlit half = {{color, i - 1, 0, 1}, {{0, 0, 0}, {w ? w : 1, h ? h : 1, 1}}, {color, i, 0, 1}, {{0, 0, 0}, {w > 1 ? w / 2 : 1, h > 1 ? h / 2 : 1, 1}}};
            vkCmdBlitImage(c, p->color.image, from, p->color.image, to, 1, &half, VK_FILTER_LINEAR);
        }
        if (levels > 1) turn_level(c, p->color.image, color, 0, levels - 1, from, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
        turn_level(c, p->color.image, color, levels - 1, 1, to, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
        VkSubmitInfo info = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
        info.commandBufferCount = 1;
        info.pCommandBuffers = &c;
        made = good(vkEndCommandBuffer(c), "vkEndCommandBuffer") && good(vkQueueSubmit(g_queue, 1, &info, VK_NULL_HANDLE), "vkQueueSubmit");
        vkQueueWaitIdle(g_queue);
    }
    if (pool) vkDestroyCommandPool(g_device, pool, NULL);
    drop_room(r);
    p->drawn = made;
    if (!made) drop_picture(p);
    return made;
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
    const PFN_vkGetInstanceProcAddr get = (PFN_vkGetInstanceProcAddr)g_gpu->get;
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

/* A format that turns linear light into the screen's as it is written, or one of linear light that
   goes on above white. */
static bool format_of(struct scene* s, VkSurfaceFormatKHR* out) {
    VkSurfaceFormatKHR some[256];
    uint32_t n = 256;
    vkGetPhysicalDeviceSurfaceFormatsKHR(g_physical, s->surface, &n, some);
    s->got_bright = false;
    for (uint32_t i = 0; s->bright && i < n; i++)
        if (some[i].format == COLOR && some[i].colorSpace == VK_COLOR_SPACE_EXTENDED_SRGB_LINEAR_EXT) {
            *out = some[i];
            return s->got_bright = true;
        }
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

/* Makes the window's pictures for its size, which is 0 where the user minimized it or the program let
   go of it. */
static bool new_chain(struct scene* s, uint32_t wide, uint32_t high) {
    VkSurfaceCapabilitiesKHR can;
    VkSurfaceFormatKHR format;
    vkDeviceWaitIdle(g_device);
    if (!good(vkGetPhysicalDeviceSurfaceCapabilitiesKHR(g_physical, s->surface, &can), "the window's size")) return false;
    if (wide && high && can.currentExtent.width != UINT32_MAX) {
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
    const VkResult got = vkGetSwapchainImagesKHR(g_device, s->chain, &s->shown_count, s->shown);
    if (got == VK_INCOMPLETE) return because("the window takes turns with more than %d pictures", MOST_SHOWN);
    if (!good(got, "vkGetSwapchainImagesKHR")) return false;
    const VkSemaphoreCreateInfo semaphore = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    for (uint32_t i = 0; i < s->shown_count; i++)
        if (!good(vkCreateSemaphore(g_device, &semaphore, NULL, &s->finished[i]), "vkCreateSemaphore")) return false;
    if (s->screen.wide == wide && s->screen.high == high) return true;
    drop_picture(&s->screen);
    return new_picture(s, &s->screen, wide, high);
}

/* The renderer. */

static void drop_sets(struct sets* d) {
    while (d) {
        struct sets* next = d->next;
        vkDestroyDescriptorPool(g_device, d->pool, NULL);
        free(d);
        d = next;
    }
}

/* Says that the open frame of `s` is on the queue, or never will be. */
static void settle(struct scene* s) {
    s->open = false;
    if (!--g_gpu->open) g_gpu->drawn(g_gpu->gpu);
}

static void close_scene(struct scene* s) {
    vkDeviceWaitIdle(g_device);
    if (s->open) settle(s);
    g_gpu->renderers--;
    for (int i = 0; i < AHEAD; i++) {
        struct frame* f = &s->frames[i];
        while (f->rooms) {
            struct room* next = f->rooms->next;
            drop_room(f->rooms);
            f->rooms = next;
        }
        if (f->reports) drop_room(f->reports);
        drop_sets(f->sets);
        drop_sets(f->lists);
        if (f->taken) vkDestroySemaphore(g_device, f->taken, NULL);
        if (f->done) vkDestroyFence(g_device, f->done, NULL);
        if (f->pool) vkDestroyCommandPool(g_device, f->pool, NULL);
    }
    for (int32_t i = 0; i < s->pipeline_count; i++) {
        vkDestroyPipeline(g_device, s->pipelines[i], NULL);
        free(s->modules[i]);
    }
    for (int32_t i = 0; i < s->picture_count; i++) drop_picture(&s->pictures[i]);
    drop_picture(&s->screen);
    drop_picture(&s->blank);
    if (s->back) drop_room(s->back);
    for (int i = 0; i < 4; i++)
        if (s->samplers[i]) vkDestroySampler(g_device, s->samplers[i], NULL);
    if (s->layout) vkDestroyPipelineLayout(g_device, s->layout, NULL);
    if (s->layout_of_set) vkDestroyDescriptorSetLayout(g_device, s->layout_of_set, NULL);
    if (s->layout_of_list) vkDestroyDescriptorSetLayout(g_device, s->layout_of_list, NULL);
    if (s->surface) {
        drop_chain(s);
        vkDestroySurfaceKHR(g_instance, s->surface, NULL);
    }
    free(s);
}

static bool new_frame(const struct scene* s, struct frame* f) {
    const VkCommandPoolCreateInfo pool = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, NULL, 0, g_gpu->family};
    const VkFenceCreateInfo fence = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, NULL, VK_FENCE_CREATE_SIGNALED_BIT};
    const VkSemaphoreCreateInfo semaphore = {VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    if (!good(vkCreateCommandPool(g_device, &pool, NULL, &f->pool), "vkCreateCommandPool")) return false;
    const VkCommandBufferAllocateInfo commands = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, NULL, f->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, 1};
    f->reports = new_room(s, MOST_PIPELINES * APART, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, VK_MEMORY_PROPERTY_HOST_CACHED_BIT);
    if (!f->reports) return false;
    memset(f->reports->at, 0, MOST_PIPELINES * APART);
    return good(vkAllocateCommandBuffers(g_device, &commands, &f->commands), "vkAllocateCommandBuffers") &&
           good(vkCreateFence(g_device, &fence, NULL, &f->done), "vkCreateFence") &&
           good(vkCreateSemaphore(g_device, &semaphore, NULL, &f->taken), "vkCreateSemaphore");
}

/* What a command hands its shaders (`std/gpu/spirv`): the first patch, how many there are, and how bright
   the first picture is drawn, and the number of pictures. */
struct pushed {
    uint64_t from, count;
    float bright;
    uint32_t apart;
    uint64_t pictures;
};

static VkShaderStageFlags pushes(void) { return VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT | (g_gpu->meshes ? VK_SHADER_STAGE_MESH_BIT_EXT | VK_SHADER_STAGE_TASK_BIT_EXT : 0); }

static bool new_layout(struct scene* s) {
    VkDescriptorSetLayoutBinding some[MOST_ARRAYS + 1] = {0};
    for (uint32_t i = 0; i <= MOST_ARRAYS; i++)
        some[i] = (VkDescriptorSetLayoutBinding){i, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1, VK_SHADER_STAGE_ALL, NULL};
    VkDescriptorSetLayoutCreateInfo set = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    set.bindingCount = MOST_ARRAYS + 1;
    set.pBindings = some;
    if (!good(vkCreateDescriptorSetLayout(g_device, &set, NULL, &s->layout_of_set), "vkCreateDescriptorSetLayout")) return false;
    /* Bit 0 of a way: the nearest pixel and no mean of four. Bit 1: the picture repeats. */
    for (int i = 0; i < 4; i++) {
        VkSamplerCreateInfo way = {VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO};
        way.magFilter = i & 1 ? VK_FILTER_NEAREST : VK_FILTER_LINEAR;
        way.minFilter = VK_FILTER_LINEAR;
        way.mipmapMode = VK_SAMPLER_MIPMAP_MODE_LINEAR;
        way.maxLod = VK_LOD_CLAMP_NONE;
        way.addressModeU = way.addressModeV = way.addressModeW = i & 2 ? VK_SAMPLER_ADDRESS_MODE_REPEAT : VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
        if (!good(vkCreateSampler(g_device, &way, NULL, &s->samplers[i]), "vkCreateSampler")) return false;
    }
    const VkDescriptorSetLayoutBinding lists[2] = {
        {0, VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, (uint32_t)s->most_pictures + 1, VK_SHADER_STAGE_ALL, NULL},
        {1, VK_DESCRIPTOR_TYPE_SAMPLER, 4, VK_SHADER_STAGE_ALL, s->samplers}};
    /* What lies past the last picture is never read, and never written either. */
    const VkDescriptorBindingFlags some_bound[2] = {VK_DESCRIPTOR_BINDING_PARTIALLY_BOUND_BIT, 0};
    const VkDescriptorSetLayoutBindingFlagsCreateInfo flags = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO, NULL, 2, some_bound};
    set.pNext = &flags;
    set.bindingCount = 2;
    set.pBindings = lists;
    if (!good(vkCreateDescriptorSetLayout(g_device, &set, NULL, &s->layout_of_list), "vkCreateDescriptorSetLayout")) return false;
    const VkDescriptorSetLayout both[2] = {s->layout_of_set, s->layout_of_list};
    VkPipelineLayoutCreateInfo layout = {VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    layout.setLayoutCount = 2;
    layout.pSetLayouts = both;
    const VkPushConstantRange first = {pushes(), 0, sizeof(struct pushed)};
    layout.pushConstantRangeCount = 1;
    layout.pPushConstantRanges = &first;
    return good(vkCreatePipelineLayout(g_device, &layout, NULL, &s->layout), "vkCreatePipelineLayout");
}

/* Whether a picture may have `wide` by `high` pixels. */
static bool sized(const VkPhysicalDeviceProperties* of, int64_t wide, int64_t high) {
    const int64_t most = of->limits.maxImageDimension2D;
    return (wide >= 1 && high >= 1 && wide <= most && high <= most) || because("a picture on this GPU has sides of 1 to %d pixels", (int)most);
}

/* How many pictures a list holds on this device, beside the blank one and the other bindings. */
static int32_t most_pictures(const VkPhysicalDeviceLimits* of) {
    const uint32_t others = MOST_ARRAYS + 1 + 4 + MOST_LAYERS;
    uint32_t most = MOST_PICTURES + 1;
    if (most > of->maxPerStageDescriptorSampledImages) most = of->maxPerStageDescriptorSampledImages;
    if (most > of->maxDescriptorSetSampledImages) most = of->maxDescriptorSetSampledImages;
    if (most > of->maxPerStageResources - others) most = of->maxPerStageResources - others;
    return (int32_t)most - 1;
}

int64_t vyrn_scene_open(int64_t shared, int32_t system, int64_t display, int64_t window, int64_t wide, int64_t high, int32_t samples, int32_t sync, bool bright) {
    static int64_t last;
    if (!shared) return because("the GPU could not be opened");
    if (!take((struct vyrn_gpu_shared*)(intptr_t)shared)) return 0;
    VkPhysicalDeviceProperties of;
    vkGetPhysicalDeviceProperties(g_physical, &of);
    if (!system && !sized(&of, wide, high)) return 0;
    struct scene* s = calloc(1, sizeof *s);
    if (!s) return because(NO_MEMORY);
    vkGetPhysicalDeviceMemoryProperties(g_physical, &s->memory);
    /* The device's own most, where the program asks for more. */
    const VkSampleCountFlags can = of.limits.framebufferColorSampleCounts & of.limits.framebufferDepthSampleCounts;
    s->most_pictures = most_pictures(&of.limits);
    s->largest = of.limits.maxStorageBufferRange;
    for (s->samples = (uint32_t)samples; s->samples > 1 && !(can & s->samples);) s->samples >>= 1;
    s->sync = sync;
    s->bright = bright;
    s->white = 1;
    static const uint32_t black = 0xff000000;
    g_gpu->renderers++;
    bool made = new_layout(s) && filled_picture(s, &s->blank, &black, 1, 1, true);
    for (int i = 0; made && i < AHEAD; i++) made = new_frame(s, &s->frames[i]);
    if (made && system && !g_gpu->shows) {
        made = because("the GPU's driver shows nothing in a window");
    } else if (made && system) {
        VkBool32 shows = VK_FALSE;
        s->surface = surface_of(system, display, window);
        made = s->surface && good(vkGetPhysicalDeviceSurfaceSupportKHR(g_physical, g_gpu->family, s->surface, &shows), "the window");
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
    case VYRN_SCENE_FAILED: return s->failed;
    case VYRN_SCENE_BRIGHT: return s->got_bright;
    case VYRN_SCENE_MESH: return g_gpu->meshes && vkCmdDrawMeshTasksEXT != NULL;
    }
    return 0;
}

int32_t vyrn_scene_pipeline(int64_t id, const uint8_t* code, int64_t n, int32_t style) {
    struct scene* s = find(id);
    if (!s) return -1;
    if (s->pipeline_count == MOST_PIPELINES) return because("a renderer has at most %d pipelines", MOST_PIPELINES) - 1;
    VkShaderModuleCreateInfo info = {VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
    size_t len = (size_t)n;
    if (!g_gpu->pick(g_gpu->gpu, &code, &len)) return because("the GPU has no form of the shaders to run") - 1;
    /* A module is words, and the program's bytes may lie anywhere. */
    uint32_t* words = malloc(len + 4);
    if (!words) return because(NO_MEMORY) - 1;
    words[0] = (uint32_t)(len / 4);
    memcpy(words + 1, code, len);
    info.codeSize = len;
    info.pCode = words + 1;
    VkShaderModule module;
    const bool loaded = good(vkCreateShaderModule(g_device, &info, NULL, &module), "vkCreateShaderModule");
    if (!loaded) {
        free(words);
        return -1;
    }
    const bool mesh = style & VYRN_STYLE_MESH, sparse = mesh && style & VYRN_STYLE_SPARSE, blend = style & (VYRN_STYLE_MIXED | VYRN_STYLE_ADDED);
    const VkPipelineShaderStageCreateInfo stages[3] = {
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, mesh ? VK_SHADER_STAGE_MESH_BIT_EXT : VK_SHADER_STAGE_VERTEX_BIT, module, VYRN_ENTRY_CORNER, NULL},
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, VK_SHADER_STAGE_FRAGMENT_BIT, module, VYRN_ENTRY_PIXEL, NULL},
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, VK_SHADER_STAGE_TASK_BIT_EXT, module, VYRN_ENTRY_SIEVE, NULL}};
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
    /* Every device takes several pictures that mix in one way. */
    const uint32_t layers = (uint32_t)(style / VYRN_STYLE_LAYER) + 1;
    if (layers > MOST_LAYERS) return because("a draw goes into at most %d pictures", MOST_LAYERS) - 1;
    const VkPipelineColorBlendAttachmentState alike[MOST_LAYERS] = {mix, mix, mix, mix};
    VkPipelineColorBlendStateCreateInfo mixes = {VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    mixes.attachmentCount = layers;
    mixes.pAttachments = alike;
    const VkFormat color[MOST_LAYERS] = {COLOR, COLOR, COLOR, COLOR};
    const VkPipelineRenderingCreateInfo into = {VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO, NULL, 0, layers, color, DEPTH, VK_FORMAT_UNDEFINED};
    VkGraphicsPipelineCreateInfo all = {VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    all.pNext = &into;
    all.stageCount = sparse ? 3 : 2;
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
    if (!made) {
        free(words);
        return -1;
    }
    s->modules[s->pipeline_count] = words;
    s->styles[s->pipeline_count] = style;
    return s->pipeline_count++;
}

/* Room for one picture more, of `wide` by `high` pixels. */
static struct picture* next_picture(struct scene* s, int64_t wide, int64_t high) {
    if (!s) return NULL;
    VkPhysicalDeviceProperties of;
    vkGetPhysicalDeviceProperties(g_physical, &of);
    if (s->picture_count == s->most_pictures) return because("a renderer on this GPU has at most %d pictures", s->most_pictures), NULL;
    if (!sized(&of, wide, high)) return NULL;
    s->list = VK_NULL_HANDLE;
    return &s->pictures[s->picture_count];
}

int32_t vyrn_scene_picture(int64_t id, int64_t wide, int64_t high) {
    struct scene* s = find(id);
    struct picture* p = next_picture(s, wide, high);
    return p && new_picture(s, p, (uint32_t)wide, (uint32_t)high) ? s->picture_count++ : -1;
}

int32_t vyrn_scene_filled(int64_t id, const uint32_t* pixels, int64_t n, int64_t wide, bool colors) {
    struct scene* s = find(id);
    if (wide < 1 || n % wide) return because("a picture whose last row is short") - 1;
    struct picture* p = next_picture(s, wide, n / wide);
    return p && filled_picture(s, p, pixels, (uint32_t)wide, (uint32_t)(n / wide), colors) ? s->picture_count++ : -1;
}

/* A frame. */

/* What the queue did before is done and seen before what comes next. */
static void order(VkCommandBuffer to, VkPipelineStageFlags also) {
    const VkMemoryBarrier all = {VK_STRUCTURE_TYPE_MEMORY_BARRIER, NULL, VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
    vkCmdPipelineBarrier(to, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT | also, 0, 1, &all, 0, NULL, 0, NULL);
}

static void empty(struct sets* d) {
    for (; d; d = d->next) {
        vkResetDescriptorPool(g_device, d->pool, 0);
        d->used = 0;
    }
}

/* Whether every check of the shaders passed in the frame `f`, which is done. */
static bool passed(struct scene* s, struct frame* f) {
    for (int32_t i = 0; i < s->pipeline_count; i++) {
        uint32_t* word = (uint32_t*)(f->reports->at + i * APART);
        if (!*word) continue;
        because("%s", vyrn_text_of(s->modules[i] + 1, s->modules[i][0], *word));
        *word = 0;
        s->failed = true;
        return false;
    }
    return true;
}

bool vyrn_scene_next(int64_t id, int32_t wide, int32_t high, double white) {
    struct scene* s = find(id);
    if (!s) return false;
    if (s->broken) return false;
    if (s->open) return because("the frame before is still open");
    /* From here on a failure leaves the frame half done, so there is no other. */
    s->broken = true;
    struct frame* f = &s->frames[s->turn % AHEAD];
    if (!good(vkWaitForFences(g_device, 1, &f->done, VK_TRUE, UINT64_MAX), "vkWaitForFences") || !passed(s, f)) return false;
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
    empty(f->sets);
    empty(f->lists);
    s->list = VK_NULL_HANDLE;
    vkResetCommandPool(g_device, f->pool, 0);
    const VkCommandBufferBeginInfo once = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, NULL, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, NULL};
    if (!good(vkBeginCommandBuffer(f->commands, &once), "vkBeginCommandBuffer")) return false;
    order(f->commands, 0);
    s->white = s->got_bright ? (float)white : 1;
    s->screen.drawn = false;
    s->layers = 0;
    s->open = true;
    g_gpu->open++;
    s->before = s->now;
    s->now = seconds();
    s->broken = false;
    if (!s->turn) s->opened = s->before = s->now;
    return true;
}

static struct picture* picture_of(struct scene* s, int32_t i) { return i < 0 ? &s->screen : &s->pictures[i]; }

/* Ends what is being drawn. What comes later reads the picture. */
static void leave(struct scene* s) {
    if (!s->layers) return;
    const VkCommandBuffer to = s->frames[s->turn % AHEAD].commands;
    vkCmdEndRenderingKHR(to);
    for (int32_t i = 0; i < s->layers; i++)
        turn_image(to, picture_of(s, s->into[i])->color.image, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                   s->into[i] < 0 ? VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
    s->layers = 0;
}

/* Begins to draw into the `n` pictures `into`, the first over the color `rgb` and the others over 0. */
static void enter(struct scene* s, const int32_t* into, int32_t n, const float* rgb) {
    const VkCommandBuffer to = s->frames[s->turn % AHEAD].commands;
    /* The depth is that of the first. */
    struct picture* p = picture_of(s, into[0]);
    const VkImageLayout colors = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL, depths = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    turn_image(to, p->depth.image, VK_IMAGE_ASPECT_DEPTH_BIT, VK_IMAGE_LAYOUT_UNDEFINED, depths);
    VkRenderingAttachmentInfo each[MOST_LAYERS] = {0};
    for (int32_t i = 0; i < n; i++) {
        struct picture* one = picture_of(s, into[i]);
        VkRenderingAttachmentInfo* color = &each[i];
        turn_image(to, one->color.image, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_UNDEFINED, colors);
        if (one->many.image) turn_image(to, one->many.image, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_UNDEFINED, colors);
        color->sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO;
        color->imageView = one->many.image ? one->many.view : one->color.view;
        color->imageLayout = colors;
        color->loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
        color->storeOp = one->many.image ? VK_ATTACHMENT_STORE_OP_DONT_CARE : VK_ATTACHMENT_STORE_OP_STORE;
        const float bright = into[i] < 0 ? s->white : 1;
        if (!i) color->clearValue.color = (VkClearColorValue){{rgb[0] * bright, rgb[1] * bright, rgb[2] * bright, 1}};
        if (one->many.image) {
            color->resolveMode = VK_RESOLVE_MODE_AVERAGE_BIT;
            color->resolveImageView = one->color.view;
            color->resolveImageLayout = colors;
        }
        one->drawn = true;
        s->into[i] = into[i];
    }
    s->layers = n;
    VkRenderingAttachmentInfo depth = {VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO};
    depth.imageView = p->depth.view;
    depth.imageLayout = depths;
    depth.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR;
    depth.storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
    const VkRect2D whole = {{0, 0}, {p->wide, p->high}};
    VkRenderingInfo info = {VK_STRUCTURE_TYPE_RENDERING_INFO};
    info.renderArea = whole;
    info.layerCount = 1;
    info.colorAttachmentCount = (uint32_t)n;
    info.pColorAttachments = each;
    info.pDepthAttachment = &depth;
    vkCmdBeginRenderingKHR(to, &info);
    /* A greater `y` is higher, so the rows count from the last. */
    const VkViewport view = {0, (float)p->high, (float)p->wide, -(float)p->high, 0, 1};
    vkCmdSetViewport(to, 0, 1, &view);
    vkCmdSetScissor(to, 0, 1, &whole);
}

static const int32_t g_screen = -1;

bool vyrn_scene_into(int64_t id, const int32_t* pictures, int64_t n, double red, double green, double blue) {
    struct scene* s = find(id);
    if (!s || !s->open) return because("there is no open frame");
    if (n > MOST_LAYERS) return because("a draw goes into at most %d pictures", MOST_LAYERS);
    for (int64_t i = 0; i < n; i++) {
        const int32_t one = pictures[i];
        if (one < 0 || one >= s->picture_count || !s->pictures[one].depth.image) return because("a picture that `target` did not make");
        if (s->pictures[one].wide != s->pictures[pictures[0]].wide || s->pictures[one].high != s->pictures[pictures[0]].high) return because("pictures of two sizes in one draw");
        for (int64_t k = 0; k < i; k++)
            if (pictures[k] == one) return because("one picture twice in a draw");
    }
    const float rgb[3] = {(float)red, (float)green, (float)blue};
    leave(s);
    if (n) enter(s, pictures, (int32_t)n, rgb);
    else enter(s, &g_screen, 1, rgb);
    s->list = VK_NULL_HANDLE;
    return true;
}

bool vyrn_scene_draw(int64_t id, int32_t pipeline, int64_t count) {
    struct scene* s = find(id);
    if (!s || !s->open) return because("there is no open frame");
    if (pipeline < 0 || pipeline >= s->pipeline_count) return because("a pipeline of another renderer");
    if (count < 0 || count > UINT32_MAX) return because("a draw of %lld corners, and %u is the most", (long long)count, UINT32_MAX);
    static const float black[3];
    if (!s->layers) enter(s, &g_screen, 1, black);
    if (s->layers != s->styles[pipeline] / VYRN_STYLE_LAYER + 1) return because("the pipeline has %d layers, and the pictures to draw into are %d", (int)(s->styles[pipeline] / VYRN_STYLE_LAYER + 1), (int)s->layers);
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

/* A set of `layout` out of `*from`, which holds `each` descriptors of the kind `kind`. */
static VkDescriptorSet new_set(struct sets** from, VkDescriptorSetLayout layout, uint32_t room, VkDescriptorType kind, uint32_t each) {
    if (!*from || (*from)->used == room) {
        /* One with room is behind the first where an earlier frame drew more. */
        struct sets** at = from;
        while (*at && (*at)->used == room) at = &(*at)->next;
        struct sets* d = *at;
        if (d) {
            *at = d->next;
        } else {
            d = calloc(1, sizeof *d);
            if (!d) return because(NO_MEMORY), VK_NULL_HANDLE;
            const VkDescriptorPoolSize sizes[2] = {{kind, room * each}, {VK_DESCRIPTOR_TYPE_SAMPLER, room * 4}};
            const VkDescriptorPoolCreateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO, NULL, 0, room, 2, sizes};
            if (!good(vkCreateDescriptorPool(g_device, &info, NULL, &d->pool), "vkCreateDescriptorPool")) {
                free(d);
                return VK_NULL_HANDLE;
            }
        }
        d->next = *from;
        *from = d;
    }
    VkDescriptorSet set;
    const VkDescriptorSetAllocateInfo info = {VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO, NULL, (*from)->pool, 1, &layout};
    if (!good(vkAllocateDescriptorSets(g_device, &info, &set), "vkAllocateDescriptorSets")) return VK_NULL_HANDLE;
    (*from)->used++;
    return set;
}

static bool draws_into(const struct scene* s, int32_t picture) {
    for (int32_t i = 0; i < s->layers; i++)
        if (s->into[i] == picture) return true;
    return false;
}

/* The pictures a shader reads while others are drawn. */
static VkDescriptorSet list_of(struct scene* s, struct frame* f) {
    if (s->list) return s->list;
    const VkDescriptorSet set = new_set(&f->lists, s->layout_of_list, LISTS, VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, (uint32_t)s->most_pictures + 1);
    if (!set) return set;
    for (int32_t i = 0; i <= s->picture_count; i++) {
        const bool reads = i < s->picture_count && s->pictures[i].drawn && !draws_into(s, i);
        s->listed[i] = (VkDescriptorImageInfo){VK_NULL_HANDLE, reads ? s->pictures[i].color.view : s->blank.color.view, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
    }
    const VkWriteDescriptorSet all = {VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, set, 0, 0, (uint32_t)s->picture_count + 1, VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, s->listed, NULL, NULL};
    vkUpdateDescriptorSets(g_device, 1, &all, 0, NULL);
    return s->list = set;
}

int32_t vyrn_scene_work(const int64_t* work, int64_t words) {
    struct scene* s = find(work[VYRN_WORK_DEVICE]);
    if (!s) return 0;
    if (!s->layers) return because("there is no open frame");
    struct frame* f = &s->frames[s->turn % AHEAD];
    const uint8_t* memory = (const uint8_t*)work - (size_t)work[VYRN_WORK_AT];
    const VkDescriptorSet sets[2] = {new_set(&f->sets, s->layout_of_set, SETS, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, MOST_ARRAYS + 1), list_of(s, f)};
    if (!sets[0] || !sets[1]) return 0;
    VkDescriptorBufferInfo arrays[MOST_ARRAYS];
    uint32_t n = 0, number;
    memcpy(&number, memory + (size_t)work[VYRN_WORK_NUMBER], sizeof number);
    for (int64_t at = VYRN_WORK_SPANS; at + 3 <= words; at += 3) {
        const uint64_t* span = (const uint64_t*)&work[at];
        if ((span[2] & 15) == VYRN_SPAN_RESULTS) continue;
        if (span[1] > s->largest) return because("an array takes %llu bytes, and the GPU allows %u in one array", (unsigned long long)span[1], s->largest);
        const uint32_t len = (uint32_t)span[1];
        if (n == MOST_ARRAYS) return because("a shader reads at most %d arrays", MOST_ARRAYS - 1);
        /* What a kernel left on the device is there already. */
        const uint64_t kept = number ? g_gpu->kept(g_gpu->gpu, number, span[0], len) : 0;
        if (kept == VYRN_KEPT_LOST) return because("the device lost an array");
        if (kept) {
            arrays[n++] = (VkDescriptorBufferInfo){(VkBuffer)kept, 0, VK_WHOLE_SIZE};
            continue;
        }
        struct room* r = room_for(s, f, (VkDeviceSize)len + 4);
        if (!r) return 0;
        memcpy(r->at + r->used, memory + span[0], len);
        /* A device with no arrays of 8 or 16 bits reads whole words. */
        arrays[n++] = (VkDescriptorBufferInfo){r->buffer, r->used, ((VkDeviceSize)(len ? len : 4) + 3) & ~(VkDeviceSize)3};
        r->used += ((VkDeviceSize)len + 4 + 255) & ~(VkDeviceSize)255;
        if (r->used > r->size) r->used = r->size;
    }
    VkWriteDescriptorSet writes[MOST_ARRAYS + 1];
    for (uint32_t i = 0; i < MOST_ARRAYS; i++) {
        if (i >= n) arrays[i] = arrays[0];
        writes[i] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, sets[0], i, 0, 1, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, NULL, &arrays[i], NULL};
    }
    const VkDescriptorBufferInfo report = {f->reports->buffer, (VkDeviceSize)s->pipeline * APART, 4};
    writes[MOST_ARRAYS] = (VkWriteDescriptorSet){VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, NULL, sets[0], REPORTS, 0, 1, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, NULL, &report, NULL};
    vkUpdateDescriptorSets(g_device, MOST_ARRAYS + 1, writes, 0, NULL);
    vkCmdBindPipeline(f->commands, VK_PIPELINE_BIND_POINT_GRAPHICS, s->pipelines[s->pipeline]);
    vkCmdBindDescriptorSets(f->commands, VK_PIPELINE_BIND_POINT_GRAPHICS, s->layout, 0, 2, sets, 0, NULL);
    struct pushed some = {0, (uint64_t)s->count, s->into[0] < 0 ? s->white : 1, 0, (uint64_t)s->picture_count};
    if (s->styles[s->pipeline] & VYRN_STYLE_MESH) {
        /* The patches of one group. */
        const uint32_t each = s->styles[s->pipeline] & VYRN_STYLE_SPARSE ? 64 : 1;
        for (uint32_t from = 0, left = (uint32_t)s->count; left;) {
            const uint32_t n = left < MOST_GROUPS * each ? left : MOST_GROUPS * each;
            some.from = from;
            some.count = n;
            vkCmdPushConstants(f->commands, s->layout, pushes(), 0, sizeof some, &some);
            vkCmdDrawMeshTasksEXT(f->commands, (n + each - 1) / each, 1, 1);
            from += n;
            left -= n;
        }
    } else {
        vkCmdPushConstants(f->commands, s->layout, pushes(), 0, sizeof some, &some);
        vkCmdDraw(f->commands, (uint32_t)s->count, 1, 0, 0);
    }
    return 1;
}

/* Puts the open frame of `s` on the queue. */
static bool submit(struct scene* s) {
    static const float black[3];
    struct frame* f = &s->frames[s->turn % AHEAD];
    leave(s);
    if (!s->screen.drawn) {
        enter(s, &g_screen, 1, black);
        leave(s);
    }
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
    }
    /* The host reads the picture and the reports, and a kernel may write what a shader read. */
    order(f->commands, VK_PIPELINE_STAGE_HOST_BIT);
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

bool vyrn_scene_end(int64_t id) {
    struct scene* s = find(id);
    if (!s || !s->open) return because("there is no open frame");
    const bool shown = submit(s);
    settle(s);
    return shown;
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
    /* What never reached the queue is never done. */
    if (s->broken) return false;
    if (!good(vkWaitForFences(g_device, 1, &s->frames[(s->turn - 1) % AHEAD].done, VK_TRUE, UINT64_MAX), "vkWaitForFences")) return false;
    if (!passed(s, &s->frames[(s->turn - 1) % AHEAD])) return false;
    const uint16_t* from = (const uint16_t*)s->back->at;
    for (int64_t i = 0; i < (int64_t)s->screen.wide * s->screen.high; i++, from += 4) pixels[i] = shown(from[0]) << 16 | shown(from[1]) << 8 | shown(from[2]);
    return true;
}
