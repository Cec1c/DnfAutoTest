/*
 * First-party explicit local test host for isolated 32-bit test directories.
 * Strictly opt-in: activates dnf_autotest_driver.dll ONLY when DNF_AUTOTEST_ENABLE=1,
 * DNF_AUTOTEST_HOST_MODE=loopback_only, and a valid DNF_AUTOTEST_CTRL_HANDLE are set.
 * Carries the .autotes PE section marker so release-guard rejects it from any release.
 *
 * Build modes (MSVC x86):
 *   - Early-init host (pre-first-frame window/audio silence):
 *       cl /nologo /LD /O2 /DDNF_AUTOTEST_HOST /DHOST_MODE_ATLAS /I../include plugin_proxy_host.c /Fe:AtlasWorkers101.dll
 *   - Plugin-tick host:
 *       cl /nologo /LD /O2 /DDNF_AUTOTEST_HOST /DHOST_MODE_DPSMETER /I../include plugin_proxy_host.c /Fe:DpsMeter.dll
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include "dnf_autotest_host.h"

#pragma section(".autotes", read)
__declspec(allocate(".autotes"))
__declspec(dllexport)
const char DnfAutotestHostMarker[8] = {'a', 'u', 't', 'o', 't', 'e', 's', 't'};

__declspec(dllexport)
const DnfAutotestHostVersion ClientPatchPluginHostVersion = DNF_HOST_VERSION_INIT;

static HMODULE g_self_module = NULL;
static volatile LONG g_driver_started = 0;
static DWORD g_main_tid = 0;
static HANDLE g_quiet_ready_event = NULL;

static int env_equals(const wchar_t *name, const wchar_t *expected) {
    wchar_t buf[64];
    DWORD n = GetEnvironmentVariableW(name, buf, 64);
    if (n == 0 || n >= 64) {
        return 0;
    }
    return lstrcmpW(buf, expected) == 0;
}

static int env_present_digits(const wchar_t *name) {
    wchar_t buf[32];
    DWORD n = GetEnvironmentVariableW(name, buf, 32);
    if (n == 0 || n >= 32 || buf[0] == L'0') {
        return 0;
    }
    for (DWORD i = 0; i < n; ++i) {
        if (buf[i] < L'0' || buf[i] > L'9') {
            return 0;
        }
    }
    return 1;
}

static int autotest_gates_ready(void) {
    return env_equals(L"DNF_AUTOTEST_ENABLE", L"1")
        && env_equals(L"DNF_AUTOTEST_HOST_MODE", L"loopback_only")
        && env_present_digits(L"DNF_AUTOTEST_CTRL_HANDLE");
}

static HMODULE load_sibling_dll(const wchar_t *filename) {
    wchar_t path[MAX_PATH];
    DWORD n = GetModuleFileNameW(g_self_module, path, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) {
        return NULL;
    }
    wchar_t *slash = NULL;
    for (DWORD i = 0; i < n; ++i) {
        if (path[i] == L'\\' || path[i] == L'/') {
            slash = &path[i];
        }
    }
    if (!slash) {
        return NULL;
    }
    size_t prefix = (size_t)(slash - path + 1);
    size_t name_len = (size_t)lstrlenW(filename);
    if (prefix + name_len + 1 >= MAX_PATH) {
        return NULL;
    }
    memcpy(path + prefix, filename, (name_len + 1) * sizeof(wchar_t));
    return LoadLibraryExW(
        path,
        NULL,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32
    );
}

static void activate_driver_once(void) {
    if (!autotest_gates_ready()) {
        return;
    }
    if (InterlockedCompareExchange(&g_driver_started, 1, 0) != 0) {
        return;
    }
    if (g_main_tid != 0) {
        wchar_t tid_buf[24];
        _snwprintf_s(tid_buf, 24, _TRUNCATE, L"%lu", (unsigned long)g_main_tid);
        SetEnvironmentVariableW(L"DNF_AUTOTEST_MAIN_TID", tid_buf);
    }
    HMODULE driver = load_sibling_dll(L"dnf_autotest_driver.dll");
    if (!driver) {
        return;
    }
    typedef int (DNF_CALL *InitFn)(const DnfAutotestHostVersion *);
    InitFn init_fn = (InitFn)GetProcAddress(driver, "DnfAutotestDriverInit");
    if (init_fn) {
        init_fn(&ClientPatchPluginHostVersion);
    }
}

#ifdef HOST_MODE_ATLAS
static HMODULE g_orig_atlas = NULL;
typedef int (__cdecl *TryInflateAtlasFn)(unsigned char *, unsigned long *, const unsigned char *, unsigned long);
static TryInflateAtlasFn g_try_inflate = NULL;
static INIT_ONCE g_orig_once = INIT_ONCE_STATIC_INIT;

typedef HANDLE (WINAPI *CreateMutexWFn)(LPSECURITY_ATTRIBUTES, BOOL, LPCWSTR);
typedef HWND (WINAPI *FindWindowWFn)(LPCWSTR, LPCWSTR);
typedef HWND (WINAPI *CreateWindowExWFn)(DWORD, LPCWSTR, LPCWSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, LPVOID);
typedef HWND (WINAPI *CreateWindowExAFn)(DWORD, LPCSTR, LPCSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, LPVOID);
typedef BOOL (WINAPI *ShowWindowFn)(HWND, int);
typedef BOOL (WINAPI *SetWindowPosFn)(HWND, HWND, int, int, int, int, UINT);
typedef BOOL (WINAPI *SetForegroundWindowFn)(HWND);
typedef BOOL (WINAPI *BringWindowToTopFn)(HWND);
typedef HWND (WINAPI *SetActiveWindowFn)(HWND);
typedef void (WINAPI *SwitchToThisWindowFn)(HWND, BOOL);
typedef HWND (WINAPI *SetFocusFn)(HWND);
typedef BOOL (WINAPI *ClipCursorFn)(const RECT *);
typedef BOOL (WINAPI *GetClipCursorFn)(LPRECT);
typedef BOOL (WINAPI *SetCursorPosFn)(int, int);
typedef BOOL (WINAPI *GetCursorPosFn)(LPPOINT);
typedef HWND (WINAPI *SetCaptureFn)(HWND);
typedef HWND (WINAPI *GetCaptureFn)(void);
typedef BOOL (WINAPI *ReleaseCaptureFn)(void);
typedef int (WINAPI *ShowCursorFn)(BOOL);
typedef HCURSOR (WINAPI *SetCursorFn)(HCURSOR);
typedef BOOL (WINAPI *FlashWindowExFn)(PFLASHWINFO);
typedef int (WINAPI *MessageBoxWFn)(HWND, LPCWSTR, LPCWSTR, UINT);
typedef int (WINAPI *MessageBoxAFn)(HWND, LPCSTR, LPCSTR, UINT);
typedef BOOL (WINAPI *SystemParametersInfoWFn)(UINT, UINT, PVOID, UINT);
typedef BOOL (WINAPI *SystemParametersInfoAFn)(UINT, UINT, PVOID, UINT);
typedef void * (WINAPI *Direct3DCreate9Fn)(UINT);

/* Exact x86 ABI layout of D3DPRESENT_PARAMETERS (56 bytes) to avoid external DirectX SDK dependency. */
typedef struct AutotestD3DPresentParams {
    UINT BackBufferWidth;
    UINT BackBufferHeight;
    UINT BackBufferFormat;
    UINT BackBufferCount;
    UINT MultiSampleType;
    DWORD MultiSampleQuality;
    UINT SwapEffect;
    HWND hDeviceWindow;
    BOOL Windowed;
    BOOL EnableAutoDepthStencil;
    UINT AutoDepthStencilFormat;
    DWORD Flags;
    UINT FullScreen_RefreshRateInHz;
    UINT PresentationInterval;
} AutotestD3DPresentParams;
#if !defined(_WIN64)
typedef char AutotestD3DPpSizeCheck[sizeof(AutotestD3DPresentParams) == 56 ? 1 : -1];
#endif

