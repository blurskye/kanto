// Viz pixmaps to one Annex B access unit per call. FFmpeg owns the codec and
// NV12 pool. The release build has neither libavfilter nor libswscale.
#include <errno.h>
#include <limits.h>
#include <linux/dma-buf.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>

#include <libavcodec/avcodec.h>
#include <libavutil/common.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <va/va_drmcommon.h>
#include <va/va_vpp.h>

#include "nv_dma.h"

// Shared with encoder.rs. DRM names describe a little-endian word, whereas
// VA's RGB fourccs name the bytes in memory.
enum { VAAPI, NVENC, X264, NVENC_DMA };
enum {
    NV12 = MKTAG('N', 'V', '1', '2'),
    YU12 = MKTAG('Y', 'U', '1', '2'),
    AR24 = MKTAG('A', 'R', '2', '4'),
    XR24 = MKTAG('X', 'R', '2', '4'),
    AB24 = MKTAG('A', 'B', '2', '4'),
    XB24 = MKTAG('X', 'B', '2', '4'),
};

typedef struct {
    int fd;
    uint32_t stride;
    uint64_t offset, size;
} Plane;

typedef struct {
    uint32_t width, height, fourcc, count;
    uint64_t modifier;
    Plane planes[4];
    const void *lease;
    const void *(*retain)(const void *);
    void (*release)(const void *);
} Input;

typedef struct {
    AVCodecContext *codec;
    AVPacket *packet;
    AVBufferRef *device;
    NvDma *dma;
    VADisplay display;
    VAConfigID config;
    VAContextID vpp;
    int64_t pts;
} Encoder;

void kanto_encoder_free(Encoder *e) {
    if (!e)
        return;
    av_packet_free(&e->packet);
    avcodec_free_context(&e->codec);
    nv_dma_free(e->dma);
    if (e->vpp != VA_INVALID_ID)
        vaDestroyContext(e->display, e->vpp);
    if (e->config != VA_INVALID_ID)
        vaDestroyConfig(e->display, e->config);
    av_buffer_unref(&e->device);
    free(e);
}

static int open_pool(Encoder *e, enum AVHWDeviceType type, const char *name,
                     enum AVPixelFormat format) {
    AVCodecContext *c = e->codec;
    int ret = av_hwdevice_ctx_create(&e->device, type, name, NULL, 0);
    if (ret < 0)
        return ret;
    c->pix_fmt = format;
    c->hw_frames_ctx = av_hwframe_ctx_alloc(e->device);
    if (!c->hw_frames_ctx)
        return AVERROR(ENOMEM);
    AVHWFramesContext *pool = (AVHWFramesContext *)c->hw_frames_ctx->data;
    pool->format = format;
    pool->sw_format = AV_PIX_FMT_NV12;
    pool->width = c->width;
    pool->height = c->height;
    return av_hwframe_ctx_init(c->hw_frames_ctx);
}

static int open_vaapi(Encoder *e, uint32_t fourcc) {
    AVCodecContext *c = e->codec;
    int ret = open_pool(e, AV_HWDEVICE_TYPE_VAAPI, getenv("KANTO_VAAPI_DEVICE"), AV_PIX_FMT_VAAPI);
    if (ret < 0)
        return ret;
    AVHWDeviceContext *device = (AVHWDeviceContext *)e->device->data;
    e->display = ((AVVAAPIDeviceContext *)device->hwctx)->display;
    if (fourcc != NV12 && fourcc != YU12) {
        if (vaCreateConfig(e->display, VAProfileNone, VAEntrypointVideoProc, NULL, 0, &e->config) !=
                VA_STATUS_SUCCESS ||
            vaCreateContext(e->display, e->config, c->width, c->height, VA_PROGRESSIVE, NULL, 0,
                            &e->vpp) != VA_STATUS_SUCCESS)
            return AVERROR_EXTERNAL;
    }
    return av_opt_set_int(c->priv_data, "async_depth", 1, 0);
}

