#include "media.h"

#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <VideoToolbox/VideoToolbox.h>

#include <dispatch/dispatch.h>
#include <fcntl.h>
#include <mach/mach.h>
#include <poll.h>
#include <servers/bootstrap.h>
#include <sys/socket.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <vector>

namespace kanto_mac {

using Bytes = std::vector<uint8_t>;
constexpr uint64_t kTimeoutUs = 3000000;
constexpr size_t kMaxPicture = 3 * 1024 * 1024 / 4 * 3;  // screen.rs, before base64

uint64_t Now() {
  return clock_gettime_nsec_np(CLOCK_MONOTONIC) / 1000;
}

void Put(Bytes& bytes, uint64_t value, unsigned count) {
  for (unsigned i = 0; i < count; ++i)
    bytes.push_back(uint8_t(value >> (8 * i)));
}

void Append(Bytes& bytes, const uint8_t* data, size_t size) {
  bytes.insert(bytes.end(), data, data + size);
}

void Field(Bytes& bytes, const char* text) {
  size_t size = strlen(text);
  bytes.push_back(uint8_t(size));
  bytes.insert(bytes.end(), text, text + size);
}

Bytes Reason(uint8_t tag, const char* text) {
  Bytes body{tag};
  body.insert(body.end(), text, text + strlen(text));
  return body;
}

bool Socket(int fd) {
  int enabled = 1;
  return fcntl(fd, F_SETFD, FD_CLOEXEC) == 0 &&
         setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &enabled, sizeof(enabled)) == 0;
}

// The daemon and the viewer may both hand us nonblocking descriptors. Never
// change file status flags shared with their other owners.
bool Wait(int fd, short events, uint64_t deadline) {
  for (;;) {
    uint64_t now = Now();
    if (now >= deadline)
      return false;
    pollfd pfd{fd, events, 0};
    int n = poll(&pfd, 1, int((deadline - now + 999) / 1000));
    if (n >= 0)
      return n && (pfd.revents & events);
    if (errno != EINTR)
      return false;
  }
}

bool Read(int fd, uint8_t* data, size_t size, uint64_t deadline) {
  while (size) {
    // The descriptor can reach us before the viewer writes H. On Darwin
    // an immediate MSG_DONTWAIT read on this handed-off socket can return
    // zero before the first byte. Require readability before testing EOF,
    // including between fragments, under a single absolute deadline.
    if (!Wait(fd, POLLIN, deadline))
      return false;
    ssize_t n = recv(fd, data, size, MSG_DONTWAIT);
    if (n > 0) {
      data += n;
      size -= n;
    } else if (!n || (errno != EINTR && errno != EAGAIN)) {
      return false;
    }
  }
  return true;
}

// Only the daemon writer and the admission worker can wait for space.
// Tiny B/F records fail closed on backpressure instead of stalling other viewers.
bool Send(int fd, const Bytes& body, bool wait = false) {
  uint64_t deadline = Now() + kTimeoutUs;
  // Both supported Mac slices are little-endian. Send the length and body
  // together without copying the compressed access unit a second time.
  uint32_t size = uint32_t(body.size());
  iovec parts[] = {{&size, sizeof(size)}, {const_cast<uint8_t*>(body.data()), body.size()}};
  msghdr message{};
  message.msg_iov = parts;
  message.msg_iovlen = 2;
  while (message.msg_iovlen) {
    ssize_t n = sendmsg(fd, &message, MSG_DONTWAIT);
    if (n > 0) {
      while (n > 0) {
        auto& part = *message.msg_iov;
        size_t used = std::min(size_t(n), part.iov_len);
        n -= used;
        part.iov_base = static_cast<uint8_t*>(part.iov_base) + used;
        part.iov_len -= used;
        if (!part.iov_len) {
          ++message.msg_iov;
          --message.msg_iovlen;
        }
      }
    } else if (!n || (errno != EINTR &&
                      (errno != EAGAIN || !wait || !Wait(fd, POLLOUT, deadline)))) {
      return false;
    }
  }
  return true;
}

struct Frame {
  Frame(IOSurfaceRef source, uint32_t gen, uint64_t time, void* ctx,
        void (*done)(void*))
      : surface(source), generation(gen), captured(time), context(ctx), release(done) {
    if (surface)
      CFRetain(surface);
  }
  ~Frame() {
    if (surface)
      CFRelease(surface);
    release(context);
  }

