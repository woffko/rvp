// Whether Direct3D 11 works here, tried before mpv's gpu-next gets RVP's
// video window (D27, src/direct3d.rs): mpv has no way back of its own, and
// where it cannot make its output the video area stays empty.
//
// The probe asks for what mpv asks for (video/out/gpu/d3d11_helpers.c,
// video/out/d3d11/context.c):
//
// - A device of the default adapter's own, never Windows' software one,
//   which mpv would take instead and which draws a film on the processor.
//   At feature level 11_0 or higher: libplacebo starts at 9_1, but its
//   compute shaders (HDR peaks, the larger scalers) need 11_0.
// - A flip-model swapchain, on a small window of the probe's own that never
//   shows: Windows lets a window have one such swapchain at a time and
//   frees it late, so mpv's window must not have had another. A session
//   without a desktop's composition (Windows' session 0) refuses it.
//
// The first window of a process ends its choice of a DPI awareness, which
// Qt makes with the application object: call it after that only.

#include "rvp-shell/cpp/shell.h"

#include <string>

#ifdef _WIN32
#include <chrono>
#include <cstdio>

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <d3d11.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "user32.lib")

namespace {

using Microsoft::WRL::ComPtr;
using Clock = std::chrono::steady_clock;

constexpr wchar_t probeClass[] = L"RvpDirect3dProbe";
constexpr int probeSize = 64;

// Microsoft's Basic Render Driver: its adapter lacks the software flag
// while it is the primary one (mpv's d3d11_helpers.c).
constexpr UINT microsoftVendor = 0x1414;
constexpr UINT basicRenderDevice = 0x8c;

long long millisecondsSince(Clock::time_point start)
{
    return std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now() - start).count();
}

std::string failure(const char *what, HRESULT result)
{
    char text[160];
    std::snprintf(text, sizeof text, "no\t%s (0x%08lx)", what, static_cast<unsigned long>(result));
    return text;
}

// The probe's window, hidden for its whole life.
class HiddenWindow {
public:
    HiddenWindow()
    {
        WNDCLASSEXW windowClass{};
        windowClass.cbSize = sizeof(windowClass);
        windowClass.lpfnWndProc = DefWindowProcW;
        windowClass.hInstance = GetModuleHandleW(nullptr);
        windowClass.lpszClassName = probeClass;
        RegisterClassExW(&windowClass);
        window = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, probeClass, L"", WS_POPUP, 0, 0,
                                 probeSize, probeSize, nullptr, nullptr, windowClass.hInstance, nullptr);
    }
    ~HiddenWindow()
    {
        if (window != nullptr)
            DestroyWindow(window);
        UnregisterClassW(probeClass, GetModuleHandleW(nullptr));
    }
    HiddenWindow(const HiddenWindow &) = delete;
    HiddenWindow &operator=(const HiddenWindow &) = delete;

    HWND handle() const { return window; }

private:
    HWND window = nullptr;
};

std::string probe()
{
    const Clock::time_point start = Clock::now();
    static constexpr D3D_FEATURE_LEVEL levels[] = {
        D3D_FEATURE_LEVEL_12_1,
        D3D_FEATURE_LEVEL_12_0,
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
    };
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    D3D_FEATURE_LEVEL level{};
    HRESULT result = D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, 0, levels,
                                       ARRAYSIZE(levels), D3D11_SDK_VERSION, &device, &level, &context);
    if (FAILED(result))
        return failure("no graphics card with feature level 11_0", result);

    ComPtr<IDXGIDevice1> dxgiDevice;
    ComPtr<IDXGIAdapter1> adapter;
    DXGI_ADAPTER_DESC1 card{};
    result = device.As(&dxgiDevice);
    if (SUCCEEDED(result))
        result = dxgiDevice->GetParent(IID_PPV_ARGS(&adapter));
    if (SUCCEEDED(result))
        result = adapter->GetDesc1(&card);
    if (FAILED(result))
        return failure("the device names no adapter", result);
    if ((card.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0
        || (card.VendorId == microsoftVendor && card.DeviceId == basicRenderDevice))
        return "no\tonly Windows' software adapter";
    const long long deviceTime = millisecondsSince(start);

    const Clock::time_point swapchainStart = Clock::now();
    ComPtr<IDXGIFactory2> factory;
    result = adapter->GetParent(IID_PPV_ARGS(&factory));
    if (FAILED(result))
        return failure("no DXGI 1.2", result);
    const HiddenWindow window;
    if (window.handle() == nullptr)
        return failure("no window for the probe", HRESULT_FROM_WIN32(GetLastError()));
    DXGI_SWAP_CHAIN_DESC1 wanted{};
    wanted.Width = probeSize;
    wanted.Height = probeSize;
    wanted.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    wanted.SampleDesc.Count = 1;
    wanted.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT | DXGI_USAGE_UNORDERED_ACCESS;
    wanted.BufferCount = 3;
    // Not FLIP_DISCARD: mpv takes that only in a program whose manifest
    // names Windows 10, and rvp.exe has none.
    wanted.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
    ComPtr<IDXGISwapChain1> swapchain;
    result = factory->CreateSwapChainForHwnd(device.Get(), window.handle(), &wanted, nullptr, nullptr,
                                             &swapchain);
    if (FAILED(result))
        return failure("no flip-model swapchain", result);
    // Freed with the device's next flush, and before the window goes.
    swapchain.Reset();
    context->ClearState();
    context->Flush();

    const auto number = static_cast<unsigned int>(level);
    char text[200];
    std::snprintf(text, sizeof text,
                  "ok\tfeature level %u_%u, vendor %04x, device %04x (device %lld ms, swapchain %lld ms)",
                  number >> 12, (number >> 8) & 0xf, card.VendorId, card.DeviceId, deviceTime,
                  millisecondsSince(swapchainStart));
    return text;
}

} // namespace
#endif

rust::String rvp_direct3d_probe()
{
#ifdef _WIN32
    return probe();
#else
    return "no\tDirect3D 11 is Windows'";
#endif
}
