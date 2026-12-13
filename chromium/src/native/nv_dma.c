// NV12 DMA-BUF -> Vulkan buffer -> FFmpeg CUDA pool. The DMA-BUF and the
// opaque FD exported to CUDA are different kinds of external memory.
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include "nv_dma.h"

#include <errno.h>
#include <libavutil/error.h>

#if defined(__has_include)
#if __has_include(<vulkan/vulkan_core.h>) && __has_include(<ffnvcodec/dynlink_cuda.h>) && \
    __has_include(<libavutil/hwcontext_cuda.h>)
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan_core.h>
#include <ffnvcodec/dynlink_cuda.h>
#include <libavutil/hwcontext_cuda.h>
#endif
#endif

#if !defined(VK_VERSION_1_2) || !defined(VK_EXT_image_drm_format_modifier)
#ifdef KANTO_REQUIRE_NV_DMA
#error "Pinned Kanto builds require Vulkan, ffnvcodec and FFmpeg CUDA headers"
#endif
#pragma message("NVENC DMA-BUF disabled: need Vulkan 1.2 headers, FFmpeg hwcontext_cuda.h and ffnvcodec/dynlink_cuda.h (KANTO_NV_CODEC_INCLUDE)")
int nv_dma_open(NvDma **out, AVBufferRef *device, uint64_t modifier, unsigned width, unsigned height) {
    (void)out;
    (void)device;
    (void)modifier;
    (void)width;
    (void)height;
    return AVERROR(ENOSYS);
}

int nv_dma_copy(NvDma *dma, const VADRMPRIMESurfaceDescriptor *src, AVFrame *dst) {
    (void)dma;
    (void)src;
    (void)dst;
    return AVERROR(ENOSYS);
}

void nv_dma_free(NvDma *dma) {
    (void)dma;
}
#else

#include <dlfcn.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include <libavutil/hwcontext.h>
#include <libavutil/log.h>

// Only core commands come from the loader. Resolve FD extensions against
// the selected device. No global dispatch or thread-local current context.
#define VK_CORE(X) \
    X(CreateInstance) X(DestroyInstance) X(EnumeratePhysicalDevices) \
    X(GetPhysicalDeviceProperties2) X(GetPhysicalDeviceMemoryProperties) \
    X(GetPhysicalDeviceQueueFamilyProperties) X(GetPhysicalDeviceFormatProperties2) \
    X(GetPhysicalDeviceImageFormatProperties2) X(GetPhysicalDeviceExternalBufferProperties) \
    X(GetPhysicalDeviceExternalSemaphoreProperties) X(EnumerateDeviceExtensionProperties) \
    X(CreateDevice) X(DestroyDevice) X(GetDeviceProcAddr) X(GetDeviceQueue) \
    X(CreateCommandPool) X(DestroyCommandPool) X(AllocateCommandBuffers) X(ResetCommandPool) \
    X(BeginCommandBuffer) X(EndCommandBuffer) X(CmdPipelineBarrier) X(CmdCopyImageToBuffer) \
    X(QueueSubmit) X(QueueWaitIdle) X(DeviceWaitIdle) X(CreateSemaphore) X(DestroySemaphore) \
    X(CreateBuffer) X(DestroyBuffer) X(GetBufferMemoryRequirements) X(BindBufferMemory) \
    X(CreateImage) X(DestroyImage) X(GetImageMemoryRequirements) X(GetImageSubresourceLayout) \
    X(BindImageMemory) X(AllocateMemory) X(FreeMemory)
#define VK_FD(X) X(GetMemoryFdKHR) X(GetMemoryFdPropertiesKHR) X(GetSemaphoreFdKHR)
#define CUDA_API(X) \
    X(CtxPushCurrent_v2) X(CtxPopCurrent_v2) X(CtxGetDevice) X(DeviceGetUuid) \
    X(ImportExternalMemory) X(ExternalMemoryGetMappedBuffer) X(DestroyExternalMemory) \
    X(ImportExternalSemaphore) X(DestroyExternalSemaphore) X(WaitExternalSemaphoresAsync) \
    X(SignalExternalSemaphoresAsync) X(MemcpyDtoDAsync_v2) X(StreamSynchronize) X(MemFree_v2)

typedef struct {
    VkSemaphore vk;
    CUexternalSemaphore cu;
} SharedSemaphore;

typedef struct {
    VkImage image;
    VkDeviceMemory memory;
} PlaneImage;