static int open_codec(Encoder *e, const Input *in, int backend, int fps, uint32_t bitrate) {
    const char *names[] = {"h264_vaapi", "h264_nvenc", "libx264", "h264_nvenc"};
    const AVCodec *codec = avcodec_find_encoder_by_name(names[backend]);
    if (!codec)
        return AVERROR_ENCODER_NOT_FOUND;
    AVCodecContext *c = e->codec = avcodec_alloc_context3(codec);
    e->packet = av_packet_alloc();
    if (!c || !e->packet)
        return AVERROR(ENOMEM);

    // 4:2:0 cannot represent an odd last row or column.
    c->width = in->width & ~1u;
    c->height = in->height & ~1u;
    c->time_base = (AVRational){1, fps};
    c->framerate = (AVRational){fps, 1};
    c->gop_size = fps * 2;
    c->max_b_frames = 0;
    c->bit_rate = c->rc_max_rate = bitrate;
    c->rc_buffer_size = FFMIN(2LL * bitrate / fps, INT_MAX);
    c->profile = AV_PROFILE_H264_MAIN;
    c->color_range = AVCOL_RANGE_MPEG;
    c->colorspace = AVCOL_SPC_SMPTE170M;
    c->log_level_offset = AV_LOG_INFO - AV_LOG_WARNING;
    int ret;
    if (backend == VAAPI) {
        ret = open_vaapi(e, in->fourcc);
    } else {
        c->pix_fmt = in->fourcc == YU12 ? AV_PIX_FMT_YUV420P : AV_PIX_FMT_NV12;
        if (backend == NVENC || backend == NVENC_DMA) {
            if (backend == NVENC_DMA) {
                ret = open_pool(e, AV_HWDEVICE_TYPE_CUDA, NULL, AV_PIX_FMT_CUDA);
                if (ret < 0)
                    return ret;
                ret = nv_dma_open(&e->dma, e->device, in->modifier, c->width, c->height);
                if (ret < 0)
                    return ret;
            } else if (in->fourcc == AR24 || in->fourcc == XR24) {
                c->pix_fmt = AV_PIX_FMT_BGRA;
            } else if (in->fourcc == AB24 || in->fourcc == XB24) {
                c->pix_fmt = AV_PIX_FMT_RGBA;
            }
            if ((ret = av_opt_set(c->priv_data, "preset", "p1", 0)) < 0 ||
                (ret = av_opt_set(c->priv_data, "tune", "ull", 0)) < 0 ||
                (ret = av_opt_set_int(c->priv_data, "delay", 0, 0)) < 0 ||
                (ret = av_opt_set_int(c->priv_data, "zerolatency", 1, 0)) < 0)
                return ret;
        } else {
            c->thread_count = 4;
            if ((ret = av_opt_set(c->priv_data, "preset", "ultrafast", 0)) < 0 ||
                (ret = av_opt_set(c->priv_data, "tune", "zerolatency", 0)) < 0)
                return ret;
        }
        ret = av_opt_set_int(c->priv_data, "forced-idr", 1, 0);
    }
    if (ret < 0)
        return ret;
    // No GLOBAL_HEADER: the decoder record comes from the IDR's own SPS/PPS.
    return avcodec_open2(c, codec, NULL);
}

// Several planes can be dup()s of one object. PRIME_2 wants one entry per
// object, its full size (not the visible plane size), and one composed layer.
static int describe(const Input *in, VADRMPRIMESurfaceDescriptor *desc) {
    uint32_t planes = 1;
    switch (in->fourcc) {
    case NV12:
        desc->fourcc = VA_FOURCC_NV12;
        planes = 2;
        break;
    case YU12:
        desc->fourcc = VA_FOURCC_I420;
        planes = 3;
        break;
    case AR24:
        desc->fourcc = VA_FOURCC_BGRA;
        break;
    case XR24:
        desc->fourcc = VA_FOURCC_BGRX;
        break;
    case AB24:
        desc->fourcc = VA_FOURCC_RGBA;
        break;
    case XB24:
        desc->fourcc = VA_FOURCC_RGBX;
        break;
    default:
        return AVERROR(ENOTSUP);
    }
    if (in->count < planes || in->count > 4 || (!in->modifier && in->count != planes))
        return AVERROR(EINVAL);
    desc->width = in->width;
    desc->height = in->height;
    desc->num_layers = 1;
    desc->layers[0].drm_format = in->fourcc;
    desc->layers[0].num_planes = in->count;
    struct stat objects[4];
    for (unsigned i = 0; i < in->count; ++i) {
        const Plane *p = &in->planes[i];
        struct stat st;
        if (fstat(p->fd, &st) < 0)
            return AVERROR(errno);
        if (st.st_size <= 0 || st.st_size > UINT32_MAX || p->offset >= (uint64_t)st.st_size ||
            !p->stride || p->stride > INT_MAX)
            return AVERROR(EINVAL);
        if (!in->modifier) {
            uint32_t rows = i ? (in->height + 1) / 2 : in->height;
            uint32_t bytes = planes == 1 ? 4 * in->width : in->width;
            if (i)
                bytes = (in->width + 1) / 2 * (planes == 2 ? 2 : 1);
            uint64_t end = (uint64_t)(rows - 1) * p->stride + bytes;
            if (p->stride < bytes || end > p->size || p->offset + end > (uint64_t)st.st_size)
                return AVERROR(EINVAL);
        }
        unsigned j = 0;
        while (j < desc->num_objects &&
               (objects[j].st_dev != st.st_dev || objects[j].st_ino != st.st_ino))
            ++j;
        if (j == desc->num_objects) {
            objects[j] = st;
            desc->objects[j].fd = p->fd;
            desc->objects[j].size = st.st_size;
            desc->objects[j].drm_format_modifier = in->modifier;
            ++desc->num_objects;
        }
        desc->layers[0].object_index[i] = j;
        desc->layers[0].offset[i] = p->offset;
        desc->layers[0].pitch[i] = p->stride;
    }
    return 0;
}