  bool Valid() const {
    if (!surface || IOSurfaceGetPixelFormat(surface) != kCVPixelFormatType_32BGRA ||
        IOSurfaceGetPlaneCount(surface) != 0)
      return false;
    size_t width = IOSurfaceGetWidth(surface), height = IOSurfaceGetHeight(surface);
    return width && width <= 8192 && height && height <= 8192 &&
           IOSurfaceGetBytesPerElement(surface) == 4 &&
           IOSurfaceGetBytesPerRow(surface) >= 4 * width &&
           IOSurfaceGetBytesPerRow(surface) <= IOSurfaceGetAllocSize(surface) / height;
  }

  void Dimensions(Bytes& bytes) const {
    Put(bytes, IOSurfaceGetWidth(surface), 2);
    Put(bytes, IOSurfaceGetHeight(surface), 2);
  }

  IOSurfaceRef surface;
  uint32_t generation;
  uint64_t captured;
  void* context;
  void (*release)(void*);
};

using Picture = std::shared_ptr<Frame>;

// Viz has four slots. Reserve two for capture and VideoToolbox even if
// several local windows stop drawing. Only distinct local pictures count.
struct LocalLoan {
  explicit LocalLoan(Picture source) : frame(std::move(source)) {}
  Picture frame;
};
using Loan = std::shared_ptr<LocalLoan>;

struct LocalPool {
  Loan Acquire(const Picture& frame) {
    if (generation != frame->generation) {
      generation = frame->generation;
      slots = {};
    }
    for (auto& slot : slots) {
      if (auto loan = slot.lock(); loan && loan->frame == frame)
        return loan;
    }
    for (auto& slot : slots) {
      if (slot.expired()) {
        auto loan = std::make_shared<LocalLoan>(frame);
        slot = loan;
        return loan;
      }
    }
    return {};
  }
  uint32_t generation = 0;
  std::array<std::weak_ptr<LocalLoan>, 2> slots;
};

// EOF isn't an R. GPUI's CVPixelBuffer marks the surface in use through
// Metal completion. Keep the lease independently of the closing socket.
void Retire(Loan picture, unsigned delayMs = 16) {
  if (IOSurfaceIsInUse(picture->frame->surface)) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, delayMs * NSEC_PER_MSEC),
                   dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
      Retire(picture, std::min(500u, 2 * delayMs));
    });
  }
}

// These layouts are shared with local_frames_mach.rs.
struct Request {
  mach_msg_header_t header;
  std::array<uint8_t, 16> proof;
};
struct PictureRight {
  mach_msg_header_t header;
  mach_msg_body_t body;
  mach_msg_port_descriptor_t port;
  uint32_t generation;
  uint32_t slot;
};
static_assert(sizeof(Request) == 40 && sizeof(PictureRight) == 48);

