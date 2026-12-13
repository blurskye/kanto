// macOS component acceptance. Act as both endpoints of the helper's bridge,
// sending real IOSurface rights over Mach and checking H.264 on the daemon FD.
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#include <array>
#include <cstdio>
#include <thread>
#include <vector>

extern "C" void kanto_mac_channel(int, int, int, uint32_t);

static void check(bool ok, const char* what) {
    if (!ok) { perror(what); exit(1); }
}

static void readAll(int fd, void* data, size_t bytes) {
    check(recv(fd, data, bytes, MSG_WAITALL) == ssize_t(bytes), "read message");
}

static std::vector<uint8_t> message(int fd) {
    uint32_t len;
    readAll(fd, &len, 4);
    check(len > 0 && len < (1 << 24), "message length");
    std::vector<uint8_t> body(len);
    readAll(fd, body.data(), len);
    return body;
}

static void key(int fd, bool first) {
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
                  body[1] == 1 && body[2] == 128 && body[3] == 2 &&
                  body[4] == 224 && body[5] == 1, "640x480 key picture");
            return;
        }
    }
    check(false, "no key picture");
}

int main() {
    @autoreleasepool {
        alarm(25);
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
            (__bridge NSString*)kIOSurfaceWidth: @640,
            (__bridge NSString*)kIOSurfaceHeight: @480,
            (__bridge NSString*)kIOSurfaceBytesPerElement: @4,
            (__bridge NSString*)kIOSurfacePixelFormat: @0x42475241,
        };
        IOSurfaceRef surface = IOSurfaceCreate((__bridge CFDictionaryRef)layout);
        check(surface != nullptr, "allocate BGRA");
        check(IOSurfaceLock(surface, 0, nullptr) == KERN_SUCCESS, "lock");
        memset(IOSurfaceGetBaseAddress(surface), 0x78, IOSurfaceGetAllocSize(surface));
        IOSurfaceUnlock(surface, 0, nullptr);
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
        msg.low = 7;
        uint64_t stamp = clock_gettime_nsec_np(CLOCK_MONOTONIC) / 1000;
        msg.capturedLow = uint32_t(stamp);
        msg.capturedHigh = uint32_t(stamp >> 32);
        check(mach_msg(&msg.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(msg), 0,
                       MACH_PORT_NULL, 1000, MACH_PORT_NULL) == KERN_SUCCESS, "send surface");
        key(video[0], true);
        check(write(video[0], "K", 1) == 1, "key");
        key(video[0], false);
        check(write(video[0], "P", 1) == 1, "stop");
        readAll(control[0], &cmd, 1);
        check(cmd == 'P', "capture stopped");
        uint8_t done[9];
        readAll(peer, done, 9);
        check(done[0] == 'D' && done[1] == 7, "lease release");
        close(control[0]);
        media.join();
        CFRelease(surface);
        mach_port_deallocate(mach_task_self(), port);
        close(video[0]);
        close(peer);
        close(server);
        unlink(addr.sun_path);
        rmdir(dir);
        puts("PASS: Mach IOSurface -> VideoToolbox, static key and release");
    }
}
