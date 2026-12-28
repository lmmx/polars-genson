// Callgrind resets costs at every dump. Labels come from the recorder's
// fixed stage table. No demangling, threshold or inclusive cost arithmetic.
#include <valgrind/callgrind.h>
#include <string.h>
void cfar_boundary(const char *stage, size_t len) {
    if (!len) {
        CALLGRIND_TOGGLE_COLLECT;
        return;
    }
    char label[48] = "cfar.";
    if (len >= sizeof(label) - 5) __builtin_trap();
    memcpy(label + 5, stage, len);
    CALLGRIND_DUMP_STATS_AT(label);
}
