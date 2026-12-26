use genson_core::genson_rs::{build_single_json_object_schema, SchemaBuilder};
use genson_core::{infer_json_schema_from_strings, SchemaInferenceConfig};
use serde_json::Value;
use std::hash::Hasher;
use xxhash_rust::xxh64::Xxh64;

/// Numeric kind tracked by `NumberStrategy` (`scalar.rs:125-178`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NumKind {
    Int,
    Float,
}

impl NumKind {
    pub fn join(self, other: NumKind) -> NumKind {
        match (self, other) {
            (NumKind::Int, NumKind::Int) => NumKind::Int,
            _ => NumKind::Float,
        }
    }

    pub fn to_type_atom(self) -> &'static str {
        match self {
            NumKind::Int => "integer",
            NumKind::Float => "number",
        }
    }
}

pub fn opt_num_join(a: Option<NumKind>, b: Option<NumKind>) -> Option<NumKind> {
    match (a, b) {
        (None, y) => y,
        (x, None) => x,
        (Some(x), Some(y)) => Some(x.join(y)),
    }
}

/// Compound strategy identity used for order-sensitive `anyOf` emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompoundTag {
    Obj,
    Arr,
}

/// Type atoms in `genson-core/src/schema.rs:135-157`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeAtom {
    Null,
    Map,
    Array,
    Object,
    Boolean,
    Integer,
    Number,
    String,
}

impl TypeAtom {
    pub fn name(self) -> &'static str {
        match self {
            TypeAtom::Null => "null",
            TypeAtom::Map => "map",
            TypeAtom::Array => "array",
            TypeAtom::Object => "object",
            TypeAtom::Boolean => "boolean",
            TypeAtom::Integer => "integer",
            TypeAtom::Number => "number",
            TypeAtom::String => "string",
        }
    }

    pub fn of_name(s: &str) -> Option<TypeAtom> {
        match s {
            "null" => Some(TypeAtom::Null),
            "map" => Some(TypeAtom::Map),
            "array" => Some(TypeAtom::Array),
            "object" => Some(TypeAtom::Object),
            "boolean" => Some(TypeAtom::Boolean),
            "integer" => Some(TypeAtom::Integer),
            "number" => Some(TypeAtom::Number),
            "string" => Some(TypeAtom::String),
            _ => None,
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            TypeAtom::Null => 0,
            TypeAtom::Map => 1,
            TypeAtom::Array => 2,
            TypeAtom::Object => 3,
            TypeAtom::Boolean => 10,
            TypeAtom::Integer => 11,
            TypeAtom::Number => 12,
            TypeAtom::String => 14,
        }
    }

    pub fn is_scalar(self) -> bool {
        matches!(
            self,
            TypeAtom::Boolean | TypeAtom::Integer | TypeAtom::Number | TypeAtom::String
        )
    }
}

/// First-seen deduplicated union forming a left-regular band with identity `[]`.
pub fn merge_keys<T: Clone + PartialEq>(a: &[T], b: &[T]) -> Vec<T> {
    let mut out = a.to_vec();
    for x in b {
        if !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

/// Canonical strictly sorted string list (matches Lean `sortStrings` using Unicode scalar order).
pub fn sort_strings_dedup(xs: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = xs.into_iter().collect();
    v.sort();
    v.dedup();
    v
}

/// Bounded semilattice intersection of sorted string lists.
pub fn req_inter(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().filter(|x| b.contains(x)).cloned().collect()
}

/// JSON value preserving document key order and duplicate keys (matching `simd_json::tape::Value`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JVal {
    Null,
    Bool(bool),
    Int(i128),
    Float(String),
    Str(String),
    Arr(Vec<JVal>),
    Obj(Vec<(String, JVal)>),
}

impl JVal {
    pub fn to_json(&self) -> String {
        match self {
            JVal::Null => "null".to_string(),
            JVal::Bool(true) => "true".to_string(),
            JVal::Bool(false) => "false".to_string(),
            JVal::Int(n) => n.to_string(),
            JVal::Float(r) => r.clone(),
            JVal::Str(s) => json_quote_lean(s),
            JVal::Arr(items) => {
                let parts: Vec<String> = items.iter().map(JVal::to_json).collect();
                format!("[{}]", parts.join(","))
            }
            JVal::Obj(fields) => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|(k, v)| format!("{}:{}", json_quote_lean(k), v.to_json()))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
    }

    pub fn has_key_in_obj(fields: &[(String, JVal)], k: &str) -> bool {
        fields.iter().any(|(fk, _)| fk == k)
    }

    pub fn lookup_first<'a>(fields: &'a [(String, JVal)], k: &str) -> Option<&'a JVal> {
        fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v)
    }
}

/// Matches Lean `jsonQuote` for deterministic vector serialization.
pub fn json_quote_lean(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Recursive-descent RFC-8259 JSON parser preserving exact document key order and duplicate keys.
/// - Delegates string unescaping to `serde_json::from_str::<String>`.
/// - Matches `simd-json` with `big-int-as-float`: integer token without `.`/`e`/`E` parseable as
///   `i64` or `u64` becomes `JVal::Int`, otherwise `JVal::Float`.
pub fn parse_jval(input: &str) -> Result<JVal, String> {
    let mut p = JsonParser {
        bytes: input.as_bytes(),
        src: input,
        pos: 0,
    };
    p.skip_ws();
    let v = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(format!("trailing bytes at offset {}", p.pos));
    }
    Ok(v)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    src: &'a str,
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JVal, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'n') => self.parse_lit("null", JVal::Null),
            Some(b't') => self.parse_lit("true", JVal::Bool(true)),
            Some(b'f') => self.parse_lit("false", JVal::Bool(false)),
            Some(b'"') => Ok(JVal::Str(self.parse_string()?)),
            Some(b'[') => self.parse_array(),
            Some(b'{') => self.parse_object(),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(b) => Err(format!("unexpected byte 0x{:02x} at offset {}", b, self.pos)),
            None => Err("unexpected EOF".to_string()),
        }
    }

    fn parse_lit(&mut self, lit: &str, val: JVal) -> Result<JVal, String> {
        if self.src[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("expected '{}' at offset {}", lit, self.pos))
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at offset {}", self.pos));
        }
        self.pos += 1;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    self.pos += 2;
                    if self.pos > self.bytes.len() {
                        return Err("unterminated escape".to_string());
                    }
                }
                b'"' => {
                    self.pos += 1;
                    let slice = &self.src[start..self.pos];
                    return serde_json::from_str::<String>(slice)
                        .map_err(|e| format!("invalid JSON string at {}: {}", start, e));
                }
                _ => self.pos += 1,
            }
        }
        Err(format!("unterminated string starting at {}", start))
    }

    fn parse_number(&mut self) -> Result<JVal, String> {
        let start = self.pos;
        let mut is_float = false;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        if self.peek() == Some(b'0') {
            self.pos += 1;
        } else {
            let dstart = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == dstart {
                return Err(format!("invalid number at offset {}", start));
            }
        }
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            let fstart = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == fstart {
                return Err(format!("invalid fraction in number at offset {}", start));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let estart = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == estart {
                return Err(format!("invalid exponent in number at offset {}", start));
            }
        }
        let raw = &self.src[start..self.pos];
        if !is_float {
            if let Ok(n) = raw.parse::<i64>() {
                return Ok(JVal::Int(n as i128));
            }
            if let Ok(n) = raw.parse::<u64>() {
                return Ok(JVal::Int(n as i128));
            }
        }
        Ok(JVal::Float(raw.to_string()))
    }

    fn parse_array(&mut self) -> Result<JVal, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JVal::Arr(items));
        }
        loop {
            let v = self.parse_value()?;
            items.push(v);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JVal::Arr(items));
                }
                _ => return Err(format!("expected ',' or ']' at offset {}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JVal, String> {
        self.pos += 1; // '{'
        let mut fields = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JVal::Obj(fields));
        }
        loop {
            self.skip_ws();
            let k = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at offset {}", self.pos));
            }
            self.pos += 1;
            let v = self.parse_value()?;
            fields.push((k, v));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JVal::Obj(fields));
                }
                _ => return Err(format!("expected ',' or '}}' at offset {}", self.pos)),
            }
        }
    }
}

/// Faithful JSON Schema AST preserving keyword order, union order, and requiredness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JSchema {
    Empty,
    TypeOnly(Vec<TypeAtom>),
    Array {
        nullable: bool,
        items: Option<Box<JSchema>>,
        kw_order: Vec<String>,
    },
    Record {
        nullable: bool,
        props: Option<Vec<(String, JSchema)>>,
        required: Option<Vec<String>>,
        kw_order: Vec<String>,
    },
    Map {
        nullable: bool,
        values: Box<JSchema>,
        kw_order: Vec<String>,
    },
    MultiType {
        types: Vec<TypeAtom>,
        props: Option<Vec<(String, JSchema)>>,
        required: Option<Vec<String>>,
        items: Option<Box<JSchema>>,
        additional_props: Option<Box<JSchema>>,
        kw_order: Vec<String>,
    },
    AnyOf(Vec<JSchema>),
}

pub fn default_record_kw_order(has_props: bool, has_req: bool) -> Vec<String> {
    let mut kw = vec!["type".to_string()];
    if has_props {
        kw.push("properties".to_string());
    }
    if has_req {
        kw.push("required".to_string());
    }
    kw
}

pub fn default_map_kw_order() -> Vec<String> {
    vec!["type".to_string(), "additionalProperties".to_string()]
}

pub fn default_array_kw_order(has_items: bool) -> Vec<String> {
    let mut kw = vec!["type".to_string()];
    if has_items {
        kw.push("items".to_string());
    }
    kw
}

fn render_type_field(types: &[TypeAtom]) -> String {
    if types.len() == 1 {
        json_quote_lean(types[0].name())
    } else {
        let parts: Vec<String> = types.iter().map(|t| json_quote_lean(t.name())).collect();
        format!("[{}]", parts.join(","))
    }
}

fn render_str_array(xs: &[String]) -> String {
    let parts: Vec<String> = xs.iter().map(|s| json_quote_lean(s)).collect();
    format!("[{}]", parts.join(","))
}

fn render_obj_fields(kw_order: &[String], kvs: Vec<(&str, String)>) -> String {
    let mut parts = Vec::new();
    for k in kw_order {
        if let Some((pk, pv)) = kvs.iter().find(|(pk, _)| *pk == k.as_str()) {
            parts.push(format!("{}:{}", json_quote_lean(pk), pv));
        }
    }
    for (pk, pv) in &kvs {
        if !kw_order.iter().any(|k| k == pk) {
            parts.push(format!("{}:{}", json_quote_lean(pk), pv));
        }
    }
    format!("{{{}}}", parts.join(","))
}

impl JSchema {
    pub fn to_json_string(&self) -> String {
        match self {
            JSchema::Empty => "{}".to_string(),
            JSchema::TypeOnly(ts) => format!("{{\"type\":{}}}", render_type_field(ts)),
            JSchema::Array {
                nullable,
                items,
                kw_order,
            } => {
                let t = if *nullable {
                    vec![TypeAtom::Null, TypeAtom::Array]
                } else {
                    vec![TypeAtom::Array]
                };
                let mut kvs = vec![("type", render_type_field(&t))];
                if let Some(it) = items {
                    kvs.push(("items", it.to_json_string()));
                }
                render_obj_fields(kw_order, kvs)
            }
            JSchema::Record {
                nullable,
                props,
                required,
                kw_order,
            } => {
                let t = if *nullable {
                    vec![TypeAtom::Null, TypeAtom::Object]
                } else {
                    vec![TypeAtom::Object]
                };
                let mut kvs = vec![("type", render_type_field(&t))];
                if let Some(ps) = props {
                    let inner: Vec<String> = ps
                        .iter()
                        .map(|(k, v)| format!("{}:{}", json_quote_lean(k), v.to_json_string()))
                        .collect();
                    kvs.push(("properties", format!("{{{}}}", inner.join(","))));
                }
                if let Some(r) = required {
                    kvs.push(("required", render_str_array(r)));
                }
                render_obj_fields(kw_order, kvs)
            }
            JSchema::Map {
                nullable,
                values,
                kw_order,
            } => {
                let t = if *nullable {
                    vec![TypeAtom::Null, TypeAtom::Object]
                } else {
                    vec![TypeAtom::Object]
                };
                let kvs = vec![
                    ("type", render_type_field(&t)),
                    ("additionalProperties", values.to_json_string()),
                ];
                render_obj_fields(kw_order, kvs)
            }
            JSchema::MultiType {
                types,
                props,
                required,
                items,
                additional_props,
                kw_order,
            } => {
                let mut kvs = vec![("type", render_type_field(types))];
                if let Some(ps) = props {
                    let inner: Vec<String> = ps
                        .iter()
                        .map(|(k, v)| format!("{}:{}", json_quote_lean(k), v.to_json_string()))
                        .collect();
                    kvs.push(("properties", format!("{{{}}}", inner.join(","))));
                }
                if let Some(ap) = additional_props {
                    kvs.push(("additionalProperties", ap.to_json_string()));
                }
                if let Some(it) = items {
                    kvs.push(("items", it.to_json_string()));
                }
                if let Some(r) = required {
                    kvs.push(("required", render_str_array(r)));
                }
                render_obj_fields(kw_order, kvs)
            }
            JSchema::AnyOf(bs) => {
                let parts: Vec<String> = bs.iter().map(JSchema::to_json_string).collect();
                format!("{{\"anyOf\":[{}]}}", parts.join(","))
            }
        }
    }