typedef HRESULT (STDMETHODCALLTYPE *D3D9CreateDeviceFn)(
    void *self,
    UINT adapter,
    UINT device_type,
    HWND focus_window,
    DWORD behavior_flags,
    AutotestD3DPresentParams *presentation_params,
    void **returned_device
);

static CreateMutexWFn g_real_create_mutex_w = NULL;
static FindWindowWFn g_real_find_window_w = NULL;
static CreateWindowExWFn g_real_create_window_ex_w = NULL;
static CreateWindowExAFn g_real_create_window_ex_a = NULL;
static ShowWindowFn g_real_show_window = NULL;
static SetWindowPosFn g_real_set_window_pos = NULL;
static SetForegroundWindowFn g_real_set_foreground_window = NULL;
static BringWindowToTopFn g_real_bring_window_to_top = NULL;
static SetActiveWindowFn g_real_set_active_window = NULL;
static SwitchToThisWindowFn g_real_switch_to_this_window = NULL;
static SetFocusFn g_real_set_focus = NULL;
static ClipCursorFn g_real_clip_cursor = NULL;
static GetClipCursorFn g_real_get_clip_cursor = NULL;
static SetCursorPosFn g_real_set_cursor_pos = NULL;
static GetCursorPosFn g_real_get_cursor_pos = NULL;
static SetCaptureFn g_real_set_capture = NULL;
static GetCaptureFn g_real_get_capture = NULL;
static ReleaseCaptureFn g_real_release_capture = NULL;
static ShowCursorFn g_real_show_cursor = NULL;
static SetCursorFn g_real_set_cursor = NULL;
static FlashWindowExFn g_real_flash_window_ex = NULL;
static MessageBoxWFn g_real_message_box_w = NULL;
static MessageBoxAFn g_real_message_box_a = NULL;
static SystemParametersInfoWFn g_real_spi_w = NULL;
static SystemParametersInfoAFn g_real_spi_a = NULL;
static Direct3DCreate9Fn g_real_direct3d_create9 = NULL;
static D3D9CreateDeviceFn g_real_d3d9_create_device = NULL;