// One encoder has fixed dimensions, plane formats and modifier. FD numbers
// and producer slots are not identities. Keep the actual files pinned, but
// never retain the producer's picture lease between transfers.
typedef struct {
    dev_t device;
    ino_t inode;
    uint32_t size, offset, pitch;
} PlaneKey;

typedef struct {
    PlaneKey keys[2];
    PlaneImage planes[2];
    int pins[2];
    unsigned count;
} ImportedPicture;

enum { IMPORT_SLOTS = 4 }; // Viz's maximum outstanding frame count.

struct NvDma {
    void *vulkan, *cuda;
#define DECLARE_VK(name) PFN_vk##name name;
    VK_CORE(DECLARE_VK)
    VK_FD(DECLARE_VK)
#undef DECLARE_VK
#define DECLARE_CU(name) tcu##name *name;
    CUDA_API(DECLARE_CU)
#undef DECLARE_CU

    AVCUDADeviceContext *ctx;
    VkInstance instance;
    VkPhysicalDevice gpu;
    VkPhysicalDeviceMemoryProperties memory;
    VkDevice device;
    uint32_t family, producer;
    VkQueue queue;
    VkCommandPool pool;
    VkCommandBuffer cmd;
    VkBuffer buffer;
    VkDeviceMemory allocation;
    CUexternalMemory external;
    CUdeviceptr ptr;
    SharedSemaphore ready, consumed;
    int reuse;
    unsigned pitch;
    uint64_t modifier;
    VkExtent3D extent[2];
    ImportedPicture imports[IMPORT_SLOTS];
    unsigned replacement;
};

static const VkFormat formats[] = {VK_FORMAT_R8_UNORM, VK_FORMAT_R8G8_UNORM};

static int driver_error(const char *operation, int code) {
    av_log(NULL, AV_LOG_WARNING, "NVENC DMA-BUF: %s failed (%d)\n", operation, code);
    return AVERROR_EXTERNAL;
}

// Resource handles live in NvDma or the caller's PlaneImage pair so partial
// initialization unwinds through the same path as a normal close.
#define CHECK(call) do { \
    int status = (call); \
    if (status) return driver_error(#call, status); \
} while (0)

// Output handles are undefined on failure. Never destroy a failed creation.
#define CREATE(handle, call) do { \
    int status = (call); \
    if (status) { \
        (handle) = 0; \
        return driver_error(#call, status); \
    } \
} while (0)

static int load_drivers(NvDma *d) {
    d->vulkan = dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL);
    d->cuda = dlopen("libcuda.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!d->vulkan || !d->cuda)
        return AVERROR(ENOSYS);
#define LOAD_VK(name) \
    d->name = (PFN_vk##name)dlsym(d->vulkan, "vk" #name); \
    if (!d->name) return AVERROR(ENOSYS);
    VK_CORE(LOAD_VK)
#undef LOAD_VK
#define LOAD_CU(name) \
    d->name = (tcu##name *)dlsym(d->cuda, "cu" #name); \
    if (!d->name) return AVERROR(ENOSYS);
    CUDA_API(LOAD_CU)
#undef LOAD_CU
    return 0;
}

static int select_gpu(NvDma *d, const CUuuid *uuid) {
    VkApplicationInfo app = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
                             .apiVersion = VK_API_VERSION_1_2};
    VkInstanceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                                 .pApplicationInfo = &app};
    CREATE(d->instance, d->CreateInstance(&info, NULL, &d->instance));
    uint32_t count = 0;
    CHECK(d->EnumeratePhysicalDevices(d->instance, &count, NULL));
    if (!count)
        return AVERROR(ENODEV);
    VkPhysicalDevice *devices = calloc(count, sizeof(*devices));
    if (!devices)
        return AVERROR(ENOMEM);
    VkResult result = d->EnumeratePhysicalDevices(d->instance, &count, devices);
    for (uint32_t i = 0; result == VK_SUCCESS && i < count; ++i) {
        VkPhysicalDeviceIDProperties id = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES};
        VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                             .pNext = &id};
        d->GetPhysicalDeviceProperties2(devices[i], &props);
        if (props.properties.apiVersion >= VK_API_VERSION_1_2 &&
            !memcmp(id.deviceUUID, uuid->bytes, VK_UUID_SIZE)) {
            d->gpu = devices[i];
            break;
        }
    }
    free(devices);
    if (!d->gpu)
        return AVERROR(ENODEV);
    d->GetPhysicalDeviceMemoryProperties(d->gpu, &d->memory);
    d->GetPhysicalDeviceQueueFamilyProperties(d->gpu, &count, NULL);
    VkQueueFamilyProperties *families = calloc(count, sizeof(*families));
    if (!families)
        return AVERROR(ENOMEM);
    d->GetPhysicalDeviceQueueFamilyProperties(d->gpu, &count, families);
    for (d->family = 0; d->family < count; ++d->family)
        if (families[d->family].queueFlags & VK_QUEUE_GRAPHICS_BIT)
            break;
    free(families);
    return d->family < count ? 0 : AVERROR(ENOTSUP);
}

