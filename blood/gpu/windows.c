/* What `native_library.blood` asks of <dlfcn.h> and of POSIX, by Windows' own calls. */
#include <stdlib.h>
#include <windows.h>

void *dlopen(const char *path, int flags) {
    wchar_t wide[1024];
    (void)flags;
    if (!MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, wide, 1024)) return NULL;
    return (void *)LoadLibraryW(wide);
}

void *dlsym(void *library, const char *symbol) {
    return (void *)(UINT_PTR)GetProcAddress((HMODULE)library, symbol);
}

int setenv(const char *name, const char *value, int overwrite) {
    if (!overwrite && getenv(name)) return 0;
    return _putenv_s(name, value) ? -1 : 0;
}