// A direct NV12 surface can outlive avcodec_send_frame. Its last FFmpeg
// reference owns a Viz lease, not just another descriptor for the pixmap.
typedef struct {
    VADisplay display;
    const void *lease;
    void (*release)(const void *);
} Import;

static void release_import(void *opaque, uint8_t *data) {
    Import *import = opaque;
    VASurfaceID surface = (uintptr_t)data;
    vaSyncSurface(import->display, surface);
    vaDestroySurfaces(import->display, &surface, 1);
    import->release(import->lease);
    free(import);
}

static int convert_vaapi(Encoder *e, VASurfaceID src, AVFrame *frame) {
    int ret = av_hwframe_get_buffer(e->codec->hw_frames_ctx, frame, 0);
    if (ret < 0)
        return ret;
    VASurfaceID dst = (uintptr_t)frame->data[3];
    VARectangle rect = {0, 0, frame->width, frame->height};
    VAProcPipelineParameterBuffer params = {
        .surface = src,
        .surface_region = &rect,
        .output_region = &rect,
        .output_color_standard = VAProcColorStandardBT601,
    };
    VABufferID buffer;
    VADisplay d = e->display;
    if (vaCreateBuffer(d, e->vpp, VAProcPipelineParameterBufferType, sizeof(params), 1, &params,
                       &buffer) != VA_STATUS_SUCCESS)
        return AVERROR_EXTERNAL;
    VAStatus status = vaBeginPicture(d, e->vpp, dst);
    if (status == VA_STATUS_SUCCESS) {
        status = vaRenderPicture(d, e->vpp, &buffer, 1);
        VAStatus end = vaEndPicture(d, e->vpp);
        // The source can go back to Viz only once this blit has completed.
        if (vaSyncSurface(d, dst) != VA_STATUS_SUCCESS || end != VA_STATUS_SUCCESS)
            status = VA_STATUS_ERROR_OPERATION_FAILED;
    }
    vaDestroyBuffer(d, buffer);
    return status == VA_STATUS_SUCCESS ? 0 : AVERROR_EXTERNAL;
}

static int import_vaapi(Encoder *e, const Input *in, VADRMPRIMESurfaceDescriptor *desc,
                        AVFrame *frame) {
    VASurfaceAttrib attrs[] = {
        {.type = VASurfaceAttribPixelFormat,
         .flags = VA_SURFACE_ATTRIB_SETTABLE,
         .value = {.type = VAGenericValueTypeInteger, .value.i = desc->fourcc}},
        {.type = VASurfaceAttribMemoryType,
         .flags = VA_SURFACE_ATTRIB_SETTABLE,
         .value = {.type = VAGenericValueTypeInteger,
                   .value.i = VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2}},
        {.type = VASurfaceAttribExternalBufferDescriptor,
         .flags = VA_SURFACE_ATTRIB_SETTABLE,
         .value = {.type = VAGenericValueTypePointer, .value.p = desc}},
    };
    int yuv = in->fourcc == NV12;
    VASurfaceID surface;
    if (vaCreateSurfaces(e->display, yuv ? VA_RT_FORMAT_YUV420 : VA_RT_FORMAT_RGB32, in->width,
                         in->height, &surface, 1, attrs, 3) != VA_STATUS_SUCCESS)
        return AVERROR_EXTERNAL;
    if (in->fourcc != NV12) {
        int ret = convert_vaapi(e, surface, frame);
        vaDestroySurfaces(e->display, &surface, 1);
        return ret;
    }
    frame->hw_frames_ctx = av_buffer_ref(e->codec->hw_frames_ctx);
    frame->data[3] = (uint8_t *)(uintptr_t)surface;
    Import *import = malloc(sizeof(*import));
    if (import && frame->hw_frames_ctx) {
        frame->buf[0] = av_buffer_create(frame->data[3], sizeof(surface), release_import, import,
                                         AV_BUFFER_FLAG_READONLY);
    }
    if (!frame->buf[0]) {
        free(import);
        vaDestroySurfaces(e->display, &surface, 1);
        return AVERROR(ENOMEM);
    }
    *import = (Import){e->display, in->retain(in->lease), in->release};
    return 0;
}

