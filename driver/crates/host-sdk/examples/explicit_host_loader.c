/* Compile-only example for a first-party test executable. The owner supplies
   the verified, linked test component and the lifetime of its control pipe. */
#define DNF_AUTOTEST_HOST 1
#include "dnf_autotest_host.h"
#ifdef _WIN32
__declspec(dllexport)
#endif
const DnfAutotestHostVersion ClientPatchPluginHostVersion = DNF_HOST_VERSION_INIT;

int run_authorized_fixture(int (*check_gates)(void), int (*wait_for_eof)(void)) {
    if (!check_gates || !wait_for_eof || !check_gates()) return 0;
    if (!DnfAutotestDriverInit(&ClientPatchPluginHostVersion)) return 0;
    int clean_eof = wait_for_eof();
    return DnfAutotestDriverShutdown() && clean_eof;
}