mach_port_t Open(int fd, const char*& reason) {
  uid_t uid;
  gid_t gid;
  pid_t pid = 0;
  socklen_t length = sizeof(pid);
  uint8_t hello[5];
  reason = "Could not verify the local viewer";
  if (getpeereid(fd, &uid, &gid) != 0 || uid != geteuid() ||
      getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &pid, &length) != 0 ||
      length != sizeof(pid) || pid <= 0)
    return MACH_PORT_NULL;
  reason = "Incomplete local viewer greeting";
  if (!Read(fd, hello, sizeof(hello), Now() + kTimeoutUs))
    return MACH_PORT_NULL;
  reason = "Invalid local viewer greeting length";
  if (memcmp(hello, "\1\0\0\0", 4) != 0)
    return MACH_PORT_NULL;
  reason = "Unsupported local viewer greeting";
  if (hello[4] != 'H')
    return MACH_PORT_NULL;

  NSString* name = [@"com.kanto.frames." stringByAppendingString:NSUUID.UUID.UUIDString];
  mach_port_t server = MACH_PORT_NULL;
  reason = "Could not register the private Mach frame channel";
  if (bootstrap_check_in(bootstrap_port, name.UTF8String, &server) != KERN_SUCCESS)
    return MACH_PORT_NULL;

  std::array<uint8_t, 16> proof;
  arc4random_buf(proof.data(), proof.size());
  Bytes welcome{'J'};
  Put(welcome, getpid(), 4);
  Append(welcome, proof.data(), proof.size());
  const char* service = name.UTF8String;
  welcome.insert(welcome.end(), service, service + strlen(service));

  struct {
    Request request;
    mach_msg_audit_trailer_t audit;
  } received{};
  auto& header = received.request.header;
  reason = "Could not authenticate the private Mach frame channel";
  bool arrived = Send(fd, welcome, true) &&
      mach_msg(&header, MACH_RCV_MSG | MACH_RCV_TIMEOUT |
                            MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT),
               0, sizeof(received), server, 1000, MACH_PORT_NULL) == MACH_MSG_SUCCESS;
  mach_port_mod_refs(mach_task_self(), server, MACH_PORT_RIGHT_RECEIVE, -1);
  if (!arrived)
    return MACH_PORT_NULL;

  // As in GPUI, audit token words 1 and 5 are effective uid and pid.
  const auto& audit = received.audit;
  if (header.msgh_size != sizeof(Request) ||
      (header.msgh_bits & MACH_MSGH_BITS_COMPLEX) ||
      MACH_MSGH_BITS_REMOTE(header.msgh_bits) != MACH_MSG_TYPE_MOVE_SEND ||
      !MACH_PORT_VALID(header.msgh_remote_port) ||
      audit.msgh_trailer_type != MACH_MSG_TRAILER_FORMAT_0 ||
      audit.msgh_trailer_size < sizeof(audit) ||
      audit.msgh_audit.val[1] != uid || audit.msgh_audit.val[5] != uint32_t(pid) ||
      received.request.proof != proof) {
    mach_msg_destroy(&header);
    return MACH_PORT_NULL;
  }
  return header.msgh_remote_port;
}

bool Export(mach_port_t reply, IOSurfaceRef surface, uint32_t generation,
            uint32_t slot) {
  PictureRight message{};
  message.header.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0) |
                             MACH_MSGH_BITS_COMPLEX;
  message.header.msgh_size = sizeof(message);
  message.header.msgh_remote_port = reply;
  message.body.msgh_descriptor_count = 1;
  message.port.name = IOSurfaceCreateMachPort(surface);
  if (!MACH_PORT_VALID(message.port.name))
    return false;
  message.port.disposition = MACH_MSG_TYPE_MOVE_SEND;
  message.port.type = MACH_MSG_PORT_DESCRIPTOR;
  message.generation = generation;
  message.slot = slot;
  auto status = mach_msg(&message.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
                         sizeof(message), 0, MACH_PORT_NULL, 0, MACH_PORT_NULL);
  if (status != MACH_MSG_SUCCESS) {
    // A timed-out send returns the copied destination right as well.
    if (status == MACH_SEND_TIMED_OUT)
      mach_msg_destroy(&message.header);
    else
      mach_port_deallocate(mach_task_self(), message.port.name);
    return false;
  }
  return true;
}

struct Binding {
  ~Binding() {
    if (surface)
      CFRelease(surface);
  }
  IOSurfaceRef surface = nullptr;  // Pin identity, not the producer's frame lease.
  uint32_t generation = 0;
  Loan held;
};

struct Viewer {
  Viewer(uint64_t id, int socket) : id(id), fd(socket) {}
  ~Viewer() {
    if (MACH_PORT_VALID(reply))
      mach_port_deallocate(mach_task_self(), reply);
    close(fd);
    for (auto& binding : bindings)
      if (binding.held)
        Retire(std::move(binding.held));
  }

  void Stop() {
    stopped = true;
    // The daemon also holds a duplicate for revocation.
    shutdown(fd, SHUT_RDWR);
  }

  bool Control(const uint8_t* bytes) {
    if (!memcmp(bytes, "\1\0\0\0D", 5) && sent && !confirmed) {
      confirmed = true;
      deadline = 0;
      return true;
    }
    if (memcmp(bytes, "\6\0\0\0R", 5) || bytes[9] >= bindings.size())
      return false;
    uint32_t generation;
    memcpy(&generation, bytes + 5, 4);
    auto& binding = bindings[bytes[9]];
    if (!binding.held || binding.generation != generation)
      return false;
    binding.held.reset();
    --outstanding;
    if (confirmed)
      deadline = 0;
    return true;
  }