    pub fn node_count(&self) -> usize {
        match self {
            JSchema::Empty | JSchema::TypeOnly(_) => 1,
            JSchema::Array { items, .. } => 1 + items.as_ref().map_or(0, |it| it.node_count()),
            JSchema::Record { props, .. } => {
                1 + props
                    .as_ref()
                    .map_or(0, |ps| ps.iter().map(|(_, v)| v.node_count()).sum())
            }
            JSchema::Map { values, .. } => 1 + values.node_count(),
            JSchema::MultiType {
                props,
                items,
                additional_props,
                ..
            } => {
                1 + props
                    .as_ref()
                    .map_or(0, |ps| ps.iter().map(|(_, v)| v.node_count()).sum::<usize>())
                    + items.as_ref().map_or(0, |it| it.node_count())
                    + additional_props.as_ref().map_or(0, |ap| ap.node_count())
            }
            JSchema::AnyOf(bs) => 1 + bs.iter().map(JSchema::node_count).sum::<usize>(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceKind {
    Map,
    Record,
}

/// Configuration mirroring `Genson.Config` / `genson_core::SchemaInferenceConfig`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub map_threshold: usize,
    pub map_max_required_keys: Option<usize>,
    pub unify_maps: bool,
    pub no_unify: Vec<String>,
    pub force_field_types: Vec<(String, ForceKind)>,
    pub force_parent_field_types: Vec<(String, ForceKind)>,
    pub force_scalar_promotion: Vec<String>,
    pub wrap_scalars: bool,
    pub coerce_strings: bool,
    pub wrap_root: Option<String>,
    pub no_root_map: bool,
    pub schema_uri_auto: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            map_threshold: 20,
            map_max_required_keys: None,
            unify_maps: false,
            no_unify: Vec::new(),
            force_field_types: Vec::new(),
            force_parent_field_types: Vec::new(),
            force_scalar_promotion: Vec::new(),
            wrap_scalars: true,
            coerce_strings: false,
            wrap_root: None,
            no_root_map: true,
            schema_uri_auto: false,
        }
    }
}

impl Config {
    pub fn lookup_force(&self, name: &str) -> Option<ForceKind> {
        self.force_field_types
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| *v)
    }

    pub fn lookup_force_parent(&self, name: &str) -> Option<ForceKind> {
        self.force_parent_field_types
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| *v)
    }

    pub fn is_forced_scalar(&self, name: &str) -> bool {
        self.force_scalar_promotion.iter().any(|k| k == name)
    }

    pub fn is_no_unify(&self, name: &str) -> bool {
        self.no_unify.iter().any(|k| k == name)
    }

    pub fn promoted_scalar_key(field_prefix: &str, scalar_type: &str) -> String {
        format!("{}__{}", field_prefix, scalar_type)
    }

    /// Convert to `genson_core::SchemaInferenceConfig` with `ignore_outer_array: false`
    /// and `schema_uri: None` (matching Layer-1/Layer-2 Lean boundary).
    pub fn to_genson_core(&self) -> SchemaInferenceConfig {
        SchemaInferenceConfig {
            ignore_outer_array: false,
            delimiter: None,
            schema_uri: if self.schema_uri_auto {
                Some("AUTO".to_string())
            } else {
                None
            },
            map_threshold: self.map_threshold,
            map_max_required_keys: self.map_max_required_keys,
            unify_maps: self.unify_maps,
            no_unify: self.no_unify.iter().cloned().collect(),
            force_field_types: self
                .force_field_types
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        match v {
                            ForceKind::Map => "map".to_string(),
                            ForceKind::Record => "record".to_string(),
                        },
                    )
                })
                .collect(),
            force_parent_field_types: self
                .force_parent_field_types
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        match v {
                            ForceKind::Map => "map".to_string(),
                            ForceKind::Record => "record".to_string(),
                        },
                    )
                })
                .collect(),
            force_scalar_promotion: self.force_scalar_promotion.iter().cloned().collect(),
            wrap_scalars: self.wrap_scalars,
            coerce_strings: self.coerce_strings,
            wrap_root: self.wrap_root.clone(),
            no_root_map: self.no_root_map,
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Replacement Sufficient-Statistics Algebra (`Genson.Algebra.Summary`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub seen_null: bool,
    pub seen_bool: bool,
    pub seen_num: Option<NumKind>,
    pub seen_str: bool,
    pub arr: Option<Box<Summary>>,
    pub obj: Option<(Vec<(String, Summary)>, Vec<String>)>,
    pub compound_order: Vec<CompoundTag>,
}

fn prop_insert_or_merge(props: &mut Vec<(String, Summary)>, k: String, v: Summary) {
    if let Some((_, existing)) = props.iter_mut().find(|(ek, _)| *ek == k) {
        *existing = Summary::combine(existing, &v);
    } else {
        props.push((k, v));
    }
}

fn prop_merge(p1: &[(String, Summary)], p2: &[(String, Summary)]) -> Vec<(String, Summary)> {
    let mut out = p1.to_vec();
    for (k, v) in p2 {
        prop_insert_or_merge(&mut out, k.clone(), v.clone());
    }
    out
}

fn bare_type_list(
    n: bool,
    b: bool,
    num: Option<NumKind>,
    st: bool,
    bare_obj: bool,
) -> Vec<TypeAtom> {
    let mut out = Vec::new();
    if b {
        out.push(TypeAtom::Boolean);
    }
    if num == Some(NumKind::Int) {
        out.push(TypeAtom::Integer);
    }
    if n {
        out.push(TypeAtom::Null);
    }
    if num == Some(NumKind::Float) {
        out.push(TypeAtom::Number);
    }
    if bare_obj {
        out.push(TypeAtom::Object);
    }
    if st {
        out.push(TypeAtom::String);
    }
    out
}

fn assemble_base_schema(non_bare: Vec<JSchema>, bare: Vec<TypeAtom>) -> JSchema {
    match bare.len() {
        0 => match non_bare.len() {
            0 => JSchema::Empty,
            1 => non_bare.into_iter().next().unwrap(),
            _ => JSchema::AnyOf(non_bare),
        },
        _ => {
            let bt_schema = JSchema::TypeOnly(bare);
            if non_bare.is_empty() {
                bt_schema
            } else {
                let mut bs = non_bare;
                bs.push(bt_schema);
                JSchema::AnyOf(bs)
            }
        }
    }
}

impl Summary {
    pub fn empty() -> Self {
        Self {
            seen_null: false,
            seen_bool: false,
            seen_num: None,
            seen_str: false,
            arr: None,
            obj: None,
            compound_order: Vec::new(),
        }
    }

    pub fn of_val(v: &JVal) -> Self {
        match v {
            JVal::Null => Self {
                seen_null: true,
                ..Self::empty()
            },
            JVal::Bool(_) => Self {
                seen_bool: true,
                ..Self::empty()
            },
            JVal::Int(_) => Self {
                seen_num: Some(NumKind::Int),
                ..Self::empty()
            },
            JVal::Float(_) => Self {
                seen_num: Some(NumKind::Float),
                ..Self::empty()
            },
            JVal::Str(_) => Self {
                seen_str: true,
                ..Self::empty()
            },
            JVal::Arr(items) => {
                let mut acc = Self::empty();
                for it in items {
                    acc = Self::combine(&acc, &Self::of_val(it));
                }
                Self {
                    arr: Some(Box::new(acc)),
                    compound_order: vec![CompoundTag::Arr],
                    ..Self::empty()
                }
            }
            JVal::Obj(fields) => {
                let mut props = Vec::new();
                let mut keys = Vec::with_capacity(fields.len());
                for (k, val) in fields {
                    keys.push(k.clone());
                    prop_insert_or_merge(&mut props, k.clone(), Self::of_val(val));
                }
                let req = sort_strings_dedup(keys);
                Self {
                    obj: Some((props, req)),
                    compound_order: vec![CompoundTag::Obj],
                    ..Self::empty()
                }
            }
        }
    }

    pub fn combine(a: &Summary, b: &Summary) -> Summary {
        let arr = match (&a.arr, &b.arr) {
            (None, x) | (x, None) => x.clone(),
            (Some(ia), Some(ib)) => Some(Box::new(Summary::combine(ia, ib))),
        };
        let obj = match (&a.obj, &b.obj) {
            (None, x) | (x, None) => x.clone(),
            (Some((p1, r1)), Some((p2, r2))) => Some((prop_merge(p1, p2), req_inter(r1, r2))),
        };
        Summary {
            seen_null: a.seen_null || b.seen_null,
            seen_bool: a.seen_bool || b.seen_bool,
            seen_num: opt_num_join(a.seen_num, b.seen_num),
            seen_str: a.seen_str || b.seen_str,
            arr,
            obj,
            compound_order: merge_keys(&a.compound_order, &b.compound_order),
        }
    }

    pub fn fold(docs: &[JVal]) -> Summary {
        let mut acc = Summary::empty();
        for d in docs {
            acc = Summary::combine(&acc, &Summary::of_val(d));
        }
        acc
    }

    pub fn to_base_schema(&self) -> JSchema {
        let arr_sch = self.arr.as_ref().map(|it| it.to_base_schema());
        let (bare_obj, obj_sch) = match &self.obj {
            None => (false, None),
            Some((ps, _)) if ps.is_empty() => (true, None),
            Some((ps, req)) => {
                let sprops: Vec<(String, JSchema)> =
                    ps.iter().map(|(k, v)| (k.clone(), v.to_base_schema())).collect();
                let r = if req.is_empty() {
                    None
                } else {
                    Some(req.clone())
                };
                let kw = default_record_kw_order(true, r.is_some());
                (
                    false,
                    Some(JSchema::Record {
                        nullable: false,
                        props: Some(sprops),
                        required: r,
                        kw_order: kw,
                    }),
                )
            }
        };
        let mut non_bare = Vec::new();
        for tag in &self.compound_order {
            match tag {
                CompoundTag::Arr => {
                    if let Some(it) = &arr_sch {
                        non_bare.push(JSchema::Array {
                            nullable: false,
                            items: Some(Box::new(it.clone())),
                            kw_order: default_array_kw_order(true),
                        });
                    }
                }
                CompoundTag::Obj => {
                    if let Some(os) = &obj_sch {
                        non_bare.push(os.clone());
                    }
                }
            }
        }
        let bare = bare_type_list(
            self.seen_null,
            self.seen_bool,
            self.seen_num,
            self.seen_str,
            bare_obj,
        );
        assemble_base_schema(non_bare, bare)
    }

    pub fn finalize(&self, cfg: &Config) -> JSchema {
        finalize_shipped(cfg, &self.to_base_schema())
    }

    /// Canonical representative for the `SemEq` commutative idempotent monoid quotient
    /// (`Genson.Algebra.Summary.canonicalize`: `.obj` before `.arr`, properties sorted by `strLt`).
    pub fn canonicalize(&self) -> Summary {
        let arr = self.arr.as_ref().map(|i| Box::new(i.canonicalize()));
        let obj = self.obj.as_ref().map(|(ps, req)| {
            let mut sorted: Vec<(String, Summary)> = Vec::new();
            for (k, v) in ps {
                let cv = v.canonicalize();
                if let Some((_, ex)) = sorted.iter_mut().find(|(ek, _)| ek == k) {
                    *ex = Summary::combine(ex, &cv);
                } else {
                    let pos = sorted.iter().position(|(ek, _)| k < ek).unwrap_or(sorted.len());
                    sorted.insert(pos, (k.clone(), cv));
                }
            }
            (sorted, sort_strings_dedup(req.iter().cloned()))
        });
        let mut compound_order = Vec::new();
        if obj.is_some() {
            compound_order.push(CompoundTag::Obj);
        }
        if arr.is_some() {
            compound_order.push(CompoundTag::Arr);
        }
        Summary {
            seen_null: self.seen_null,
            seen_bool: self.seen_bool,
            seen_num: self.seen_num,
            seen_str: self.seen_str,
            arr,
            obj,
            compound_order,
        }
    }

    pub fn sem_eq(&self, other: &Summary) -> bool {
        self.canonicalize() == other.canonicalize()
    }

    /// Structural Xxh64 hash preserving exact equality (`a == b => a.hash64() == b.hash64()`).
    pub fn hash64(&self) -> u64 {
        let mut h = Xxh64::new(0);
        self.feed_hash(&mut h);
        h.finish()
    }