/* Process-local virtual mouse/cursor state: zero bidirectional coupling with host OS pointer. */
static volatile LONG g_vcursor_init = 0;
static volatile LONG g_vcursor_x = 0;
static volatile LONG g_vcursor_y = 0;
static volatile LONG g_vclip_active = 0;
static RECT g_vclip_rect = {0, 0, 1067, 600};
static volatile LONG g_vshow_count = 0;
static void * volatile g_vcursor_handle = NULL;
static void * volatile g_vcapture_hwnd = NULL;

static int autotest_parking_x(void) {
    return GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) + 64;
}

static void ensure_virtual_cursor_initialized(void) {
    if (InterlockedCompareExchange(&g_vcursor_init, 1, 0) == 0) {
        InterlockedExchange(&g_vcursor_x, autotest_parking_x() + 533);
        InterlockedExchange(&g_vcursor_y, 300);
    }
}

static int is_top_level_window(HWND hwnd) {
    if (!hwnd) {
        return 0;
    }
    LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    return (style & WS_CHILD) == 0;
}

static HANDLE WINAPI autotest_create_mutex_w(
    LPSECURITY_ATTRIBUTES attrs,
    BOOL initial_owner,
    LPCWSTR name
) {
    /* Wait until quiet-launch WH_CBT + quiet-audio are installed before creating any window. */
    if (g_quiet_ready_event) {
        WaitForSingleObject(g_quiet_ready_event, 3000);
    }
    CreateMutexWFn real_fn = g_real_create_mutex_w ? g_real_create_mutex_w : CreateMutexW;
    if (name && name[0] != L'\0' && wcsncmp(name, L"Global\\", 7) != 0) {
        wchar_t scoped[260];
        int written = _snwprintf_s(
            scoped,
            260,
            _TRUNCATE,
            L"%.*ls_autotest_%lu",
            220,
            name,
            (unsigned long)GetCurrentProcessId()
        );
        if (written > 0) {
            return real_fn(attrs, initial_owner, scoped);
        }
    }
    return real_fn(attrs, initial_owner, name);
}

static HWND WINAPI autotest_find_window_w(LPCWSTR cls, LPCWSTR title) {
    if (g_quiet_ready_event) {
        WaitForSingleObject(g_quiet_ready_event, 3000);
    }
    FindWindowWFn real_fn = g_real_find_window_w ? g_real_find_window_w : FindWindowW;
    HWND found = real_fn(cls, title);
    if (!found) {
        return NULL;
    }
    DWORD owner_pid = 0;
    GetWindowThreadProcessId(found, &owner_pid);
    return owner_pid == GetCurrentProcessId() ? found : NULL;
}

