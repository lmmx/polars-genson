import json
import random

r = random.Random(917428)
keys = [
    "",
    "a",
    "A",
    "~",
    "~!",
    "a_",
    "a_1",
    "a_2",
    "a_1_1",
    "a-1",
    "a-2",
    "a?1",
    "a.1",
    "a__1",
    "a__2",
    "a%1",
    "a%2",
    "a_",
    "type",
    "items",
    "required",
    "properties",
    "additionalProperties",
    "enum",
    "description",
    "x",
    "0",
    "1",
    "23A",
    "_0",
    "é",
    "字段",
    "Ａ",
    "12",
    "_12",
    "🤦",
    "a\x00",
    "#",
    "$schema",
    "#x",
    "f[]",
    "names",
    "\\",
    "a\\",
    'a"',
    "a/b",
    "f__int",
    "f__float",
    "f__string",
    "document",
    "document_1",
    "document_types",
    "a_values",
    "f_values",
]


def ty(t, allow=True):
    if allow and t != "null" and r.random() < 0.38:
        return ["null", t][:: r.choice([-1, 1])]
    return t


def rec(d, root=False):
    names = r.sample(keys, r.randrange(1 if root else 0, 6 if root else 3))
    if root and r.randrange(13) == 2:
        names = r.sample(keys, 17)
    props = {k: child(d) for k in names}
    out = {"type": ty("object", not root)}
    if names or r.randrange(2):
        out["properties"] = props
    if r.randrange(3):
        out["required"] = r.sample(names, r.randrange(len(names) + 1))
        if root and len(names) > 10:
            out["required"] = names[:15]
    if root and r.randrange(3) == 0:
        out["$schema"] = "http://json-schema.org/schema#"
    return out


def child(d):
    if not d or r.random() < 0.52:
        return {
            "type": ty(r.choice(["boolean", "number", "integer", "string", "null"]))
        }
    n = r.randrange(9)
    if n < 3:
        return {"type": ty("array"), "items": child(d - 1)}
    if n < 5:
        return {"type": ty("object"), "additionalProperties": child(d - 1)}
    if n < 8:
        return rec(d - 1)
    return {"type": "array", "items": {}}


def emit(hits, schema):
    print(json.dumps([hits, schema], ensure_ascii=False, separators=(",", ":")))


def root(field):
    return {"type": "object", "properties": {"a": field}}


def nest(d):
    v = {"type": "integer"}
    for _ in range(d):
        v = {"type": ["array", "null"], "items": v}
    return v


for i in range(3000):
    emit(True, rec(r.randrange(1, 6), True))

emit(True, root(nest(14)))
emit(
    True,
    {
        "type": "object",
        "properties": {
            "a": {"type": "object", "properties": {"k": {"type": "integer"}}},
            "b": {"type": "object", "properties": {"k": {"type": "integer"}}},
        },
    },
)
for schema in [
    {},
    {"type": "object"},
    {"type": "object", "properties": {}},
    {"type": "array", "items": {}},
    {"type": "object", "additionalProperties": {"type": "integer"}},
    {"type": ["null", "object"], "properties": {"f": {"type": "string"}}},
    root({"type": ["integer", "string"]}),
    root({"type": ["null", "null"]}),
    root({"type": ["null", "array"], "items": {}}),
    root({"type": "array", "items": [{"type": "string"}]}),
    root(
        {
            "type": "object",
            "properties": {},
            "additionalProperties": {"type": "integer"},
        }
    ),
    root({"type": "string", "description": "x"}),
    root(True),
    root({"anyOf": [{"type": "null"}, {"type": "object"}]}),
    root(nest(15)),
    root({"type": "object", "properties": {"#/$defs/x": {"type": "integer"}}}),
    root({"type": "object", "properties": {"#/definitions/y": {"type": "integer"}}}),
    {
        "type": "object",
        "properties": {
            **{str(i): {"type": "integer"} for i in range(1000)},
            "last": {"type": "string", "format": "uuid"},
        },
    },
]:
    emit(False, schema)
