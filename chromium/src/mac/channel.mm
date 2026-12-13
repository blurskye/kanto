// The browser receives a fresh random proof and bootstrap name through an
// authenticated Unix stream. Only Mach carries the IOSurface rights. The
// stream stays open for releases from both Metal and VideoToolbox readers.
#import "media.h"
#import <Foundation/Foundation.h>
#include <bsm/libbsm.h>
#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <sys/event.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#include <array>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <memory>
#include <mutex>

namespace {
struct Owned {
    explicit Owned(int value) : fd(value) {}
    Owned(const Owned&) = delete;
    ~Owned() { if (fd >= 0) close(fd); }
    int fd;
};

void bound(int fd) {
    int on = 1;
    timeval limit{2, 0};
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof(on));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &limit, sizeof(limit));
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof(limit));
}

bool transfer(int fd, void* data, size_t size, bool send_data) {
    auto* p = static_cast<uint8_t*>(data);
    while (size) {
        ssize_t n = send_data ? send(fd, p, size, 0) : recv(fd, p, size, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n < 0 && (errno == EWOULDBLOCK || errno == EAGAIN)) {
            pollfd wait{fd, short(send_data ? POLLOUT : POLLIN), 0};
            if (poll(&wait, 1, 2000) > 0 && (wait.revents & wait.events)) continue;
        }
        if (n <= 0) return false;
        p += n;
        size -= n;
    }
    return true;
}

using Proof = std::array<uint8_t, 16>;
struct SurfaceMessage {
    mach_msg_header_t header;
    mach_msg_body_t body;
    mach_msg_port_descriptor_t surface;
    Proof proof;
    uint32_t generation, lease_lo, lease_hi, time_lo, time_hi;
};
struct Handshake {
    Proof proof;
    char name[80];
};

struct Peer {
    explicit Peer(int fd) : socket(fd) {}
    Owned socket;
    Proof proof;
    std::mutex writer;
};

struct Lease {
    std::shared_ptr<Peer> peer;
    uint64_t id;
    static void release(void* context) {
        std::unique_ptr<Lease> lease(static_cast<Lease*>(context));
        uint8_t bytes[9] = {'D'};
        memcpy(bytes + 1, &lease->id, 8);
        std::lock_guard<std::mutex> lock(lease->peer->writer);
        if (!transfer(lease->peer->socket.fd, bytes, sizeof(bytes), true))
            shutdown(lease->peer->socket.fd, SHUT_RDWR);
    }
};

struct Port {
    mach_port_t receive = MACH_PORT_NULL;
    mach_port_t set = MACH_PORT_NULL;
    Handshake hello{};
    ~Port() {
        if (set) mach_port_mod_refs(mach_task_self(), set, MACH_PORT_RIGHT_PORT_SET, -1);
        if (receive) mach_port_mod_refs(mach_task_self(), receive, MACH_PORT_RIGHT_RECEIVE, -1);
    }
    bool open() {
        snprintf(hello.name, sizeof(hello.name), "dev.kanto.viz.%s", NSUUID.UUID.UUIDString.UTF8String);
        return bootstrap_check_in(bootstrap_port, hello.name, &receive) == KERN_SUCCESS &&
            mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_PORT_SET, &set) == KERN_SUCCESS &&
            mach_port_move_member(mach_task_self(), receive, set) == KERN_SUCCESS;
    }
    bool frame(void* media, pid_t pid, const std::shared_ptr<Peer>& peer, uint32_t generation,
               bool retiring) {
        struct { SurfaceMessage picture; mach_msg_audit_trailer_t audit; } message{};
        auto& p = message.picture;
        auto result = mach_msg(&p.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT |
            MACH_RCV_TRAILER_TYPE(MACH_MSG_TRAILER_FORMAT_0) |
            MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT), 0, sizeof(message),
            set, 0, MACH_PORT_NULL);
        if (result == MACH_RCV_TIMED_OUT || result == MACH_RCV_INTERRUPTED) return true;
        if (result != KERN_SUCCESS) return false;
        bool accepted = peer && generation && p.header.msgh_size == sizeof(SurfaceMessage) &&
            (p.header.msgh_bits & MACH_MSGH_BITS_COMPLEX) &&
            message.audit.msgh_trailer_type == MACH_MSG_TRAILER_FORMAT_0 &&
            message.audit.msgh_trailer_size >= sizeof(mach_msg_audit_trailer_t) &&
            audit_token_to_pid(message.audit.msgh_audit) == pid &&
            audit_token_to_euid(message.audit.msgh_audit) == geteuid() &&
            p.body.msgh_descriptor_count == 1 && p.surface.type == MACH_MSG_PORT_DESCRIPTOR &&
            p.surface.disposition == MACH_MSG_TYPE_MOVE_SEND && MACH_PORT_VALID(p.surface.name) &&
            p.proof == peer->proof && p.generation == generation;
        IOSurfaceRef surface = accepted && !retiring ? IOSurfaceLookupFromMachPort(p.surface.name) : nullptr;
        const uint64_t id = uint64_t(p.lease_hi) << 32 | p.lease_lo;
        const uint64_t at = uint64_t(p.time_hi) << 32 | p.time_lo;
        mach_msg_destroy(&p.header);
        if (!accepted) return true; // A retired generation can still be in flight.
        if (retiring) {
            // The producer is still draining. Return the authenticated lease
            // without forwarding it to the restarted viewer or encoder.
            Lease::release(new Lease{peer, id});
            return true;
        }
        if (!surface) return false;
        bool ok = kanto_mac_media_push(media, surface, generation, at, new Lease{peer, id}, Lease::release);
        CFRelease(surface);
        return ok;
    }
};