static int create_device(NvDma *d) {
    const char *extensions[] = {
        VK_KHR_EXTERNAL_MEMORY_FD_EXTENSION_NAME, VK_KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION_NAME,
        VK_EXT_EXTERNAL_MEMORY_DMA_BUF_EXTENSION_NAME, VK_EXT_IMAGE_DRM_FORMAT_MODIFIER_EXTENSION_NAME,
        VK_EXT_QUEUE_FAMILY_FOREIGN_EXTENSION_NAME,
    };
    uint32_t count = 0;
    CHECK(d->EnumerateDeviceExtensionProperties(d->gpu, NULL, &count, NULL));
    VkExtensionProperties *available = calloc(count, sizeof(*available));
    if (!available)
        return AVERROR(ENOMEM);
    VkResult result = d->EnumerateDeviceExtensionProperties(d->gpu, NULL, &count, available);
    // FOREIGN covers other producers too. With EXTERNAL the source must
    // originate on the same GPU and driver as this Vulkan device.
    d->producer = VK_QUEUE_FAMILY_EXTERNAL;
    for (uint32_t i = 0; result == VK_SUCCESS && i < count; ++i)
        if (!strcmp(available[i].extensionName, VK_EXT_QUEUE_FAMILY_FOREIGN_EXTENSION_NAME))
            d->producer = VK_QUEUE_FAMILY_FOREIGN_EXT;
    free(available);
    if (result != VK_SUCCESS)
        return AVERROR_EXTERNAL;

    float priority = 1;
    VkDeviceQueueCreateInfo queue = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
                                     .queueFamilyIndex = d->family,
                                     .queueCount = 1, .pQueuePriorities = &priority};
    VkDeviceCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
        .queueCreateInfoCount = 1, .pQueueCreateInfos = &queue,
        .enabledExtensionCount = d->producer == VK_QUEUE_FAMILY_FOREIGN_EXT ? 5 : 4,
        .ppEnabledExtensionNames = extensions,
    };
    CREATE(d->device, d->CreateDevice(d->gpu, &info, NULL, &d->device));
#define LOAD_FD(name) \
    d->name = (PFN_vk##name)d->GetDeviceProcAddr(d->device, "vk" #name); \
    if (!d->name) return AVERROR(ENOSYS);
    VK_FD(LOAD_FD)
#undef LOAD_FD
    d->GetDeviceQueue(d->device, d->family, 0, &d->queue);
    VkCommandPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
                                    .queueFamilyIndex = d->family};
    CREATE(d->pool, d->CreateCommandPool(d->device, &pool, NULL, &d->pool));
    VkCommandBufferAllocateInfo cmd = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                                       .commandPool = d->pool, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY,
                                       .commandBufferCount = 1};
    CHECK(d->AllocateCommandBuffers(d->device, &cmd, &d->cmd));
    return 0;
}