  bool Publish(const Picture& frame, LocalPool& pool) {
    if (stopped || !reply || !frame || last.lock() == frame)
      return true;
    auto loan = outstanding < 2 ? pool.Acquire(frame) : Loan();
    if (!loan) {
      if (!deadline)
        deadline = Now() + kTimeoutUs;
      return true;
    }

    // CoreVideo may recycle a surface independently of the capture slot.
    // Never replace an outstanding binding, including across a resize.
    size_t slot = bindings.size();
    for (size_t i = 0; i < bindings.size(); ++i) {
      const auto& b = bindings[i];
      if (b.surface && IOSurfaceGetID(b.surface) == IOSurfaceGetID(frame->surface)) {
        if (b.held)
          return true;
        slot = i;
        break;
      }
      if (!b.held && (slot == bindings.size() || !b.surface ||
                      b.generation != frame->generation))
        slot = i;
    }
    auto& binding = bindings[slot];
    if (!binding.surface || IOSurfaceGetID(binding.surface) != IOSurfaceGetID(frame->surface) ||
        binding.generation != frame->generation) {
      if (!Export(reply, frame->surface, frame->generation, slot))
        return false;
      Bytes buffer{'B'};
      Put(buffer, frame->generation, 4);
      buffer.push_back(uint8_t(slot));
      frame->Dimensions(buffer);
      if (!Send(fd, buffer))
        return false;
      if (binding.surface)
        CFRelease(binding.surface);
      binding.surface = frame->surface;
      CFRetain(binding.surface);
      binding.generation = frame->generation;
    }

    Bytes body{'F'};
    Put(body, binding.generation, 4);
    body.push_back(uint8_t(slot));
    Put(body, frame->captured, 8);
    Put(body, Now(), 8);
    if (!Send(fd, body))
      return false;
    binding.held = std::move(loan);
    ++outstanding;
    if (confirmed)
      deadline = 0;
    else if (!deadline)
      deadline = Now() + kTimeoutUs;
    sent = active = true;
    last = frame;
    return true;
  }

  uint64_t id;
  int fd;
  mach_port_t reply = MACH_PORT_NULL;
  std::array<Binding, 8> bindings;
  std::weak_ptr<Frame> last;
  unsigned outstanding = 0;
  uint64_t deadline = 0;
  bool sent = false, confirmed = false, active = false, reported = false;
  bool stopped = false;
};

}  // namespace kanto_mac

// A VT output callback and the final release of its input buffer need not
// coincide. Tie a second reference to the actual CVPixelBuffer lifetime.
@interface KantoVideoInput : NSObject {
 @public
  kanto_mac::Picture picture;
}
@end
@implementation KantoVideoInput
@end

namespace kanto_mac {

struct Output {
  Bytes greeting;
  Bytes config;
  Bytes picture;
};

// VT produces AVC length-prefixed NALs. screen.rs also reconstructs a
// decoder record from the parameter sets in every IDR for late subscribers.
bool Packetize(CMSampleBufferRef sample, const Frame& frame, bool force,
               Output& output) {
  auto format = CMSampleBufferGetFormatDescription(sample);
  auto data = CMSampleBufferGetDataBuffer(sample);
  if (!format || !data || !CMSampleBufferDataIsReady(sample) ||
      CMSampleBufferGetNumSamples(sample) != 1)
    return false;
  size_t size = CMBlockBufferGetDataLength(data);
  if (!size || size > kMaxPicture)
    return false;

  const uint8_t* sps = nullptr;
  const uint8_t* pps = nullptr;
  size_t spsSize = 0, ppsSize = 0;
  int prefix = 0;
  if (CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
          format, 0, &sps, &spsSize, nullptr, &prefix) != noErr ||
      prefix != 4 || spsSize < 4 || spsSize > UINT16_MAX || (sps[0] & 31) != 7 ||
      CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
          format, 1, &pps, &ppsSize, nullptr, nullptr) != noErr ||
      !ppsSize || ppsSize > UINT16_MAX || (pps[0] & 31) != 8)
    return false;

  auto& body = output.picture;
  body.reserve(22 + 8 + spsSize + ppsSize + size);
  body.insert(body.end(), {'F', 0});
  frame.Dimensions(body);
  Put(body, frame.captured, 8);
  Put(body, Now(), 8);
  size_t start = body.size();
  body.resize(start + size);
  if (CMBlockBufferCopyDataBytes(data, 0, size, body.data() + start) != kCMBlockBufferNoErr)
    return false;

  bool slice = false, idr = false;
  for (size_t i = start; i < body.size();) {
    if (body.size() - i < 5)
      return false;
    uint32_t length = (uint32_t(body[i]) << 24) | (uint32_t(body[i + 1]) << 16) |
                      (uint32_t(body[i + 2]) << 8) | body[i + 3];
    i += 4;
    if (!length || length > body.size() - i)
      return false;
    uint8_t kind = body[i] & 31;
    slice |= kind == 1 || kind == 5;
    idr |= kind == 5;
    i += length;
  }
  if (!idr)
    return slice && !force;
  if (size + 8 + spsSize + ppsSize > kMaxPicture)
    return false;

  auto& config = output.config;
  config.push_back('C');
  frame.Dimensions(config);
  config.insert(config.end(), {1, sps[1], sps[2], sps[3], 0xff, 0xe1});
  Bytes sets;
  auto parameter = [&](const uint8_t* unit, size_t n) {
    uint8_t hi = uint8_t(n >> 8), lo = uint8_t(n);
    config.insert(config.end(), {hi, lo});
    Append(config, unit, n);
    sets.insert(sets.end(), {0, 0, hi, lo});
    Append(sets, unit, n);
  };
  parameter(sps, spsSize);
  config.push_back(1);
  parameter(pps, ppsSize);
  body[1] = 1;
  body.insert(body.begin() + start, sets.begin(), sets.end());
  return true;
}

