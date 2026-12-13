/* This Source Code Form is subject to the terms of the Mozilla Public License
 * Version 2.0. If a copy of the MPL was not distributed with this file, You can
 * obtain one at https://mozilla.org/MPL/2.0/. */

// Run as a parent/child pair. The child cannot open the producer's NT handle
// until the parent duplicates it. Both sides use WARP; the readback only
// belongs to the smoke so it can check the shared pixels.
#include <windows.h>
#include <d3d11_1.h>
#include <dxgi1_2.h>
#include <wrl/client.h>

#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>

using Microsoft::WRL::ComPtr;

static void Check(bool ok, const char* operation) {
  if (!ok) {
    std::fprintf(stderr, "%s failed (last error %lu)\n", operation, GetLastError());
    std::exit(1);
  }
}

static void CheckHr(HRESULT result, const char* operation) {
  // Keyed mutex waits return positive codes even on timeout or abandonment.
  if (result != S_OK) {
    std::fprintf(stderr, "%s returned %#lx\n", operation, result);
    std::exit(1);
  }
}

template <typename T>
static void Receive(HANDLE pipe, T& value) {
  DWORD count = 0;
  Check(ReadFile(pipe, &value, sizeof(value), &count, nullptr) &&
            count == sizeof(value),
        "read pipe message");
}

template <typename T>
static void Send(HANDLE pipe, const T& value) {
  DWORD count = 0;
  Check(WriteFile(pipe, &value, sizeof(value), &count, nullptr) &&
            count == sizeof(value),
        "write pipe message");
}

struct Warp {
  ComPtr<ID3D11Device> device;
  ComPtr<ID3D11DeviceContext> context;
  Warp() {
    CheckHr(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr,
                              D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0,
                              D3D11_SDK_VERSION, &device, nullptr, &context),
            "create WARP device");
  }
};

static constexpr std::array<uint32_t, 3> kRows{0xffff0000, 0xff00ff00,
                                                0xff0000ff};

static void ReadPictures() {
  const HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
  const HANDLE output = GetStdHandle(STD_OUTPUT_HANDLE);
  uintptr_t wireHandle = 0;
  Receive(input, wireHandle);
  const auto handle = reinterpret_cast<HANDLE>(wireHandle);
  Warp warp;
  ComPtr<ID3D11Device1> device;
  CheckHr(warp.device.As(&device), "query D3D11.1");
  ComPtr<ID3D11Texture2D> texture;
  CheckHr(device->OpenSharedResource1(handle, IID_PPV_ARGS(&texture)),
          "open the duplicated handle");
  Check(CloseHandle(handle), "close the duplicate");
  ComPtr<IDXGIKeyedMutex> mutex;
  CheckHr(texture.As(&mutex), "query consumer mutex");

  D3D11_TEXTURE2D_DESC desc{};
  texture->GetDesc(&desc);
  Check(desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM && desc.Width == 64 &&
            desc.Height == 32,
        "check imported texture");
  desc.MiscFlags = 0;
  desc.BindFlags = 0;
  desc.Usage = D3D11_USAGE_STAGING;
  desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
  ComPtr<ID3D11Texture2D> staging;
  CheckHr(warp.device->CreateTexture2D(&desc, nullptr, &staging),
          "allocate test readback");

  for (uint32_t expected : kRows) {
    uint8_t frame = 0;
    Receive(input, frame);
    Check(frame == 'F', "frame notification");
    CheckHr(mutex->AcquireSync(0, 3000), "acquire frame for reading");
    warp.context->CopyResource(staging.Get(), texture.Get());
    D3D11_MAPPED_SUBRESOURCE map{};
    CheckHr(warp.context->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &map),
            "read back shared pixels");
    for (UINT y = 0; y < desc.Height; ++y) {
      const auto* row = reinterpret_cast<const uint32_t*>(
          static_cast<const uint8_t*>(map.pData) + y * map.RowPitch);
      Check(row[desc.Width / 2] == expected, "shared row value");
    }
    warp.context->Unmap(staging.Get(), 0);
    CheckHr(mutex->ReleaseSync(0), "release frame after reading");
    Send(output, uint8_t('R'));
  }
}

