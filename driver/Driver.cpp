#include "Driver.h"

#include <sddl.h>
#include <sstream>
#include <cstdio>
#include <cstring>

using namespace Microsoft::WRL;

namespace MyIdd {

// Minimal valid 128-byte EDID block describing "MyIDD Virtual Display".
static const BYTE kDefaultEdid[128] = {
    0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, // Header
    0x36, 0x64, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, // Manufacturer "MID", Product 0x0001
    0x01, 0x22,                                     // Week 1, Year 2024
    0x01, 0x04,                                     // EDID 1.4
    0xA5, 0x3C, 0x22, 0x78, 0x22,                   // Digital input, 60cm x 34cm
    0xEE, 0x95, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54, // Chromaticity
    0x21, 0x08, 0x00,                               // Established timings
    0xD1, 0xC0, 0x81, 0xC0, 0x81, 0x80, 0x95, 0x00, // Standard timings
    0xB3, 0x00, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    // Detailed Timing Descriptor: 1920x1080 @ 60Hz
    0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40,
    0x58, 0x2C, 0x45, 0x00, 0x58, 0x54, 0x21, 0x00, 0x00, 0x1E,
    // Monitor Name Descriptor: "MyIDD Virtual"
    0x00, 0x00, 0x00, 0xFC, 0x00,
    'M',  'y',  'I',  'D',  'D',  ' ',  'V',  'i',  'r',  't',  'u',  'a',  'l',
    // Range Limits / Dummy Descriptors
    0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, // Extension count
    0xCB  // Valid EDID 1.4 checksum (sum of all 128 bytes % 256 == 0)
};

static const DisplayMode kSupportedModes[] = {
    { 1280,  720,  30 },
    { 1280,  720,  60 },
    { 1600,  900,  60 },
    { 1920, 1080,  30 },
    { 1920, 1080,  60 },
    { 1920, 1080, 120 },
    { 2560, 1440,  60 },
    { 2560, 1440, 120 },
    { 3840, 2160,  30 },
    { 3840, 2160,  60 },
};

static void FillSignalInfo(DISPLAYCONFIG_VIDEO_SIGNAL_INFO& info, UINT width, UINT height, UINT hz, UINT vsync_divider) {
    info.totalSize.cx = info.activeSize.cx = width;
    info.totalSize.cy = info.activeSize.cy = height;
    info.AdditionalSignalInfo.vSyncFreqDivider = vsync_divider;
    info.AdditionalSignalInfo.videoStandard = 255;
    info.vSyncFreq.Numerator = hz;
    info.vSyncFreq.Denominator = 1;
    info.hSyncFreq.Numerator = hz * height;
    info.hSyncFreq.Denominator = 1;
    info.pixelRate = static_cast<UINT64>(hz) * width * height;
    info.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_PROGRESSIVE;
}

static IDDCX_MONITOR_MODE CreateMonitorMode(UINT width, UINT height, UINT hz, IDDCX_MONITOR_MODE_ORIGIN origin) {
    IDDCX_MONITOR_MODE mode{};
    mode.Size = sizeof(mode);
    mode.Origin = origin;
    FillSignalInfo(mode.MonitorVideoSignalInfo, width, height, hz, 0);
    return mode;
}

static IDDCX_TARGET_MODE CreateTargetMode(UINT width, UINT height, UINT hz) {
    IDDCX_TARGET_MODE mode{};
    mode.Size = sizeof(mode);
    FillSignalInfo(mode.TargetVideoSignalInfo.targetVideoSignalInfo, width, height, hz, 1);
    return mode;
}

// ============================================================================
// Direct3DDevice
// ============================================================================

Direct3DDevice::Direct3DDevice(LUID adapter_luid) : AdapterLuid(adapter_luid) {}

HRESULT Direct3DDevice::Init() {
    HRESULT hr = CreateDXGIFactory2(0, IID_PPV_ARGS(&DxgiFactory));
    if (FAILED(hr)) return hr;

    hr = DxgiFactory->EnumAdapterByLuid(AdapterLuid, IID_PPV_ARGS(&Adapter));
    if (FAILED(hr)) return hr;

    hr = D3D11CreateDevice(
        Adapter.Get(),
        D3D_DRIVER_TYPE_UNKNOWN,
        nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        nullptr,
        0,
        D3D11_SDK_VERSION,
        &Device,
        nullptr,
        &DeviceContext);

    return hr;
}

// ============================================================================
// SwapChainProcessor
// ============================================================================

SwapChainProcessor::SwapChainProcessor(
    IDDCX_SWAPCHAIN swap_chain,
    std::shared_ptr<Direct3DDevice> device,
    HANDLE new_frame_event)
    : m_swapChain(swap_chain),
      m_device(std::move(device)),
      m_availableBufferEvent(new_frame_event) {
    m_terminateEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    m_thread = std::thread(&SwapChainProcessor::Run, this);
}

SwapChainProcessor::~SwapChainProcessor() {
    if (m_terminateEvent) {
        SetEvent(m_terminateEvent);
    }
    if (m_thread.joinable()) {
        m_thread.join();
    }
    if (m_terminateEvent) {
        CloseHandle(m_terminateEvent);
        m_terminateEvent = nullptr;
    }
    if (m_swapChain) {
        WdfObjectDelete(m_swapChain);
        m_swapChain = nullptr;
    }
}

void SwapChainProcessor::Run() {
    ComPtr<IDXGIDevice> dxgiDevice;
    if (FAILED(m_device->Device.As(&dxgiDevice))) {
        return;
    }

    IDARG_IN_SWAPCHAINSETDEVICE setDevice{};
    setDevice.pDevice = dxgiDevice.Get();
    if (FAILED(IddCxSwapChainSetDevice(m_swapChain, &setDevice))) {
        return;
    }

    HANDLE waitHandles[2] = { m_availableBufferEvent, m_terminateEvent };

    for (;;) {
        IDARG_OUT_RELEASEANDACQUIREBUFFER buffer{};
        HRESULT hr = IddCxSwapChainReleaseAndAcquireBuffer(m_swapChain, &buffer);

        if (hr == E_PENDING) {
            DWORD waitResult = WaitForMultipleObjects(2, waitHandles, FALSE, 100);
            if (waitResult == WAIT_OBJECT_0 + 1) {
                break; // Terminated
            }
            continue;
        }
        if (FAILED(hr)) {
            break;
        }

        // Note: buffer.MetaData.pSurface is owned by IddCx; do NOT Release/Attach it.
        // Acknowledge frame completion so DWM continues presenting smoothly.
        hr = IddCxSwapChainFinishedProcessingFrame(m_swapChain);
        if (FAILED(hr)) {
            break;
        }
    }
}

// ============================================================================
// IndirectMonitorContext
// ============================================================================

IndirectMonitorContext::IndirectMonitorContext(IDDCX_MONITOR monitor, IndirectDeviceContext* device_ctx)
    : m_monitor(monitor), m_deviceCtx(device_ctx) {}

IndirectMonitorContext::~IndirectMonitorContext() {
    UnassignSwapChain();
}

void IndirectMonitorContext::AssignSwapChain(
    IDDCX_SWAPCHAIN swap_chain,
    LUID render_adapter,
    HANDLE new_frame_event) {
    std::lock_guard<std::mutex> lock(m_swapChainMutex);
    m_swapChainProcessor.reset();

    auto device = std::make_shared<Direct3DDevice>(render_adapter);
    if (FAILED(device->Init())) {
        WdfObjectDelete(swap_chain);
        return;
    }

    m_swapChainProcessor = std::make_unique<SwapChainProcessor>(
        swap_chain, std::move(device), new_frame_event);
}

void IndirectMonitorContext::UnassignSwapChain() {
    std::lock_guard<std::mutex> lock(m_swapChainMutex);
    m_swapChainProcessor.reset();
}

// ============================================================================
// IndirectDeviceContext
// ============================================================================

IndirectDeviceContext::IndirectDeviceContext(WDFDEVICE device)
    : m_wdfDevice(device) {}

IndirectDeviceContext::~IndirectDeviceContext() {
    StopControlPipe();
}

void IndirectDeviceContext::InitAdapter() {
    IDDCX_ADAPTER_CAPS adapterCaps{};
    adapterCaps.Size = sizeof(adapterCaps);
    adapterCaps.MaxMonitorsSupported = kMaxMonitors;
    adapterCaps.EndPointDiagnostics.Size = sizeof(adapterCaps.EndPointDiagnostics);
    adapterCaps.EndPointDiagnostics.GammaSupport = IDDCX_FEATURE_IMPLEMENTATION_NONE;
    adapterCaps.EndPointDiagnostics.TransmissionType = IDDCX_TRANSMISSION_TYPE_WIRED_OTHER;
    adapterCaps.EndPointDiagnostics.pEndPointFriendlyName = L"MyIDD Virtual Display Adapter";
    adapterCaps.EndPointDiagnostics.pEndPointManufacturerName = L"MyIDD";
    adapterCaps.EndPointDiagnostics.pEndPointModelName = L"MyIDD-v1";

    IDDCX_ENDPOINT_VERSION version{};
    version.Size = sizeof(version);
    version.MajorVer = 1;
    version.MinorVer = 0;
    adapterCaps.EndPointDiagnostics.pFirmwareVersion = &version;
    adapterCaps.EndPointDiagnostics.pHardwareVersion = &version;

    WDF_OBJECT_ATTRIBUTES attr;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attr, IndirectDeviceContextWrapper);

