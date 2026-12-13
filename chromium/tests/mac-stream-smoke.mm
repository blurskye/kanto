// macOS component acceptance. Act as Viz and the daemon, with a separate
// native viewer importing the same IOSurfaces as the VideoToolbox encoder.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <CoreVideo/CoreVideo.h>
#import <VideoToolbox/VideoToolbox.h>
#include <arpa/inet.h>
#include <bsm/libbsm.h>
#include <fcntl.h>
#include <mach/mach.h>
#include <poll.h>
#include <servers/bootstrap.h>
#include <spawn.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <thread>
#include <vector>

extern "C" void kanto_mac_channel(int, int, int, uint32_t);

static void check(bool ok, const char* what) {
    if (!ok) { fprintf(stderr, "Failed: %s\n", what); exit(1); }
}

static void readAll(int fd, void* data, size_t bytes) {
    while (bytes) {
        auto n = recv(fd, data, bytes, 0);
        if (n < 0 && errno == EINTR) continue;
        check(n > 0, "read message");
        data = static_cast<uint8_t*>(data) + n;
        bytes -= size_t(n);
    }
}

static std::vector<uint8_t> message(int fd) {
    uint32_t len;
    readAll(fd, &len, 4);
    check(len > 0 && len < (1 << 24), "message length");
    std::vector<uint8_t> body(len);
    readAll(fd, body.data(), len);
    return body;
}

template<class T>
static T field(const std::vector<uint8_t>& bytes, size_t offset) {
    T value;
    check(offset + sizeof(value) <= bytes.size(), "message field");
    memcpy(&value, bytes.data() + offset, sizeof(value));
    return value;
}