int wmain(int argc, wchar_t** argv) {
  if (argc == 2 && std::wstring(argv[1]) == L"--read-frames") {
    ReadPictures();
    return 0;
  }

  Warp warp;
  D3D11_TEXTURE2D_DESC desc{};
  desc.Width = 64;
  desc.Height = 32;
  desc.MipLevels = 1;
  desc.ArraySize = 1;
  desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
  desc.SampleDesc.Count = 1;
  desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
  desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED_NTHANDLE |
                   D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
  ComPtr<ID3D11Texture2D> texture;
  CheckHr(warp.device->CreateTexture2D(&desc, nullptr, &texture),
          "allocate shared BGRA");
  ComPtr<ID3D11RenderTargetView> target;
  CheckHr(warp.device->CreateRenderTargetView(texture.Get(), nullptr, &target),
          "open render target");
  ComPtr<IDXGIResource1> resource;
  CheckHr(texture.As(&resource), "query DXGI resource");
  HANDLE shared = nullptr;
  CheckHr(resource->CreateSharedHandle(nullptr, DXGI_SHARED_RESOURCE_READ,
                                       nullptr, &shared),
          "create a read-only NT handle");

  SECURITY_ATTRIBUTES inheritable{sizeof(inheritable), nullptr, TRUE};
  HANDLE cmdRead = nullptr, cmdWrite = nullptr;
  HANDLE ackRead = nullptr, ackWrite = nullptr;
  Check(CreatePipe(&cmdRead, &cmdWrite, &inheritable, 0) &&
            CreatePipe(&ackRead, &ackWrite, &inheritable, 0) &&
            SetHandleInformation(cmdWrite, HANDLE_FLAG_INHERIT, 0) &&
            SetHandleInformation(ackRead, HANDLE_FLAG_INHERIT, 0),
        "create notification pipes");
  STARTUPINFOW startup{};
  startup.cb = sizeof(startup);
  startup.dwFlags = STARTF_USESTDHANDLES;
  startup.hStdInput = cmdRead;
  startup.hStdOutput = ackWrite;
  startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
  PROCESS_INFORMATION child{};
  std::wstring command = L"\"" + std::wstring(argv[0]) + L"\" --read-frames";
  Check(CreateProcessW(nullptr, command.data(), nullptr, nullptr, TRUE, 0,
                       nullptr, nullptr, &startup, &child),
        "start viewer process");
  CloseHandle(cmdRead);
  CloseHandle(ackWrite);
  HANDLE remote = nullptr;
  Check(DuplicateHandle(GetCurrentProcess(), shared, child.hProcess, &remote,
                        0, FALSE, DUPLICATE_SAME_ACCESS),
        "duplicate texture into viewer");
  CloseHandle(shared);
  Send(cmdWrite, reinterpret_cast<uintptr_t>(remote));

  ComPtr<IDXGIKeyedMutex> mutex;
  CheckHr(texture.As(&mutex), "query producer mutex");
  for (uint32_t row : kRows) {
    CheckHr(mutex->AcquireSync(0, 3000), "acquire released slot for writing");
    const float rgba[4] = {float((row >> 16) & 255) / 255.0f,
                           float((row >> 8) & 255) / 255.0f,
                           float(row & 255) / 255.0f, 1.0f};
    warp.context->ClearRenderTargetView(target.Get(), rgba);
    CheckHr(mutex->ReleaseSync(0), "publish rendered pixels");
    Send(cmdWrite, uint8_t('F'));
    uint8_t release = 0;
    Receive(ackRead, release);
    Check(release == 'R', "release before reusing slot");
  }

  CloseHandle(cmdWrite);
  CloseHandle(ackRead);
  Check(WaitForSingleObject(child.hProcess, 5000) == WAIT_OBJECT_0,
        "wait for viewer");
  DWORD status = 1;
  Check(GetExitCodeProcess(child.hProcess, &status) && status == 0,
        "viewer status");
  CloseHandle(child.hThread);
  CloseHandle(child.hProcess);
  std::puts("WARP: transferred a read-only BGRA texture; drew and released three pictures in one slot");
  return 0;
}