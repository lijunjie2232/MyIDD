#pragma once

#define NOMINMAX
#include <windows.h>
#include <wdf.h>
#include <iddcx.h>
#include <dxgi1_5.h>
#include <d3d11_2.h>
#include <wrl.h>

#include <atomic>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace MyIdd {

// Named pipe used by myidd-server to control the virtual display at runtime.
constexpr wchar_t kControlPipeName[] = L"\\\\.\\pipe\\MyIddDriverCtrl";

// Hardware/adapter identifiers reported to Windows.
constexpr UINT kMaxMonitors = 1;
constexpr UINT kDefaultWidth = 1920;
constexpr UINT kDefaultHeight = 1080;
constexpr UINT kDefaultRefreshHz = 60;

struct DisplayMode {
    UINT width;
    UINT height;
    UINT refresh_hz;
};

// Direct3D device wrapper used by the swapchain processing thread.
struct Direct3DDevice {
    explicit Direct3DDevice(LUID adapter_luid);
    HRESULT Init();

    LUID AdapterLuid;
    Microsoft::WRL::ComPtr<IDXGIFactory5> DxgiFactory;
    Microsoft::WRL::ComPtr<IDXGIAdapter1> Adapter;
    Microsoft::WRL::ComPtr<ID3D11Device> Device;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> DeviceContext;
};

// Processes frames from DWM so the virtual display stays responsive and active.
class SwapChainProcessor {
public:
    SwapChainProcessor(IDDCX_SWAPCHAIN swap_chain,
                       std::shared_ptr<Direct3DDevice> device,
                       HANDLE new_frame_event);
    ~SwapChainProcessor();

private:
    void Run();

    IDDCX_SWAPCHAIN m_swapChain;
    std::shared_ptr<Direct3DDevice> m_device;
    HANDLE m_availableBufferEvent;
    HANDLE m_terminateEvent;
    std::thread m_thread;
};

// Context attached to the WDFDEVICE.
class IndirectDeviceContext {
public:
    explicit IndirectDeviceContext(WDFDEVICE device);
    virtual ~IndirectDeviceContext();

    void InitAdapter();
    void FinishInit();

    // Runtime control invoked by the named pipe server.
    bool PlugMonitor(UINT width, UINT height, UINT refresh_hz);
    bool UnplugMonitor();
    bool SetPreferredMode(UINT width, UINT height, UINT refresh_hz);
    std::string GetStatusJson();

    DisplayMode GetPreferredMode();

    WDFDEVICE GetWdfDevice() const { return m_wdfDevice; }
    IDDCX_ADAPTER GetAdapter() const { return m_adapter; }

private:
    void StartControlPipe();
    void StopControlPipe();
    void ControlPipeLoop();
    std::string HandleCommand(const std::string& cmd);

    WDFDEVICE m_wdfDevice;
    IDDCX_ADAPTER m_adapter = nullptr;
    IDDCX_MONITOR m_monitor = nullptr;

    std::mutex m_mutex;
    std::mutex m_modeMutex;
    bool m_monitorPlugged = false;
    DisplayMode m_preferredMode{ kDefaultWidth, kDefaultHeight, kDefaultRefreshHz };
    std::string m_lastError;

    std::atomic<bool> m_pipeRunning{ false };
    std::thread m_pipeThread;
};

// Context attached to the IDDCX_MONITOR object.
class IndirectMonitorContext {
public:
    explicit IndirectMonitorContext(IDDCX_MONITOR monitor, IndirectDeviceContext* device_ctx);
    virtual ~IndirectMonitorContext();

    void AssignSwapChain(IDDCX_SWAPCHAIN swap_chain, LUID render_adapter, HANDLE new_frame_event);
    void UnassignSwapChain();
    IndirectDeviceContext* GetDeviceContext() const { return m_deviceCtx; }

private:
    IDDCX_MONITOR m_monitor;
    IndirectDeviceContext* m_deviceCtx;
    std::mutex m_swapChainMutex;
    std::unique_ptr<SwapChainProcessor> m_swapChainProcessor;
};

struct IndirectDeviceContextWrapper {
    IndirectDeviceContext* Context;
    void Cleanup() {
        delete Context;
        Context = nullptr;
    }
};

struct IndirectMonitorContextWrapper {
    IndirectMonitorContext* Context;
    void Cleanup() {
        delete Context;
        Context = nullptr;
    }
};

} // namespace MyIdd

using IndirectDeviceContextWrapper = MyIdd::IndirectDeviceContextWrapper;
using IndirectMonitorContextWrapper = MyIdd::IndirectMonitorContextWrapper;

WDF_DECLARE_CONTEXT_TYPE(IndirectDeviceContextWrapper);
WDF_DECLARE_CONTEXT_TYPE(IndirectMonitorContextWrapper);

// WDF / IddCx C callbacks
extern "C" {
DRIVER_INITIALIZE DriverEntry;
EVT_WDF_DRIVER_DEVICE_ADD MyIddDeviceAdd;
EVT_WDF_DEVICE_D0_ENTRY MyIddDeviceD0Entry;

EVT_IDD_CX_ADAPTER_INIT_FINISHED MyIddAdapterInitFinished;
EVT_IDD_CX_ADAPTER_COMMIT_MODES MyIddAdapterCommitModes;

EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION MyIddParseMonitorDescription;
EVT_IDD_CX_MONITOR_GET_DEFAULT_DESCRIPTION_MODES MyIddMonitorGetDefaultModes;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES MyIddMonitorQueryModes;
EVT_IDD_CX_MONITOR_ASSIGN_SWAPCHAIN MyIddMonitorAssignSwapChain;
EVT_IDD_CX_MONITOR_UNASSIGN_SWAPCHAIN MyIddMonitorUnassignSwapChain;
}
