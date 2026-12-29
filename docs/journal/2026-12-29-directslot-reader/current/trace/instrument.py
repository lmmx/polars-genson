"""Insert a trace tap in a disposable stock Callgrind source tree on x86-64."""
from pathlib import Path
import sys

src = Path(sys.argv[1]) / "callgrind/main.c"
text = src.read_text()


def after(anchor, body):
    global text
    assert text.count(anchor) == 1
    text = text.replace(anchor, anchor + "\n" + body)


after("exec_state CLG_(current_state);", """
#include "pub_tool_libcfile.h"
static ULong branch_words[8192];
static Int words_used = 0;

static void flush_trace(void)
{
   Int n = words_used * sizeof(ULong);
   if (n > 0) tl_assert(VG_(write)(9, branch_words, n) == n);
   words_used = 0;
}

static void record_branch(Addr pc, Bool miss, Bool indirect, UWord dst)
{
   tl_assert((pc >> 60) == 0);
   if (words_used > 8190) flush_trace();
   ULong word = (ULong)pc | ((ULong)(!!CLG_(current_state).collect) << 63)
                | ((ULong)(!!miss) << 62) | ((ULong)(!!indirect) << 61);
   if (!indirect) word |= (ULong)(!!dst) << 60;
   branch_words[words_used++] = word;
   if (indirect) branch_words[words_used++] = (ULong)dst;
}""")
after("miss = 1 & do_cond_branch_predict(CLG_(bb_base) + ii->instr_offset, taken);",
      "    record_branch(CLG_(bb_base) + ii->instr_offset, miss, False, taken);")
after("miss = 1 & do_ind_branch_predict(CLG_(bb_base) + ii->instr_offset, actual_dst);",
      "    record_branch(CLG_(bb_base) + ii->instr_offset, miss, True, actual_dst);")
after("void CLG_(fini)(Int exitcode)\n{", "  flush_trace();")
src.write_text(text)