static constexpr int width = 1280, height = 720;
// Decode the actual HD IDR to video-range NV12. Asking for BGRA here could
// undo the encoder's choice of matrix and mask a mismatch with other clients.
static void checkColor(std::vector<uint8_t>& body, uint8_t blue) {
    size_t pos = 22;
    const uint8_t* sets[2];
    size_t sizes[2];
    for (int i = 0; i < 2; ++i) {
        sizes[i] = ntohl(field<uint32_t>(body, pos));
        pos += 4;
        check(sizes[i] && sizes[i] <= body.size() - pos && (body[pos] & 31) == 7 + i,
              "SPS/PPS before IDR");
        sets[i] = body.data() + pos;
        pos += sizes[i];
    }
    CMVideoFormatDescriptionRef format = nullptr;
    check(CMVideoFormatDescriptionCreateFromH264ParameterSets(
              nullptr, 2, sets, sizes, 4, &format) == noErr, "decode format");
    CMBlockBufferRef data = nullptr;
    const size_t length = body.size() - pos;
    check(length && CMBlockBufferCreateWithMemoryBlock(nullptr, body.data() + pos, length,
              kCFAllocatorNull, nullptr, 0, length, 0, &data) == noErr, "IDR data");
    CMSampleBufferRef sample = nullptr;
    check(CMSampleBufferCreateReady(nullptr, data, format, 1, 0, nullptr, 1, &length,
                                    &sample) == noErr, "IDR sample");
    VTDecompressionSessionRef session = nullptr;
    NSDictionary* output = @{
        (__bridge NSString*)kCVPixelBufferPixelFormatTypeKey:
            @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
    };
    check(VTDecompressionSessionCreate(nullptr, format, nullptr, (__bridge CFDictionaryRef)output,
                                       nullptr, &session) == noErr, "create test decoder");
    __block CVPixelBufferRef decoded = nullptr;
    check(VTDecompressionSessionDecodeFrameWithOutputHandler(
              session, sample, VTDecodeFrameFlags(0), nullptr,
              ^(OSStatus status, VTDecodeInfoFlags, CVImageBufferRef image, CMTime, CMTime) {
                  if (status == noErr && image)
                      decoded = CVPixelBufferRetain(image);
              }) == noErr && VTDecompressionSessionFinishDelayedFrames(session) == noErr &&
          VTDecompressionSessionWaitForAsynchronousFrames(session) == noErr && decoded,
          "decode IDR");
    check(CVPixelBufferGetPixelFormatType(decoded) == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange &&
          CVPixelBufferLockBaseAddress(decoded, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess,
          "read test NV12");
    auto plane = [](CVPixelBufferRef pixel, size_t index) {
        return static_cast<const uint8_t*>(CVPixelBufferGetBaseAddressOfPlane(pixel, index)) +
            (height >> (1 + index)) * CVPixelBufferGetBytesPerRowOfPlane(pixel, index) + width / 2;
    };
    const int y = plane(decoded, 0)[0], u = plane(decoded, 1)[0], v = plane(decoded, 1)[1];
    printf("HD BGRA(blue=%d,green=224,red=16) -> YUV(%d,%d,%d)\n", blue, y, u, v);
    check(abs(y - (16 + ((66 * 16 + 129 * 224 + 25 * blue + 128) >> 8))) <= 6 &&
          abs(u - (128 + ((-38 * 16 - 74 * 224 + 112 * blue + 128) >> 8))) <= 6 &&
          abs(v - (128 + ((112 * 16 - 94 * 224 - 18 * blue + 128) >> 8))) <= 6,
          "limited BT.601 HD color");
    CVPixelBufferUnlockBaseAddress(decoded, kCVPixelBufferLock_ReadOnly);
    CVPixelBufferRelease(decoded);
    VTDecompressionSessionInvalidate(session);
    CFRelease(session);
    CFRelease(sample);
    CFRelease(data);
    CFRelease(format);
}

static void key(int fd, bool first, uint64_t captured, uint8_t blue) {
    bool config = false, greeting = !first;
    for (int i = 0; i < 4; ++i) {
        auto body = message(fd);
        if (body[0] == 'H') {
            check(body.size() > 4 && body.size() >= 4u + body[3], "encoder greeting");
            printf("VideoToolbox: %.*s hardware=%d\n", body[3], body.data()+4, body[2]&1);
            greeting = true;
        } else if (body[0] == 'C') {
            check(body.size() >= 13 && body[5] == 1 && body[9] == 255, "avcC");
            config = true;
        } else {
            check(body[0] == 'F' && greeting && (config || !first) && body.size() > 27 &&
                  body[1] == 1 && field<uint16_t>(body, 2) == width &&
                  field<uint16_t>(body, 4) == height && field<uint64_t>(body, 6) == captured,
                  "HD key picture");
            checkColor(body, blue);
            return;
        }
    }
    check(false, "no key picture");
}

// Only the test coordination socket carries expectations. The viewer must
// obtain the actual pixels and lease coordinates from the helper.
struct Expected {
    uint64_t captured;
    uint32_t generation, surface;
};

static int connectViewer(const char* path) {
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    addr.sun_len = sizeof(addr);
    snprintf(addr.sun_path, sizeof(addr.sun_path), "%s", path);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    check(connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0, "viewer connect");
    return fd;
}

static void awaitByte(int fd, uint8_t expected) {
    uint8_t value;
    readAll(fd, &value, 1);
    check(value == expected, "viewer synchronization");
}

static void quiet(int fd, int milliseconds, const char* what);

static void negotiate(int fd, mach_port_t reply, bool valid) {
    check(fd > STDERR_FILENO, "viewer descriptor");
    // Exercise admission both before the first byte and between fragments.
    if (valid) quiet(fd, 25, "early viewer refusal before hello");
    check(write(fd, "\1\0\0\0", 4) == 4, "viewer hello size");
    if (valid) quiet(fd, 25, "early viewer refusal during hello");
    check(write(fd, "H", 1) == 1, "viewer hello");
    auto welcome = message(fd);
    if (welcome[0] == 'N')
        fprintf(stderr, "Viewer refused before proof (valid=%d): %.*s\n", valid,
                int(welcome.size() - 1), welcome.data() + 1);
    check(welcome.size() > 21 && welcome.size() <= 145 && welcome[0] == 'J' &&
          field<uint32_t>(welcome, 1) == uint32_t(getppid()) &&
          !memchr(welcome.data() + 21, 0, welcome.size() - 21), "viewer welcome");
    welcome.push_back(0);
    mach_port_t server = MACH_PORT_NULL;
    check(bootstrap_look_up(bootstrap_port, reinterpret_cast<char*>(welcome.data() + 21),
                            &server) == KERN_SUCCESS, "viewer bootstrap lookup");
    struct {
        mach_msg_header_t header;
        uint8_t proof[16];
    } request{};
    request.header.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND);
    request.header.msgh_size = sizeof(request);
    request.header.msgh_remote_port = server;
    request.header.msgh_local_port = reply;
    memcpy(request.proof, welcome.data() + 5, sizeof(request.proof));
    if (!valid) request.proof[0] ^= 1;
    check(mach_msg(&request.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(request),
                   0, MACH_PORT_NULL, 1000, MACH_PORT_NULL) == KERN_SUCCESS, "viewer proof");
    mach_port_deallocate(mach_task_self(), server);
}

