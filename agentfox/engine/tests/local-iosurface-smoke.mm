/* This Source Code Form is subject to the terms of the Mozilla Public License
 * Version 2.0. If a copy of the MPL was not distributed with this file, you can
 * obtain one at https://mozilla.org/MPL/2.0/. */

// The child receives an IOSurface send right, imports it into a second Metal
// process, then reports release. The same surface is used for every picture.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <CoreVideo/CoreVideo.h>
#import <Metal/Metal.h>

#include <bsm/libbsm.h>
#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

#include <array>
#include <cstdio>
#include <cstdlib>

struct SurfaceMessage {
  mach_msg_header_t header;
  mach_msg_body_t body;
  mach_msg_port_descriptor_t surface;
};

struct Request {
  mach_msg_header_t header;
  uint32_t frame;
};

struct ReceivedRequest {
  Request request;
  mach_msg_audit_trailer_t trailer;
};

static constexpr std::array<uint32_t, 3> kRows{0xffff0000, 0xff00ff00,
                                                0xff0000ff};

static void Check(bool ok, const char* operation) {
  if (!ok) {
    std::fprintf(stderr, "%s failed\n", operation);
    std::exit(1);
  }
}

static void CheckMach(kern_return_t result, const char* operation) {
  if (result != KERN_SUCCESS) {
    std::fprintf(stderr, "%s failed (%s [%d])\n", operation,
                 mach_error_string(result), result);
    std::exit(1);
  }
}

static mach_port_t OpenReplyPort() {
  mach_port_t port = MACH_PORT_NULL;
  CheckMach(mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &port),
            "allocate reply port");
  return port;
}

static void RequestFrame(mach_port_t server, mach_port_t reply, uint32_t frame) {
  Request request{};
  request.header.msgh_bits =
      MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND_ONCE);
  request.header.msgh_size = sizeof(request);
  request.header.msgh_remote_port = server;
  request.header.msgh_local_port = reply;
  request.frame = frame;
  CheckMach(mach_msg(&request.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                     sizeof(request), 0, MACH_PORT_NULL, 3000, MACH_PORT_NULL),
            "send frame request");
}

static mach_port_t ReceiveRequest(mach_port_t server, pid_t child, uint32_t frame) {
  ReceivedRequest message{};
  CheckMach(mach_msg(&message.request.header,
                     MACH_RCV_MSG | MACH_RCV_TIMEOUT |
                         MACH_RCV_TRAILER_TYPE(MACH_MSG_TRAILER_FORMAT_0) |
                         MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT),
                     0, sizeof(message), server, 8000, MACH_PORT_NULL),
            "receive frame request");
  Check(message.request.header.msgh_size == sizeof(Request) &&
            message.trailer.msgh_trailer_size >= sizeof(mach_msg_audit_trailer_t) &&
            audit_token_to_pid(message.trailer.msgh_audit) == child &&
            audit_token_to_euid(message.trailer.msgh_audit) == geteuid() &&
            message.request.frame == frame,
        "verify viewer identity and release order");
  return message.request.header.msgh_remote_port;
}

static void SendFrame(mach_port_t reply, IOSurfaceRef surface) {
  if (surface) {
    SurfaceMessage message{};
    message.header.msgh_bits =
        MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND_ONCE, 0) | MACH_MSGH_BITS_COMPLEX;
    message.header.msgh_size = sizeof(message);
    message.header.msgh_remote_port = reply;
    message.body.msgh_descriptor_count = 1;
    message.surface.name = IOSurfaceCreateMachPort(surface);
    Check(MACH_PORT_VALID(message.surface.name), "export IOSurface");
    message.surface.disposition = MACH_MSG_TYPE_MOVE_SEND;
    message.surface.type = MACH_MSG_PORT_DESCRIPTOR;
    CheckMach(mach_msg(&message.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                      sizeof(message), 0, MACH_PORT_NULL, 3000, MACH_PORT_NULL),
              "send IOSurface");
  } else {
    mach_msg_header_t message{};
    message.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND_ONCE, 0);
    message.msgh_size = sizeof(message);
    message.msgh_remote_port = reply;
    CheckMach(mach_msg(&message, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                      sizeof(message), 0, MACH_PORT_NULL, 3000, MACH_PORT_NULL),
              "send ready notification");
  }
}