struct Encoder {
  VTCompressionSessionRef session = nullptr;
  int64_t pts = 0;

  ~Encoder() { Reset(); }

  void Reset() {
    if (session) {
      VTCompressionSessionCompleteFrames(session, kCMTimeIndefinite);
      VTCompressionSessionInvalidate(session);
      CFRelease(session);
      session = nullptr;
    }
    pts = 0;
  }

  bool Start(const Frame& frame, int fps, int bitrate, Bytes& greeting) {
    NSDictionary* specification = @{
      (__bridge NSString*)kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder: @YES
    };
    NSDictionary* attributes = @{
      (__bridge NSString*)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
      (__bridge NSString*)kCVPixelBufferIOSurfacePropertiesKey: @{}
    };
    if (VTCompressionSessionCreate(
            nullptr, int32_t(IOSurfaceGetWidth(frame.surface)),
            int32_t(IOSurfaceGetHeight(frame.surface)), kCMVideoCodecType_H264,
            (__bridge CFDictionaryRef)specification, (__bridge CFDictionaryRef)attributes,
            nullptr, nullptr, nullptr, &session) != noErr)
      return false;

    NSDictionary* settings = @{
      (__bridge NSString*)kVTCompressionPropertyKey_RealTime: @YES,
      (__bridge NSString*)kVTCompressionPropertyKey_AllowFrameReordering: @NO,
      (__bridge NSString*)kVTCompressionPropertyKey_ProfileLevel:
          (__bridge NSString*)kVTProfileLevel_H264_Main_AutoLevel,
      // Kanto decodes limited-range BT.601 on every platform. VideoToolbox
      // would otherwise choose a different BGRA conversion for HD surfaces.
      (__bridge NSString*)kVTCompressionPropertyKey_YCbCrMatrix:
          (__bridge NSString*)kCMFormatDescriptionYCbCrMatrix_ITU_R_601_4,
      (__bridge NSString*)kVTCompressionPropertyKey_PixelTransferProperties: @{
        (__bridge NSString*)kVTPixelTransferPropertyKey_DestinationYCbCrMatrix:
            (__bridge NSString*)kCVImageBufferYCbCrMatrix_ITU_R_601_4
      },
      (__bridge NSString*)kVTCompressionPropertyKey_AverageBitRate: @(bitrate),
      (__bridge NSString*)kVTCompressionPropertyKey_ExpectedFrameRate: @(fps),
      (__bridge NSString*)kVTCompressionPropertyKey_MaxKeyFrameInterval: @(2 * fps)
    };
    if (VTSessionSetProperties(session, (__bridge CFDictionaryRef)settings) != noErr ||
        VTCompressionSessionPrepareToEncodeFrames(session) != noErr)
      return false;
    CFTypeRef hardware = nullptr;
    VTSessionCopyProperty(session, kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,
                          nullptr, &hardware);
    bool accelerated = hardware && CFEqual(hardware, kCFBooleanTrue);
    if (hardware)
      CFRelease(hardware);
    // Version one: there is no scroll stamp in the Chromium capture ABI.
    greeting = {'H', 1, uint8_t(accelerated)};
    Field(greeting, "VideoToolbox");
    Field(greeting, "iosurface");
    greeting.insert(greeting.end(), {0, 0, uint8_t(!accelerated)});
    return true;
  }

