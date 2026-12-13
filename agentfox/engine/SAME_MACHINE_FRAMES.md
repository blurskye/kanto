# Native browser frames on Windows and macOS

The desktop uses the private daemon ingress to obtain Linux DMA-BUF, Windows
D3D11, and macOS IOSurface frames. The public browser event stream continues
to carry status, input verdicts, sound, and encoded video. The private
stream may also offer a separate channel to the engine's cropped BGRA pictures.
A local picture carries the same viewport and scroll stamp as the corresponding
encoded picture.

## Admission and fallback

- Offer the channel only on the daemon's authenticated private socket or pipe.
  TCP loopback and paired-device streams do not get the offer. Bind an
  unguessable offer to the admitted viewer and browser session. Consume it on
  successful attach and invalidate it on detach, restart, or lease expiry.
- Check the peer's OS identity before transferring resources. The Windows pipe
  is owner-only and rejects remote clients. Check the Windows token SID and use
  the OS-supplied pipe client PID, pinning the process handle used for duplication.
  On macOS, compare Unix peer credentials and bind the Mach exchange to that
  connection with a nonce and the kernel's audit token.
- Keep H.264 running until a renderer successfully samples a local frame. An
  import attempt and the release of an undisplayed frame are both insufficient
  to disable video. Maintain video while any viewer still needs it. A refusal,
  incompatible adapter, timeout, renderer failure, or disconnect restores video
  and requests a key picture. A generation change does not invalidate releases
  for an older pool that is still in use.

## Windows: D3D11

The ANGLE capture pool in engine patch 0032 already blits into BGRA D3D11
textures. For local sharing, create the pool with
`D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX`.
Export each texture once with `IDXGIResource1::CreateSharedHandle` and read-only
access. The admitted desktop pins the same-user engine process and uses
`DuplicateHandle` to take ownership of its own copy. The producer keeps the
source handle through the binding's lifetime, so a disconnect during handoff
does not leave a duplicate in the desktop. Check the desktop's DXGI adapter
LUID against the capture device and import with
`ID3D11Device1::OpenSharedResource1`.

The accelerated path blits under the keyed mutex and waits for the GL fence.
With software WebRender, the engine uses a D3D11 device on the admitted
viewer's adapter and uploads the cropped, mapped BGRA framebuffer directly
with one `UpdateSubresource` call under the mutex. The engine flushes its
D3D11 context before releasing the mutex and publishing the slot. GPUI holds
the mutex while submitting the sample,
then unbinds the view and releases the mutex. The encoder is another reader
when it can take the same texture: its device must open the NT handle and
honor the mutex as well. Only reuse a slot after all readers have let go.
Keep the existing encoder path available when the NT handle, keyed mutex, or
adapter negotiation fails. WARP is a test adapter, not an assumption about
which adapter the native client uses.

## macOS: IOSurface

Export the BGRA buffers from the CoreVideo pool in engine patch 0031 with
`IOSurfaceCreateMachPort`. An IOSurface ID is not the handoff capability, and
a Unix socket can carry a file descriptor but cannot carry a Mach send right.
Use the admitted Unix socket to rendezvous on a fresh name in the current
launchd bootstrap namespace. Send the rights in Mach messages to the
authenticated peer, accepting them only from the expected audit identity.
Keep this rendezvous scoped to the connection; if it cannot be established,
stay on video. Import with `IOSurfaceLookupFromMachPort` and wrap the buffer
for GPUI's Metal renderer.

The accelerated path waits for the producer's GL fence before publishing
a picture. With software WebRender, the engine copies the cropped BGRA rows
once from its mapped framebuffer into a locked CoreVideo buffer and unlocks
it before publishing. GPUI retains the slot until the Metal command buffer
that samples it completes. The
engine keeps the CoreVideo buffer live for every viewer and VideoToolbox
reader that still holds it. A viewer dropping its displayed picture isn't
enough to let CoreVideo reuse the buffer while Metal is reading it.

## Runner acceptance

Use the repo's Windows and macOS mozconfigs and package the engine, daemon,
and GPUI desktop. Run both modes on the same fixture using an isolated daemon
profile. Require the local negotiation and first-draw events; record a pool
slot being reused after its release, and check that no slot is reused early.
Compare non-blank rows in desktop screenshots at equal scroll positions.
Repeat with local admission refused and require H.264 to keep painting.
Record paint rate, capture-to-paint percentiles, and CPU from the same
timed viewport and input load. Record the browser compositor and the actual
GPUI renderer separately; software WebRender can feed a desktop using Metal.
