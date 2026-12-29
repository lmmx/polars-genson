"""Count repeated dictionary lookups by UTF-8 key length in a disposable build."""

from context_c import WITNESS
from build_reuse import extend
from merge.build_census import build, after, edit


def instrument(src):
    extend(src)
    f = src / "genson_rs/interned.rs"
    after(f, "last_keys: Vec<KeyId>,", "    repeat_by_len: [usize; 32],")
    after(f, "last_keys: Vec::new(),", "            repeat_by_len: [0; 32],")
    edit(
        f,
        '"rows":n, "keys":self.keys.len(),',
        '"rows":n, "repeat":&self.repeat_by_len[..], "keys":self.keys.len(),',
    )
    edit(
        f,
        "        let id = self.key_id(key);",
        """        let previous = self.keys.len();
        let id = self.key_id(key);
        if (id as usize) < previous {
            self.repeat_by_len[key.len().min(31)] += 1;
        }""",
    )


if __name__ == "__main__":
    build(instrument, WITNESS.name)