    IDARG_IN_ADAPTER_INIT adapterInit{};
    adapterInit.WdfDevice = m_wdfDevice;
    adapterInit.pCaps = &adapterCaps;
    adapterInit.ObjectAttributes = &attr;

    IDARG_OUT_ADAPTER_INIT adapterInitOut{};
    NTSTATUS status = IddCxAdapterInitAsync(&adapterInit, &adapterInitOut);
    if (NT_SUCCESS(status)) {
        m_adapter = adapterInitOut.AdapterObject;
        auto* wrapper = WdfObjectGet_IndirectDeviceContextWrapper(m_adapter);
        wrapper->Context = this;
    }
}

void IndirectDeviceContext::FinishInit() {
    // Start control pipe so myidd-server can dynamically plug/unplug based on physical monitor presence.
    // Do not blindly plug a virtual monitor on startup; myidd-server will plug it automatically
    // whenever no physical monitor is connected (or when always_on / full_idd_control is enabled).
    StartControlPipe();
}

bool IndirectDeviceContext::PlugMonitor(UINT width, UINT height, UINT refresh_hz) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_lastError.clear();
    if (!m_adapter) {
        m_lastError = "adapter not initialized";
        return false;
    }

    {
        std::lock_guard<std::mutex> modeLock(m_modeMutex);
        m_preferredMode = { width, height, refresh_hz };
    }
    if (m_monitorPlugged && m_monitor) {
        return true;
    }

    WDF_OBJECT_ATTRIBUTES attr;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attr, IndirectMonitorContextWrapper);
    attr.EvtCleanupCallback = [](WDFOBJECT object) {
        auto* wrapper = WdfObjectGet_IndirectMonitorContextWrapper(object);
        if (wrapper) wrapper->Cleanup();
    };

    IDDCX_MONITOR_INFO monitorInfo{};
    monitorInfo.Size = sizeof(monitorInfo);
    monitorInfo.MonitorType = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED;
    monitorInfo.ConnectorIndex = 0;
    monitorInfo.MonitorDescription.Size = sizeof(monitorInfo.MonitorDescription);
    monitorInfo.MonitorDescription.Type = IDDCX_MONITOR_DESCRIPTION_TYPE_EDID;
    monitorInfo.MonitorDescription.DataSize = sizeof(kDefaultEdid);
    monitorInfo.MonitorDescription.pData = const_cast<BYTE*>(kDefaultEdid);
    CoCreateGuid(&monitorInfo.MonitorContainerId);

    IDARG_IN_MONITORCREATE monitorCreate{};
    monitorCreate.ObjectAttributes = &attr;
    monitorCreate.pMonitorInfo = &monitorInfo;

    IDARG_OUT_MONITORCREATE monitorCreateOut{};
    NTSTATUS status = IddCxMonitorCreate(m_adapter, &monitorCreate, &monitorCreateOut);
    if (!NT_SUCCESS(status)) {
        char buf[128];
        std::snprintf(buf, sizeof(buf), "IddCxMonitorCreate failed (0x%08X)", static_cast<unsigned>(status));
        m_lastError = buf;
        return false;
    }

    m_monitor = monitorCreateOut.MonitorObject;
    auto* wrapper = WdfObjectGet_IndirectMonitorContextWrapper(m_monitor);
    wrapper->Context = new IndirectMonitorContext(m_monitor, this);

    IDARG_OUT_MONITORARRIVAL arrivalOut{};
    status = IddCxMonitorArrival(m_monitor, &arrivalOut);
    if (!NT_SUCCESS(status)) {
        char buf[128];
        std::snprintf(buf, sizeof(buf), "IddCxMonitorArrival failed (0x%08X)", static_cast<unsigned>(status));
        m_lastError = buf;
        WdfObjectDelete(m_monitor);
        m_monitor = nullptr;
        return false;
    }

    m_monitorPlugged = true;
    return true;
}

