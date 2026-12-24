/* What Windows alone asks of a server that stays up (`windows.blood`). */
#include <windows.h>
#include <mmsystem.h>

/* PROCESSINFOCLASS::ProcessIoPriority and IO_PRIORITY_HINT::IoPriorityNormal. */
#define PROCESS_IO_PRIORITY 33
#define IO_PRIORITY_NORMAL 2

typedef LONG(NTAPI *SetProcess)(HANDLE, int, const ULONG *, ULONG);

/* Normal CPU, memory and I/O priority: a bit for each that was refused. */
unsigned ig_server_claim_normal(void) {
    HANDLE process = GetCurrentProcess();
    MEMORY_PRIORITY_INFORMATION memory = {MEMORY_PRIORITY_NORMAL};
    ULONG io = IO_PRIORITY_NORMAL;
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    SetProcess set = ntdll ? (SetProcess)(void *)GetProcAddress(ntdll, "NtSetInformationProcess") : NULL;
    unsigned refused = 0;
    if (!SetPriorityClass(process, NORMAL_PRIORITY_CLASS)) refused |= 1;
    if (!SetProcessInformation(process, ProcessMemoryPriority, &memory, sizeof memory)) refused |= 2;
    if (!set || set(process, PROCESS_IO_PRIORITY, &io, sizeof io) < 0) refused |= 4;
    return refused;
}

/* The system timer at 1 ms, honoured although the process's one window is never shown: from Windows 11 on a process
 * whose windows are all hidden may be held to the default period otherwise. A Windows older than that setting refuses
 * it and keeps the timer anyway. Whether the timer was raised. */
int ig_server_raise_timer(void) {
    PROCESS_POWER_THROTTLING_STATE always = {
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, 0,
    };
    SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &always, sizeof always);
    return timeBeginPeriod(1) == TIMERR_NOERROR;
}

void ig_server_rest_timer(void) { timeEndPeriod(1); }

/* 1 a close request, 2 the Windows session ending. */
static volatile LONG asked;

static LRESULT CALLBACK procedure(HWND window, UINT message, WPARAM wide, LPARAM data) {
    switch (message) {
    case WM_CLOSE: /* The server stops by itself, so the window stays until it does. */
        InterlockedExchange(&asked, 1);
        return 0;
    case WM_QUERYENDSESSION:
        return 1;
    case WM_ENDSESSION: /* The session ends once this returns, so it never does: the process ends when it has saved. */
        if (!wide) return 0;
        InterlockedExchange(&asked, 2);
        for (;;) Sleep(INFINITE);
    default:
        return DefWindowProcW(window, message, wide, data);
    }
}

static DWORD WINAPI pump(void *created) {
    HINSTANCE instance = GetModuleHandleW(NULL);
    WNDCLASSW class = {0};
    MSG message;
    HWND window;
    class.lpfnWndProc = procedure;
    class.hInstance = instance;
    class.lpszClassName = L"integra-server";
    if (!RegisterClassW(&class)) return 1;
    /* A top-level window, never shown: `taskkill` closes a process by its top-level windows. */
    window = CreateWindowExW(0, class.lpszClassName, class.lpszClassName, 0, 0, 0, 0, 0, NULL, NULL, instance, NULL);
    if (!window) return 1;
    SetEvent((HANDLE)created);
    while (GetMessageW(&message, NULL, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    return 0;
}

/* The process's hidden window, on a thread of its own for as long as the process lives. Whether it is there. */
int ig_server_open_window(void) {
    static HANDLE thread;
    HANDLE either[2], created;
    int up;
    if (thread) return 1;
    created = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!created) return 0;
    thread = CreateThread(NULL, 0, pump, created, 0, NULL);
    either[0] = created;
    either[1] = thread;
    up = thread && WaitForMultipleObjects(2, either, FALSE, INFINITE) == WAIT_OBJECT_0;
    CloseHandle(created);
    if (thread && !up) {
        CloseHandle(thread);
        thread = NULL;
    }
    return up;
}

unsigned ig_server_window_asked(void) { return (unsigned)InterlockedExchange(&asked, 0); }