struct LocalPicture {
    CVPixelBufferRef buffer;
    uint32_t generation;
    uint8_t slot;

    void release(int fd) {
        CFRelease(buffer);
        uint8_t bytes[10] = {6, 0, 0, 0, 'R'};
        memcpy(bytes + 5, &generation, 4);
        bytes[9] = slot;
        check(write(fd, bytes, sizeof(bytes)) == sizeof(bytes), "viewer release");
    }
};

static LocalPicture receiveLocal(int sync, int fd, mach_port_t reply, uint8_t color) {
    Expected expected;
    readAll(sync, &expected, sizeof(expected));
    auto binding = message(fd);
    check(binding.size() == 10 && binding[0] == 'B' &&
          field<uint32_t>(binding, 1) == expected.generation && binding[5] < 8 &&
          field<uint16_t>(binding, 6) == width && field<uint16_t>(binding, 8) == height,
          "viewer BGRA binding");

    struct Right {
        mach_msg_header_t header;
        mach_msg_body_t body;
        mach_msg_port_descriptor_t surface;
        uint32_t generation, slot;
    };
    struct {
        Right right;
        mach_msg_audit_trailer_t audit;
    } received{};
    auto& right = received.right;
    check(mach_msg(&right.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT |
                   MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT), 0, sizeof(received),
                   reply, 2000, MACH_PORT_NULL) == KERN_SUCCESS, "viewer receive Mach right");
    check(right.header.msgh_size == sizeof(Right) &&
          (right.header.msgh_bits & MACH_MSGH_BITS_COMPLEX) &&
          right.body.msgh_descriptor_count == 1 &&
          right.surface.type == MACH_MSG_PORT_DESCRIPTOR &&
          right.surface.disposition == MACH_MSG_TYPE_MOVE_SEND && MACH_PORT_VALID(right.surface.name) &&
          right.generation == expected.generation && right.slot == binding[5] &&
          received.audit.msgh_trailer_type == MACH_MSG_TRAILER_FORMAT_0 &&
          received.audit.msgh_trailer_size >= sizeof(received.audit) &&
          audit_token_to_euid(received.audit.msgh_audit) == geteuid() &&
          audit_token_to_pid(received.audit.msgh_audit) == getppid(), "viewer Mach identity and slot");
    IOSurfaceRef surface = IOSurfaceLookupFromMachPort(right.surface.name);
    mach_port_deallocate(mach_task_self(), right.surface.name);
    check(surface && IOSurfaceGetID(surface) == expected.surface, "original Viz IOSurface");
    CVPixelBufferRef pixel = nullptr;
    check(CVPixelBufferCreateWithIOSurface(nullptr, surface, nullptr, &pixel) == kCVReturnSuccess,
          "viewer CoreVideo import");
    CFRelease(surface);

    auto frame = message(fd);
    check(frame.size() >= 22 && frame[0] == 'F' && !memcmp(frame.data()+1, binding.data()+1, 5) &&
          field<uint64_t>(frame, 6) == expected.captured &&
          field<uint64_t>(frame, 14) >= expected.captured, "viewer frame and timestamps");
    check(CVPixelBufferGetPixelFormatType(pixel) == kCVPixelFormatType_32BGRA &&
          CVPixelBufferGetWidth(pixel) == width && CVPixelBufferGetHeight(pixel) == height &&
          CVPixelBufferLockBaseAddress(pixel, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess,
          "viewer lock BGRA");
    // Read back only in this smoke. Keep the CoreVideo reader alive until R.
    auto* pixels = static_cast<const uint8_t*>(CVPixelBufferGetBaseAddress(pixel));
    check(pixels && pixels[0] == color && pixels[(height - 1) * CVPixelBufferGetBytesPerRow(pixel) +
          (width - 1) * 4] == color, "viewer pixels");
    CVPixelBufferUnlockBaseAddress(pixel, kCVPixelBufferLock_ReadOnly);
    check(write(sync, "F", 1) == 1, "viewer frame received");
    return {pixel, expected.generation, binding[5]};
}