// Limited-range BT.601. Average each 2x2 block before subsampling chroma.
static void rgb_to_nv12(const uint8_t *src, size_t stride, int red, AVFrame *frame) {
    for (int y = 0; y < frame->height; y += 2) {
        uint8_t *uv = frame->data[1] + y / 2 * frame->linesize[1];
        for (int x = 0; x < frame->width; x += 2) {
            int r = 0, g = 0, b = 0;
            for (int dy = 0; dy < 2; ++dy) {
                uint8_t *luma = frame->data[0] + (y + dy) * frame->linesize[0];
                for (int dx = 0; dx < 2; ++dx) {
                    const uint8_t *p = src + (y + dy) * stride + (x + dx) * 4;
                    luma[x + dx] = 16 + ((66 * p[red] + 129 * p[1] + 25 * p[2 - red] + 128) >> 8);
                    r += p[red];
                    g += p[1];
                    b += p[2 - red];
                }
            }
            uv[x] = 128 + ((-38 * r - 74 * g + 112 * b + 512) >> 10);
            uv[x + 1] = 128 + ((112 * r - 94 * g - 18 * b + 512) >> 10);
        }
    }
}

static int sync_read(int fd, uint64_t phase) {
    struct dma_buf_sync sync = {.flags = DMA_BUF_SYNC_READ | phase};
    while (ioctl(fd, DMA_BUF_IOCTL_SYNC, &sync) < 0) {
        if (errno == ENOTTY) // Ordinary shared files, including memfd.
            return 0;
        if (errno != EINTR && errno != EAGAIN)
            return AVERROR(errno);
    }
    return 0;
}

// Copy only validated linear rows into FFmpeg-owned, padded memory. A mapping
// of a tiled or implicit layout is not evidence that its bytes are linear.
static int copy_pixels(const Input *in, const VADRMPRIMESurfaceDescriptor *desc, AVFrame *frame) {
    int ret = av_frame_get_buffer(frame, 0);
    if (ret < 0)
        return ret;
    for (unsigned i = 0; i < in->count; ++i) {
        const Plane *p = &in->planes[i];
        size_t size = desc->objects[desc->layers[0].object_index[i]].size;
        void *base = mmap(NULL, size, PROT_READ, MAP_SHARED, p->fd, 0);
        if (base == MAP_FAILED)
            return AVERROR(errno);
        ret = sync_read(p->fd, DMA_BUF_SYNC_START);
        if (ret == 0) {
            const uint8_t *src = (const uint8_t *)base + p->offset;
            if (in->count == 1 && frame->format == AV_PIX_FMT_NV12) {
                int red = in->fourcc == AR24 || in->fourcc == XR24 ? 2 : 0;
                rgb_to_nv12(src, p->stride, red, frame);
            } else {
                int bytes = av_image_get_linesize(frame->format, frame->width, i);
                av_image_copy_plane(frame->data[i], frame->linesize[i], src, p->stride, bytes,
                                    i ? frame->height / 2 : frame->height);
            }
            ret = sync_read(p->fd, DMA_BUF_SYNC_END);
        }
        munmap(base, size);
        if (ret < 0)
            return ret;
    }
    return 0;
}