bool IndirectDeviceContext::UnplugMonitor() {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_lastError.clear();
    if (!m_monitorPlugged || !m_monitor) {
        return true;
    }

    NTSTATUS status = IddCxMonitorDeparture(m_monitor);
    m_monitor = nullptr;
    m_monitorPlugged = false;
    if (!NT_SUCCESS(status)) {
        char buf[128];
        std::snprintf(buf, sizeof(buf), "IddCxMonitorDeparture failed (0x%08X)", static_cast<unsigned>(status));
        m_lastError = buf;
        return false;
    }
    return true;
}

bool IndirectDeviceContext::SetPreferredMode(UINT width, UINT height, UINT refresh_hz) {
    bool wasPlugged = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        {
            std::lock_guard<std::mutex> modeLock(m_modeMutex);
            m_preferredMode = { width, height, refresh_hz };
        }
        wasPlugged = m_monitorPlugged;
    }
    // Re-plugging triggers Windows to re-query the preferred mode cleanly.
    if (wasPlugged) {
        UnplugMonitor();
        return PlugMonitor(width, height, refresh_hz);
    }
    return true;
}

DisplayMode IndirectDeviceContext::GetPreferredMode() {
    std::lock_guard<std::mutex> modeLock(m_modeMutex);
    return m_preferredMode;
}