static void viewer(const char* path) {
    int sync = connectViewer(path);
    mach_port_t reply = MACH_PORT_NULL;
    check(mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &reply) == KERN_SUCCESS,
          "allocate viewer reply port");
    int refused = connectViewer(path);
    negotiate(refused, reply, false);
    check(message(refused)[0] == 'N', "reject incorrect Mach proof");
    close(refused);

    int fd = connectViewer(path);
    negotiate(fd, reply, true);
    auto first = receiveLocal(sync, fd, reply, 0x78);
    awaitByte(sync, 'D');
    check(write(fd, "\1\0\0\0D", 5) == 5, "viewer drawn");
    auto second = receiveLocal(sync, fd, reply, 0x38);
    check(first.slot != second.slot, "held viewer slot not overwritten");
    awaitByte(sync, 'J');
    mach_port_t extra = MACH_PORT_NULL;
    check(mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &extra) == KERN_SUCCESS,
          "second viewer reply port");
    int joined = connectViewer(path);
    negotiate(joined, extra, true);
    quiet(joined, 100, "two viewers exhausted the Viz pool");
    first.release(fd);
    auto third = receiveLocal(sync, fd, reply, 0xc0);
    auto shared = receiveLocal(sync, joined, extra, 0xc0);
    check(write(joined, "\\1\\0\\0\\0D", 5) == 5, "second viewer drawn");
    awaitByte(sync, 'R');
    second.release(fd);
    third.release(fd);
    check(write(sync, "R", 1) == 1, "first viewer released");
    awaitByte(sync, 'R');
    shared.release(joined);
    awaitByte(sync, 'X');
    close(joined);
    mach_port_mod_refs(mach_task_self(), extra, MACH_PORT_RIGHT_RECEIVE, -1);
    close(fd);
    close(sync);
    mach_port_mod_refs(mach_task_self(), reply, MACH_PORT_RIGHT_RECEIVE, -1);
}

static void admit(int video, int listener, uint64_t viewerId) {
    int fd = accept(listener, nullptr, nullptr);
    check(fd >= 0, "accept viewer");
    uint8_t command[9] = {'Q'};
    memcpy(command + 1, &viewerId, 8);
    iovec bytes{command, sizeof(command)};
    alignas(cmsghdr) unsigned char rights[CMSG_SPACE(sizeof(fd))]{};
    msghdr msg{};
    msg.msg_iov = &bytes;
    msg.msg_iovlen = 1;
    msg.msg_control = rights;
    msg.msg_controllen = sizeof(rights);
    auto* c = CMSG_FIRSTHDR(&msg);
    c->cmsg_level = SOL_SOCKET;
    c->cmsg_type = SCM_RIGHTS;
    c->cmsg_len = CMSG_LEN(sizeof(fd));
    memcpy(CMSG_DATA(c), &fd, sizeof(fd));
    check(sendmsg(video, &msg, 0) == sizeof(command), "admit viewer via SCM_RIGHTS");
    close(fd);
}

static void report(int video, uint64_t viewerId, bool drawing) {
    auto body = message(video);
    check(body.size() == 10 && body[0] == 'Q' && field<uint64_t>(body, 1) == viewerId &&
          body[9] == uint8_t(drawing), "viewer draw feedback");
}

static void expectLocal(int sync, IOSurfaceRef surface, uint32_t gen, uint64_t stamp) {
    Expected expected{stamp, gen, IOSurfaceGetID(surface)};
    check(write(sync, &expected, sizeof(expected)) == sizeof(expected), "viewer expectations");
    awaitByte(sync, 'F');
}

static void quiet(int fd, int milliseconds, const char* what) {
    pollfd event{fd, POLLIN, 0};
    check(poll(&event, 1, milliseconds) == 0, what);
}