    fn feed_hash(&self, h: &mut Xxh64) {
        h.write_u8(self.seen_null as u8);
        h.write_u8(self.seen_bool as u8);
        h.write_u8(match self.seen_num {
            None => 0,
            Some(NumKind::Int) => 1,
            Some(NumKind::Float) => 2,
        });
        h.write_u8(self.seen_str as u8);
        match &self.arr {
            None => h.write_u8(0),
            Some(it) => {
                h.write_u8(1);
                it.feed_hash(h);
            }
        }
        match &self.obj {
            None => h.write_u8(0),
            Some((ps, req)) => {
                h.write_u8(1);
                h.write_u64(ps.len() as u64);
                for (k, v) in ps {
                    h.write_u64(k.len() as u64);
                    h.write(k.as_bytes());
                    v.feed_hash(h);
                }
                h.write_u64(req.len() as u64);
                for r in req {
                    h.write_u64(r.len() as u64);
                    h.write(r.as_bytes());
                }
            }
        }
        h.write_u64(self.compound_order.len() as u64);
        for c in &self.compound_order {
            h.write_u8(match c {
                CompoundTag::Obj => 1,
                CompoundTag::Arr => 2,
            });
        }
    }
}

pub fn dedup_first_vals(docs: &[JVal]) -> Vec<JVal> {
    let mut out = Vec::new();
    for d in docs {
        if !out.contains(d) {
            out.push(d.clone());
        }
    }
    out
}