std::string IndirectDeviceContext::GetStatusJson() {
    std::lock_guard<std::mutex> lock(m_mutex);
    DisplayMode mode = GetPreferredMode();
    char buf[256];
    std::snprintf(
        buf, sizeof(buf),
        "{\"ok\":true,\"plugged\":%s,\"width\":%u,\"height\":%u,\"refresh_hz\":%u}\n",
        m_monitorPlugged ? "true" : "false",
        mode.width,
        mode.height,
        mode.refresh_hz);
    return std::string(buf);
}

void IndirectDeviceContext::StartControlPipe() {
    if (m_pipeRunning.exchange(true)) return;
    m_pipeThread = std::thread(&IndirectDeviceContext::ControlPipeLoop, this);
}

void IndirectDeviceContext::StopControlPipe() {
    m_pipeRunning.store(false);
    // Wake up ConnectNamedPipe if blocked by opening a dummy connection.
    HANDLE hWake = CreateFileW(kControlPipeName, GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING, 0, nullptr);
    if (hWake != INVALID_HANDLE_VALUE) {
        CloseHandle(hWake);
    }
    if (m_pipeThread.joinable()) {
        m_pipeThread.join();
    }
}

void IndirectDeviceContext::ControlPipeLoop() {
    // Allow LocalSystem and Authenticated Users to connect to the control pipe.
    SECURITY_ATTRIBUTES sa{};
    sa.nLength = sizeof(sa);
    sa.bInheritHandle = FALSE;
    PSECURITY_DESCRIPTOR sd = nullptr;
    if (ConvertStringSecurityDescriptorToSecurityDescriptorW(
            L"D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)", SDDL_REVISION_1, &sd, nullptr)) {
        sa.lpSecurityDescriptor = sd;
    }

    while (m_pipeRunning.load()) {
        HANDLE hPipe = CreateNamedPipeW(
            kControlPipeName,
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            sd ? &sa : nullptr);

        if (hPipe == INVALID_HANDLE_VALUE) {
            Sleep(500);
            continue;
        }

        BOOL connected = ConnectNamedPipe(hPipe, nullptr)
                             ? TRUE
                             : (GetLastError() == ERROR_PIPE_CONNECTED);
        if (connected && m_pipeRunning.load()) {
            char buffer[512]{};
            DWORD bytesRead = 0;
            if (ReadFile(hPipe, buffer, sizeof(buffer) - 1, &bytesRead, nullptr) && bytesRead > 0) {
                std::string cmd(buffer, bytesRead);
                std::string reply = HandleCommand(cmd);
                DWORD bytesWritten = 0;
                WriteFile(hPipe, reply.data(), static_cast<DWORD>(reply.size()), &bytesWritten, nullptr);
                FlushFileBuffers(hPipe);
            }
        }

        DisconnectNamedPipe(hPipe);
        CloseHandle(hPipe);
    }

    if (sd) {
        LocalFree(sd);
    }
}