  bool Encode(const Picture& frame, int fps, int bitrate, bool key, Output& output) {
    if (!session) {
      if (!Start(*frame, fps, bitrate, output.greeting))
        return false;
      key = true;
    }
    CVPixelBufferRef pixel = nullptr;
    if (CVPixelBufferCreateWithIOSurface(nullptr, frame->surface, nullptr, &pixel) !=
        kCVReturnSuccess)
      return false;
    // The compression session's matrix describes its output. Also tell the
    // BGRA pixel transfer which coefficients to use before the hardware encode.
    CVBufferSetAttachment(pixel, kCVImageBufferYCbCrMatrixKey,
                          kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                          kCVAttachmentMode_ShouldPropagate);
    KantoVideoInput* lease = [KantoVideoInput new];
    lease->picture = frame;
    CVBufferSetAttachment(pixel, CFSTR("dev.kanto.viz.lease"),
                          (__bridge CFTypeRef)lease, kCVAttachmentMode_ShouldNotPropagate);

    NSDictionary* options = key ? @{
      (__bridge NSString*)kVTEncodeFrameOptionKey_ForceKeyFrame: @YES
    } : nil;
    // A second encode of a static frame must advance the encoder clock, but
    // its original capture time still goes on the wire.
    pts = std::max(pts + 1, int64_t(Now()));
    struct Result {
      CMSampleBufferRef sample = nullptr;
      ~Result() {
        if (sample)
          CFRelease(sample);
      }
    };
    auto result = std::make_shared<Result>();
    OSStatus status = VTCompressionSessionEncodeFrameWithOutputHandler(
        session, pixel, CMTimeMake(pts, 1000000), CMTimeMake(1, fps),
        (__bridge CFDictionaryRef)options, nullptr,
        ^(OSStatus status, VTEncodeInfoFlags flags, CMSampleBufferRef sample) {
          if (status == noErr && !(flags & kVTEncodeInfo_FrameDropped) && sample) {
            CFRetain(sample);
            result->sample = sample;
          }
        });
    CFRelease(pixel);
    // Only one job is in flight. Drain on the codec worker so even a single
    // static IDR is delivered, without stalling publication to local viewers.
    return status == noErr &&
           VTCompressionSessionCompleteFrames(session, kCMTimeIndefinite) == noErr &&
           result->sample && Packetize(result->sample, *frame, key, output);
  }
};