static void released(int peer, uint64_t lease) {
    uint8_t done[9];
    readAll(peer, done, sizeof(done));
    check(done[0] == 'D' && !memcmp(done + 1, &lease, 8), "Viz lease release");
}

int main(int argc, char** argv) {
    @autoreleasepool {
        alarm(25);
        if (argc == 3 && !strcmp(argv[1], "--viewer")) {
            viewer(argv[2]);
            return 0;
        }
        int video[2], control[2];
        check(socketpair(AF_UNIX, SOCK_STREAM, 0, video) == 0, "video pair");
        check(socketpair(AF_UNIX, SOCK_STREAM, 0, control) == 0, "control pair");
        sockaddr_un addr{};
        addr.sun_family = AF_UNIX;
        addr.sun_len = sizeof(addr);
        char dir[] = "/tmp/kviz.XXXXXX";
        check(mkdtemp(dir) != nullptr, "private directory");
        snprintf(addr.sun_path, sizeof(addr.sun_path), "%s/helper", dir);
        int server = socket(AF_UNIX, SOCK_STREAM, 0);
        check(bind(server, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0, "bind");
        check(listen(server, 1) == 0, "listen");
        std::thread media([&] {
            kanto_mac_channel(video[1], control[1], server, getpid());
            close(control[1]);
            close(video[1]);
        });
        const uint8_t start[] = {'S', 60, 0, 0, 0x1b, 0xb7, 0};
        check(write(video[0], start, sizeof(start)) == sizeof(start), "start");
        uint8_t cmd;
        readAll(control[0], &cmd, 1);
        check(cmd == 'S', "capture enabled");
        uint32_t gen = 1;
        check(write(control[0], &gen, 4) == 4, "generation");
        // Audio and capture generation changes share the Rust control pipe.
        const uint8_t pcm[] = {'U', 123, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 20, 0, 236, 255};
        uint32_t audio = 0x80000000u | sizeof(pcm);
        check(write(control[0], &audio, 4) == 4, "audio header");
        check(write(control[0], pcm, sizeof(pcm)) == sizeof(pcm), "send PCM");
        check(message(video[0]) == std::vector<uint8_t>(pcm, pcm + sizeof(pcm)), "PCM forwarding");
        int peer = socket(AF_UNIX, SOCK_STREAM, 0);
        check(connect(peer, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0, "connect");
        char hello[96]{};
        readAll(peer, hello, sizeof(hello));
        mach_port_t port = MACH_PORT_NULL;
        check(bootstrap_look_up(bootstrap_port, hello + 16, &port) == KERN_SUCCESS, "lookup");
        NSDictionary* layout = @{
            (__bridge NSString*)kIOSurfaceWidth: @(width),
            (__bridge NSString*)kIOSurfaceHeight: @(height),
            (__bridge NSString*)kIOSurfaceBytesPerElement: @4,
            (__bridge NSString*)kIOSurfacePixelFormat: @0x42475241,
        };
        auto allocate = [&](uint8_t color) {
            IOSurfaceRef surface = IOSurfaceCreate((__bridge CFDictionaryRef)layout);
            check(surface != nullptr, "allocate BGRA");
            check(IOSurfaceLock(surface, 0, nullptr) == KERN_SUCCESS, "lock");
            auto* pixels = static_cast<uint8_t*>(IOSurfaceGetBaseAddress(surface));
            for (int y = 0; y < height; ++y) {
                auto* row = pixels + y * IOSurfaceGetBytesPerRow(surface);
                for (int x = 0; x < width; ++x) {
                    row[4 * x] = color;
                    row[4 * x + 1] = 224;
                    row[4 * x + 2] = 16;
                    row[4 * x + 3] = 255;
                }
            }
            IOSurfaceUnlock(surface, 0, nullptr);
            return surface;
        };
        auto publish = [&](IOSurfaceRef surface, uint64_t lease) {
            struct {
                mach_msg_header_t header;
                mach_msg_body_t body;
                mach_msg_port_descriptor_t right;
                char proof[16];
                uint32_t generation, low, high, capturedLow, capturedHigh;
            } msg{};
            msg.header.msgh_bits = MACH_MSGH_BITS_COMPLEX | MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0);
            msg.header.msgh_size = sizeof(msg);
            msg.header.msgh_remote_port = port;
            msg.body.msgh_descriptor_count = 1;
            msg.right.type = MACH_MSG_PORT_DESCRIPTOR;
            msg.right.name = IOSurfaceCreateMachPort(surface);
            msg.right.disposition = MACH_MSG_TYPE_MOVE_SEND;
            memcpy(msg.proof, hello, 16);
            msg.generation = gen;
            msg.low = uint32_t(lease);
            msg.high = uint32_t(lease >> 32);
            uint64_t stamp = clock_gettime_nsec_np(CLOCK_MONOTONIC) / 1000;
            msg.capturedLow = uint32_t(stamp);
            msg.capturedHigh = uint32_t(stamp >> 32);
            check(mach_msg(&msg.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(msg), 0,
                           MACH_PORT_NULL, 1000, MACH_PORT_NULL) == KERN_SUCCESS, "send surface");
            return stamp;
        };
        IOSurfaceRef surface = allocate(0x78);
        uint64_t stamp = publish(surface, 5);
        key(video[0], true, stamp, 0x78);
        check(write(video[0], "K", 1) == 1, "key");
        key(video[0], false, stamp, 0x78);

        // Let two P/S cycles reach the media thread before the controller
        // retires either stream. Old pictures and PCM must never reappear.
        for (int cycle = 0; cycle < 2; ++cycle) {
            check(write(video[0], "P", 1) == 1, "rapid stop");
            check(write(video[0], start, sizeof(start)) == sizeof(start), "rapid start");
            readAll(control[0], &cmd, 1);
            check(cmd == 'P', "stop forwarded");
            readAll(control[0], &cmd, 1);
            check(cmd == 'S', "start forwarded");
        }
        released(peer, 5);
        publish(surface, 6);
        released(peer, 6);
        uint32_t fence = 0x80000000u;
        for (int cycle = 0; cycle < 2; ++cycle) {
            check(write(control[0], &audio, 4) == 4, "stale PCM header");
            check(write(control[0], pcm, sizeof(pcm)) == sizeof(pcm), "stale PCM");
            check(write(control[0], &fence, 4) == 4, "stop fence");
            ++gen;
            check(write(control[0], &gen, 4) == 4, "restart generation");
        }
        uint8_t fresh[sizeof(pcm)];
        memcpy(fresh, pcm, sizeof(pcm));
        fresh[1] = 42;
        check(write(control[0], &audio, 4) == 4, "fresh PCM header");
        check(write(control[0], fresh, sizeof(fresh)) == sizeof(fresh), "fresh PCM");
        check(message(video[0]) == std::vector<uint8_t>(fresh, fresh + sizeof(fresh)),
              "only restarted PCM can follow rapid stops");
        close(peer);
        peer = socket(AF_UNIX, SOCK_STREAM, 0);
        check(connect(peer, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0, "reconnect");
        readAll(peer, hello, sizeof(hello));
        stamp = publish(surface, 7);
        key(video[0], true, stamp, 0x78);

        // Q follows O0 on the same stream, so the successful handshake also
        // establishes that the helper has processed the demand change.
        check(write(video[0], "O\0", 2) == 2, "local only");
        sockaddr_un local{};
        local.sun_family = AF_UNIX;
        local.sun_len = sizeof(local);
        snprintf(local.sun_path, sizeof(local.sun_path), "%s/viewer", dir);
        int listener = socket(AF_UNIX, SOCK_STREAM, 0);
        check(bind(listener, reinterpret_cast<sockaddr*>(&local), sizeof(local)) == 0 &&
              listen(listener, 3) == 0, "viewer listener");

        pid_t child;
        char mode[] = "--viewer";
        char* args[] = {argv[0], mode, local.sun_path, nullptr};
        extern char** environ;
        posix_spawnattr_t attr;
        posix_spawn_file_actions_t actions;
        check(posix_spawnattr_init(&attr) == 0 &&
              posix_spawnattr_setflags(&attr, POSIX_SPAWN_CLOEXEC_DEFAULT) == 0 &&
              posix_spawn_file_actions_init(&actions) == 0 &&
              posix_spawn_file_actions_addopen(&actions, STDIN_FILENO, "/dev/null", O_RDONLY, 0) == 0 &&
              posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0) == 0 &&
              posix_spawn_file_actions_addinherit_np(&actions, STDERR_FILENO) == 0 &&
              posix_spawn(&child, argv[0], &actions, &attr, args, environ) == 0, "spawn viewer");
        posix_spawn_file_actions_destroy(&actions);
        posix_spawnattr_destroy(&attr);
        int sync = accept(listener, nullptr, nullptr);
        check(sync >= 0, "accept viewer synchronization");
        constexpr uint64_t viewerId = 0x1234567800000042ULL;
        admit(video[0], listener, viewerId - 1);
        report(video[0], viewerId - 1, false);
        admit(video[0], listener, viewerId);

        // A viewer joining a static page must receive the cached frame. Only
        // D can confirm drawing, and D does not release the producer lease.
        // As in the daemon, keep the listener alive through the handoff of
        // the accepted socket and the first frame on the new connection.
        expectLocal(sync, surface, gen, stamp);
        quiet(video[0], 50, "premature viewer confirmation");
        check(write(sync, "D", 1) == 1, "allow draw confirmation");
        report(video[0], viewerId, true);
        IOSurfaceRef second = allocate(0x38);
        constexpr uint64_t secondLease = 0x100000008ULL;
        uint64_t secondStamp = publish(second, secondLease);
        expectLocal(sync, second, gen, secondStamp);
        quiet(peer, 0, "replaced picture still held by viewer");
        check(write(video[0], "K", 1) == 1, "key while video disabled");
        quiet(video[0], 250, "H.264 while local only");

        // No new Viz paint: O1 must encode the very surface still held by
        // the local viewer. Stop drops the cache and drains VT before R.
        check(write(video[0], "O\1", 2) == 2, "mixed demand");
        key(video[0], true, secondStamp, 0x38);
        // Two pinned local pictures must leave room for a remote frame.
        // A second viewer joining now cannot take another distinct lease.
        IOSurfaceRef third = allocate(0xc0);
        uint64_t thirdStamp = publish(third, 9);
        auto next = message(video[0]);
        if (next[0] == 'C') next = message(video[0]);
        check(next[0] == 'F' && field<uint64_t>(next, 6) == thirdStamp,
              "remote video continued while window stalled");
        check(write(video[0], "K", 1) == 1, "remote key while stalled");
        key(video[0], false, thirdStamp, 0xc0);
        check(write(sync, "J", 1) == 1, "join second viewer");
        admit(video[0], listener, viewerId + 1);
        released(peer, 7);
        expectLocal(sync, third, gen, thirdStamp);
        expectLocal(sync, third, gen, thirdStamp);
        report(video[0], viewerId + 1, true);
        close(listener);
        unlink(local.sun_path);
        check(write(video[0], "P", 1) == 1, "stop");
        readAll(control[0], &cmd, 1);
        check(cmd == 'P', "capture stopped");
        report(video[0], viewerId, false);
        report(video[0], viewerId + 1, false);
        quiet(peer, 100, "producer released before final viewer");
        check(write(sync, "R", 1) == 1, "release final picture");
        released(peer, secondLease);
        awaitByte(sync, 'R');
        quiet(peer, 100, "released shared picture before second viewer");
        check(write(sync, "R", 1) == 1, "release shared picture");
        released(peer, 9);
        CFRelease(third);
        check(write(sync, "X", 1) == 1, "close viewer");
        close(sync);
        int status;
        check(waitpid(child, &status, 0) == child && WIFEXITED(status) && WEXITSTATUS(status) == 0,
              "viewer exit");
        quiet(peer, 0, "duplicate lease release");
        CFRelease(second);
        close(control[0]);
        media.join();
        CFRelease(surface);
        mach_port_deallocate(mach_task_self(), port);
        close(video[0]);
        close(peer);
        close(server);
        unlink(addr.sun_path);
        rmdir(dir);
        puts("PASS: PCM, rapid restart fencing, Mach IOSurface -> VideoToolbox, static key, two local viewers, stalled window and mixed leases");
    }
}
