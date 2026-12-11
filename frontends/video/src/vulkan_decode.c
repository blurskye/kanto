#include <errno.h>
#include <stdint.h>
#include <libavutil/hwcontext.h>
#include <libavutil/version.h>

#if __has_include(<vulkan/vulkan.h>) && __has_include(<libavutil/hwcontext_vulkan.h>) && LIBAVUTIL_VERSION_MAJOR == 60
#include <libavutil/hwcontext_vulkan.h>

struct video_handles {
    PFN_vkGetInstanceProcAddr proc_addr;
    uint64_t instance, physical, device;
    uint32_t graphics, graphics_flags, decode, cuda;
};

struct video_image_state {
    uint64_t semaphore, value;
    int32_t layout;
};

int kanto_vulkan_decode_device(const struct video_handles *handles, int interop, AVBufferRef **result)
{
    static const char *const decode_extensions[] = {
        VK_KHR_VIDEO_QUEUE_EXTENSION_NAME,
        VK_KHR_VIDEO_DECODE_QUEUE_EXTENSION_NAME,
        VK_KHR_VIDEO_DECODE_H264_EXTENSION_NAME,
    };
    static const char *const cuda_extensions[] = {
        VK_KHR_EXTERNAL_MEMORY_FD_EXTENSION_NAME,
        VK_KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION_NAME,
    };
    if (interop ? !handles->cuda : handles->decode == UINT32_MAX)
        return AVERROR(ENOSYS);

    AVBufferRef *ref = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VULKAN);
    if (!ref)
        return AVERROR(ENOMEM);

    AVHWDeviceContext *ctx = (AVHWDeviceContext *)ref->data;
    AVVulkanDeviceContext *vk = ctx->hwctx;
    vk->get_proc_addr = handles->proc_addr;
    vk->inst = (VkInstance)(uintptr_t)handles->instance;
    vk->phys_dev = (VkPhysicalDevice)(uintptr_t)handles->physical;
    vk->act_dev = (VkDevice)(uintptr_t)handles->device;
    vk->device_features.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    vk->enabled_dev_extensions = interop ? cuda_extensions : decode_extensions;
    vk->nb_enabled_dev_extensions = interop ? 2 : 3;

    // FFmpeg uses the first queue of each family. Specify both families so that
    // the decoded images are created for concurrent graphics and video access.
    vk->qf[0] = (AVVulkanDeviceQueueFamily) {
        .idx = handles->graphics,
        .num = 1,
        .flags = handles->graphics_flags,
    };
    vk->nb_qf = 1;
    if (!interop) {
        vk->qf[vk->nb_qf++] = (AVVulkanDeviceQueueFamily) {
            .idx = handles->decode,
            .num = 1,
            .flags = VK_QUEUE_VIDEO_DECODE_BIT_KHR,
            .video_caps = VK_VIDEO_CODEC_OPERATION_DECODE_H264_BIT_KHR,
        };
    }
#if FF_API_VULKAN_FIXED_QUEUES
    // FFmpeg 8 still checks the legacy fields even when qf[] is populated.
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
    vk->queue_family_index = vk->queue_family_comp_index = vk->queue_family_tx_index = handles->graphics;
    vk->nb_graphics_queues = vk->nb_comp_queues = vk->nb_tx_queues = 1;
    vk->queue_family_decode_index = interop ? -1 : (int)handles->decode;
    vk->nb_decode_queues = !interop;
    vk->queue_family_encode_index = -1;
#pragma GCC diagnostic pop
#endif
    int status = av_hwdevice_ctx_init(ref);
    if (status < 0) {
        av_buffer_unref(&ref);
        return status;
    }
    *result = ref;
    return 0;
}

int kanto_vulkan_nv12_images(const AVFrame *frame, uint32_t dimensions[2], uint64_t images[2])
{
    if (!frame->hw_frames_ctx || !frame->data[0] || frame->format != AV_PIX_FMT_VULKAN ||
        frame->crop_left || frame->crop_top)
        return 0;

    const AVHWFramesContext *frames = (const AVHWFramesContext *)frame->hw_frames_ctx->data;
    const AVVulkanFramesContext *vk = frames->hwctx;
    const AVVkFrame *image = (const AVVkFrame *)frame->data[0];
    const AVVulkanDeviceContext *device = frames->device_ctx->hwctx;
    const int split = image->img[1] != VK_NULL_HANDLE;
    if (frames->sw_format != AV_PIX_FMT_NV12 ||
        !(vk->usage & VK_IMAGE_USAGE_SAMPLED_BIT) || vk->nb_layers != 1 ||
        !image->img[0] || !image->sem[0])
        return 0;
    if (split ? (vk->format[0] != VK_FORMAT_R8_UNORM || vk->format[1] != VK_FORMAT_R8G8_UNORM ||
                 !image->sem[1] || image->queue_family[0] != (uint32_t)device->qf[0].idx ||
                 image->queue_family[1] != (uint32_t)device->qf[0].idx)
              : (vk->format[0] != VK_FORMAT_G8_B8R8_2PLANE_420_UNORM ||
                 !(vk->img_flags & VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT) ||
                 image->queue_family[0] != VK_QUEUE_FAMILY_IGNORED))
        return 0;

    dimensions[0] = frames->width;
    dimensions[1] = frames->height;
    images[0] = (uint64_t)(uintptr_t)image->img[0];
    images[1] = (uint64_t)(uintptr_t)image->img[1];
    return 1;
}

