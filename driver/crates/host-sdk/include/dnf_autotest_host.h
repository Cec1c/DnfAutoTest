#ifndef DNF_AUTOTEST_HOST_H
#define DNF_AUTOTEST_HOST_H
#include <stdint.h>

#if defined(_WIN32)
#define DNF_CALL __cdecl
#else
#define DNF_CALL
#endif
#ifdef __cplusplus
extern "C" {
#endif

#define TEST_HOST_EXPLICIT_OPT_IN 1u
typedef struct DnfAutotestHostVersion {
    uint32_t magic, size, host_api, component;
    uint32_t config, minimum_config, native_api, flags;
} DnfAutotestHostVersion;
typedef char DnfHostSizeCheck[sizeof(DnfAutotestHostVersion) == 32 ? 1 : -1];
#define DNF_HOST_VERSION_INIT {0x31565053u, 32u, 0x10000u, 0x10000u, \
                               0u, 0u, 0u, TEST_HOST_EXPLICIT_OPT_IN}

#if defined(_WIN32) && defined(DNF_AUTOTEST_HOST)
__declspec(dllexport)
#endif
extern const DnfAutotestHostVersion ClientPatchPluginHostVersion;
/* Both functions return 1 on success. Shutdown joins all serving threads. */
int DNF_CALL DnfAutotestDriverInit(const DnfAutotestHostVersion *version);
int DNF_CALL DnfAutotestDriverShutdown(void);
#ifdef __cplusplus
}
#endif
#endif