static IOSurfaceRef ReceiveFrame(mach_port_t port, bool first) {
  struct {
    SurfaceMessage message;
    mach_msg_max_trailer_t trailer;
  } received{};
  auto& message = received.message;
  CheckMach(mach_msg(&message.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0,
                     sizeof(received), port, 8000, MACH_PORT_NULL),
            "receive picture");
  if (!first) {
    Check(message.header.msgh_size == sizeof(mach_msg_header_t),
          "receive ready notification");
    return nullptr;
  }
  Check(message.header.msgh_size == sizeof(SurfaceMessage) &&
            (message.header.msgh_bits & MACH_MSGH_BITS_COMPLEX) &&
            message.body.msgh_descriptor_count == 1 &&
            message.surface.type == MACH_MSG_PORT_DESCRIPTOR,
        "receive IOSurface right");
  IOSurfaceRef surface = IOSurfaceLookupFromMachPort(message.surface.name);
  CheckMach(mach_port_deallocate(mach_task_self(), message.surface.name),
            "release IOSurface send right");
  Check(surface, "import IOSurface");
  return surface;
}

static id<MTLTexture> SurfaceTexture(id<MTLDevice> device, IOSurfaceRef surface) {
  MTLTextureDescriptor* desc = [MTLTextureDescriptor
      texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                   width:64 height:32 mipmapped:NO];
  desc.storageMode = MTLStorageModeShared;
  desc.usage = MTLTextureUsageShaderRead;
  id<MTLTexture> texture = [device newTextureWithDescriptor:desc
                                                  iosurface:surface plane:0];
  Check(texture != nil, "import IOSurface into Metal");
  return texture;
}

static void Viewer(id<MTLDevice> device, const char* name) {
  mach_port_t server = MACH_PORT_NULL;
  CheckMach(bootstrap_look_up(bootstrap_port, name, &server),
            "look up the producer");
  auto reply = OpenReplyPort();
  CVMetalTextureCacheRef cache = nullptr;
  Check(CVMetalTextureCacheCreate(kCFAllocatorDefault, nullptr, device, nullptr,
                                 &cache) == kCVReturnSuccess,
        "create Metal texture cache");
  CVPixelBufferRef pixelBuffer = nullptr;
  CVMetalTextureRef importedTexture = nullptr;
  id<MTLTexture> texture = nil;
  for (uint32_t frame = 0; frame < kRows.size(); ++frame) {
    RequestFrame(server, reply, frame);
    if (auto surface = ReceiveFrame(reply, frame == 0)) {
      NSDictionary* attrs = @{(__bridge NSString*)kCVPixelBufferMetalCompatibilityKey: @YES};
      Check(CVPixelBufferCreateWithIOSurface(kCFAllocatorDefault, surface,
                                            (__bridge CFDictionaryRef)attrs,
                                            &pixelBuffer) == kCVReturnSuccess,
            "wrap IOSurface as a CoreVideo buffer");
      CFRelease(surface);
      Check(CVMetalTextureCacheCreateTextureFromImage(
                kCFAllocatorDefault, cache, pixelBuffer, nullptr,
                MTLPixelFormatBGRA8Unorm, 64, 32, 0,
                &importedTexture) == kCVReturnSuccess,
            "import a CoreVideo picture into Metal");
      texture = CVMetalTextureGetTexture(importedTexture);
      Check(texture != nil, "get imported Metal texture");
    }
    // Read the middle column through Metal's texture API, for the smoke only.
    uint32_t rows[32]{};
    [texture getBytes:rows bytesPerRow:sizeof(uint32_t)
           fromRegion:MTLRegionMake2D(32, 0, 1, 32) mipmapLevel:0];
    for (uint32_t pixel : rows) {
      Check(pixel == kRows[frame], "shared row value");
    }
  }
  // The last release, without asking for another picture.
  RequestFrame(server, reply, uint32_t(kRows.size()));
  CFRelease(importedTexture);
  CFRelease(pixelBuffer);
  CFRelease(cache);
  mach_port_destroy(mach_task_self(), reply);
  mach_port_deallocate(mach_task_self(), server);
}