static HWND WINAPI autotest_create_window_ex_w(
    DWORD ex_style,
    LPCWSTR cls,
    LPCWSTR title,
    DWORD style,
    int x,
    int y,
    int w,
    int h,
    HWND parent,
    HMENU menu,
    HINSTANCE inst,
    LPVOID param
) {
    if (g_quiet_ready_event) {
        WaitForSingleObject(g_quiet_ready_event, 3000);
    }
    CreateWindowExWFn real_fn = g_real_create_window_ex_w ? g_real_create_window_ex_w : CreateWindowExW;
    if ((style & WS_CHILD) == 0) {
        x = autotest_parking_x();
        ex_style |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if (InterlockedCompareExchange(&g_vcursor_init, 1, 0) == 0) {
            InterlockedExchange(&g_vcursor_x, x + (w > 0 ? w / 2 : 533));
            InterlockedExchange(&g_vcursor_y, (y >= 0 ? y : 0) + (h > 0 ? h / 2 : 300));
        }
    }
    return real_fn(ex_style, cls, title, style, x, y, w, h, parent, menu, inst, param);
}

static HWND WINAPI autotest_create_window_ex_a(
    DWORD ex_style,
    LPCSTR cls,
    LPCSTR title,
    DWORD style,
    int x,
    int y,
    int w,
    int h,
    HWND parent,
    HMENU menu,
    HINSTANCE inst,
    LPVOID param
) {
    if (g_quiet_ready_event) {
        WaitForSingleObject(g_quiet_ready_event, 3000);
    }
    CreateWindowExAFn real_fn = g_real_create_window_ex_a ? g_real_create_window_ex_a : CreateWindowExA;
    if ((style & WS_CHILD) == 0) {
        x = autotest_parking_x();
        ex_style |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if (InterlockedCompareExchange(&g_vcursor_init, 1, 0) == 0) {
            InterlockedExchange(&g_vcursor_x, x + (w > 0 ? w / 2 : 533));
            InterlockedExchange(&g_vcursor_y, (y >= 0 ? y : 0) + (h > 0 ? h / 2 : 300));
        }
    }
    return real_fn(ex_style, cls, title, style, x, y, w, h, parent, menu, inst, param);
}

static BOOL WINAPI autotest_set_window_pos(
    HWND hwnd,
    HWND insert_after,
    int x,
    int y,
    int cx,
    int cy,
    UINT flags
) {
    SetWindowPosFn real_fn = g_real_set_window_pos ? g_real_set_window_pos : SetWindowPos;
    if (is_top_level_window(hwnd)) {
        flags |= SWP_NOACTIVATE;
        flags &= ~SWP_NOMOVE;
        x = autotest_parking_x();
        if (insert_after == HWND_TOPMOST || insert_after == HWND_TOP) {
            insert_after = HWND_NOTOPMOST;
        }
    }
    return real_fn(hwnd, insert_after, x, y, cx, cy, flags);
}