std::string IndirectDeviceContext::HandleCommand(const std::string& raw) {
    std::istringstream iss(raw);
    std::string verb;
    iss >> verb;

    if (verb == "STATUS") {
        return GetStatusJson();
    }
    if (verb == "PLUG") {
        UINT w = kDefaultWidth, h = kDefaultHeight, hz = kDefaultRefreshHz;
        iss >> w >> h >> hz;
        bool ok = PlugMonitor(w, h, hz);
        if (ok) return GetStatusJson();
        std::lock_guard<std::mutex> lock(m_mutex);
        std::string err = m_lastError.empty() ? "plug failed" : m_lastError;
        return "{\"ok\":false,\"error\":\"" + err + "\"}\n";
    }
    if (verb == "UNPLUG") {
        bool ok = UnplugMonitor();
        if (ok) return GetStatusJson();
        std::lock_guard<std::mutex> lock(m_mutex);
        std::string err = m_lastError.empty() ? "unplug failed" : m_lastError;
        return "{\"ok\":false,\"error\":\"" + err + "\"}\n";
    }
    if (verb == "SET_MODE") {
        UINT w = kDefaultWidth, h = kDefaultHeight, hz = kDefaultRefreshHz;
        if (iss >> w >> h >> hz) {
            bool ok = SetPreferredMode(w, h, hz);
            if (ok) return GetStatusJson();
            std::lock_guard<std::mutex> lock(m_mutex);
            std::string err = m_lastError.empty() ? "set_mode failed" : m_lastError;
            return "{\"ok\":false,\"error\":\"" + err + "\"}\n";
        }
        return "{\"ok\":false,\"error\":\"usage: SET_MODE <w> <h> <hz>\"}\n";
    }
    return "{\"ok\":false,\"error\":\"unknown command\"}\n";
}

} // namespace MyIdd

// ============================================================================
// WDF / IddCx Entry Points & Callbacks
// ============================================================================