int main(int argc, char** argv) {
  @autoreleasepool {
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    Check(device != nil, "create Metal device");
    if (argc == 2) {
      Viewer(device, argv[1]);
      return 0;
    }
    NSDictionary* properties = @{
      (__bridge NSString*)kIOSurfaceWidth: @64,
      (__bridge NSString*)kIOSurfaceHeight: @32,
      (__bridge NSString*)kIOSurfaceBytesPerElement: @4,
      (__bridge NSString*)kIOSurfacePixelFormat: @0x42475241  // BGRA
    };
    IOSurfaceRef surface = IOSurfaceCreate((__bridge CFDictionaryRef)properties);
    Check(surface, "allocate IOSurface");
    id<MTLTexture> texture = SurfaceTexture(device, surface);
    NSString* service =
        [@"com.kanto.frames.smoke." stringByAppendingString:NSUUID.UUID.UUIDString];
    mach_port_t server = MACH_PORT_NULL;
    CheckMach(bootstrap_check_in(bootstrap_port, service.UTF8String, &server),
              "register disposable rendezvous");
    pid_t child = 0;
    char* args[] = {argv[0], const_cast<char*>(service.UTF8String), nullptr};
    extern char** environ;
    Check(posix_spawn(&child, argv[0], nullptr, nullptr, args, environ) == 0,
          "start viewer process");

    id<MTLCommandQueue> queue = [device newCommandQueue];
    id<MTLBuffer> upload = [device newBufferWithLength:64 * 32 * sizeof(uint32_t)
                                              options:MTLResourceStorageModeShared];
    Check(queue != nil && upload != nil, "allocate producer command queue and upload");
    for (uint32_t frame = 0; frame < kRows.size(); ++frame) {
      const auto reply = ReceiveRequest(server, child, frame);
      auto* pixels = static_cast<uint32_t*>(upload.contents);
      for (size_t i = 0; i < 64 * 32; ++i) {
        pixels[i] = kRows[frame];
      }
      id<MTLCommandBuffer> buffer = [queue commandBuffer];
      id<MTLBlitCommandEncoder> blit = [buffer blitCommandEncoder];
      [blit copyFromBuffer:upload sourceOffset:0
          sourceBytesPerRow:64 * sizeof(uint32_t)
        sourceBytesPerImage:64 * 32 * sizeof(uint32_t)
                 sourceSize:MTLSizeMake(64, 32, 1)
                  toTexture:texture destinationSlice:0 destinationLevel:0
          destinationOrigin:MTLOriginMake(0, 0, 0)];
      [blit endEncoding];
      [buffer commit];
      [buffer waitUntilCompleted];
      Check(buffer.status == MTLCommandBufferStatusCompleted, "complete the producer blit");
      SendFrame(reply, frame == 0 ? surface : nullptr);
    }
    auto reply = ReceiveRequest(server, child, uint32_t(kRows.size()));
    mach_port_deallocate(mach_task_self(), reply);
    int status = -1;
    Check(waitpid(child, &status, 0) == child && WIFEXITED(status) &&
              WEXITSTATUS(status) == 0,
          "viewer status");
    mach_port_destroy(mach_task_self(), server);
    CFRelease(surface);
    std::printf("Metal (%s): transferred an IOSurface, drew and released three pictures in one slot\n",
                device.name.UTF8String);
    return 0;
  }
}