// Split import is only valid when each view independently supports the
// supplied modifier and has exactly one memory plane (no auxiliary metadata).
static int check_plane(NvDma *d, unsigned i) {
    VkDrmFormatModifierPropertiesListEXT list = {
        .sType = VK_STRUCTURE_TYPE_DRM_FORMAT_MODIFIER_PROPERTIES_LIST_EXT,
    };
    VkFormatProperties2 format = {.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2, .pNext = &list};
    d->GetPhysicalDeviceFormatProperties2(d->gpu, formats[i], &format);
    if (!list.drmFormatModifierCount)
        return AVERROR(ENOTSUP);
    list.pDrmFormatModifierProperties = calloc(list.drmFormatModifierCount,
                                               sizeof(*list.pDrmFormatModifierProperties));
    if (!list.pDrmFormatModifierProperties)
        return AVERROR(ENOMEM);
    d->GetPhysicalDeviceFormatProperties2(d->gpu, formats[i], &format);
    int supported = 0;
    for (uint32_t j = 0; j < list.drmFormatModifierCount; ++j) {
        const VkDrmFormatModifierPropertiesEXT *p = &list.pDrmFormatModifierProperties[j];
        if (p->drmFormatModifier == d->modifier && p->drmFormatModifierPlaneCount == 1 &&
            (p->drmFormatModifierTilingFeatures & VK_FORMAT_FEATURE_TRANSFER_SRC_BIT))
            supported = 1;
    }
    free(list.pDrmFormatModifierProperties);
    if (!supported)
        return AVERROR(ENOTSUP);

    VkPhysicalDeviceImageDrmFormatModifierInfoEXT mod = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_DRM_FORMAT_MODIFIER_INFO_EXT,
        .drmFormatModifier = d->modifier, .sharingMode = VK_SHARING_MODE_EXCLUSIVE,
    };
    VkPhysicalDeviceExternalImageFormatInfo ext = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
        .pNext = &mod, .handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT,
    };
    VkPhysicalDeviceImageFormatInfo2 query = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,
        .pNext = &ext, .format = formats[i], .type = VK_IMAGE_TYPE_2D,
        .tiling = VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT, .usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT,
    };
    VkExternalImageFormatProperties external = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES};
    VkImageFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2,
                                      .pNext = &external};
    CHECK(d->GetPhysicalDeviceImageFormatProperties2(d->gpu, &query, &props));
    VkExternalMemoryFeatureFlags features = external.externalMemoryProperties.externalMemoryFeatures;
    if (!(features & VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT) ||
        d->extent[i].width > props.imageFormatProperties.maxExtent.width ||
        d->extent[i].height > props.imageFormatProperties.maxExtent.height)
        return AVERROR(ENOTSUP);
    return 0;
}

static int share_semaphore(NvDma *d, SharedSemaphore *sem) {
    VkExportSemaphoreCreateInfo export = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_SEMAPHORE_CREATE_INFO,
        .handleTypes = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_OPAQUE_FD_BIT,
    };
    VkSemaphoreCreateInfo info = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO, .pNext = &export};
    CREATE(sem->vk, d->CreateSemaphore(d->device, &info, NULL, &sem->vk));
    VkSemaphoreGetFdInfoKHR get = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_GET_FD_INFO_KHR,
                                   .semaphore = sem->vk,
                                   .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_OPAQUE_FD_BIT};
    CUDA_EXTERNAL_SEMAPHORE_HANDLE_DESC handle = {.type = CU_EXTERNAL_SEMAPHORE_HANDLE_TYPE_OPAQUE_FD};
    CHECK(d->GetSemaphoreFdKHR(d->device, &get, &handle.handle.fd));
    CUresult result = d->ImportExternalSemaphore(&sem->cu, &handle);
    if (result != CUDA_SUCCESS) {
        sem->cu = NULL;
        close(handle.handle.fd);
        return driver_error("cuImportExternalSemaphore", result);
    }
    return 0;
}

static int initialize(NvDma *d) {
    CUdevice device;
    CUuuid uuid;
    CHECK(d->CtxGetDevice(&device));
    CHECK(d->DeviceGetUuid(&uuid, device));
    int ret = select_gpu(d, &uuid);
    if (ret < 0)
        return ret;
    ret = create_device(d);
    if (ret < 0)
        return ret;
    for (unsigned i = 0; i < 2; ++i) {
        ret = check_plane(d, i);
        if (ret < 0)
            return ret;
    }
    VkPhysicalDeviceExternalSemaphoreInfo query = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_INFO,
        .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_OPAQUE_FD_BIT,
    };
    VkExternalSemaphoreProperties props = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_SEMAPHORE_PROPERTIES};
    d->GetPhysicalDeviceExternalSemaphoreProperties(d->gpu, &query, &props);
    if (!(props.externalSemaphoreFeatures & VK_EXTERNAL_SEMAPHORE_FEATURE_EXPORTABLE_BIT))
        return AVERROR(ENOTSUP);
    ret = share_semaphore(d, &d->ready);
    return ret < 0 ? ret : share_semaphore(d, &d->consumed);
}

int nv_dma_open(NvDma **out, AVBufferRef *device, uint64_t modifier, unsigned width, unsigned height) {
    // Explicit linear or uncompressed NVIDIA block-linear 2D only. Exclude
    // implicit/invalid modifiers and other vendors' tiling/compression.
    if (modifier && ((modifier >> 56) != 3 || !(modifier & 0x10) || (modifier & (7ULL << 23))))
        return AVERROR(ENOTSUP);
    NvDma *d = *out = calloc(1, sizeof(*d));
    if (!d)
        return AVERROR(ENOMEM);
    int ret = load_drivers(d);
    if (ret < 0)
        return ret;
    d->modifier = modifier;
    d->extent[0] = (VkExtent3D){width, height, 1};
    d->extent[1] = (VkExtent3D){width / 2, height / 2, 1};
    d->ctx = ((AVHWDeviceContext *)device->data)->hwctx;
    CHECK(d->CtxPushCurrent_v2(d->ctx->cuda_ctx));
    ret = initialize(d);
    CUcontext previous;
    CHECK(d->CtxPopCurrent_v2(&previous));
    return ret;
}

