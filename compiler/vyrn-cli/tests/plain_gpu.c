/* The Vulkan loader at REAL_VULKAN, but no device has integers of 64 bits, floats of 16, arrays of
   16 or 8, or mesh shaders, as on many phones. With REFUSES_DRAWING set, no device opens that
   would draw. */
#define _GNU_SOURCE
#include "../../../std/c/gpu.h"
#include "../../../std/c/gpu_vk.h"
#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>

/* `gpu_vk.h` declares only what `gpu.c` reads. */
static const VkResult FEATURE_NOT_PRESENT = (VkResult)-8, INVALID_SHADER = (VkResult)-1000012000;

static PFN_vkGetInstanceProcAddr real;
static PFN_vkGetDeviceProcAddr device_function;
static PFN_vkGetPhysicalDeviceFeatures2 features;
static PFN_vkCreateDevice create_device;
static PFN_vkEnumerateDeviceExtensionProperties extensions;
static PFN_vkCreateShaderModule create_module;

/* The structure of type `type` in the chain `at`, or NULL. */
static void* linked(const void* at, VkStructureType type) {
    struct link {
        VkStructureType type;
        void* next;
    };
    for (const struct link* l = at; l; l = l->next)
        if (l->type == type) return (void*)l;
    return NULL;
}

static void VKAPI_PTR fewer_features(VkPhysicalDevice device, VkPhysicalDeviceFeatures2* has) {
    features(device, has);
    has->features.shaderInt64 = 0;
    VkPhysicalDeviceVulkan11Features* v11 = linked(has, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES);
    VkPhysicalDeviceVulkan12Features* v12 = linked(has, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES);
    if (v11) v11->storageBuffer16BitAccess = 0;
    if (v12) v12->storageBuffer8BitAccess = v12->shaderFloat16 = 0;
}

static VkResult VKAPI_PTR without_meshes(VkPhysicalDevice of, const char* layer, uint32_t* n, VkExtensionProperties* out) {
    const VkResult got = extensions(of, layer, n, out);
    for (uint32_t i = 0; out && i < *n; i++)
        if (!strcmp(out[i].extensionName, "VK_EXT_mesh_shader")) out[i].extensionName[0] = 0;
    return got;
}

static VkResult VKAPI_PTR create_with_fewer(VkPhysicalDevice of, const VkDeviceCreateInfo* info, const VkAllocationCallbacks* with, VkDevice* device) {
    const VkPhysicalDeviceVulkan11Features* v11 = linked(info, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES);
    const VkPhysicalDeviceVulkan12Features* v12 = linked(info, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES);
    if (info->pEnabledFeatures->shaderInt64 || v11->storageBuffer16BitAccess || v12->storageBuffer8BitAccess || v12->shaderFloat16) return FEATURE_NOT_PRESENT;
    if (getenv("REFUSES_DRAWING") && linked(info, VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_FEATURES)) return FEATURE_NOT_PRESENT;
    return create_device(of, info, with, device);
}

static VkResult VKAPI_PTR create_plain(VkDevice device, const VkShaderModuleCreateInfo* info, const VkAllocationCallbacks* with, VkShaderModule* module) {
    const uint32_t capability = 2u << 16 | 17;
    for (size_t at = 5; info->pCode[at] == capability; at += 2) {
        const uint32_t needs = info->pCode[at + 1];
        if (needs == VYRN_INT64 || needs == VYRN_FLOAT16 || needs == VYRN_STORAGE_16 || needs == VYRN_STORAGE_8) return INVALID_SHADER;
    }
    return create_module(device, info, with, module);
}

static PFN_vkVoidFunction VKAPI_PTR of_device(VkDevice device, const char* name) {
    PFN_vkVoidFunction f = device_function(device, name);
    if (strcmp(name, "vkCreateShaderModule")) return f;
    create_module = (PFN_vkCreateShaderModule)f;
    return (PFN_vkVoidFunction)create_plain;
}

PFN_vkVoidFunction vkGetInstanceProcAddr(VkInstance instance, const char* name) {
    if (!real) real = (PFN_vkGetInstanceProcAddr)dlsym(dlopen(getenv("REAL_VULKAN"), RTLD_NOW | RTLD_LOCAL), "vkGetInstanceProcAddr");
    PFN_vkVoidFunction f = real(instance, name);
    if (!strcmp(name, "vkGetPhysicalDeviceFeatures2")) {
        features = (PFN_vkGetPhysicalDeviceFeatures2)f;
        return (PFN_vkVoidFunction)fewer_features;
    }
    if (!strcmp(name, "vkEnumerateDeviceExtensionProperties")) {
        extensions = (PFN_vkEnumerateDeviceExtensionProperties)f;
        return (PFN_vkVoidFunction)without_meshes;
    }
    if (!strcmp(name, "vkCreateDevice")) {
        create_device = (PFN_vkCreateDevice)f;
        return (PFN_vkVoidFunction)create_with_fewer;
    }
    if (strcmp(name, "vkGetDeviceProcAddr")) return f;
    device_function = (PFN_vkGetDeviceProcAddr)f;
    return (PFN_vkVoidFunction)of_device;
}
