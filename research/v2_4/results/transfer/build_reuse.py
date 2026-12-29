"""Extend a disposable count-only witness with direct lexer path counts."""

from shared import LOCAL
from merge.build_census import build, instrument, edit, after


def extend(src):
    instrument(src)
    f = src / "genson_rs/interned.rs"
    fields = [
        "key_visits",
        "key_hits",
        "object_visits",
        "object_hits",
        "lookup_hits",
        "new_members",
    ]
    after(f, "last_keys: Vec<KeyId>,", "\n".join(f"    {k}: usize," for k in fields))
    after(
        f, "last_keys: Vec::new(),", "\n".join(f"            {k}: 0," for k in fields)
    )
    edit(
        f,
        '"rows":n, "keys":self.keys.len(),',
        '"rows":n, "keys":self.keys.len(),'
        + "".join(f'"{k}":self.{k},' for k in fields),
    )
    after(
        f,
        "fn row_key(&mut self, key: &str) -> KeyId {",
        "        self.key_visits += 1;",
    )
    after(
        f,
        "if *self.keys[last as usize] == *key {",
        "                self.key_hits += 1;",
    )
    after(
        f,
        "fn row_object(&mut self, first: usize) -> StateId {",
        "        self.object_visits += 1;",
    )
    after(
        f,
        "if *self.objs[obj as usize].props == self.members[first..] {",
        "                self.object_hits += 1;",
    )
    after(
        f,
        "if let Some(&state) = self.row_objects.get(&self.members[first..]) {",
        "            self.lookup_hits += 1;",
    )
    edit(
        f,
        "self.objs.push(obj.clone());",
        "self.new_members += obj.props.len(); self.objs.push(obj.clone());",
        n=2,
    )


if __name__ == "__main__":
    build(extend, LOCAL.name)