static uint32_t memory_type(NvDma *d, uint32_t mask, VkMemoryPropertyFlags flags) {
    for (uint32_t i = 0; i < d->memory.memoryTypeCount; ++i)
        if ((mask & (1u << i)) && (d->memory.memoryTypes[i].propertyFlags & flags) == flags)
            return i;
    return UINT32_MAX;
}

// Allocate once, when the CUDA pool tells us its actual pitch. An opaque
// buffer, unlike an imported modifier image, has a plain byte layout in CUDA.
static int share_buffer(NvDma *d, size_t bytes) {
    VkPhysicalDeviceExternalBufferInfo query = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO,
        .usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT,
        .handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT,
    };
    VkExternalBufferProperties props = {.sType = VK_STRUCTURE_TYPE_EXTERNAL_BUFFER_PROPERTIES};
    d->GetPhysicalDeviceExternalBufferProperties(d->gpu, &query, &props);
    if (!(props.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_EXPORTABLE_BIT))
        return AVERROR(ENOTSUP);
    VkExternalMemoryBufferCreateInfo ext = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_BUFFER_CREATE_INFO, .handleTypes = query.handleType,
    };
    VkBufferCreateInfo buffer = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .pNext = &ext,
        .size = bytes, .usage = query.usage, .sharingMode = VK_SHARING_MODE_EXCLUSIVE,
    };
    CREATE(d->buffer, d->CreateBuffer(d->device, &buffer, NULL, &d->buffer));
    VkMemoryRequirements req;
    d->GetBufferMemoryRequirements(d->device, d->buffer, &req);
    uint32_t type = memory_type(d, req.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    if (type == UINT32_MAX)
        return AVERROR(ENOTSUP);
    VkMemoryDedicatedAllocateInfo dedicated = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .buffer = d->buffer,
    };
    VkExportMemoryAllocateInfo export = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_MEMORY_ALLOCATE_INFO,
        .pNext = &dedicated, .handleTypes = query.handleType,
    };
    VkMemoryAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .pNext = &export,
                                  .allocationSize = req.size, .memoryTypeIndex = type};
    CREATE(d->allocation, d->AllocateMemory(d->device, &alloc, NULL, &d->allocation));
    CHECK(d->BindBufferMemory(d->device, d->buffer, d->allocation, 0));
    VkMemoryGetFdInfoKHR get = {.sType = VK_STRUCTURE_TYPE_MEMORY_GET_FD_INFO_KHR,
                                .memory = d->allocation, .handleType = query.handleType};
    CUDA_EXTERNAL_MEMORY_HANDLE_DESC handle = {
        .type = CU_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD, .size = req.size,
        .flags = 1, // CUDA_EXTERNAL_MEMORY_DEDICATED, absent from ffnvcodec 12.
    };
    CHECK(d->GetMemoryFdKHR(d->device, &get, &handle.handle.fd));
    CUresult result = d->ImportExternalMemory(&d->external, &handle);
    if (result != CUDA_SUCCESS) {
        d->external = NULL;
        close(handle.handle.fd);
        return driver_error("cuImportExternalMemory", result);
    }
    CUDA_EXTERNAL_MEMORY_BUFFER_DESC mapping = {.size = bytes};
    CREATE(d->ptr, d->ExternalMemoryGetMappedBuffer(&d->ptr, d->external, &mapping));
    return 0;
}