// Read exactly the command byte with ancillary data. The next Q may be
// queued immediately behind this command, carrying a different viewer.
bool command(int video, int control, void* media, uint64_t& stops) {
    uint8_t tag = 0;
    iovec iov{&tag, 1};
    alignas(cmsghdr) unsigned char rights[CMSG_SPACE(sizeof(int))]{};
    msghdr msg{};
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    msg.msg_control = rights;
    msg.msg_controllen = sizeof(rights);
    if (recvmsg(video, &msg, 0) != 1) return false;
    Owned viewer(-1);
    auto* c = CMSG_FIRSTHDR(&msg);
    if (c && c->cmsg_level == SOL_SOCKET && c->cmsg_type == SCM_RIGHTS &&
        c->cmsg_len == CMSG_LEN(sizeof(int))) memcpy(&viewer.fd, CMSG_DATA(c), sizeof(int));
    if ((msg.msg_flags & MSG_CTRUNC) || (tag == 'Q') != (viewer.fd >= 0)) return false;
    uint64_t arg = 0;
    size_t bytes = 0;
    switch (tag) {
        case 'Q': bytes = 8; break;
        case 'S': bytes = 6; break;
        case 'O': bytes = 1; break;
        case 'P': case 'K': break;
        case 'C': {
            uint8_t crop[24];
            return transfer(video, crop, sizeof(crop), false);
        }
        default: return false;
    }
    if (!transfer(video, &arg, bytes, false)) return false;
    int fd = viewer.fd;
    viewer.fd = -1;
    if (!kanto_mac_media_command(media, tag, arg, fd)) return false;
    if (tag == 'P') ++stops;
    return (tag != 'S' && tag != 'P') || transfer(control, &tag, 1, true);
}

bool watch(int queue, uintptr_t ident, int16_t filter) {
    struct kevent event;
    EV_SET(&event, ident, filter, EV_ADD, 0, 0, nullptr);
    return kevent(queue, &event, 1, nullptr, 0, nullptr) == 0;
}

bool update(int control, void* media, uint32_t& generation, std::shared_ptr<Peer>& peer,
            uint64_t& stops) {
    uint32_t word;
    if (!transfer(control, &word, sizeof(word), false)) return false;
    if (word == 0x80000000u) {
        if (!stops) return false;
        --stops;
        word = 0;
    } else if (word & 0x80000000u) {
        uint32_t size = word & 0x7fffffffu;
        uint8_t pcm[13 + 4800 * 4];
        return size >= 17 && size <= sizeof(pcm) && transfer(control, pcm, size, false) &&
               pcm[0] == 'U' && (stops || !generation || kanto_mac_media_audio(media, pcm, size));
    }
    generation = word;
    kanto_mac_media_reset(media);
    peer.reset();
    return true;
}

void run(int video, int control, int listener, pid_t pid) {
    bound(video);
    bound(control);
    Port port;
    Owned queue(kqueue());
    if (!port.open() || !watch(queue.fd, video, EVFILT_READ) ||
        !watch(queue.fd, control, EVFILT_READ) || !watch(queue.fd, listener, EVFILT_READ) ||
        !watch(queue.fd, port.set, EVFILT_MACHPORT)) return;
    std::unique_ptr<void, decltype(&kanto_mac_media_free)> media(
        kanto_mac_media_new(video), kanto_mac_media_free);
    if (!media) return;
    std::shared_ptr<Peer> peer;
    uint32_t generation = 0;
    // S can arrive on video before Rust sees P on control. Do not reuse a
    // prior surface or queued audio while that stop is still in flight.
    uint64_t stops = 0;
    for (;;) {
        struct kevent event;
        int n = kevent(queue.fd, nullptr, 0, &event, 1, nullptr);
        if (n < 0 && errno == EINTR) continue;
        if (n != 1 || event.flags & EV_ERROR) return;
        @autoreleasepool {
            if (event.filter == EVFILT_MACHPORT) {
                if (!port.frame(media.get(), pid, peer, generation, stops != 0)) return;
            } else if (event.ident == uintptr_t(control)) {
                pollfd change{control, POLLIN, 0};
                if (poll(&change, 1, 0) == 0) continue;
                if (!update(control, media.get(), generation, peer, stops)) return;
            } else if (event.ident == uintptr_t(listener)) {
                auto incoming = std::make_shared<Peer>(accept(listener, nullptr, nullptr));
                int fd = incoming->socket.fd;
                pid_t browser = -1;
                socklen_t len = sizeof(browser);
                uid_t uid;
                gid_t gid;
                if (fd < 0 || getpeereid(fd, &uid, &gid) != 0 || uid != geteuid() ||
                    getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &browser, &len) != 0 || browser != pid)
                    continue;
                // Rust queues the new generation before it asks CDP to open a
                // connection. kqueue can report both descriptors in either order.
                pollfd change{control, POLLIN, 0};
                while (poll(&change, 1, 0) > 0) {
                    if (!update(control, media.get(), generation, peer, stops)) return;
                }
                if (!generation) continue;
                bound(fd);
                arc4random_buf(port.hello.proof.data(), port.hello.proof.size());
                incoming->proof = port.hello.proof;
                if (!transfer(fd, &port.hello, sizeof(port.hello), true)) return;
                peer = std::move(incoming);
            } else if (!command(video, control, media.get(), stops)) {
                return;
            }
        }
    }
}
}  // namespace

extern "C" void kanto_mac_channel(int video, int control, int listener, uint32_t pid) {
    @autoreleasepool { run(video, control, listener, static_cast<pid_t>(pid)); }
}