int kanto_vulkan_cuda_pool(AVBufferRef *device, int width, int height, AVBufferRef **result)
{
    AVBufferRef *ref = av_hwframe_ctx_alloc(device);
    if (!ref)
        return AVERROR(ENOMEM);
    AVHWFramesContext *frames = (AVHWFramesContext *)ref->data;
    AVVulkanFramesContext *vk = frames->hwctx;
    frames->format = AV_PIX_FMT_VULKAN;
    frames->sw_format = AV_PIX_FMT_NV12;
    frames->width = width;
    frames->height = height;
    vk->flags = AV_VK_FRAME_FLAG_DISABLE_MULTIPLANE;
    vk->usage = VK_IMAGE_USAGE_SAMPLED_BIT;
    int status = av_hwframe_ctx_init(ref);
    if (status < 0)
        av_buffer_unref(&ref);
    *result = ref;
    return status;
}

int kanto_vulkan_wait_cuda_copy(const AVFrame *frame)
{
    const AVHWFramesContext *frames = (const AVHWFramesContext *)frame->hw_frames_ctx->data;
    const AVVulkanDeviceContext *vk = frames->device_ctx->hwctx;
    const AVVkFrame *image = (const AVVkFrame *)frame->data[0];
    PFN_vkGetDeviceProcAddr get_device =
        (PFN_vkGetDeviceProcAddr)vk->get_proc_addr(vk->inst, "vkGetDeviceProcAddr");
    PFN_vkWaitSemaphores wait = (PFN_vkWaitSemaphores)get_device(vk->act_dev, "vkWaitSemaphores");
    const VkSemaphoreWaitInfo info = {
        .sType = VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO,
        .semaphoreCount = 2,
        .pSemaphores = image->sem,
        .pValues = image->sem_value,
    };
    // Do not release the NVDEC source while CUDA still reads it.
    return wait(vk->act_dev, &info, UINT64_MAX) == VK_SUCCESS ? 0 : AVERROR_EXTERNAL;
}

void kanto_vulkan_lock_frame(const AVFrame *frame, struct video_image_state state[2])
{
    AVHWFramesContext *frames = (AVHWFramesContext *)frame->hw_frames_ctx->data;
    AVVulkanFramesContext *vk = frames->hwctx;
    AVVkFrame *image = (AVVkFrame *)frame->data[0];
    vk->lock_frame(frames, image);
    for (int i = 0; i < 2 && image->img[i]; ++i)
        state[i] = (struct video_image_state) {
            .semaphore = (uint64_t)(uintptr_t)image->sem[i],
            .value = image->sem_value[i],
            .layout = image->layout[i],
        };
}

void kanto_vulkan_unlock_frame(const AVFrame *frame, int submitted)
{
    AVHWFramesContext *frames = (AVHWFramesContext *)frame->hw_frames_ctx->data;
    AVVulkanFramesContext *vk = frames->hwctx;
    AVVkFrame *image = (AVVkFrame *)frame->data[0];
    if (submitted) {
        for (int i = 0; i < 2 && image->img[i]; ++i) {
            image->layout[i] = VK_IMAGE_LAYOUT_GENERAL;
            image->access[i] = VK_ACCESS_SHADER_READ_BIT;
            ++image->sem_value[i];
        }
    }
    vk->unlock_frame(frames, image);
}
#else
// FFmpeg can be linked on systems that don't install the Vulkan development headers.
struct video_handles;
struct video_image_state;
int kanto_vulkan_decode_device(const struct video_handles *handles, int interop, AVBufferRef **result)
{
    (void)handles;
    (void)interop;
    (void)result;
    return AVERROR(ENOSYS);
}
int kanto_vulkan_nv12_images(const AVFrame *frame, uint32_t dimensions[2], uint64_t images[2])
{
    (void)frame;
    (void)dimensions;
    (void)images;
    return 0;
}
int kanto_vulkan_cuda_pool(AVBufferRef *device, int width, int height, AVBufferRef **result)
{
    (void)device;
    (void)width;
    (void)height;
    (void)result;
    return AVERROR(ENOSYS);
}
int kanto_vulkan_wait_cuda_copy(const AVFrame *frame)
{
    (void)frame;
    return AVERROR(ENOSYS);
}
void kanto_vulkan_lock_frame(const AVFrame *frame, struct video_image_state *state)
{
    (void)frame;
    (void)state;
}
void kanto_vulkan_unlock_frame(const AVFrame *frame, int submitted)
{
    (void)frame;
    (void)submitted;
}
#endif