static int import_plane(NvDma *d, const VADRMPRIMESurfaceDescriptor *src,
                        unsigned i, PlaneImage *plane) {
    unsigned object = src->layers[0].object_index[i];
    int fd = src->objects[object].fd;
    uint64_t size = src->objects[object].size;
    VkSubresourceLayout layout = {.offset = src->layers[0].offset[i],
                                  .rowPitch = src->layers[0].pitch[i]};
    if (src->objects[object].drm_format_modifier != d->modifier ||
        layout.rowPitch < src->width ||
        layout.offset + layout.rowPitch * (d->extent[i].height - 1) + src->width > size)
        return AVERROR(EINVAL);

    VkMemoryFdPropertiesKHR fd_props = {.sType = VK_STRUCTURE_TYPE_MEMORY_FD_PROPERTIES_KHR};
    const VkExternalMemoryHandleTypeFlagBits kind = VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT;
    CHECK(d->GetMemoryFdPropertiesKHR(d->device, kind, fd, &fd_props));
    VkImageDrmFormatModifierExplicitCreateInfoEXT mod = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_DRM_FORMAT_MODIFIER_EXPLICIT_CREATE_INFO_EXT,
        .drmFormatModifier = d->modifier, .drmFormatModifierPlaneCount = 1,
        .pPlaneLayouts = &layout,
    };
    VkExternalMemoryImageCreateInfo ext = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO, .pNext = &mod,
        .handleTypes = kind,
    };
    VkImageCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .pNext = &ext,
        .imageType = VK_IMAGE_TYPE_2D, .format = formats[i], .extent = d->extent[i],
        .mipLevels = 1, .arrayLayers = 1, .samples = VK_SAMPLE_COUNT_1_BIT,
        .tiling = VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT, .usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT,
        .sharingMode = VK_SHARING_MODE_EXCLUSIVE, .initialLayout = VK_IMAGE_LAYOUT_UNDEFINED,
    };
    CREATE(plane->image, d->CreateImage(d->device, &info, NULL, &plane->image));
    VkImageSubresource sub = {.aspectMask = VK_IMAGE_ASPECT_MEMORY_PLANE_0_BIT_EXT};
    VkSubresourceLayout actual;
    d->GetImageSubresourceLayout(d->device, plane->image, &sub, &actual);
    if (actual.offset != layout.offset || actual.rowPitch != layout.rowPitch)
        return AVERROR(ENOTSUP);

    VkMemoryRequirements req;
    d->GetImageMemoryRequirements(d->device, plane->image, &req);
    uint32_t type = memory_type(d, req.memoryTypeBits & fd_props.memoryTypeBits, 0);
    if (type == UINT32_MAX || req.size > size)
        return AVERROR(ENOTSUP);

    VkMemoryDedicatedAllocateInfo only = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .image = plane->image,
    };
    VkImportMemoryFdInfoKHR import = {
        .sType = VK_STRUCTURE_TYPE_IMPORT_MEMORY_FD_INFO_KHR, .handleType = kind,
        .pNext = &only,
        .fd = fcntl(fd, F_DUPFD_CLOEXEC, 0),
    };
    if (import.fd < 0)
        return AVERROR(errno);
    VkMemoryAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .pNext = &import,
                                  .allocationSize = size, .memoryTypeIndex = type};
    VkResult result = d->AllocateMemory(d->device, &alloc, NULL, &plane->memory);
    if (result != VK_SUCCESS) {
        plane->memory = VK_NULL_HANDLE;
        close(import.fd); // Vulkan consumes the duplicate only on success.
        return driver_error("vkAllocateMemory(DMA-BUF)", result);
    }
    CHECK(d->BindImageMemory(d->device, plane->image, plane->memory, 0));
    return 0;
}

static void discard_picture(NvDma *d, ImportedPicture *picture) {
    for (unsigned i = 0; i < picture->count; ++i) {
        PlaneImage *plane = &picture->planes[i];
        if (plane->image)
            d->DestroyImage(d->device, plane->image, NULL);
        if (plane->memory)
            d->FreeMemory(d->device, plane->memory, NULL);
        close(picture->pins[i]);
    }
    *picture = (ImportedPicture){0};
}

static int same_plane(const PlaneKey *a, const PlaneKey *b) {
    return a->device == b->device && a->inode == b->inode && a->size == b->size &&
           a->offset == b->offset && a->pitch == b->pitch;
}