// Viz's I420 descriptors alias a single read-only shared memory region,
// not a PRIME object. describe() checked every offset, row pitch and extent.
// Pack the two chroma planes together while writing the VA surface, without
// a staging copy or a second colour conversion.
static int pack_i420(const Input *in, const VADRMPRIMESurfaceDescriptor *desc, AVFrame *dst) {
    if (desc->num_objects != 1 || dst->format != AV_PIX_FMT_NV12 ||
        dst->width != (int)(in->width & ~1u) || dst->height != (int)(in->height & ~1u) ||
        !dst->data[0] || !dst->data[1] ||
        dst->linesize[0] < dst->width || dst->linesize[1] < dst->width)
        return AVERROR(EINVAL);
    size_t size = desc->objects[0].size;
    const Plane *p = in->planes;
    void *base = mmap(NULL, size, PROT_READ, MAP_SHARED, p[0].fd, 0);
    if (base == MAP_FAILED)
        return AVERROR(errno);
    const uint8_t *src = base;
    av_image_copy_plane(dst->data[0], dst->linesize[0], src + p[0].offset, p[0].stride,
                        dst->width, dst->height);
    for (int y = 0; y < dst->height / 2; ++y) {
        const uint8_t *u = src + p[1].offset + y * p[1].stride;
        const uint8_t *v = src + p[2].offset + y * p[2].stride;
        uint8_t *uv = dst->data[1] + y * dst->linesize[1];
        for (int x = 0; x < dst->width / 2; ++x) {
            uv[2 * x] = u[x];
            uv[2 * x + 1] = v[x];
        }
    }
    munmap(base, size);
    return 0;
}

static int upload_i420(Encoder *e, const Input *in, const VADRMPRIMESurfaceDescriptor *desc,
                       AVFrame *frame) {
    int ret = av_hwframe_get_buffer(e->codec->hw_frames_ctx, frame, 0);
    if (ret < 0)
        return ret;
    AVFrame *mapped = av_frame_alloc();
    if (!mapped)
        return AVERROR(ENOMEM);
    mapped->format = AV_PIX_FMT_NV12;
    ret = av_hwframe_map(mapped, frame, AV_HWFRAME_MAP_WRITE | AV_HWFRAME_MAP_OVERWRITE);
    if (ret >= 0)
        ret = pack_i420(in, desc, mapped);
    // Unmap before submitting the destination to the encoder.
    av_frame_free(&mapped);
    return ret;
}

// Rust owns *state, including after failure. *data borrows its packet until
// the next call or destruction. A delayed packet would strand a static page.
int kanto_encode(Encoder **state, const Input *in, int backend, int fps, uint32_t bitrate,
                 int force, const uint8_t **data) {
    VADRMPRIMESurfaceDescriptor desc = {0};
    int ret = describe(in, &desc);
    if (ret < 0)
        return ret;
    if (in->fourcc == YU12 && in->modifier)
        return AVERROR(ENOTSUP);
    if (backend == NVENC_DMA) {
        if (in->fourcc != NV12 || in->count != 2 || ((in->width | in->height) & 1))
            return AVERROR(ENOTSUP);
    } else if (backend != VAAPI && in->modifier) {
        return AVERROR(ENOTSUP);
    }
    Encoder *e = *state;
    if (!e) {
        e = *state = calloc(1, sizeof(*e));
        if (!e)
            return AVERROR(ENOMEM);
        e->config = e->vpp = VA_INVALID_ID;
        ret = open_codec(e, in, backend, fps, bitrate);
        if (ret < 0)
            return ret;
    }
    AVFrame *frame = av_frame_alloc();
    if (!frame)
        return AVERROR(ENOMEM);
    frame->format = e->codec->pix_fmt;
    frame->width = e->codec->width;
    frame->height = e->codec->height;
    if (backend == VAAPI && in->fourcc == YU12) {
        ret = upload_i420(e, in, &desc, frame);
    } else if (backend == VAAPI) {
        ret = import_vaapi(e, in, &desc, frame);
    } else if (backend == NVENC_DMA) {
        // NVENC caches CUDA registrations beyond av_frame_unref. Only submit
        // stable, contiguous pool allocations, never transient import pointers.
        ret = av_hwframe_get_buffer(e->codec->hw_frames_ctx, frame, 0);
        if (ret >= 0)
            ret = nv_dma_copy(e->dma, &desc, frame);
    } else {
        ret = copy_pixels(in, &desc, frame);
    }
    if (ret >= 0) {
        frame->pts = e->pts++;
        if (force)
            frame->pict_type = AV_PICTURE_TYPE_I;
        ret = avcodec_send_frame(e->codec, frame);
    }
    av_frame_free(&frame);
    if (ret < 0)
        return ret;
    ret = avcodec_receive_packet(e->codec, e->packet);
    if (ret < 0)
        return ret;
    *data = e->packet->data;
    return e->packet->size;
}