static BOOL WINAPI autotest_show_window(HWND hwnd, int cmd) {
    ShowWindowFn real_fn = g_real_show_window ? g_real_show_window : ShowWindow;
    SetWindowPosFn pos_fn = g_real_set_window_pos ? g_real_set_window_pos : SetWindowPos;
    if (is_top_level_window(hwnd)) {
        pos_fn(hwnd, HWND_NOTOPMOST, autotest_parking_x(), 0, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
        if (cmd == SW_SHOW || cmd == SW_SHOWNORMAL || cmd == SW_SHOWDEFAULT || cmd == SW_RESTORE || cmd == SW_SHOWMAXIMIZED) {
            cmd = SW_SHOWNOACTIVATE;
        }
    }
    return real_fn(hwnd, cmd);
}

static BOOL WINAPI autotest_set_foreground_window(HWND hwnd) {
    (void)hwnd;
    return TRUE;
}

static BOOL WINAPI autotest_bring_window_to_top(HWND hwnd) {
    (void)hwnd;
    return TRUE;
}

static HWND WINAPI autotest_set_active_window(HWND hwnd) {
    (void)hwnd;
    return NULL;
}

static void WINAPI autotest_switch_to_this_window(HWND hwnd, BOOL alt_tab) {
    (void)hwnd;
    (void)alt_tab;
}

static HWND WINAPI autotest_set_focus(HWND hwnd) {
    (void)hwnd;
    return NULL;
}

static BOOL WINAPI autotest_clip_cursor(const RECT *rect) {
    if (rect) {
        g_vclip_rect = *rect;
        InterlockedExchange(&g_vclip_active, 1);
    } else {
        InterlockedExchange(&g_vclip_active, 0);
    }
    return TRUE;
}

static BOOL WINAPI autotest_get_clip_cursor(LPRECT rect) {
    if (!rect) {
        return FALSE;
    }
    if (InterlockedCompareExchange(&g_vclip_active, 0, 0) != 0) {
        *rect = g_vclip_rect;
    } else {
        int px = autotest_parking_x();
        rect->left = px;
        rect->top = 0;
        rect->right = px + 1067;
        rect->bottom = 600;
    }
    return TRUE;
}

static BOOL WINAPI autotest_set_cursor_pos(int x, int y) {
    InterlockedExchange(&g_vcursor_init, 1);
    InterlockedExchange(&g_vcursor_x, x);
    InterlockedExchange(&g_vcursor_y, y);
    return TRUE;
}

static BOOL WINAPI autotest_get_cursor_pos(LPPOINT pt) {
    if (!pt) {
        return FALSE;
    }
    ensure_virtual_cursor_initialized();
    pt->x = InterlockedCompareExchange(&g_vcursor_x, 0, 0);
    pt->y = InterlockedCompareExchange(&g_vcursor_y, 0, 0);
    return TRUE;
}

static HWND WINAPI autotest_set_capture(HWND hwnd) {
    return (HWND)InterlockedExchangePointer(&g_vcapture_hwnd, (void *)hwnd);
}

static HWND WINAPI autotest_get_capture(void) {
    return (HWND)InterlockedCompareExchangePointer(&g_vcapture_hwnd, NULL, NULL);
}

static BOOL WINAPI autotest_release_capture(void) {
    InterlockedExchangePointer(&g_vcapture_hwnd, NULL);
    return TRUE;
}

static int WINAPI autotest_show_cursor(BOOL show) {
    return (int)(show ? InterlockedIncrement(&g_vshow_count) : InterlockedDecrement(&g_vshow_count));
}

static HCURSOR WINAPI autotest_set_cursor(HCURSOR cursor) {
    return (HCURSOR)InterlockedExchangePointer(&g_vcursor_handle, (void *)cursor);
}

static BOOL WINAPI autotest_flash_window_ex(PFLASHWINFO info) {
    (void)info;
    return FALSE;
}

static int WINAPI autotest_message_box_w(HWND hwnd, LPCWSTR text, LPCWSTR caption, UINT type) {
    (void)hwnd;
    (void)text;
    (void)caption;
    (void)type;
    return IDOK;
}

static int WINAPI autotest_message_box_a(HWND hwnd, LPCSTR text, LPCSTR caption, UINT type) {
    (void)hwnd;
    (void)text;
    (void)caption;
    (void)type;
    return IDOK;
}

static int is_spi_readonly_action(UINT action) {
    switch (action) {
        case SPI_GETBEEP:
        case SPI_GETMOUSE:
        case SPI_GETBORDER:
        case SPI_GETKEYBOARDSPEED:
        case SPI_GETSCREENSAVETIMEOUT:
        case SPI_GETSCREENSAVEACTIVE:
        case SPI_GETKEYBOARDDELAY:
        case SPI_GETICONTITLELOGFONT:
        case SPI_GETDRAGFULLWINDOWS:
        case SPI_GETNONCLIENTMETRICS:
        case SPI_GETMINIMIZEDMETRICS:
        case SPI_GETICONMETRICS:
        case SPI_GETWORKAREA:
        case SPI_GETFILTERKEYS:
        case SPI_GETTOGGLEKEYS:
        case SPI_GETMOUSEKEYS:
        case SPI_GETSTICKYKEYS:
        case SPI_GETHIGHCONTRAST:
        case SPI_GETANIMATION:
        case SPI_GETWHEELSCROLLLINES:
            return 1;
        default:
            return 0;
    }
}

static BOOL WINAPI autotest_spi_w(UINT action, UINT param, PVOID pv_param, UINT win_ini) {
    if (!is_spi_readonly_action(action) || win_ini != 0) {
        return TRUE;
    }
    SystemParametersInfoWFn real_fn = g_real_spi_w ? g_real_spi_w : SystemParametersInfoW;
    return real_fn(action, param, pv_param, 0);
}

static BOOL WINAPI autotest_spi_a(UINT action, UINT param, PVOID pv_param, UINT win_ini) {
    if (!is_spi_readonly_action(action) || win_ini != 0) {
        return TRUE;
    }
    SystemParametersInfoAFn real_fn = g_real_spi_a ? g_real_spi_a : SystemParametersInfoA;
    return real_fn(action, param, pv_param, 0);
}

static HRESULT STDMETHODCALLTYPE autotest_d3d9_create_device(
    void *self,
    UINT adapter,
    UINT device_type,
    HWND focus_window,
    DWORD behavior_flags,
    AutotestD3DPresentParams *pp,
    void **returned_device
) {
    D3D9CreateDeviceFn real_fn = g_real_d3d9_create_device;
    if (!real_fn) {
        return E_FAIL;
    }
    if (pp && !pp->Windowed) {
        AutotestD3DPresentParams safe_pp = *pp;
        safe_pp.Windowed = TRUE;
        safe_pp.FullScreen_RefreshRateInHz = 0;
        safe_pp.BackBufferFormat = 0; /* D3DFMT_UNKNOWN: inherit desktop format */
        return real_fn(self, adapter, device_type, focus_window, behavior_flags, &safe_pp, returned_device);
    }
    return real_fn(self, adapter, device_type, focus_window, behavior_flags, pp, returned_device);
}

static void * WINAPI autotest_direct3d_create9(UINT sdk_version) {
    if (!g_real_direct3d_create9) {
        return NULL;
    }
    void *d3d = g_real_direct3d_create9(sdk_version);
    if (d3d) {
        /* IDirect3D9::CreateDevice is vtable slot 16 (3 IUnknown + 13 IDirect3D9 methods). */
        void **vtable = *(void ***)d3d;
        if (vtable && vtable[16] != (void *)&autotest_d3d9_create_device) {
            DWORD old_prot = 0;
            if (VirtualProtect(&vtable[16], sizeof(void *), PAGE_READWRITE, &old_prot)) {
                if (!g_real_d3d9_create_device) {
                    g_real_d3d9_create_device = (D3D9CreateDeviceFn)vtable[16];
                }
                vtable[16] = (void *)&autotest_d3d9_create_device;
                VirtualProtect(&vtable[16], sizeof(void *), old_prot, &old_prot);
            }
        }
    }
    return d3d;
}

static void patch_iat_entry(IMAGE_THUNK_DATA *iat, uintptr_t replacement, uintptr_t *saved) {
    DWORD old_prot = 0;
    if (VirtualProtect(&iat->u1.Function, sizeof(iat->u1.Function), PAGE_READWRITE, &old_prot)) {
        *saved = (uintptr_t)iat->u1.Function;
        iat->u1.Function = replacement;
        VirtualProtect(&iat->u1.Function, sizeof(iat->u1.Function), old_prot, &old_prot);
    }
}

/* Isolate single-instance checks, cursor/mouse state, focus, popups and D3D9 windowed mode. */
static void isolate_single_instance_iat(void) {
    HMODULE exe = GetModuleHandleW(NULL);
    if (!exe) {
        return;
    }
    unsigned char *base = (unsigned char *)exe;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)base;
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) {
        return;
    }
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) {
        return;
    }
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (dir.VirtualAddress == 0) {
        return;
    }
    IMAGE_IMPORT_DESCRIPTOR *desc = (IMAGE_IMPORT_DESCRIPTOR *)(base + dir.VirtualAddress);
    for (; desc->Name != 0; ++desc) {
        const char *dll_name = (const char *)(base + desc->Name);
        int is_k32 = _stricmp(dll_name, "KERNEL32.dll") == 0;
        int is_u32 = _stricmp(dll_name, "USER32.dll") == 0;
        int is_d3d9 = _stricmp(dll_name, "d3d9.dll") == 0;
        if (!is_k32 && !is_u32 && !is_d3d9) {
            continue;
        }
        IMAGE_THUNK_DATA *orig = (IMAGE_THUNK_DATA *)(base + (desc->OriginalFirstThunk ? desc->OriginalFirstThunk : desc->FirstThunk));
        IMAGE_THUNK_DATA *iat = (IMAGE_THUNK_DATA *)(base + desc->FirstThunk);
        for (; orig->u1.AddressOfData != 0; ++orig, ++iat) {
            if (IMAGE_SNAP_BY_ORDINAL(orig->u1.Ordinal)) {
                continue;
            }
            IMAGE_IMPORT_BY_NAME *imp = (IMAGE_IMPORT_BY_NAME *)(base + orig->u1.AddressOfData);
            const char *fn = (const char *)imp->Name;
            uintptr_t saved = 0;
            if (is_k32 && strcmp(fn, "CreateMutexW") == 0 && !g_real_create_mutex_w) {
                patch_iat_entry(iat, (uintptr_t)&autotest_create_mutex_w, &saved);
                g_real_create_mutex_w = (CreateMutexWFn)saved;
            } else if (is_d3d9 && strcmp(fn, "Direct3DCreate9") == 0 && !g_real_direct3d_create9) {
                patch_iat_entry(iat, (uintptr_t)&autotest_direct3d_create9, &saved);
                g_real_direct3d_create9 = (Direct3DCreate9Fn)saved;
            } else if (is_u32) {
                if (strcmp(fn, "FindWindowW") == 0 && !g_real_find_window_w) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_find_window_w, &saved);
                    g_real_find_window_w = (FindWindowWFn)saved;
                } else if (strcmp(fn, "CreateWindowExW") == 0 && !g_real_create_window_ex_w) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_create_window_ex_w, &saved);
                    g_real_create_window_ex_w = (CreateWindowExWFn)saved;
                } else if (strcmp(fn, "CreateWindowExA") == 0 && !g_real_create_window_ex_a) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_create_window_ex_a, &saved);
                    g_real_create_window_ex_a = (CreateWindowExAFn)saved;
                } else if (strcmp(fn, "ShowWindow") == 0 && !g_real_show_window) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_show_window, &saved);
                    g_real_show_window = (ShowWindowFn)saved;
                } else if (strcmp(fn, "SetWindowPos") == 0 && !g_real_set_window_pos) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_window_pos, &saved);
                    g_real_set_window_pos = (SetWindowPosFn)saved;
                } else if (strcmp(fn, "SetForegroundWindow") == 0 && !g_real_set_foreground_window) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_foreground_window, &saved);
                    g_real_set_foreground_window = (SetForegroundWindowFn)saved;
                } else if (strcmp(fn, "BringWindowToTop") == 0 && !g_real_bring_window_to_top) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_bring_window_to_top, &saved);
                    g_real_bring_window_to_top = (BringWindowToTopFn)saved;
                } else if (strcmp(fn, "SetActiveWindow") == 0 && !g_real_set_active_window) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_active_window, &saved);
                    g_real_set_active_window = (SetActiveWindowFn)saved;
                } else if (strcmp(fn, "SwitchToThisWindow") == 0 && !g_real_switch_to_this_window) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_switch_to_this_window, &saved);
                    g_real_switch_to_this_window = (SwitchToThisWindowFn)saved;
                } else if (strcmp(fn, "SetFocus") == 0 && !g_real_set_focus) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_focus, &saved);
                    g_real_set_focus = (SetFocusFn)saved;
                } else if (strcmp(fn, "ClipCursor") == 0 && !g_real_clip_cursor) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_clip_cursor, &saved);
                    g_real_clip_cursor = (ClipCursorFn)saved;
                } else if (strcmp(fn, "GetClipCursor") == 0 && !g_real_get_clip_cursor) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_get_clip_cursor, &saved);
                    g_real_get_clip_cursor = (GetClipCursorFn)saved;
                } else if (strcmp(fn, "SetCursorPos") == 0 && !g_real_set_cursor_pos) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_cursor_pos, &saved);
                    g_real_set_cursor_pos = (SetCursorPosFn)saved;
                } else if (strcmp(fn, "GetCursorPos") == 0 && !g_real_get_cursor_pos) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_get_cursor_pos, &saved);
                    g_real_get_cursor_pos = (GetCursorPosFn)saved;
                } else if (strcmp(fn, "SetCapture") == 0 && !g_real_set_capture) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_capture, &saved);
                    g_real_set_capture = (SetCaptureFn)saved;
                } else if (strcmp(fn, "GetCapture") == 0 && !g_real_get_capture) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_get_capture, &saved);
                    g_real_get_capture = (GetCaptureFn)saved;
                } else if (strcmp(fn, "ReleaseCapture") == 0 && !g_real_release_capture) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_release_capture, &saved);
                    g_real_release_capture = (ReleaseCaptureFn)saved;
                } else if (strcmp(fn, "ShowCursor") == 0 && !g_real_show_cursor) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_show_cursor, &saved);
                    g_real_show_cursor = (ShowCursorFn)saved;
                } else if (strcmp(fn, "SetCursor") == 0 && !g_real_set_cursor) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_set_cursor, &saved);
                    g_real_set_cursor = (SetCursorFn)saved;
                } else if (strcmp(fn, "FlashWindowEx") == 0 && !g_real_flash_window_ex) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_flash_window_ex, &saved);
                    g_real_flash_window_ex = (FlashWindowExFn)saved;
                } else if (strcmp(fn, "MessageBoxW") == 0 && !g_real_message_box_w) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_message_box_w, &saved);
                    g_real_message_box_w = (MessageBoxWFn)saved;
                } else if (strcmp(fn, "MessageBoxA") == 0 && !g_real_message_box_a) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_message_box_a, &saved);
                    g_real_message_box_a = (MessageBoxAFn)saved;
                } else if (strcmp(fn, "SystemParametersInfoW") == 0 && !g_real_spi_w) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_spi_w, &saved);
                    g_real_spi_w = (SystemParametersInfoWFn)saved;
                } else if (strcmp(fn, "SystemParametersInfoA") == 0 && !g_real_spi_a) {
                    patch_iat_entry(iat, (uintptr_t)&autotest_spi_a, &saved);
                    g_real_spi_a = (SystemParametersInfoAFn)saved;
                }
            }
        }
    }
}