static int picture_planes(NvDma *d, const VADRMPRIMESurfaceDescriptor *src,
                          const PlaneImage **out) {
    PlaneKey keys[2];
    for (unsigned i = 0; i < 2; ++i) {
        unsigned n = src->layers[0].object_index[i];
        if (n >= src->num_objects || src->objects[n].drm_format_modifier != d->modifier)
            return AVERROR(EINVAL);
        struct stat st;
        if (fstat(src->objects[n].fd, &st) < 0)
            return AVERROR(errno);
        if (st.st_size != src->objects[n].size)
            return AVERROR(EINVAL);
        keys[i] = (PlaneKey){st.st_dev, st.st_ino, src->objects[n].size,
                             src->layers[0].offset[i], src->layers[0].pitch[i]};
    }
    for (unsigned i = 0; i < IMPORT_SLOTS; ++i) {
        ImportedPicture *p = &d->imports[i];
        if (p->count == 2 && same_plane(&p->keys[0], &keys[0]) &&
            same_plane(&p->keys[1], &keys[1])) {
            *out = p->planes;
            return 0;
        }
    }
    // copy_images waits for the previous transfer, even on error. No old
    // command can be reading an image at the point we evict its import.
    ImportedPicture *p = &d->imports[d->replacement++ % IMPORT_SLOTS];
    discard_picture(d, p);
    for (unsigned i = 0; i < 2; ++i) {
        int fd = src->objects[src->layers[0].object_index[i]].fd;
        p->pins[i] = fcntl(fd, F_DUPFD_CLOEXEC, 0);
        if (p->pins[i] < 0) {
            int ret = AVERROR(errno);
            discard_picture(d, p);
            return ret;
        }
        p->count++;
        p->keys[i] = keys[i];
        int ret = import_plane(d, src, i, &p->planes[i]);
        if (ret < 0) {
            discard_picture(d, p);
            return ret;
        }
    }
    *out = p->planes;
    return 0;
}

// The pinned Viz native-handle blit waits for GPU completion before sending
// the frame. Acquire in GENERAL: transitioning from UNDEFINED would discard
// that content. No other writer can reuse the planes while Rust holds its Arc.
static void ownership(NvDma *d, const PlaneImage planes[2], int acquire) {
    VkImageMemoryBarrier images[2];
    for (unsigned i = 0; i < 2; ++i) {
        images[i] = (VkImageMemoryBarrier){
            .sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
            .srcAccessMask = acquire ? 0 : VK_ACCESS_TRANSFER_READ_BIT,
            .dstAccessMask = acquire ? VK_ACCESS_TRANSFER_READ_BIT : 0,
            .oldLayout = VK_IMAGE_LAYOUT_GENERAL, .newLayout = VK_IMAGE_LAYOUT_GENERAL,
            .srcQueueFamilyIndex = acquire ? d->producer : d->family,
            .dstQueueFamilyIndex = acquire ? d->family : d->producer,
            .image = planes[i].image,
            .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1},
        };
    }
    VkBufferMemoryBarrier buffer = {
        .sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
        .srcAccessMask = acquire ? 0 : VK_ACCESS_TRANSFER_WRITE_BIT,
        .dstAccessMask = acquire ? VK_ACCESS_TRANSFER_WRITE_BIT : 0,
        .srcQueueFamilyIndex = acquire ? VK_QUEUE_FAMILY_EXTERNAL : d->family,
        .dstQueueFamilyIndex = acquire ? d->family : VK_QUEUE_FAMILY_EXTERNAL,
        .buffer = d->buffer, .size = VK_WHOLE_SIZE,
    };
    d->CmdPipelineBarrier(d->cmd, acquire ? VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT : VK_PIPELINE_STAGE_TRANSFER_BIT,
                          acquire ? VK_PIPELINE_STAGE_TRANSFER_BIT : VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                          0, 0, NULL, !acquire || d->reuse, &buffer, 2, images);
}

static int copy_images(NvDma *d, const PlaneImage planes[2]) {
    CHECK(d->ResetCommandPool(d->device, d->pool, 0));
    VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                      .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    CHECK(d->BeginCommandBuffer(d->cmd, &begin));
    ownership(d, planes, 1);
    for (unsigned i = 0; i < 2; ++i) {
        VkBufferImageCopy copy = {
            .bufferOffset = i ? (VkDeviceSize)d->pitch * d->extent[0].height : 0,
            .bufferRowLength = d->pitch >> i, // texels: UV has two bytes per texel
            .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
            .imageExtent = d->extent[i],
        };
        d->CmdCopyImageToBuffer(d->cmd, planes[i].image, VK_IMAGE_LAYOUT_GENERAL, d->buffer, 1, &copy);
    }
    ownership(d, planes, 0);
    CHECK(d->EndCommandBuffer(d->cmd));
    VkPipelineStageFlags wait = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
        .waitSemaphoreCount = d->reuse, .pWaitSemaphores = &d->consumed.vk, .pWaitDstStageMask = &wait,
        .commandBufferCount = 1, .pCommandBuffers = &d->cmd,
        .signalSemaphoreCount = 1, .pSignalSemaphores = &d->ready.vk,
    };
    CHECK(d->QueueSubmit(d->queue, 1, &submit, VK_NULL_HANDLE));
    // One private queue and one picture in flight. Retire reads even if the
    // next CUDA call fails; never wait in CUDA on a failed Vulkan submission.
    VkResult result = d->QueueWaitIdle(d->queue);
    if (result != VK_SUCCESS) {
        d->DeviceWaitIdle(d->device);
        return driver_error("vkQueueWaitIdle", result);
    }
    return 0;
}

