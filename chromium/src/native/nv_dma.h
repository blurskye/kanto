#pragma once

#include <libavutil/frame.h>
#include <va/va.h>
#include <va/va_drmcommon.h>

typedef struct NvDma NvDma;

// One bridge per encoder. The CUDA device must outlive the bridge.
int nv_dma_open(NvDma **out, AVBufferRef *device, uint64_t modifier, unsigned width, unsigned height);
// Borrows the Viz lease until all GPU reads complete, including on failure.
int nv_dma_copy(NvDma *dma, const VADRMPRIMESurfaceDescriptor *src, AVFrame *dst);
void nv_dma_free(NvDma *dma);