static BOOL CALLBACK load_orig_atlas(PINIT_ONCE once, PVOID param, PVOID *ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    g_orig_atlas = load_sibling_dll(L"AtlasWorkers101.orig.dll");
    if (g_orig_atlas) {
        g_try_inflate = (TryInflateAtlasFn)GetProcAddress(g_orig_atlas, "TryInflateAtlas");
    }
    return TRUE;
}

static DWORD WINAPI bootstrap_thread(LPVOID param) {
    (void)param;
    activate_driver_once();
    if (g_quiet_ready_event) {
        SetEvent(g_quiet_ready_event);
    }
    return 0;
}

__declspec(dllexport)
int __cdecl TryInflateAtlas(unsigned char *dest, unsigned long *size, const unsigned char *src, unsigned long n) {
    InitOnceExecuteOnce(&g_orig_once, load_orig_atlas, NULL, NULL);
    if (g_try_inflate) {
        return g_try_inflate(dest, size, src, n);
    }
    return -1;
}

BOOL WINAPI DllMain(HINSTANCE inst, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        g_self_module = (HMODULE)inst;
        g_main_tid = GetCurrentThreadId();
        DisableThreadLibraryCalls((HMODULE)inst);
        if (autotest_gates_ready()) {
            g_quiet_ready_event = CreateEventW(NULL, TRUE, FALSE, NULL);
            isolate_single_instance_iat();
            HANDLE t = CreateThread(NULL, 0, bootstrap_thread, NULL, 0, NULL);
            if (t) {
                CloseHandle(t);
            } else if (g_quiet_ready_event) {
                SetEvent(g_quiet_ready_event);
            }
        }
    }
    return TRUE;
}
#elif defined(HOST_MODE_DPSMETER)
static HMODULE g_orig_dps = NULL;
typedef BOOL (__cdecl *PluginInitFn)(void);
typedef void (__cdecl *DpsFeedFn)(const void *);
typedef void (__cdecl *DpsToggleFn)(void);
static PluginInitFn g_orig_init = NULL;
static DpsFeedFn g_orig_feed = NULL;
static DpsToggleFn g_orig_toggle = NULL;