struct Media {
  explicit Media(int socket) : fd(socket) {
    timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, state);
    dispatch_group_enter(work);
    dispatch_source_set_event_handler(timer, ^{ Schedule(); });
    dispatch_source_set_cancel_handler(timer, ^{ dispatch_group_leave(work); });
    dispatch_resume(timer);
  }
  ~Media() { close(fd); }

  // State transitions, local publication and all daemon writes are serialized
  // here. Blocking admissions, viewer reads and VT run outside this queue.
  dispatch_queue_t state = dispatch_queue_create("dev.kanto.frames", DISPATCH_QUEUE_SERIAL);
  dispatch_group_t work = dispatch_group_create();
  dispatch_source_t timer;
  int fd;
  bool closed = false;
  std::vector<std::shared_ptr<Viewer>> viewers;
  LocalPool pool;
  Picture latest;
  Encoder encoder;
  int fps = 0, bitrate = 0;
  bool capture = false, video = false, key = false, dirty = false, busy = false;
  bool retrying = false;
  uint64_t epoch = 0, next = 0;

  void Stop() {
    if (closed)
      return;
    closed = true;
    dispatch_source_cancel(timer);
    latest.reset();
    for (const auto& viewer : viewers)
      viewer->Stop();
  }

  void Fail() {
    Stop();
    // Wake the channel's command reader on asynchronous failure.
    shutdown(fd, SHUT_RDWR);
  }

  void Write(const Bytes& body) {
    if (!closed && !body.empty() && !Send(fd, body, true))
      Fail();
  }

  void Report(uint64_t id, bool drawing) {
    Bytes body{'Q'};
    Put(body, id, 8);
    body.push_back(uint8_t(drawing));
    Write(body);
  }

  void Update(Viewer& viewer) {
    if (viewer.stopped)
      return;
    if (!viewer.Publish(latest, pool)) {
      viewer.Stop();
      return;
    }
    bool drawing = viewer.confirmed && viewer.active;
    if (viewer.reported != drawing) {
      viewer.reported = drawing;
      Report(viewer.id, drawing);
    }
  }

  // A viewer can be admitted before S or after the last paint. Its reader
  // outlives any pause, and GPUI confirms only once per connection.
  void Serve(Viewer* viewer) {
    const char* reason = nullptr;
    mach_port_t reply = Open(viewer->fd, reason);
    if (reply) {
      dispatch_sync(state, ^{
        viewer->reply = reply;
        Update(*viewer);
      });
      for (;;) {
        pollfd pfd{viewer->fd, POLLIN, 0};
        int n = poll(&pfd, 1, 1000);
        if (n < 0 && errno == EINTR)
          continue;
        if (n < 0 || (n && !(pfd.revents & POLLIN)))
          break;
        if (!n) {
          dispatch_sync(state, ^{
            // A disconnected viewer may have completed GPU retirement
            // without an R. Retry a pending static frame on the same tick.
            if (viewer->deadline) {
              Update(*viewer);
              if (viewer->deadline && Now() >= viewer->deadline)
                viewer->Stop();
            }
          });
          continue;
        }
        uint8_t bytes[10]{};
        uint64_t deadline = Now() + kTimeoutUs;
        if (!Read(viewer->fd, bytes, 5, deadline) ||
            (bytes[0] == 6 && !Read(viewer->fd, bytes + 5, 5, deadline)))
          break;
        const uint8_t* control = bytes;
        dispatch_sync(state, ^{
          if ((viewer->deadline && Now() >= viewer->deadline) || !viewer->Control(control))
            viewer->Stop();
          else if (control[0] == 6) {
            // R can unblock other windows even without another Viz paint.
            for (const auto& window : viewers)
              Update(*window);
          } else {
            Update(*viewer);
          }
        });
      }
    } else {
      Send(viewer->fd, Reason('N', reason));
    }
    dispatch_sync(state, ^{
      viewer->Stop();
      Report(viewer->id, false);
      viewers.erase(std::find_if(viewers.begin(), viewers.end(),
                                 [viewer](const auto& v) { return v.get() == viewer; }));
    });
  }

  void Admit(uint64_t id, int socket) {
    auto viewer = std::make_shared<Viewer>(id, socket);
    bool duplicate = std::any_of(viewers.begin(), viewers.end(),
                                 [id](const auto& v) { return v->id == id; });
    if (duplicate || viewers.size() >= 32 || !Socket(socket)) {
      viewer->Stop();
      if (!duplicate)
        Report(id, false);
      return;
    }
    viewers.push_back(viewer);
    dispatch_group_async(work, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      @autoreleasepool {
        Serve(viewer.get());
      }
    });
  }

  void Restart() {
    ++epoch;
    next = 0;
    key = true;
    retrying = false;
    if (!busy)
      encoder.Reset();
  }

  void Reset() {
    latest.reset();
    dirty = false;
    Restart();
    for (auto& viewer : viewers) {
      viewer->active = false;
      viewer->deadline = 0;
      Update(*viewer);
    }
  }

  void Schedule() {
    if (closed || busy || !video || !latest || (!dirty && !key))
      return;
    uint64_t now = Now();
    if (now < next) {
      dispatch_source_set_timer(timer, dispatch_time(DISPATCH_TIME_NOW, (next - now) * 1000),
                                DISPATCH_TIME_FOREVER, 0);
      return;
    }

    next = now + 1000000 / fps;
    busy = true;
    Picture frame = latest;
    uint64_t job = epoch;
    int rate = fps, bits = bitrate;
    bool force = key;
    key = dirty = false;
    dispatch_group_async(work, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      @autoreleasepool {
        Output output;
        bool ok = encoder.Encode(frame, rate, bits, force, output);
        const Output* result = &output;
        dispatch_sync(state, ^{
          busy = false;
          if (closed || job != epoch) {
            // Never carry references or packets over a tab/format change.
            encoder.Reset();
          } else if (ok) {
            retrying = false;
            Write(result->greeting);
            Write(result->config);
            Write(result->picture);
          } else if (!retrying) {
            // A realtime drop must not strand a static key request. Start a
            // clean reference chain with the newest lease, once.
            retrying = key = true;
            encoder.Reset();
          } else {
            Write(Reason('E', "VideoToolbox could not encode a BGRA IOSurface"));
            Fail();
          }
          Schedule();
        });
      }
    });
  }

  bool Command(uint8_t tag, uint64_t arg, int socket) {
    if (socket >= 0 && (closed || tag != 'Q'))
      close(socket);
    if (closed)
      return false;
    switch (tag) {
      case 'Q':
        if (socket < 0)
          return false;
        Admit(arg, socket);
        break;
      case 'S':
        if (!(arg & 0xffff) || (arg & 0xffff) > 120 || !(arg >> 16) ||
            (arg >> 16) > 100000000)
          return false;
        fps = int(arg & 0xffff);
        bitrate = int(arg >> 16);
        capture = video = true;
        Restart();
        break;
      case 'P':
        capture = video = false;
        Reset();
        break;
      case 'O':
        video = capture && arg;
        if (!video)
          Restart();
        else
          key = true;
        break;
      case 'K':
        if (video)
          key = true;
        break;
      default:
        return true;
    }
    Schedule();
    return !closed;
  }

  bool Push(const Picture& frame) {
    if (closed)
      return false;
    if (!capture)
      return true;
    if (latest && (frame->generation < latest->generation ||
                   (frame->generation == latest->generation && frame->captured &&
                    frame->captured < latest->captured)))
      return true;
    if (!frame->Valid())
      return false;
    if (latest && (frame->generation != latest->generation ||
                   IOSurfaceGetWidth(frame->surface) != IOSurfaceGetWidth(latest->surface) ||
                   IOSurfaceGetHeight(frame->surface) != IOSurfaceGetHeight(latest->surface)))
      Restart();
    latest = frame;
    for (const auto& viewer : viewers)
      Update(*viewer);
    dirty = true;
    Schedule();
    return !closed;
  }
};

}  // namespace kanto_mac