static int copy_to_pool(NvDma *d, AVFrame *dst, size_t bytes) {
    CUDA_EXTERNAL_SEMAPHORE_WAIT_PARAMS wait = {0};
    CUDA_EXTERNAL_SEMAPHORE_SIGNAL_PARAMS signal = {0};
    CUstream stream = d->ctx->stream;
    CHECK(d->WaitExternalSemaphoresAsync(&d->ready.cu, &wait, 1, stream));
    CUresult result = d->MemcpyDtoDAsync_v2((CUdeviceptr)(uintptr_t)dst->data[0], d->ptr, bytes, stream);
    if (result == CUDA_SUCCESS)
        result = d->SignalExternalSemaphoresAsync(&d->consumed.cu, &signal, 1, stream);
    // Drain even if enqueue failed midway. FFmpeg may release the destination
    // immediately on error or pass it straight to NVENC on success.
    CHECK(d->StreamSynchronize(stream));
    if (result != CUDA_SUCCESS)
        return driver_error("CUDA NV12 copy/signal", result);
    d->reuse = 1;
    return 0;
}

int nv_dma_copy(NvDma *d, const VADRMPRIMESurfaceDescriptor *src, AVFrame *dst) {
    unsigned pitch = dst->linesize[0];
    size_t y = (size_t)pitch * src->height;
    size_t bytes = y + y / 2;
    if (src->width != d->extent[0].width || src->height != d->extent[0].height ||
        dst->linesize[0] <= 0 || pitch < src->width || (pitch & 1) ||
        dst->linesize[1] != dst->linesize[0] || !dst->buf[0] || dst->buf[0]->size < bytes ||
        dst->data[0] != dst->buf[0]->data || (uintptr_t)dst->data[1] != (uintptr_t)dst->data[0] + y ||
        (d->pitch && d->pitch != pitch))
        return AVERROR(EINVAL);
    d->pitch = pitch;
    // Workers can change between pictures. Keep every push/pop on one thread.
    CHECK(d->CtxPushCurrent_v2(d->ctx->cuda_ctx));
    const PlaneImage *planes = NULL;
    int ret = d->buffer ? 0 : share_buffer(d, bytes);
    if (ret >= 0)
        ret = picture_planes(d, src, &planes);
    if (ret >= 0)
        ret = copy_images(d, planes);
    if (ret >= 0)
        ret = copy_to_pool(d, dst, bytes);
    CUcontext previous;
    CHECK(d->CtxPopCurrent_v2(&previous));
    return ret;
}

void nv_dma_free(NvDma *d) {
    if (!d)
        return;
    if (d->ctx && d->CtxPushCurrent_v2(d->ctx->cuda_ctx) == CUDA_SUCCESS) {
        CUcontext previous;
        d->StreamSynchronize(d->ctx->stream);
        if (d->ptr)
            d->MemFree_v2(d->ptr);
        if (d->external)
            d->DestroyExternalMemory(d->external);
        if (d->ready.cu)
            d->DestroyExternalSemaphore(d->ready.cu);
        if (d->consumed.cu)
            d->DestroyExternalSemaphore(d->consumed.cu);
        d->CtxPopCurrent_v2(&previous);
    }
    if (d->device) {
        if (d->pool)
            d->DestroyCommandPool(d->device, d->pool, NULL);
        for (unsigned i = 0; i < IMPORT_SLOTS; ++i)
            discard_picture(d, &d->imports[i]);
        if (d->ready.vk)
            d->DestroySemaphore(d->device, d->ready.vk, NULL);
        if (d->consumed.vk)
            d->DestroySemaphore(d->device, d->consumed.vk, NULL);
        if (d->buffer)
            d->DestroyBuffer(d->device, d->buffer, NULL);
        if (d->allocation)
            d->FreeMemory(d->device, d->allocation, NULL);
        d->DestroyDevice(d->device, NULL);
    }
    if (d->instance)
        d->DestroyInstance(d->instance, NULL);
    if (d->cuda)
        dlclose(d->cuda);
    if (d->vulkan)
        dlclose(d->vulkan);
    free(d);
}
#endif