static void ensure_orig_dps(void) {
    if (g_orig_dps) {
        return;
    }
    g_orig_dps = load_sibling_dll(L"DpsMeter.orig.dll");
    if (g_orig_dps) {
        g_orig_init = (PluginInitFn)GetProcAddress(g_orig_dps, "ClientPatchPluginInit");
        g_orig_feed = (DpsFeedFn)GetProcAddress(g_orig_dps, "S5A3DpsFeed");
        g_orig_toggle = (DpsToggleFn)GetProcAddress(g_orig_dps, "S5A3DpsToggle");
    }
}

__declspec(dllexport)
BOOL __cdecl ClientPatchPluginInit(void) {
    g_main_tid = GetCurrentThreadId();
    ensure_orig_dps();
    BOOL ok = g_orig_init ? g_orig_init() : TRUE;
    activate_driver_once();
    return ok;
}

__declspec(dllexport)
void __cdecl S5A3DpsFeed(const void *frame) {
    if (g_orig_feed) {
        g_orig_feed(frame);
    }
}

__declspec(dllexport)
void __cdecl S5A3DpsToggle(void) {
    if (g_orig_toggle) {
        g_orig_toggle();
    }
}

BOOL WINAPI DllMain(HINSTANCE inst, DWORD reason, LPVOID reserved) {
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        g_self_module = (HMODULE)inst;
        DisableThreadLibraryCalls((HMODULE)inst);
    }
    return TRUE;
}
#else
#error "Define either HOST_MODE_ATLAS or HOST_MODE_DPSMETER"
#endif