extern "C" void* kanto_mac_media_new(int fd) {
  int socket = fcntl(fd, F_DUPFD_CLOEXEC, 0);
  if (socket < 0)
    return nullptr;
  if (!kanto_mac::Socket(socket)) {
    close(socket);
    return nullptr;
  }
  return new kanto_mac::Media(socket);
}

extern "C" void kanto_mac_media_free(void* opaque) {
  auto* media = static_cast<kanto_mac::Media*>(opaque);
  if (!media)
    return;
  dispatch_sync(media->state, ^{ media->Stop(); });
  // Never join from the state queue: readers and VT finish there.
  dispatch_group_wait(media->work, DISPATCH_TIME_FOREVER);
  delete media;
}

extern "C" void kanto_mac_media_reset(void* opaque) {
  auto* media = static_cast<kanto_mac::Media*>(opaque);
  if (media)
    dispatch_sync(media->state, ^{ media->Reset(); });
}

extern "C" bool kanto_mac_media_audio(void* opaque, const uint8_t* data, uint32_t size) {
  auto* media = static_cast<kanto_mac::Media*>(opaque);
  __block bool ok = false;
  dispatch_sync(media->state, ^{
    if (media->capture)
      media->Write(kanto_mac::Bytes(data, data + size));
    ok = !media->closed;
  });
  return ok;
}

extern "C" bool kanto_mac_media_command(void* opaque, uint8_t tag, uint64_t arg, int fd) {
  auto* media = static_cast<kanto_mac::Media*>(opaque);
  if (!media) {
    if (fd >= 0)
      close(fd);
    return false;
  }
  __block bool ok = false;
  dispatch_sync(media->state, ^{ ok = media->Command(tag, arg, fd); });
  return ok;
}

extern "C" bool kanto_mac_media_push(void* opaque, IOSurfaceRef surface,
                                     uint32_t generation, uint64_t captured_us,
                                     void* context, void (*release)(void*)) {
  auto picture = std::make_shared<kanto_mac::Frame>(surface, generation, captured_us,
                                                   context, release);
  auto* media = static_cast<kanto_mac::Media*>(opaque);
  if (!media)
    return false;
  __block bool ok = false;
  dispatch_sync(media->state, ^{ ok = media->Push(picture); });
  return ok;
}
