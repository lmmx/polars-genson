"""Exact comparison pairs. Keep historical and refreshed measurements separate."""
import os

PAIRS = {
    "43610e93": ("43610e9329c902dcc310bcc578c5e960a3cf8623", "28400ee2314474b82be7bc607ce72c06212f94ac"),
    "b07d875a": ("b07d875aee9b0842447b80aa8f43aae10f0b5da8", "f82d65e053e94ffee76d51880a5404d132c8f967"),
}
S1 = os.environ.get("DIRECTSLOT_BASE", "43610e93")
S1_FULL, HELD_FULL = PAIRS[S1]