pub fn dedup_first_by_summary(docs: &[JVal]) -> Vec<JVal> {
    let mut seen: std::collections::HashMap<u64, Vec<Summary>> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for d in docs {
        let s = Summary::of_val(d);
        let h = s.hash64();
        let bucket = seen.entry(h).or_default();
        if !bucket.iter().any(|existing| existing == &s) {
            bucket.push(s);
            out.push(d.clone());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Binary reduction trees & Catalan shape enumeration (`Genson.OrderBand.BinTree`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum BinTree<T> {
    Empty,
    Leaf(T),
    Node(Box<BinTree<T>>, Box<BinTree<T>>),
}

impl<T: Clone> BinTree<T> {
    pub fn reduce_summary(&self) -> Summary
    where
        T: AsRef<JVal>,
    {
        match self {
            BinTree::Empty => Summary::empty(),
            BinTree::Leaf(v) => Summary::of_val(v.as_ref()),
            BinTree::Node(l, r) => Summary::combine(&l.reduce_summary(), &r.reduce_summary()),
        }
    }

    pub fn flatten(&self) -> Vec<T> {
        match self {
            BinTree::Empty => Vec::new(),
            BinTree::Leaf(v) => vec![v.clone()],
            BinTree::Node(l, r) => {
                let mut out = l.flatten();
                out.extend(r.flatten());
                out
            }
        }
    }

    pub fn leaf_count(&self) -> usize {
        match self {
            BinTree::Empty => 0,
            BinTree::Leaf(_) => 1,
            BinTree::Node(l, r) => l.leaf_count() + r.leaf_count(),
        }
    }

    pub fn merge_count(&self) -> usize {
        match self {
            BinTree::Empty | BinTree::Leaf(_) => 0,
            BinTree::Node(l, r) => 1 + l.merge_count() + r.merge_count(),
        }
    }
}

impl AsRef<JVal> for JVal {
    fn as_ref(&self) -> &JVal {
        self
    }
}

pub fn left_fold_tree<T: Clone>(xs: &[T]) -> BinTree<T> {
    if xs.is_empty() {
        return BinTree::Empty;
    }
    let mut acc = BinTree::Leaf(xs[0].clone());
    for x in &xs[1..] {
        acc = BinTree::Node(Box::new(acc), Box::new(BinTree::Leaf(x.clone())));
    }
    acc
}

pub fn right_fold_tree<T: Clone>(xs: &[T]) -> BinTree<T> {
    if xs.is_empty() {
        return BinTree::Empty;
    }
    let mut acc = BinTree::Leaf(xs[xs.len() - 1].clone());
    for x in xs[..xs.len() - 1].iter().rev() {
        acc = BinTree::Node(Box::new(BinTree::Leaf(x.clone())), Box::new(acc));
    }
    acc
}

pub fn balanced_tree<T: Clone>(xs: &[T]) -> BinTree<T> {
    match xs.len() {
        0 => BinTree::Empty,
        1 => BinTree::Leaf(xs[0].clone()),
        n => {
            let mid = n / 2;
            BinTree::Node(
                Box::new(balanced_tree(&xs[..mid])),
                Box::new(balanced_tree(&xs[mid..])),
            )
        }
    }
}

pub fn chunked_tree<T: Clone>(xs: &[T], chunk_size: usize) -> BinTree<T> {
    assert!(chunk_size >= 1);
    if xs.is_empty() {
        return BinTree::Empty;
    }
    let chunk_trees: Vec<BinTree<T>> = xs.chunks(chunk_size).map(left_fold_tree).collect();
    let mut acc = chunk_trees[0].clone();
    for t in &chunk_trees[1..] {
        acc = BinTree::Node(Box::new(acc), Box::new(t.clone()));
    }
    acc
}

/// Enumerate all Catalan binary tree shapes over `xs` (`n = 2..=5` => `1, 2, 5, 14` shapes).
pub fn all_catalan_trees<T: Clone>(xs: &[T]) -> Vec<(String, BinTree<T>)> {
    fn rec<T: Clone>(xs: &[T], labels: &[&str]) -> Vec<(String, BinTree<T>)> {
        match xs.len() {
            0 => vec![("()".to_string(), BinTree::Empty)],
            1 => vec![(labels[0].to_string(), BinTree::Leaf(xs[0].clone()))],
            n => {
                let mut out = Vec::new();
                for split in 1..n {
                    let lefts = rec(&xs[..split], &labels[..split]);
                    let rights = rec(&xs[split..], &labels[split..]);
                    for (ls, lt) in &lefts {
                        for (rs, rt) in &rights {
                            out.push((
                                format!("({},{})", ls, rs),
                                BinTree::Node(Box::new(lt.clone()), Box::new(rt.clone())),
                            ));
                        }
                    }
                }
                out
            }
        }
    }
    let label_buf: Vec<String> = (0..xs.len())
        .map(|i| ((b'a' + (i as u8)) as char).to_string())
        .collect();
    let labels: Vec<&str> = label_buf.iter().map(|s| s.as_str()).collect();
    rec(xs, &labels)
}

// ---------------------------------------------------------------------------
// Shipped Layer-1 Twin (`Genson.Reference`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShippedStratKind {
    Obj,
    Arr,
    Null,
    Bool,
    Num,
    Str,
    Typeless,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShippedStrat {
    Obj {
        props: Vec<(String, ShippedNode)>,
        req: Option<Vec<String>>,
        extra_kw: Vec<String>,
    },
    Arr {
        items: ShippedNode,
        extra_kw: Vec<String>,
    },
    Null(Vec<String>),
    Bool(Vec<String>),
    Num(NumKind, Vec<String>),
    Str(Vec<String>),
    Typeless(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShippedNode {
    pub strats: Vec<ShippedStrat>,
}

impl ShippedNode {
    pub fn empty() -> Self {
        Self { strats: Vec::new() }
    }
}

impl ShippedStrat {
    fn kind(&self) -> ShippedStratKind {
        match self {
            ShippedStrat::Obj { .. } => ShippedStratKind::Obj,
            ShippedStrat::Arr { .. } => ShippedStratKind::Arr,
            ShippedStrat::Null(_) => ShippedStratKind::Null,
            ShippedStrat::Bool(_) => ShippedStratKind::Bool,
            ShippedStrat::Num(_, _) => ShippedStratKind::Num,
            ShippedStrat::Str(_) => ShippedStratKind::Str,
            ShippedStrat::Typeless(_) => ShippedStratKind::Typeless,
        }
    }

    fn new_of_same_kind(&self) -> ShippedStrat {
        match self {
            ShippedStrat::Obj { .. } => ShippedStrat::Obj {
                props: Vec::new(),
                req: None,
                extra_kw: Vec::new(),
            },
            ShippedStrat::Arr { .. } => ShippedStrat::Arr {
                items: ShippedNode::empty(),
                extra_kw: Vec::new(),
            },
            ShippedStrat::Null(_) => ShippedStrat::Null(Vec::new()),
            ShippedStrat::Bool(_) => ShippedStrat::Bool(Vec::new()),
            ShippedStrat::Num(_, _) => ShippedStrat::Num(NumKind::Int, Vec::new()),
            ShippedStrat::Str(_) => ShippedStrat::Str(Vec::new()),
            ShippedStrat::Typeless(_) => ShippedStrat::Typeless(Vec::new()),
        }
    }

    fn obj_schema_keys(
        props: &[(String, ShippedNode)],
        req: &Option<Vec<String>>,
        extra_kw: &[String],
    ) -> Vec<String> {
        let has_p = !props.is_empty();
        let has_r = matches!(req, Some(rs) if !rs.is_empty());
        let mut out: Vec<String> = extra_kw
            .iter()
            .filter(|k| k.as_str() != "required" || has_r)
            .cloned()
            .collect();
        if has_p && !extra_kw.iter().any(|k| k == "properties") {
            out.push("properties".to_string());
        }
        if has_r && !extra_kw.iter().any(|k| k == "required") {
            out.push("required".to_string());
        }
        out
    }

    fn bare_type(&self) -> Option<&'static str> {
        match self {
            ShippedStrat::Obj {
                props,
                req,
                extra_kw,
            } => {
                if Self::obj_schema_keys(props, req, extra_kw).is_empty() {
                    Some("object")
                } else {
                    None
                }
            }
            ShippedStrat::Arr { .. } | ShippedStrat::Typeless(_) => None,
            ShippedStrat::Null(kw) if kw.is_empty() => Some("null"),
            ShippedStrat::Bool(kw) if kw.is_empty() => Some("boolean"),
            ShippedStrat::Num(k, kw) if kw.is_empty() => Some(k.to_type_atom()),
            ShippedStrat::Str(kw) if kw.is_empty() => Some("string"),
            _ => None,
        }
    }

    fn to_schema(&self) -> JSchema {
        match self {
            ShippedStrat::Obj {
                props,
                req,
                extra_kw,
            } => {
                let has_p = !props.is_empty();
                let has_r = matches!(req, Some(rs) if !rs.is_empty());
                let ps = if has_p {
                    Some(
                        props
                            .iter()
                            .map(|(k, v)| (k.clone(), shipped_node_to_schema(v)))
                            .collect(),
                    )
                } else {
                    None
                };
                let r = if has_r { req.clone() } else { None };
                let kw = if extra_kw.is_empty() {
                    default_record_kw_order(has_p, has_r)
                } else {
                    let mut kept: Vec<String> = extra_kw
                        .iter()
                        .filter(|k| k.as_str() != "required" || has_r)
                        .cloned()
                        .collect();
                    let has_type = kept.iter().any(|k| k == "type");
                    let has_props_kw = kept.iter().any(|k| k == "properties");
                    let has_req_kw = kept.iter().any(|k| k == "required");
                    if !has_type {
                        kept.push("type".to_string());
                    }
                    if has_p && !has_props_kw {
                        kept.push("properties".to_string());
                    }
                    if has_r && !has_req_kw {
                        kept.push("required".to_string());
                    }
                    kept
                };
                JSchema::Record {
                    nullable: false,
                    props: ps,
                    required: r,
                    kw_order: kw,
                }
            }
            ShippedStrat::Arr { items, extra_kw } => {
                let kw = if extra_kw.is_empty() {
                    default_array_kw_order(true)
                } else {
                    let mut v = extra_kw.clone();
                    v.push("type".to_string());
                    v.push("items".to_string());
                    v
                };
                JSchema::Array {
                    nullable: false,
                    items: Some(Box::new(shipped_node_to_schema(items))),
                    kw_order: kw,
                }
            }
            ShippedStrat::Null(_) => JSchema::TypeOnly(vec![TypeAtom::Null]),
            ShippedStrat::Bool(_) => JSchema::TypeOnly(vec![TypeAtom::Boolean]),
            ShippedStrat::Num(NumKind::Int, _) => JSchema::TypeOnly(vec![TypeAtom::Integer]),
            ShippedStrat::Num(NumKind::Float, _) => JSchema::TypeOnly(vec![TypeAtom::Number]),
            ShippedStrat::Str(_) => JSchema::TypeOnly(vec![TypeAtom::String]),
            ShippedStrat::Typeless(_) => JSchema::Empty,
        }
    }
}

fn schema_order(ss: &[ShippedStrat]) -> Vec<ShippedStrat> {
    let mut non_bare = Vec::new();
    let mut bare = Vec::new();
    for s in ss {
        if s.bare_type().is_some() {
            bare.push(s.clone());
        } else {
            non_bare.push(s.clone());
        }
    }
    bare.sort_by(|a, b| a.bare_type().unwrap_or("").cmp(b.bare_type().unwrap_or("")));
    non_bare.extend(bare);
    non_bare
}

pub fn shipped_node_to_schema(node: &ShippedNode) -> JSchema {
    let mut non_bare = Vec::new();
    let mut bare = Vec::new();
    for s in &node.strats {
        if let Some(atom) = s.bare_type().and_then(TypeAtom::of_name) {
            bare.push(atom);
        } else {
            non_bare.push(s.to_schema());
        }
    }
    bare.sort_by(|a, b| a.name().cmp(b.name()));
    bare.dedup();
    assemble_base_schema(non_bare, bare)
}

fn val_strat_kind(v: &JVal) -> ShippedStratKind {
    match v {
        JVal::Null => ShippedStratKind::Null,
        JVal::Bool(_) => ShippedStratKind::Bool,
        JVal::Int(_) | JVal::Float(_) => ShippedStratKind::Num,
        JVal::Str(_) => ShippedStratKind::Str,
        JVal::Arr(_) => ShippedStratKind::Arr,
        JVal::Obj(_) => ShippedStratKind::Obj,
    }
}

fn new_strat_for_val(v: &JVal) -> ShippedStrat {
    match v {
        JVal::Null => ShippedStrat::Null(Vec::new()),
        JVal::Bool(_) => ShippedStrat::Bool(Vec::new()),
        JVal::Int(_) => ShippedStrat::Num(NumKind::Int, Vec::new()),
        JVal::Float(_) => ShippedStrat::Num(NumKind::Float, Vec::new()),
        JVal::Str(_) => ShippedStrat::Str(Vec::new()),
        JVal::Arr(_) => ShippedStrat::Arr {
            items: ShippedNode::empty(),
            extra_kw: Vec::new(),
        },
        JVal::Obj(_) => ShippedStrat::Obj {
            props: Vec::new(),
            req: None,
            extra_kw: Vec::new(),
        },
    }
}

fn add_val_to_strat(s: &mut ShippedStrat, v: &JVal) {
    match (s, v) {
        (ShippedStrat::Obj { props, req, .. }, JVal::Obj(fs)) => {
            for (k, fv) in fs {
                if let Some((_, node)) = props.iter_mut().find(|(pk, _)| pk == k) {
                    shipped_add_object(node, fv);
                } else {
                    let mut n = ShippedNode::empty();
                    shipped_add_object(&mut n, fv);
                    props.push((k.clone(), n));
                }
            }
            let fkeys = sort_strings_dedup(fs.iter().map(|(k, _)| k.clone()));
            *req = match req {
                None => Some(fkeys),
                Some(r) => Some(req_inter(r, &fkeys)),
            };
        }
        (ShippedStrat::Arr { items, .. }, JVal::Arr(vs)) => {
            for it in vs {
                shipped_add_object(items, it);
            }
        }
        (ShippedStrat::Num(_, _), JVal::Float(_)) => {
            // handled via replacement below if needed
        }
        _ => {}
    }
}

pub fn shipped_add_object(node: &mut ShippedNode, v: &JVal) {
    let vk = val_strat_kind(v);
    if let Some(s) = node.strats.iter_mut().find(|s| s.kind() == vk) {
        if let (ShippedStrat::Num(_, kw), JVal::Float(_)) = (&*s, v) {
            let kw = kw.clone();
            *s = ShippedStrat::Num(NumKind::Float, kw);
        } else {
            add_val_to_strat(s, v);
        }
    } else {
        if matches!(node.strats.last(), Some(ShippedStrat::Typeless(_))) {
            node.strats.pop();
        }
        let mut created = new_strat_for_val(v);
        add_val_to_strat(&mut created, v);
        node.strats.push(created);
    }
}

pub fn shipped_seq_build(docs: &[JVal]) -> ShippedNode {
    let mut node = ShippedNode::empty();
    for d in docs {
        shipped_add_object(&mut node, d);
    }
    node
}

fn absorb_strat(own: &mut ShippedStrat, other: &ShippedStrat) {
    match (own, other) {
        (
            ShippedStrat::Obj {
                props: p1,
                req: r1,
                extra_kw: kw1,
            },
            ShippedStrat::Obj {
                props: p2,
                req: r2,
                extra_kw: kw2,
            },
        ) => {
            let other_keys = ShippedStrat::obj_schema_keys(p2, r2, kw2);
            *kw1 = merge_keys(kw1, &other_keys);
            *r1 = match (&*r1, r2) {
                (_, None) => r1.clone(),
                (None, Some(rs)) => Some(rs.clone()),
                (Some(rs1), Some(rs2)) => Some(req_inter(rs1, rs2)),
            };
            for (k, v2) in p2 {
                if let Some((_, v1)) = p1.iter_mut().find(|(pk, _)| pk == k) {
                    *v1 = shipped_absorb(v1, v2);
                } else {
                    p1.push((k.clone(), shipped_absorb(&ShippedNode::empty(), v2)));
                }
            }
        }
        (
            ShippedStrat::Arr { items: i1, .. },
            ShippedStrat::Arr { items: i2, .. },
        ) => {
            *i1 = shipped_absorb(i1, i2);
        }
        (ShippedStrat::Num(k1, _), ShippedStrat::Num(k2, _)) => {
            *k1 = k1.join(*k2);
        }
        _ => {}
    }
}

fn absorb_strategy(node: &mut ShippedNode, s: &ShippedStrat) {
    if let Some(existing) = node.strats.iter_mut().find(|e| e.kind() == s.kind()) {
        absorb_strat(existing, s);
    } else if matches!(s, ShippedStrat::Typeless(_)) {
        if node.strats.is_empty() {
            node.strats.push(ShippedStrat::Typeless(Vec::new()));
        }
    } else {
        if matches!(node.strats.last(), Some(ShippedStrat::Typeless(_))) {
            node.strats.pop();
        }
        let mut created = s.new_of_same_kind();
        absorb_strat(&mut created, s);
        node.strats.push(created);
    }
}

pub fn shipped_absorb(a: &ShippedNode, b: &ShippedNode) -> ShippedNode {
    let mut out = a.clone();
    if b.strats.is_empty() {
        absorb_strategy(&mut out, &ShippedStrat::Typeless(Vec::new()));
    } else if b.strats.len() == 1 {
        absorb_strategy(&mut out, &b.strats[0]);
    } else {
        for s in schema_order(&b.strats) {
            absorb_strategy(&mut out, &s);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShippedBuilder {
    pub uri_set: bool,
    pub root: ShippedNode,
}

fn strip_empty_req(node: &ShippedNode) -> ShippedNode {
    ShippedNode {
        strats: node
            .strats
            .iter()
            .map(|s| match s {
                ShippedStrat::Obj {
                    props,
                    req,
                    extra_kw,
                } => ShippedStrat::Obj {
                    props: props
                        .iter()
                        .map(|(k, v)| (k.clone(), strip_empty_req(v)))
                        .collect(),
                    req: match req {
                        Some(rs) if rs.is_empty() => None,
                        other => other.clone(),
                    },
                    extra_kw: extra_kw.clone(),
                },
                ShippedStrat::Arr { items, extra_kw } => ShippedStrat::Arr {
                    items: strip_empty_req(items),
                    extra_kw: extra_kw.clone(),
                },
                other => other.clone(),
            })
            .collect(),
    }
}

pub fn shipped_add_builder_auto(a: &ShippedBuilder, b: &ShippedBuilder) -> ShippedBuilder {
    if !a.uri_set {
        ShippedBuilder {
            uri_set: true,
            root: shipped_absorb(&a.root, &b.root),
        }
    } else {
        ShippedBuilder {
            uri_set: true,
            root: shipped_absorb(&a.root, &strip_empty_req(&b.root)),
        }
    }
}

// ---------------------------------------------------------------------------
// Shipped Layer-2 Rewrite & Unification (`Genson.Reference`)
// ---------------------------------------------------------------------------

fn is_null_schema(s: &JSchema) -> bool {
    matches!(s, JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null])
}

fn schema_types(s: &JSchema) -> Vec<TypeAtom> {
    match s {
        JSchema::Empty => vec![],
        JSchema::TypeOnly(ts) => ts.clone(),
        JSchema::Array { nullable, .. } => {
            if *nullable {
                vec![TypeAtom::Null, TypeAtom::Array]
            } else {
                vec![TypeAtom::Array]
            }
        }
        JSchema::Record { nullable, .. } | JSchema::Map { nullable, .. } => {
            if *nullable {
                vec![TypeAtom::Null, TypeAtom::Object]
            } else {
                vec![TypeAtom::Object]
            }
        }
        JSchema::MultiType { types, .. } => types.clone(),
        JSchema::AnyOf(_) => vec![],
    }
}

fn base_type_atom(s: &JSchema) -> Option<TypeAtom> {
    match schema_types(s).as_slice() {
        [t] => Some(*t),
        [TypeAtom::Null, t] | [t, TypeAtom::Null] => Some(*t),
        _ => None,
    }
}

fn is_scalar_schema(s: &JSchema) -> bool {
    base_type_atom(s).is_some_and(TypeAtom::is_scalar)
}

fn is_array_schema(s: &JSchema) -> bool {
    matches!(s, JSchema::Array { .. })
}

fn is_record_schema(s: &JSchema) -> bool {
    matches!(s, JSchema::Record { props: Some(_), .. })
}

fn is_empty_record_schema(s: &JSchema) -> bool {
    match s {
        JSchema::Record { props: None, .. } => true,
        JSchema::Record { props: Some(ps), .. } => ps.is_empty(),
        JSchema::TypeOnly(ts) => ts == &[TypeAtom::Object],
        _ => false,
    }
}

fn non_null_view(s: &JSchema) -> JSchema {
    match s {
        JSchema::TypeOnly(ts) if ts.len() == 2 && ts[0] == TypeAtom::Null => {
            JSchema::TypeOnly(vec![ts[1]])
        }
        JSchema::TypeOnly(ts) if ts.len() == 2 && ts[1] == TypeAtom::Null => {
            JSchema::TypeOnly(vec![ts[0]])
        }
        JSchema::Array {
            nullable: true,
            items,
            kw_order,
        } => JSchema::Array {
            nullable: false,
            items: items.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::Record {
            nullable: true,
            props,
            required,
            kw_order,
        } => JSchema::Record {
            nullable: false,
            props: props.clone(),
            required: required.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::Map {
            nullable: true,
            values,
            kw_order,
        } => JSchema::Map {
            nullable: false,
            values: values.clone(),
            kw_order: kw_order.clone(),
        },
        other => other.clone(),
    }
}

fn make_nullable(s: &JSchema) -> JSchema {
    match s {
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null] => s.clone(),
        JSchema::TypeOnly(ts) if ts.len() == 1 => JSchema::TypeOnly(vec![TypeAtom::Null, ts[0]]),
        JSchema::TypeOnly(ts) => {
            if ts.contains(&TypeAtom::Null) {
                s.clone()
            } else {
                let mut v = vec![TypeAtom::Null];
                v.extend(ts.iter().copied());
                JSchema::TypeOnly(v)
            }
        }
        JSchema::Array {
            items, kw_order, ..
        } => JSchema::Array {
            nullable: true,
            items: items.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::Record {
            props,
            required,
            kw_order,
            ..
        } => JSchema::Record {
            nullable: true,
            props: props.clone(),
            required: required.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::Map {
            values, kw_order, ..
        } => JSchema::Map {
            nullable: true,
            values: values.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            kw_order,
        } => {
            let mut ts = types.clone();
            if !ts.contains(&TypeAtom::Null) {
                ts.insert(0, TypeAtom::Null);
            }
            JSchema::MultiType {
                types: ts,
                props: props.clone(),
                required: required.clone(),
                items: items.clone(),
                additional_props: additional_props.clone(),
                kw_order: kw_order.clone(),
            }
        }
        other => JSchema::AnyOf(vec![JSchema::TypeOnly(vec![TypeAtom::Null]), other.clone()]),
    }
}

fn kinds_clash(cfg: &Config, kinds: &[TypeAtom]) -> bool {
    let has_num_or_bool = kinds.iter().any(|t| {
        matches!(
            t,
            TypeAtom::Integer | TypeAtom::Number | TypeAtom::Boolean
        )
    });
    let coerced = cfg.coerce_strings && has_num_or_bool;
    let mut deduped = Vec::new();
    for t in kinds {
        if *t != TypeAtom::Null && !(coerced && *t == TypeAtom::String) && !deduped.contains(t) {
            deduped.push(*t);
        }
    }
    deduped.len() >= 2
        && !deduped
            .iter()
            .all(|t| matches!(t, TypeAtom::Integer | TypeAtom::Number))
}

fn schemas_compatible(a: &JSchema, b: &JSchema) -> Option<JSchema> {
    if a == b {
        Some(a.clone())
    } else if is_null_schema(a) {
        Some(if is_null_schema(b) {
            b.clone()
        } else {
            make_nullable(b)
        })
    } else if is_null_schema(b) {
        Some(if is_null_schema(a) {
            a.clone()
        } else {
            make_nullable(a)
        })
    } else if non_null_view(a) == non_null_view(b) {
        Some(make_nullable(&non_null_view(a)))
    } else {
        None
    }
}

fn sort_types_by_rank(ts: &[TypeAtom]) -> Vec<TypeAtom> {
    if ts.len() == 2 && ts.contains(&TypeAtom::Null) {
        return ts.to_vec();
    }
    let mut out = ts.to_vec();
    out.sort_by_key(|t| t.rank());
    out
}

pub fn reorder_unions(s: &JSchema) -> JSchema {
    match s {
        JSchema::Empty => JSchema::Empty,
        JSchema::TypeOnly(ts) => JSchema::TypeOnly(sort_types_by_rank(ts)),
        JSchema::Array {
            nullable,
            items,
            kw_order,
        } => JSchema::Array {
            nullable: *nullable,
            items: items.as_ref().map(|it| Box::new(reorder_unions(it))),
            kw_order: kw_order.clone(),
        },
        JSchema::Record {
            nullable,
            props,
            required,
            kw_order,
        } => JSchema::Record {
            nullable: *nullable,
            props: props
                .as_ref()
                .map(|ps| ps.iter().map(|(k, v)| (k.clone(), reorder_unions(v))).collect()),
            required: required.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::Map {
            nullable,
            values,
            kw_order,
        } => JSchema::Map {
            nullable: *nullable,
            values: Box::new(reorder_unions(values)),
            kw_order: kw_order.clone(),
        },
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            kw_order,
        } => JSchema::MultiType {
            types: sort_types_by_rank(types),
            props: props
                .as_ref()
                .map(|ps| ps.iter().map(|(k, v)| (k.clone(), reorder_unions(v))).collect()),
            required: required.clone(),
            items: items.as_ref().map(|it| Box::new(reorder_unions(it))),
            additional_props: additional_props
                .as_ref()
                .map(|ap| Box::new(reorder_unions(ap))),
            kw_order: kw_order.clone(),
        },
        JSchema::AnyOf(bs) => JSchema::AnyOf(bs.iter().map(reorder_unions).collect()),
    }
}

fn add_field_schema(acc: &mut Vec<(String, Vec<JSchema>)>, name: String, sch: JSchema) {
    if let Some((_, vs)) = acc.iter_mut().find(|(k, _)| *k == name) {
        vs.push(sch);
    } else {
        acc.push((name, vec![sch]));
    }
}

fn inc_count(acc: &mut Vec<(String, usize)>, name: String) {
    if let Some((_, n)) = acc.iter_mut().find(|(k, _)| *k == name) {
        *n += 1;
    } else {
        acc.push((name, 1));
    }
}

fn get_count(acc: &[(String, usize)], name: &str) -> usize {
    acc.iter()
        .find(|(k, _)| k == name)
        .map(|(_, n)| *n)
        .unwrap_or(0)
}

fn record_props_slice(s: &JSchema) -> &[(String, JSchema)] {
    match s {
        JSchema::Record {
            props: Some(ps), ..
        } => ps,
        _ => &[],
    }
}

fn record_req_slice(s: &JSchema) -> &[String] {
    match s {
        JSchema::Record {
            required: Some(rs), ..
        } => rs,
        _ => &[],
    }
}

pub fn try_mixed_scalar_promotion(a: &JSchema, b: &JSchema, field_name: &str) -> Option<JSchema> {
    let ta = base_type_atom(a)?;
    let tb = base_type_atom(b)?;
    if ta.is_scalar() && tb.is_scalar() && ta != tb {
        let k1 = Config::promoted_scalar_key(field_name, ta.name());
        let k2 = Config::promoted_scalar_key(field_name, tb.name());
        Some(JSchema::Record {
            nullable: false,
            props: Some(vec![(k1, a.clone()), (k2, b.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        })
    } else {
        None
    }
}

/// Pre-fix `unify_record_schemas` from `research/perf-archaeology` (`5d32c9ab`).
pub fn unify_record_schemas_5d32(cfg: &Config, schemas: &[JSchema]) -> Option<JSchema> {
    let n = schemas.len();
    if n == 0 || !schemas.iter().all(|s| is_record_schema(s) || is_empty_record_schema(s)) {
        return None;
    }
    let mut fields = Vec::new();
    let mut counts = Vec::new();
    for s in schemas {
        for (k, v) in record_props_slice(s) {
            add_field_schema(&mut fields, k.clone(), non_null_view(v));
            inc_count(&mut counts, k.clone());
        }
    }
    let mut in_all = Vec::new();
    let mut in_some = Vec::new();
    for (k, vs) in fields {
        let u = unify_field_schemas_seq(16, cfg, &k, &vs)?;
        let c = get_count(&counts, &k);
        if c == n {
            in_all.push((k, u));
        } else {
            in_some.push((k, u));
        }
    }
    let req: Vec<String> = in_all.iter().map(|(k, _)| k.clone()).collect();
    let mut props = in_all;
    for (k, u) in in_some {
        props.push((k, make_nullable(&u)));
    }
    let has_p = !props.is_empty();
    let has_r = !req.is_empty();
    Some(JSchema::Record {
        nullable: false,
        props: if has_p { Some(props) } else { None },
        required: if has_r { Some(req) } else { None },
        kw_order: default_record_kw_order(has_p, has_r),
    })
}

/// Shipped `master` `unify_record_schemas` (`unification.rs:633-750`).
pub fn unify_record_schemas(cfg: &Config, schemas: &[JSchema]) -> Option<JSchema> {
    let n = schemas.len();
    if n == 0 || !schemas.iter().all(|s| is_record_schema(s) || is_empty_record_schema(s)) {
        return None;
    }
    let mut fields = Vec::new();
    let mut counts = Vec::new();
    let mut req_in = Vec::new();
    for s in schemas {
        for rk in record_req_slice(s) {
            inc_count(&mut req_in, rk.clone());
        }
        for (k, v) in record_props_slice(s) {
            add_field_schema(&mut fields, k.clone(), non_null_view(v));
            inc_count(&mut counts, k.clone());
        }
    }
    let mut in_all = Vec::new();
    let mut in_some = Vec::new();
    for (k, vs) in fields {
        let u = unify_field_schemas_seq(16, cfg, &k, &vs)?;
        let c = get_count(&counts, &k);
        let rc = get_count(&req_in, &k);
        if c == n {
            in_all.push((k, rc, u));
        } else {
            in_some.push((k, u));
        }
    }
    let req: Vec<String> = in_all
        .iter()
        .filter_map(|(k, rc, _)| if *rc == n { Some(k.clone()) } else { None })
        .collect();
    let mut props: Vec<(String, JSchema)> = in_all
        .into_iter()
        .map(|(k, rc, u)| (k, if rc == n { u } else { make_nullable(&u) }))
        .collect();
    for (k, u) in in_some {
        props.push((k, make_nullable(&u)));
    }
    let has_p = !props.is_empty();
    let has_r = !req.is_empty();
    Some(JSchema::Record {
        nullable: false,
        props: if has_p { Some(props) } else { None },
        required: if has_r { Some(req) } else { None },
        kw_order: default_record_kw_order(has_p, has_r),
    })
}

pub fn unify_pair_no_promo(fuel: usize, cfg: &Config, field_name: &str, a: &JSchema, b: &JSchema) -> Option<JSchema> {
    if fuel == 0 {
        return None;
    }
    if let Some(u) = schemas_compatible(a, b) {
        return Some(u);
    }
    if (is_record_schema(a) || is_empty_record_schema(a))
        && (is_record_schema(b) || is_empty_record_schema(b))
    {
        unify_record_pair(cfg, a, b, |c, k, x, y| unify_pair_no_promo(fuel - 1, c, k, x, y))
    } else {
        let _ = field_name;
        None
    }
}

pub fn unify_record_pair(
    cfg: &Config,
    a: &JSchema,
    b: &JSchema,
    mut unify_pair: impl FnMut(&Config, &str, &JSchema, &JSchema) -> Option<JSchema>,
) -> Option<JSchema> {
    if !(is_record_schema(a) || is_empty_record_schema(a))
        || !(is_record_schema(b) || is_empty_record_schema(b))
    {
        return None;
    }
    let pa = record_props_slice(a);
    let pb = record_props_slice(b);
    let ra = record_req_slice(a);
    let rb = record_req_slice(b);
    let req_both = |k: &str| ra.iter().any(|r| r == k) && rb.iter().any(|r| r == k);
    let mut bu = Vec::new();
    for (k, va) in pa {
        if let Some((_, vb)) = pb.iter().find(|(bk, _)| bk == k) {
            let u = unify_pair(cfg, k, &non_null_view(va), &non_null_view(vb))?;
            bu.push((k.clone(), u));
        }
    }
    let only_a: Vec<(String, JSchema)> = pa
        .iter()
        .filter(|(k, _)| !pb.iter().any(|(bk, _)| bk == k))
        .map(|(k, va)| (k.clone(), make_nullable(&non_null_view(va))))
        .collect();
    let only_b: Vec<(String, JSchema)> = pb
        .iter()
        .filter(|(k, _)| !pa.iter().any(|(ak, _)| ak == k))
        .map(|(k, vb)| (k.clone(), make_nullable(&non_null_view(vb))))
        .collect();
    let req: Vec<String> = bu
        .iter()
        .filter_map(|(k, _)| if req_both(k) { Some(k.clone()) } else { None })
        .collect();
    let mut props: Vec<(String, JSchema)> = bu
        .into_iter()
        .map(|(k, u)| {
            let v = if req_both(&k) { u } else { make_nullable(&u) };
            (k, v)
        })
        .collect();
    props.extend(only_a);
    props.extend(only_b);
    let has_p = !props.is_empty();
    let has_r = !req.is_empty();
    Some(JSchema::Record {
        nullable: false,
        props: if has_p { Some(props) } else { None },
        required: if has_r { Some(req) } else { None },
        kw_order: default_record_kw_order(has_p, has_r),
    })
}

fn unify_field_pair_seq(
    fuel: usize,
    cfg: &Config,
    field_name: &str,
    a: &JSchema,
    b: &JSchema,
) -> Option<JSchema> {
    if fuel == 0 {
        return None;
    }
    if let Some(u) = schemas_compatible(a, b) {
        return Some(u);
    }
    if is_array_schema(a) && is_array_schema(b) {
        match (a, b) {
            (JSchema::Array { items: None, .. }, JSchema::Array { items: None, .. }) => {
                Some(JSchema::Array {
                    nullable: false,
                    items: None,
                    kw_order: default_array_kw_order(false),
                })
            }
            (JSchema::Array { items: Some(ia), .. }, JSchema::Array { items: None, .. }) => {
                Some(JSchema::Array {
                    nullable: false,
                    items: Some(ia.clone()),
                    kw_order: default_array_kw_order(true),
                })
            }
            (JSchema::Array { items: None, .. }, JSchema::Array { items: Some(ib), .. }) => {
                Some(JSchema::Array {
                    nullable: false,
                    items: Some(ib.clone()),
                    kw_order: default_array_kw_order(true),
                })
            }
            (
                JSchema::Array {
                    items: Some(ia), ..
                },
                JSchema::Array {
                    items: Some(ib), ..
                },
            ) => unify_field_pair_seq(fuel - 1, cfg, "items", ia, ib).map(|u| JSchema::Array {
                nullable: false,
                items: Some(Box::new(u)),
                kw_order: default_array_kw_order(true),
            }),
            _ => None,
        }
    } else if (is_record_schema(a) || is_empty_record_schema(a))
        && (is_record_schema(b) || is_empty_record_schema(b))
    {
        unify_record_schemas(cfg, &[a.clone(), b.clone()])
    } else if !cfg.wrap_scalars {
        None
    } else if is_record_schema(a) && is_scalar_schema(b) {
        let tb = base_type_atom(b)?;
        let wk = Config::promoted_scalar_key(field_name, tb.name());
        let prom = JSchema::Record {
            nullable: false,
            props: Some(vec![(wk, b.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        unify_record_schemas(cfg, &[a.clone(), prom])
    } else if is_record_schema(b) && is_scalar_schema(a) {
        let ta = base_type_atom(a)?;
        let wk = Config::promoted_scalar_key(field_name, ta.name());
        let prom = JSchema::Record {
            nullable: false,
            props: Some(vec![(wk, a.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        unify_record_schemas(cfg, &[b.clone(), prom])
    } else if is_scalar_schema(a) && is_scalar_schema(b) {
        try_mixed_scalar_promotion(a, b, field_name)
    } else {
        None
    }
}

pub fn unify_field_schemas_seq(
    fuel: usize,
    cfg: &Config,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 || schemas.is_empty() {
        return None;
    }
    let mut acc = schemas[0].clone();
    for s in &schemas[1..] {
        if &acc != s {
            acc = unify_field_pair_seq(fuel - 1, cfg, field_name, &acc, s)?;
        }
    }
    Some(acc)
}

fn unify_any_of_scalars(cfg: &Config, field_name: &str, schemas: &[JSchema]) -> Option<JSchema> {
    if !cfg.wrap_scalars {
        return None;
    }
    let nullable = schemas.iter().any(is_null_schema);
    let non_null: Vec<JSchema> = schemas
        .iter()
        .filter(|s| !is_null_schema(s))
        .cloned()
        .collect();
    let all_numeric = non_null.len() >= 2
        && non_null.iter().all(|s| {
            matches!(
                base_type_atom(s),
                Some(TypeAtom::Integer | TypeAtom::Number)
            )
        });
    if all_numeric {
        let any_null = nullable
            || non_null
                .iter()
                .any(|s| schema_types(s).contains(&TypeAtom::Null));
        let widened = JSchema::TypeOnly(vec![TypeAtom::Number]);
        return Some(if any_null {
            make_nullable(&widened)
        } else {
            widened
        });
    }
    let has_scalars = non_null.iter().any(is_scalar_schema);
    let has_objects = non_null
        .iter()
        .any(|s| is_record_schema(s) || is_empty_record_schema(s));
    let scalar_kinds: Vec<TypeAtom> = non_null
        .iter()
        .filter_map(base_type_atom)
        .filter(|t| t.is_scalar())
        .collect();
    if !has_scalars || !(has_objects || kinds_clash(cfg, &scalar_kinds)) {
        return None;
    }
    let mut promoted = Vec::with_capacity(non_null.len());
    for s in &non_null {
        if !is_scalar_schema(s) {
            promoted.push(s.clone());
        } else {
            let t = base_type_atom(s)?;
            let wk = Config::promoted_scalar_key(field_name, t.name());
            promoted.push(JSchema::Record {
                nullable: false,
                props: Some(vec![(wk, s.clone())]),
                required: None,
                kw_order: default_record_kw_order(true, false),
            });
        }
    }
    unify_record_schemas(cfg, &promoted).map(|u| if nullable { make_nullable(&u) } else { u })
}

fn map_value_schema(
    cfg: &Config,
    field_name: Option<&str>,
    values: &[JSchema],
    no_unify: bool,
) -> JSchema {
    let nullable = values.iter().any(is_null_schema);
    let non_null: Vec<JSchema> = values
        .iter()
        .filter(|s| !is_null_schema(s))
        .cloned()
        .collect();
    if non_null.is_empty() {
        return JSchema::TypeOnly(vec![TypeAtom::Null]);
    }
    let fv = non_null_view(&non_null[0]);
    let unified = if non_null[1..].iter().all(|v| non_null_view(v) == fv) {
        fv
    } else if no_unify {
        JSchema::TypeOnly(vec![TypeAtom::String])
    } else {
        let fname = field_name.unwrap_or("");
        let res = if non_null
            .iter()
            .all(|s| is_record_schema(s) || is_empty_record_schema(s))
        {
            unify_record_schemas(cfg, &non_null)
        } else if non_null.iter().all(is_scalar_schema) {
            let bts: Vec<TypeAtom> = non_null.iter().filter_map(base_type_atom).collect();
            match bts.as_slice() {
                [] => None,
                [b, rest @ ..] if rest.iter().all(|x| x == b) => {
                    Some(JSchema::TypeOnly(vec![TypeAtom::Null, *b]))
                }
                _ => None,
            }
        } else {
            None
        };
        res.or_else(|| unify_any_of_scalars(cfg, fname, &non_null))
            .unwrap_or(JSchema::TypeOnly(vec![TypeAtom::String]))
    };
    if nullable {
        make_nullable(&unified)
    } else {
        unified
    }
}

pub fn forced_map_value_schema(cfg: &Config, field_name: Option<&str>, s: &JSchema) -> JSchema {
    match s {
        JSchema::Map { values, .. } => (**values).clone(),
        JSchema::Record {
            props: Some(ps), ..
        } => {
            let no_unify = ps.iter().any(|(k, _)| cfg.is_no_unify(k));
            let vals: Vec<JSchema> = ps.iter().map(|(_, v)| v.clone()).collect();
            map_value_schema(cfg, field_name, &vals, no_unify)
        }
        JSchema::Record { props: None, .. } => JSchema::TypeOnly(vec![TypeAtom::Null]),
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Object] => {
            JSchema::TypeOnly(vec![TypeAtom::Null])
        }
        JSchema::TypeOnly(ts) => {
            let scalars: Vec<JSchema> = ts
                .iter()
                .filter(|t| **t != TypeAtom::Null && **t != TypeAtom::Object)
                .map(|t| JSchema::TypeOnly(vec![*t]))
                .collect();
            map_value_schema(cfg, field_name, &scalars, false)
        }
        JSchema::MultiType { types, props, .. } => {
            let entries = props.as_deref().unwrap_or(&[]);
            let no_unify = entries.iter().any(|(k, _)| cfg.is_no_unify(k));
            let mut vals: Vec<JSchema> = entries.iter().map(|(_, v)| v.clone()).collect();
            vals.extend(
                types
                    .iter()
                    .filter(|t| **t != TypeAtom::Null && **t != TypeAtom::Object)
                    .map(|t| JSchema::TypeOnly(vec![*t])),
            );
            map_value_schema(cfg, field_name, &vals, no_unify)
        }
        JSchema::AnyOf(branches) => {
            let mut vals = Vec::new();
            let mut no_unify = false;
            for b in branches {
                match b {
                    JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null] => {}
                    JSchema::Record {
                        props: Some(ps), ..
                    } => {
                        for (k, v) in ps {
                            vals.push(v.clone());
                            if cfg.is_no_unify(k) {
                                no_unify = true;
                            }
                        }
                    }
                    JSchema::Map { values, .. } => vals.push((**values).clone()),
                    other => vals.push(other.clone()),
                }
            }
            map_value_schema(cfg, field_name, &vals, no_unify)
        }
        other => map_value_schema(cfg, field_name, &[other.clone()], false),
    }
}

pub fn unified_values(
    cfg: &Config,
    _field_name: Option<&str>,
    props: &[(String, JSchema)],
) -> Option<JSchema> {
    let (_, first) = props.first()?;
    let fv = non_null_view(first);
    if props[1..].iter().all(|(_, v)| non_null_view(v) == fv) {
        Some(fv)
    } else if !cfg.unify_maps || props.iter().any(|(k, _)| cfg.is_no_unify(k)) {
        None
    } else {
        let children: Vec<JSchema> = props.iter().map(|(_, v)| v.clone()).collect();
        if children
            .iter()
            .all(|s| is_record_schema(s) || is_empty_record_schema(s))
        {
            unify_record_schemas(cfg, &children)
        } else {
            None
        }
    }
}

fn identical_record_values(props: &[(String, JSchema)]) -> Option<JSchema> {
    let (_, first) = props.first()?;
    if props.len() > 1 && is_record_schema(first) && props[1..].iter().all(|(_, v)| v == first) {
        Some(first.clone())
    } else {
        None
    }
}

fn rewrite_objects_aux(
    fuel: usize,
    cfg: &Config,
    field_name: Option<&str>,
    is_root: bool,
    s: &JSchema,
) -> JSchema {
    if fuel == 0 {
        return s.clone();
    }
    if let Some(name) = field_name {
        if cfg.is_forced_scalar(name) && cfg.lookup_force(name).is_none() {
            if let Some(t) = base_type_atom(s) {
                if t.is_scalar() {
                    let wk = Config::promoted_scalar_key(name, t.name());
                    return JSchema::Record {
                        nullable: false,
                        props: Some(vec![(wk, s.clone())]),
                        required: None,
                        kw_order: default_record_kw_order(true, false),
                    };
                }
            }
        }
    }
    match field_name.and_then(|n| cfg.lookup_force(n)) {
        Some(ForceKind::Map) => {
            let vals = rewrite_objects_aux(
                fuel - 1,
                cfg,
                None,
                false,
                &forced_map_value_schema(cfg, field_name, s),
            );
            let nullable = schema_types(s).contains(&TypeAtom::Null);
            JSchema::Map {
                nullable,
                values: Box::new(vals),
                kw_order: default_map_kw_order(),
            }
        }
        Some(ForceKind::Record) => match s {
            JSchema::Record {
                nullable,
                props: Some(ps),
                required,
                kw_order,
            } => JSchema::Record {
                nullable: *nullable,
                props: Some(
                    ps.iter()
                        .map(|(k, v)| (k.clone(), rewrite_objects_aux(fuel - 1, cfg, Some(k), false, v)))
                        .collect(),
                ),
                required: required.clone(),
                kw_order: kw_order.clone(),
            },
            other => other.clone(),
        },
        None => match s {
            JSchema::AnyOf(bl) => {
                if let Some(u) = unify_any_of_scalars(cfg, field_name.unwrap_or(""), bl) {
                    rewrite_objects_aux(fuel - 1, cfg, field_name, is_root, &u)
                } else {
                    JSchema::AnyOf(
                        bl.iter()
                            .map(|b| rewrite_objects_aux(fuel - 1, cfg, field_name, false, b))
                            .collect(),
                    )
                }
            }
            JSchema::Record {
                nullable,
                props: None,
                required,
                kw_order,
            } => {
                if cfg.map_threshold == 0 && !(is_root && cfg.no_root_map) {
                    JSchema::Map {
                        nullable: *nullable,
                        values: Box::new(JSchema::TypeOnly(vec![TypeAtom::Null])),
                        kw_order: default_map_kw_order(),
                    }
                } else {
                    JSchema::Record {
                        nullable: *nullable,
                        props: None,
                        required: required.clone(),
                        kw_order: kw_order.clone(),
                    }
                }
            }
            JSchema::Record {
                nullable,
                props: Some(ps),
                required,
                kw_order,
            } if ps.is_empty() => {
                if cfg.map_threshold == 0 && !(is_root && cfg.no_root_map) {
                    JSchema::Map {
                        nullable: *nullable,
                        values: Box::new(JSchema::TypeOnly(vec![TypeAtom::Null])),
                        kw_order: default_map_kw_order(),
                    }
                } else {
                    JSchema::Record {
                        nullable: *nullable,
                        props: Some(Vec::new()),
                        required: required.clone(),
                        kw_order: kw_order.clone(),
                    }
                }
            }
            JSchema::Record {
                nullable,
                props: Some(ps),
                required,
                kw_order,
            } => {
                let rewrite_props = || {
                    ps.iter()
                        .map(|(k, v)| (k.clone(), rewrite_objects_aux(fuel - 1, cfg, Some(k), false, v)))
                        .collect()
                };
                let parent_forced_rec = ps
                    .iter()
                    .any(|(k, _)| cfg.lookup_force_parent(k) == Some(ForceKind::Record));
                let holds_promoted = ps.iter().any(|(k, _)| cfg.is_forced_scalar(k));
                let is_promoted = field_name.is_some_and(|n| cfg.is_forced_scalar(n));
                if parent_forced_rec || holds_promoted || is_promoted {
                    return JSchema::Record {
                        nullable: *nullable,
                        props: Some(rewrite_props()),
                        required: required.clone(),
                        kw_order: kw_order.clone(),
                    };
                }
                let may_be_map = ps.len() >= cfg.map_threshold && !(is_root && cfg.no_root_map);
                if may_be_map {
                    if let Some(v) = identical_record_values(ps) {
                        return JSchema::Map {
                            nullable: *nullable,
                            values: Box::new(rewrite_objects_aux(fuel - 1, cfg, None, false, &v)),
                            kw_order: default_map_kw_order(),
                        };
                    }
                }
                let req_count = required.as_ref().map_or(0, Vec::len);
                let few_req = cfg.map_max_required_keys.is_none_or(|m| req_count <= m);
                if may_be_map && few_req {
                    if let Some(v) = unified_values(cfg, field_name, ps) {
                        // Mirrors shipped line 476: overwrites type to non-nullable "object"!
                        return JSchema::Map {
                            nullable: false,
                            values: Box::new(rewrite_objects_aux(fuel - 1, cfg, None, false, &v)),
                            kw_order: default_map_kw_order(),
                        };
                    }
                }
                JSchema::Record {
                    nullable: *nullable,
                    props: Some(rewrite_props()),
                    required: required.clone(),
                    kw_order: kw_order.clone(),
                }
            }
            JSchema::Array {
                nullable,
                items: Some(it),
                kw_order,
            } => JSchema::Array {
                nullable: *nullable,
                items: Some(Box::new(rewrite_objects_aux(fuel - 1, cfg, None, false, it))),
                kw_order: kw_order.clone(),
            },
            JSchema::Map {
                nullable,
                values,
                kw_order,
            } => JSchema::Map {
                nullable: *nullable,
                values: Box::new(rewrite_objects_aux(
                    fuel - 1,
                    cfg,
                    None,
                    false,
                    values,
                )),
                kw_order: kw_order.clone(),
            },
            other => other.clone(),
        },
    }
}

pub fn rewrite_objects(
    cfg: &Config,
    field_name: Option<&str>,
    is_root: bool,
    s: &JSchema,
) -> JSchema {
    rewrite_objects_aux(16, cfg, field_name, is_root, s)
}

pub fn finalize_shipped(cfg: &Config, s: &JSchema) -> JSchema {
    reorder_unions(&rewrite_objects(cfg, None, true, s))
}

// ---------------------------------------------------------------------------
// Schema Acceptance (`accepts_base`) & Normalization (`normalise_val`)
// ---------------------------------------------------------------------------

fn matches_type_atom(t: TypeAtom, v: &JVal) -> bool {
    matches!(
        (t, v),
        (TypeAtom::Null, JVal::Null)
            | (TypeAtom::Boolean, JVal::Bool(_))
            | (TypeAtom::Integer, JVal::Int(_))
            | (TypeAtom::Number, JVal::Int(_) | JVal::Float(_))
            | (TypeAtom::String, JVal::Str(_))
            | (TypeAtom::Array, JVal::Arr(_))
            | (TypeAtom::Object | TypeAtom::Map, JVal::Obj(_))
    )
}

pub fn accepts_base(s: &JSchema, v: &JVal) -> bool {
    match s {
        JSchema::Empty => true,
        JSchema::TypeOnly(ts) => ts.iter().any(|t| matches_type_atom(*t, v)),
        JSchema::Array {
            nullable, items, ..
        } => match v {
            JVal::Null => *nullable,
            JVal::Arr(vs) => match items {
                None => true,
                Some(it) => vs.iter().all(|x| accepts_base(it, x)),
            },
            _ => false,
        },
        JSchema::Record {
            nullable,
            props,
            required,
            ..
        } => match v {
            JVal::Null => *nullable,
            JVal::Obj(fs) => {
                let req_ok = match required {
                    None => true,
                    Some(rs) => rs.iter().all(|k| JVal::has_key_in_obj(fs, k)),
                };
                let props_ok = match props {
                    None => true,
                    Some(ps) => fs.iter().all(|(k, fv)| match ps.iter().find(|(pk, _)| pk == k) {
                        None => true,
                        Some((_, sch)) => accepts_base(sch, fv),
                    }),
                };
                req_ok && props_ok
            }
            _ => false,
        },
        JSchema::Map {
            nullable, values, ..
        } => match v {
            JVal::Null => *nullable,
            JVal::Obj(fs) => fs.iter().all(|(_, fv)| accepts_base(values, fv)),
            _ => false,
        },
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            ..
        } => {
            if !types.iter().any(|t| matches_type_atom(*t, v)) {
                return false;
            }
            match v {
                JVal::Obj(fs) => {
                    let req_ok = match required {
                        None => true,
                        Some(rs) => rs.iter().all(|k| JVal::has_key_in_obj(fs, k)),
                    };
                    let props_ok = match props {
                        None => true,
                        Some(ps) => fs.iter().all(|(k, fv)| match ps.iter().find(|(pk, _)| pk == k) {
                            None => true,
                            Some((_, sch)) => accepts_base(sch, fv),
                        }),
                    };
                    let ap_ok = match additional_props {
                        None => true,
                        Some(ap) => fs.iter().all(|(_, fv)| accepts_base(ap, fv)),
                    };
                    req_ok && props_ok && ap_ok
                }
                JVal::Arr(vs) => match items {
                    None => true,
                    Some(it) => vs.iter().all(|x| accepts_base(it, x)),
                },
                _ => true,
            }
        }
        JSchema::AnyOf(bs) => bs.iter().any(|b| accepts_base(b, v)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormCfg {
    pub empty_as_null: bool,
    pub coerce_string: bool,
}

impl Default for NormCfg {
    fn default() -> Self {
        Self {
            empty_as_null: true,
            coerce_string: false,
        }
    }
}

fn normalise_val_aux(fuel: usize, cfg: NormCfg, s: &JSchema, v: &JVal) -> JVal {
    if fuel == 0 {
        return v.clone();
    }
    let norm_fields = |ps: &[(String, JSchema)], fs: &[(String, JVal)]| -> Vec<(String, JVal)> {
        ps.iter()
            .map(|(k, sch)| {
                let fv = JVal::lookup_first(fs, k).unwrap_or(&JVal::Null);
                (k.clone(), normalise_val_aux(fuel - 1, cfg, sch, fv))
            })
            .collect()
    };
    match s {
        JSchema::Empty => v.clone(),
        JSchema::TypeOnly(ts) => match ts.as_slice() {
            [TypeAtom::Null] => JVal::Null,
            [TypeAtom::String] => match v {
                JVal::Null => JVal::Null,
                JVal::Str(st) => JVal::Str(st.clone()),
                other => JVal::Str(other.to_json()),
            },
            [TypeAtom::Integer] => match v {
                JVal::Int(n) => JVal::Int(*n),
                _ => JVal::Null,
            },
            [TypeAtom::Number] => match v {
                JVal::Int(n) => JVal::Int(*n),
                JVal::Float(r) => JVal::Float(r.clone()),
                _ => JVal::Null,
            },
            [TypeAtom::Boolean] => match v {
                JVal::Bool(b) => JVal::Bool(*b),
                _ => JVal::Null,
            },
            [TypeAtom::Null, t] => match v {
                JVal::Null => JVal::Null,
                other => normalise_val_aux(fuel - 1, cfg, &JSchema::TypeOnly(vec![*t]), other),
            },
            _ => v.clone(),
        },
        JSchema::Record {
            nullable,
            props: Some(ps),
            ..
        } => match v {
            JVal::Obj(fs) => JVal::Obj(norm_fields(ps, fs)),
            _ if *nullable => JVal::Null,
            _ => JVal::Obj(norm_fields(ps, &[])),
        },
        JSchema::Record {
            nullable,
            props: None,
            ..
        } => match v {
            JVal::Null => JVal::Null,
            JVal::Obj(_) => JVal::Obj(Vec::new()),
            _ if *nullable => JVal::Null,
            _ => JVal::Obj(Vec::new()),
        },
        JSchema::Array {
            items: Some(it), ..
        } => match v {
            JVal::Null => JVal::Null,
            JVal::Arr(xs) if xs.is_empty() => {
                if cfg.empty_as_null {
                    JVal::Null
                } else {
                    JVal::Arr(Vec::new())
                }
            }
            JVal::Arr(xs) => JVal::Arr(
                xs.iter()
                    .map(|x| normalise_val_aux(fuel - 1, cfg, it, x))
                    .collect(),
            ),
            other => JVal::Arr(vec![normalise_val_aux(fuel - 1, cfg, it, other)]),
        },
        _ => v.clone(),
    }
}

pub fn normalise_val(cfg: NormCfg, s: &JSchema, v: &JVal) -> JVal {
    normalise_val_aux(16, cfg, s, v)
}

// ---------------------------------------------------------------------------
// Live shipped `genson-core` helpers (exact order-sensitive JSON strings)
// ---------------------------------------------------------------------------

/// Build ground-truth sequential base schema via `SchemaBuilder::new(None)` +
/// `build_single_json_object_schema`. Returns exact `serde_json::to_string` output.
pub fn shipped_seq_base_schema_from_strs(docs: &[&str]) -> String {
    let mut b = SchemaBuilder::new(None);
    for d in docs {
        let mut bytes = d.as_bytes().to_vec();
        build_single_json_object_schema(&mut b, &mut bytes);
    }
    serde_json::to_string(&b.to_schema()).expect("schema always serialises")
}

/// Run shipped `infer_json_schema_from_strings` under the requested `GENSON_PARALLEL` mode.
pub fn infer_with_genson_core(
    docs: &[&str],
    cfg: &Config,
    parallel_mode: &str,
) -> Result<String, String> {
    crate::with_genson_parallel(parallel_mode, || {
        let res = infer_json_schema_from_strings(docs, cfg.to_genson_core())?;
        Ok(serde_json::to_string(&res.schema).expect("schema always serialises"))
    })
}

/// Run shipped `infer_json_schema_from_strings` directly with a raw `SchemaInferenceConfig`.
pub fn infer_with_raw_config(
    docs: &[&str],
    cfg: SchemaInferenceConfig,
    parallel_mode: &str,
) -> Result<String, String> {
    crate::with_genson_parallel(parallel_mode, || {
        let res = infer_json_schema_from_strings(docs, cfg)?;
        Ok(serde_json::to_string(&res.schema).expect("schema always serialises"))
    })
}

/// Evaluate a JSON string value against an already-parsed `JSchema` by parsing via `parse_jval`.
pub fn accepts_json_str(schema: &JSchema, doc: &str) -> Result<bool, String> {
    Ok(accepts_base(schema, &parse_jval(doc)?))
}

/// Compute exact string parity for a `serde_json::Value` against a JSON string.
pub fn json_str_eq_val(expected: &str, val: &Value) -> bool {
    expected == serde_json::to_string(val).expect("value always serialises")
}

/// Normalize ONLY JSON-Schema keyword order (`type`, `properties`, `additionalProperties`,
/// `items`, `required`, `anyOf`, `$schema`) so we can distinguish pure `CE1`
/// `extra_keywords` pollution (emitted by `add_schema_from_object_par_iter` calling
/// `builder.absorb`) from ANY difference in `properties` key order, `anyOf` branch order,
/// `type` union order, `required` list, or schema semantics.
pub fn normalize_schema_kw_order(s: &str) -> String {
    fn norm_val(v: &Value) -> Value {
        match v {
            Value::Array(arr) => Value::Array(arr.iter().map(norm_val).collect()),
            Value::Object(map) => {
                let mut out = serde_json::Map::new();
                for k in ["$schema", "type", "properties", "additionalProperties", "items", "required", "anyOf"] {
                    if let Some(child) = map.get(k) {
                        let nc = if k == "properties" {
                            // Preserve exact document/first-seen property key order!
                            match child {
                                Value::Object(pm) => {
                                    let mut p_out = serde_json::Map::new();
                                    for (pk, pv) in pm {
                                        p_out.insert(pk.clone(), norm_val(pv));
                                    }
                                    Value::Object(p_out)
                                }
                                other => norm_val(other),
                            }
                        } else {
                            norm_val(child)
                        };
                        out.insert(k.to_string(), nc);
                    }
                }
                for (k, child) in map {
                    if !out.contains_key(k) {
                        out.insert(k.clone(), norm_val(child));
                    }
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }
    let v: Value = serde_json::from_str(s).expect("valid JSON schema string");
    serde_json::to_string(&norm_val(&v)).expect("schema always serialises")
}

// ---------------------------------------------------------------------------
// Unit tests: 100% parity against `research/data/lean_vectors.json`
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost_vocab::Op;

    fn load_lean_vectors() -> Value {
        let raw = std::fs::read_to_string("../../research/data/lean_vectors.json")
            .expect("read lean_vectors.json");
        serde_json::from_str(&raw).expect("parse lean_vectors.json")
    }

    fn named_config(name: &str) -> Config {
        match name {
            "default" => Config::default(),
            "thresh2" => Config {
                map_threshold: 2,
                no_root_map: false,
                ..Default::default()
            },
            "maxReq1" => Config {
                map_threshold: 2,
                map_max_required_keys: Some(1),
                no_root_map: false,
                ..Default::default()
            },
            "forceMap" => Config {
                force_field_types: vec![("m".to_string(), ForceKind::Map)],
                ..Default::default()
            },
            "forceMapNoUnify" => Config {
                force_field_types: vec![("m".to_string(), ForceKind::Map)],
                no_unify: vec!["b".to_string()],
                ..Default::default()
            },
            "unifyMaps" => Config {
                map_threshold: 2,
                no_root_map: false,
                unify_maps: true,
                ..Default::default()
            },
            other => panic!("unknown lean vector config: {}", other),
        }
    }

    #[test]
    fn test_lean_vectors_all_30_schema_cases() {
        let vectors = load_lean_vectors();
        let cases = vectors["schema_vectors"].as_array().unwrap();
        assert_eq!(cases.len(), 30, "expected 30 schema_vectors");

        for case in cases {
            let id = case["id"].as_str().unwrap();
            let doc_strs: Vec<&str> = case["docs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            let docs: Vec<JVal> = doc_strs
                .iter()
                .map(|s| parse_jval(s).unwrap_or_else(|e| panic!("{}: parse failed: {}", id, e)))
                .collect();

            let s = Summary::fold(&docs);
            let base_json = s.to_base_schema().to_json_string();
            let expected_summary = case["summary_base_schema"].as_str().unwrap();
            assert_eq!(base_json, expected_summary, "summary_base_schema mismatch for {}", id);

            let dedup_json = Summary::fold(&dedup_first_vals(&docs))
                .to_base_schema()
                .to_json_string();
            let expected_dedup = case["dedup_first_base_schema"].as_str().unwrap();
            assert_eq!(dedup_json, expected_dedup, "dedup_first mismatch for {}", id);

            // Soundness check
            let base_schema = s.to_base_schema();
            for (i, d) in docs.iter().enumerate() {
                assert!(
                    accepts_base(&base_schema, d),
                    "soundness failed for {} doc {}",
                    id,
                    i
                );
            }

            // Shipped Layer-1 twin AND live genson-core sequential builder
            if let Some(expected_shipped) = case["shipped_base_schema"].as_str() {
                let twin_shipped = shipped_node_to_schema(&shipped_seq_build(&docs)).to_json_string();
                assert_eq!(
                    twin_shipped, expected_shipped,
                    "shipped twin mismatch for {}",
                    id
                );

                let live_shipped = shipped_seq_base_schema_from_strs(&doc_strs);
                assert_eq!(
                    live_shipped, expected_shipped,
                    "LIVE genson-core sequential SchemaBuilder mismatch for {}",
                    id
                );
            }

            // Finalized config matrix: twin vs Lean AND vs live genson-core sequential
            let finalized = case["finalized"].as_object().unwrap();
            for (cname, expected_v) in finalized {
                let expected = expected_v.as_str().unwrap();
                let cfg = named_config(cname);
                let twin_fin = s.finalize(&cfg).to_json_string();
                assert_eq!(
                    twin_fin, expected,
                    "finalized twin mismatch for {} [{}]",
                    id, cname
                );

                let live_fin = infer_with_genson_core(&doc_strs, &cfg, "0")
                    .unwrap_or_else(|e| panic!("live infer failed for {} [{}]: {}", id, cname, e));
                // `infer_json_schema_from_strings` calls `builder.absorb` per row
                // (`genson_rs/mod.rs:166`), which triggers CE1 `extra_keywords` reordering
                // (`properties`/`required` before `type`). Normalize ONLY schema-keyword order
                // while keeping property order, required order, anyOf order, and union order exact.
                assert_eq!(
                    normalize_schema_kw_order(&live_fin),
                    normalize_schema_kw_order(expected),
                    "LIVE genson-core sequential finalized mismatch for {} [{}] (raw live={}, expected={})",
                    id, cname, live_fin, expected
                );
            }
        }
    }

    #[test]
    fn test_lean_vectors_catalan4() {
        let vectors = load_lean_vectors();
        let cat = &vectors["catalan4"];
        let doc_strs: Vec<&str> = cat["docs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let docs: Vec<JVal> = doc_strs.iter().map(|s| parse_jval(s).unwrap()).collect();
        let expected = cat["expected_base_schema"].as_str().unwrap();

        let trees = all_catalan_trees(&docs);
        assert_eq!(trees.len(), 5);
        let lean_trees = cat["trees"].as_array().unwrap();
        assert_eq!(lean_trees.len(), 5);

        for (i, (shape, tree)) in trees.iter().enumerate() {
            let got = tree.reduce_summary().to_base_schema().to_json_string();
            assert_eq!(got, expected, "catalan4 mismatch for {}", shape);
            assert_eq!(tree.merge_count(), 3, "catalan4 merge_count for {}", shape);
            assert_eq!(
                lean_trees[i]["base_schema"].as_str().unwrap(),
                got,
                "lean catalan4 entry {} mismatch",
                i
            );
        }
    }

    #[test]
    fn test_lean_vectors_all_12_counterexamples_twin() {
        let vectors = load_lean_vectors();
        let ces = vectors["counterexamples"].as_array().unwrap();
        assert_eq!(ces.len(), 12);

        let by_id = |id: &str| -> &Value {
            ces.iter()
                .find(|v| v["id"].as_str() == Some(id))
                .unwrap_or_else(|| panic!("missing counterexample {}", id))
        };

        let d_int = JVal::Int(1);
        let d_empty = JVal::Obj(vec![]);
        let d_arr1 = JVal::Arr(vec![JVal::Int(1)]);
        let d_a = JVal::Obj(vec![("a".to_string(), JVal::Int(1))]);
        let d_ab = JVal::Obj(vec![
            ("a".to_string(), JVal::Int(1)),
            ("b".to_string(), JVal::Int(2)),
        ]);
        let d_b2 = JVal::Obj(vec![("b".to_string(), JVal::Int(2))]);

        // CE1
        let ce1 = by_id("ce_absorb_not_identity_keywords");
        assert_eq!(
            shipped_node_to_schema(&shipped_absorb(&ShippedNode::empty(), &shipped_seq_build(&[d_a.clone()])))
                .to_json_string(),
            ce1["absorbed_empty_docA"].as_str().unwrap()
        );
        assert_eq!(
            shipped_node_to_schema(&shipped_seq_build(&[d_a.clone()])).to_json_string(),
            ce1["direct_docA"].as_str().unwrap()
        );

        // CE2
        let ce2 = by_id("ce_absorb_not_assoc_schema_order");
        let a2 = shipped_seq_build(&[d_int]);
        let b2 = shipped_seq_build(&[d_empty, d_arr1]);
        let c2 = shipped_seq_build(&[d_a.clone()]);
        assert_eq!(
            shipped_node_to_schema(&shipped_absorb(&shipped_absorb(&a2, &b2), &c2)).to_json_string(),
            ce2["left"].as_str().unwrap()
        );
        assert_eq!(
            shipped_node_to_schema(&shipped_absorb(&a2, &shipped_absorb(&b2, &c2))).to_json_string(),
            ce2["right"].as_str().unwrap()
        );

        // CE3
        let ce3 = by_id("ce_addBuilder_auto_non_assoc_and_unsound");
        let b_empty = ShippedBuilder { uri_set: false, root: ShippedNode::empty() };
        let b1 = ShippedBuilder { uri_set: false, root: shipped_seq_build(&[d_ab.clone()]) };
        let b2b = ShippedBuilder { uri_set: false, root: shipped_seq_build(&[d_a.clone()]) };
        let b3b = ShippedBuilder { uri_set: false, root: shipped_seq_build(&[d_b2.clone()]) };
        let b1p = shipped_add_builder_auto(&b_empty, &b1);
        let ce3l = shipped_add_builder_auto(&shipped_add_builder_auto(&b1p, &b2b), &b3b);
        let ce3r = shipped_add_builder_auto(&b1p, &shipped_add_builder_auto(&b2b, &b3b));
        assert_eq!(
            shipped_node_to_schema(&ce3l.root).to_json_string(),
            ce3["left_after_uri"].as_str().unwrap()
        );
        assert_eq!(
            shipped_node_to_schema(&ce3r.root).to_json_string(),
            ce3["right_after_uri"].as_str().unwrap()
        );
        assert_eq!(
            Summary::fold(&[d_ab, d_a.clone(), d_b2.clone()])
                .to_base_schema()
                .to_json_string(),
            ce3["summary_base"].as_str().unwrap()
        );

        // CE4
        let ce4 = by_id("ce_key_order_not_comm");
        assert_eq!(
            Summary::combine(&Summary::of_val(&d_a), &Summary::of_val(&d_b2))
                .to_base_schema()
                .to_json_string(),
            ce4["ab"].as_str().unwrap()
        );
        assert_eq!(
            Summary::combine(&Summary::of_val(&d_b2), &Summary::of_val(&d_a))
                .to_base_schema()
                .to_json_string(),
            ce4["ba"].as_str().unwrap()
        );

        // CE5
        let ce5 = by_id("ce_drop_first_not_equal");
        assert_eq!(
            Summary::fold(&[d_b2.clone(), d_a.clone()])
                .to_base_schema()
                .to_json_string(),
            ce5["drop_first"].as_str().unwrap()
        );
        assert_eq!(
            Summary::fold(&dedup_first_vals(&[d_a.clone(), d_b2.clone(), d_a.clone()]))
                .to_base_schema()
                .to_json_string(),
            ce5["dedup_first"].as_str().unwrap()
        );

        // CE6
        let ce6 = by_id("ce_unify_record_pair_not_assoc_order");
        let ti = JSchema::TypeOnly(vec![TypeAtom::Integer]);
        let ts = JSchema::TypeOnly(vec![TypeAtom::String]);
        let mk_rec = |ks: &[&str]| JSchema::Record {
            nullable: false,
            props: Some(ks.iter().map(|k| (k.to_string(), ti.clone())).collect()),
            required: Some(ks.iter().map(|k| k.to_string()).collect()),
            kw_order: default_record_kw_order(true, true),
        };
        let r_ab = mk_rec(&["a", "b"]);
        let r_ac = mk_rec(&["a", "c"]);
        let r_bc = mk_rec(&["b", "c"]);
        let cfg = Config::default();
        let ce6l = unify_record_pair(&cfg, &r_ab, &r_ac, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y))
            .and_then(|ab| unify_record_pair(&cfg, &ab, &r_bc, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y)))
            .unwrap();
        let ce6r = unify_record_pair(&cfg, &r_ac, &r_bc, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y))
            .and_then(|bc| unify_record_pair(&cfg, &r_ab, &bc, |c, k, x, y| unify_pair_no_promo(16, c, k, x, y)))
            .unwrap();
        assert_eq!(ce6l.to_json_string(), ce6["left"].as_str().unwrap());
        assert_eq!(ce6r.to_json_string(), ce6["right"].as_str().unwrap());

        // CE7
        let ce7 = by_id("ce_mixed_scalar_promo_not_idempotent");
        let ce7_2 = unify_field_schemas_seq(16, &cfg, "x", &[ti.clone(), ts.clone()]).unwrap();
        let ce7_3 = unify_field_schemas_seq(16, &cfg, "x", &[ti.clone(), ts.clone(), ti.clone()]).unwrap();
        assert_eq!(ce7_2.to_json_string(), ce7["int_str"].as_str().unwrap());
        assert_eq!(ce7_3.to_json_string(), ce7["int_str_int"].as_str().unwrap());
        assert!(unify_pair_no_promo(16, &cfg, "x", &ti, &ts).is_none());
        assert!(ce7["no_promo_int_str"].is_null());

        // CE8
        let ce8 = by_id("ce_early_forced_map_diverges");
        let row1 = parse_jval(r#"{"m":{"a":1}}"#).unwrap();
        let row2 = parse_jval(r#"{"m":{"b":1.5}}"#).unwrap();
        let cfg_fm = named_config("forceMap");
        let cfg_fmnu = named_config("forceMapNoUnify");
        assert_eq!(
            rewrite_objects(&cfg_fmnu, None, true, &Summary::of_val(&row1).to_base_schema()).to_json_string(),
            ce8["early_row1"].as_str().unwrap()
        );
        assert_eq!(
            rewrite_objects(&cfg_fmnu, None, true, &Summary::of_val(&row2).to_base_schema()).to_json_string(),
            ce8["early_row2"].as_str().unwrap()
        );
        assert_eq!(
            Summary::fold(&[row1.clone(), row2.clone()]).finalize(&cfg_fmnu).to_json_string(),
            ce8["post_no_unify"].as_str().unwrap()
        );
        assert_eq!(
            Summary::fold(&[row1, row2]).finalize(&cfg_fm).to_json_string(),
            ce8["post_plain"].as_str().unwrap()
        );

        // CE9
        let ce9 = by_id("ce_legacy_required_unsound_5d32c9ab");
        let s_req_x = JSchema::Record {
            nullable: false,
            props: Some(vec![("x".to_string(), ti.clone())]),
            required: Some(vec!["x".to_string()]),
            kw_order: default_record_kw_order(true, true),
        };
        let s_opt_x = JSchema::Record {
            nullable: false,
            props: Some(vec![("x".to_string(), ti.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        assert_eq!(
            unify_record_schemas_5d32(&cfg, &[s_req_x.clone(), s_opt_x.clone()])
                .unwrap()
                .to_json_string(),
            ce9["legacy_5d32c9ab"].as_str().unwrap()
        );
        assert_eq!(
            unify_record_schemas(&cfg, &[s_req_x, s_opt_x])
                .unwrap()
                .to_json_string(),
            ce9["master"].as_str().unwrap()
        );

        // CE10
        let ce10 = by_id("ce_normalise_missing_record_vs_null");
        let inner_nn = JSchema::Record {
            nullable: false,
            props: Some(vec![("x".to_string(), ts.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let inner_null = JSchema::Record {
            nullable: true,
            props: Some(vec![("x".to_string(), ts.clone())]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let outer_nn = JSchema::Record {
            nullable: false,
            props: Some(vec![("sub".to_string(), inner_nn)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        let outer_null = JSchema::Record {
            nullable: false,
            props: Some(vec![("sub".to_string(), inner_null)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        assert_eq!(
            normalise_val(NormCfg::default(), &outer_nn, &JVal::Obj(vec![])).to_json(),
            ce10["non_null_inner"].as_str().unwrap()
        );
        assert_eq!(
            normalise_val(NormCfg::default(), &outer_null, &JVal::Obj(vec![])).to_json(),
            ce10["nullable_inner"].as_str().unwrap()
        );

        // CE11
        let ce11 = by_id("ce_unified_values_drops_null");
        let uv = unified_values(
            &cfg,
            None,
            &[
                ("a".to_string(), ts.clone()),
                ("b".to_string(), JSchema::TypeOnly(vec![TypeAtom::Null, TypeAtom::String])),
            ],
        )
        .unwrap();
        assert_eq!(uv.to_json_string(), ce11["unified"].as_str().unwrap());

        // CE12
        let ce12 = by_id("ce_heuristic_map_drops_outer_null");
        let null_rec = JSchema::Record {
            nullable: true,
            props: Some(vec![("a".to_string(), ts.clone()), ("b".to_string(), ts)]),
            required: None,
            kw_order: default_record_kw_order(true, false),
        };
        assert_eq!(
            rewrite_objects(&named_config("thresh2"), None, true, &null_rec).to_json_string(),
            ce12["rewritten"].as_str().unwrap()
        );
    }

    #[test]
    fn test_lean_vectors_op_vocabulary_exact_match() {
        let vectors = load_lean_vectors();
        let lean_ops = vectors["op_vocabulary"].as_array().unwrap();
        assert_eq!(lean_ops.len(), Op::ALL.len());
        for (i, op) in Op::ALL.iter().enumerate() {
            assert_eq!(lean_ops[i]["op"].as_str().unwrap(), op.name());
            assert_eq!(lean_ops[i]["stage"].as_str().unwrap(), op.stage().name());
        }
    }

    #[test]
    fn test_parser_preserves_duplicate_keys_and_bigint_rule() {
        let v = parse_jval(r#"{"a":1,"b":999999999999999999999,"a":2.5,"c":18446744073709551615}"#).unwrap();
        match v {
            JVal::Obj(fs) => {
                assert_eq!(fs.len(), 4);
                assert_eq!(fs[0].0, "a");
                assert!(matches!(fs[0].1, JVal::Int(1)));
                assert!(matches!(&fs[1].1, JVal::Float(s) if s == "999999999999999999999"));
                assert_eq!(fs[2].0, "a");
                assert!(matches!(&fs[2].1, JVal::Float(s) if s == "2.5"));
                assert!(matches!(fs[3].1, JVal::Int(18446744073709551615)));
            }
            _ => panic!("expected object"),
        }
    }
}