extern "C" NTSTATUS DriverEntry(PDRIVER_OBJECT DriverObject, PUNICODE_STRING RegistryPath) {
    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, MyIddDeviceAdd);

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT(&attributes);

    return WdfDriverCreate(DriverObject, RegistryPath, &attributes, &config, WDF_NO_HANDLE);
}

extern "C" NTSTATUS MyIddDeviceAdd(WDFDRIVER /*Driver*/, PWDFDEVICE_INIT DeviceInit) {
    WDF_PNPPOWER_EVENT_CALLBACKS pnpCallbacks;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&pnpCallbacks);
    pnpCallbacks.EvtDeviceD0Entry = MyIddDeviceD0Entry;
    WdfDeviceInitSetPnpPowerEventCallbacks(DeviceInit, &pnpCallbacks);

    IDD_CX_CLIENT_CONFIG iddConfig;
    IDD_CX_CLIENT_CONFIG_INIT(&iddConfig);
    iddConfig.EvtIddCxAdapterInitFinished = MyIddAdapterInitFinished;
    iddConfig.EvtIddCxAdapterCommitModes = MyIddAdapterCommitModes;
    iddConfig.EvtIddCxParseMonitorDescription = MyIddParseMonitorDescription;
    iddConfig.EvtIddCxMonitorGetDefaultDescriptionModes = MyIddMonitorGetDefaultModes;
    iddConfig.EvtIddCxMonitorQueryTargetModes = MyIddMonitorQueryModes;
    iddConfig.EvtIddCxMonitorAssignSwapChain = MyIddMonitorAssignSwapChain;
    iddConfig.EvtIddCxMonitorUnassignSwapChain = MyIddMonitorUnassignSwapChain;

    NTSTATUS status = IddCxDeviceInitConfig(DeviceInit, &iddConfig);
    if (!NT_SUCCESS(status)) return status;

    WDF_OBJECT_ATTRIBUTES attr;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attr, IndirectDeviceContextWrapper);
    attr.EvtCleanupCallback = [](WDFOBJECT object) {
        auto* wrapper = WdfObjectGet_IndirectDeviceContextWrapper(object);
        if (wrapper) wrapper->Cleanup();
    };

    WDFDEVICE device = nullptr;
    status = WdfDeviceCreate(&DeviceInit, &attr, &device);
    if (!NT_SUCCESS(status)) return status;

    status = IddCxDeviceInitialize(device);
    if (!NT_SUCCESS(status)) return status;

    auto* wrapper = WdfObjectGet_IndirectDeviceContextWrapper(device);
    wrapper->Context = new MyIdd::IndirectDeviceContext(device);
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddDeviceD0Entry(WDFDEVICE Device, WDF_POWER_DEVICE_STATE /*PreviousState*/) {
    auto* wrapper = WdfObjectGet_IndirectDeviceContextWrapper(Device);
    if (wrapper && wrapper->Context) {
        wrapper->Context->InitAdapter();
    }
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddAdapterInitFinished(IDDCX_ADAPTER AdapterObject, const IDARG_IN_ADAPTER_INIT_FINISHED* pInArgs) {
    if (NT_SUCCESS(pInArgs->AdapterInitStatus)) {
        auto* wrapper = WdfObjectGet_IndirectDeviceContextWrapper(AdapterObject);
        if (wrapper && wrapper->Context) {
            wrapper->Context->FinishInit();
        }
    }
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddAdapterCommitModes(IDDCX_ADAPTER /*AdapterObject*/, const IDARG_IN_COMMITMODES* /*pInArgs*/) {
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddParseMonitorDescription(
    const IDARG_IN_PARSEMONITORDESCRIPTION* pInArgs,
    IDARG_OUT_PARSEMONITORDESCRIPTION* pOutArgs) {
    const UINT count = static_cast<UINT>(std::size(MyIdd::kSupportedModes));
    pOutArgs->MonitorModeBufferOutputCount = count;
    if (pInArgs->MonitorModeBufferInputCount < count) {
        return (pInArgs->MonitorModeBufferInputCount > 0) ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
    }

    for (UINT i = 0; i < count; ++i) {
        const auto& m = MyIdd::kSupportedModes[i];
        pInArgs->pMonitorModes[i] = MyIdd::CreateMonitorMode(
            m.width, m.height, m.refresh_hz, IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR);
    }
    pOutArgs->PreferredMonitorModeIdx = 4; // 1920x1080@60 default
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddMonitorGetDefaultModes(
    IDDCX_MONITOR MonitorObject,
    const IDARG_IN_GETDEFAULTDESCRIPTIONMODES* pInArgs,
    IDARG_OUT_GETDEFAULTDESCRIPTIONMODES* pOutArgs) {
    auto* wrapper = WdfObjectGet_IndirectMonitorContextWrapper(MonitorObject);
    MyIdd::DisplayMode pref = (wrapper && wrapper->Context)
        ? wrapper->Context->GetDeviceContext()->GetPreferredMode()
        : MyIdd::DisplayMode{ MyIdd::kDefaultWidth, MyIdd::kDefaultHeight, MyIdd::kDefaultRefreshHz };

    const UINT count = static_cast<UINT>(std::size(MyIdd::kSupportedModes));
    pOutArgs->DefaultMonitorModeBufferOutputCount = count;
    if (pInArgs->DefaultMonitorModeBufferInputCount < count) {
        return (pInArgs->DefaultMonitorModeBufferInputCount > 0) ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
    }

    UINT prefIdx = 0;
    for (UINT i = 0; i < count; ++i) {
        const auto& m = MyIdd::kSupportedModes[i];
        pInArgs->pDefaultMonitorModes[i] = MyIdd::CreateMonitorMode(
            m.width, m.height, m.refresh_hz, IDDCX_MONITOR_MODE_ORIGIN_DRIVER);
        if (m.width == pref.width && m.height == pref.height && m.refresh_hz == pref.refresh_hz) {
            prefIdx = i;
        }
    }
    pOutArgs->PreferredMonitorModeIdx = prefIdx;
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddMonitorQueryModes(
    IDDCX_MONITOR /*MonitorObject*/,
    const IDARG_IN_QUERYTARGETMODES* pInArgs,
    IDARG_OUT_QUERYTARGETMODES* pOutArgs) {
    const UINT count = static_cast<UINT>(std::size(MyIdd::kSupportedModes));
    pOutArgs->TargetModeBufferOutputCount = count;
    if (pInArgs->TargetModeBufferInputCount < count) {
        return (pInArgs->TargetModeBufferInputCount > 0) ? STATUS_BUFFER_TOO_SMALL : STATUS_SUCCESS;
    }
    for (UINT i = 0; i < count; ++i) {
        const auto& m = MyIdd::kSupportedModes[i];
        pInArgs->pTargetModes[i] = MyIdd::CreateTargetMode(m.width, m.height, m.refresh_hz);
    }
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddMonitorAssignSwapChain(
    IDDCX_MONITOR MonitorObject,
    const IDARG_IN_SETSWAPCHAIN* pInArgs) {
    auto* wrapper = WdfObjectGet_IndirectMonitorContextWrapper(MonitorObject);
    if (wrapper && wrapper->Context) {
        wrapper->Context->AssignSwapChain(
            pInArgs->hSwapChain, pInArgs->RenderAdapterLuid, pInArgs->hNextSurfaceAvailable);
    }
    return STATUS_SUCCESS;
}

extern "C" NTSTATUS MyIddMonitorUnassignSwapChain(IDDCX_MONITOR MonitorObject) {
    auto* wrapper = WdfObjectGet_IndirectMonitorContextWrapper(MonitorObject);
    if (wrapper && wrapper->Context) {
        wrapper->Context->UnassignSwapChain();
    }
    return STATUS_SUCCESS;
}
