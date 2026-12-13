#pragma once

#include <IOSurface/IOSurface.h>
#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Serialize these calls. The helper duplicates the daemon socket and owns
// its write side; the caller continues to read commands from the original.
void* kanto_mac_media_new(int fd);
void kanto_mac_media_free(void* media);

// Forget the old tab before accepting its replacement's first surface.
void kanto_mac_media_reset(void* media);
bool kanto_mac_media_audio(void* media, const uint8_t* data, uint32_t size);

// Q takes ownership of the admitted viewer fd, including on failure.
// For S, arg = fps | (uint64_t(bitrate) << 16). Other commands pass fd = -1.
bool kanto_mac_media_command(void* media, uint8_t tag, uint64_t arg, int fd);

// Borrows a completed BGRA surface and always consumes the producer lease.
// The latest lease stays available for static viewers and key requests.
// release must be thread-safe, including for disconnected GPU readers that
// may outlive the stream. It must not synchronously reenter these functions.
bool kanto_mac_media_push(void* media, IOSurfaceRef surface, uint32_t generation,
                          uint64_t captured_us, void* context,
                          void (*release)(void*));

#ifdef __cplusplus
}
#endif
