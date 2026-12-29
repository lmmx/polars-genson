//! Direct Avro for inferred record trees. Keep complex unions, annotations,
//! wrappers and depth handling on the existing JSON Schema converter.
use crate::dag::{kw, Dag, Id, Sym};
use crate::value::object;
use avrotize::common::avro_name;
use avrotize::converter::{
    postprocess::disambiguate_named_types,
    structs::{create_array_type, create_avro_record, create_map_type, nullable},
};
use avrotize::dependency_resolver::adjust_resolved_dependencies;
use rustc_hash::FxHashSet;
use serde_json::Value;

// Admission is separate from emission. Even a refusal at the last field
// leaves no partially constructed Avro tree to destroy. Check shared schemas
// once per depth. A nullable container can consume two converter levels.
fn admitted(dag: &Dag, id: Id, depth: u8, seen: &mut FxHashSet<(Id, u8)>) -> bool {
    if depth >= 16 {
        return false;
    }
    if !seen.insert((id, depth)) {
        return true;
    }
    let Some(obj) = dag.as_object(id) else {
        return false;
    };
    let Some((ty, optional)) = kind(dag, id) else {
        return false;
    };
    if depth == 0 && (ty != kw::OBJECT || optional) {
        return false;
    }
    if !obj.keys().all(|k| match k {
        kw::TYPE => true,
        kw::SCHEMA => depth == 0,
        kw::PROPERTIES | kw::REQUIRED | kw::ADDITIONAL_PROPERTIES => ty == kw::OBJECT,
        kw::ITEMS => ty == kw::ARRAY,
        _ => false,
    }) {
        return false;
    }
    match ty {
        kw::BOOLEAN | kw::INTEGER | kw::NUMBER | kw::STRING | kw::NULL => true,
        kw::ARRAY => {
            let Some(items) = dag.get(id, kw::ITEMS) else {
                return false;
            };
            // Preserve the shipped nullable-empty-array preparation rule.
            if dag.as_object(items).is_some_and(|o| o.is_empty()) {
                !optional
            } else {
                admitted(dag, items, depth + 1, seen)
            }
        }
        kw::OBJECT => {
            if let Some(values) = dag.get(id, kw::ADDITIONAL_PROPERTIES) {
                return depth != 0 && obj.len() == 2 && admitted(dag, values, depth + 1, seen);
            }
            if let Some(req) = dag.get(id, kw::REQUIRED) {
                if !dag
                    .as_array(req)
                    .is_some_and(|r| r.iter().all(|&k| dag.as_sym(k).is_some()))
                {
                    return false;
                }
            }
            let Some(props) = dag.get(id, kw::PROPERTIES) else {
                return depth != 0;
            };
            let Some(props) = dag.as_object(props) else {
                return false;
            };
            (depth != 0 || !props.is_empty())
                && props.iter().all(|(key, field)| {
                    // The converter resolves definition pointers even in field names.
                    !dag.name(key).starts_with("#/") && admitted(dag, field, depth + 1, seen)
                })
        }
        _ => false,
    }
}

fn kind(dag: &Dag, id: Id) -> Option<(Sym, bool)> {
    let ty = dag.get(id, kw::TYPE)?;
    if let Some(sym) = dag.as_sym(ty) {
        return Some((sym, false));
    }
    let &[a, b] = dag.as_array(ty)? else {
        return None;
    };
    let inner = match (dag.as_sym(a)?, dag.as_sym(b)?) {
        (kw::NULL, kw::NULL) => return None,
        (kw::NULL, t) | (t, kw::NULL) => t,
        _ => return None,
    };
    Some((inner, true))
}

struct Writer<'a> {
    dag: &'a Dag,
    names: FxHashSet<(String, String)>,
    collision: bool,
}

impl Writer<'_> {
    fn field_type(&mut self, id: Id, parent: &str, name: &str, ns: &str, required: bool) -> Value {
        let dag = self.dag;
        let (ty, optional) = kind(dag, id).expect("admitted schema");
        let value = match ty {
            kw::NULL if !required => return Value::Array(vec!["null".into()]),
            kw::NULL => "null".into(),
            kw::BOOLEAN => "boolean".into(),
            kw::INTEGER => "int".into(),
            kw::NUMBER => "float".into(),
            kw::STRING => "string".into(),
            kw::ARRAY => {
                let items = dag.get(id, kw::ITEMS).unwrap();
                let inner = if dag.as_object(items).unwrap().is_empty() {
                    "null".into()
                } else {
                    self.field_type(items, parent, name, ns, true)
                };
                create_array_type(inner)
            }
            kw::OBJECT => match dag.get(id, kw::ADDITIONAL_PROPERTIES) {
                Some(values) => {
                    let inner =
                        self.field_type(values, parent, &format!("{name}_values"), ns, true);
                    create_map_type(inner, Some(name))
                }
                None => self.record(id, if name.is_empty() { parent } else { name }, ns),
            },
            _ => unreachable!("admitted schema"),
        };
        if optional || !required {
            nullable(value)
        } else {
            value
        }
    }

    fn record(&mut self, id: Id, raw: &str, ns: &str) -> Value {
        let dag = self.dag;
        let name = avro_name(raw);
        let child_ns = format!("{ns}.{name}_types");
        let required = dag
            .get(id, kw::REQUIRED)
            .and_then(|r| dag.as_array(r))
            .unwrap_or_default();
        let index = (required.len() > 8).then(|| {
            required
                .iter()
                .filter_map(|&s| dag.as_sym(s))
                .collect::<FxHashSet<_>>()
        });
        let mut fields = Vec::new();
        if let Some(props) = dag.get(id, kw::PROPERTIES).and_then(|p| dag.as_object(p)) {
            fields.reserve(props.len());
            for (key, child) in props.iter() {
                let req = match &index {
                    Some(set) => set.contains(&key),
                    None => required.iter().any(|&s| dag.is_sym(s, key)),
                };
                let field = dag.name(key);
                let ty = self.field_type(child, &name, field, &child_ns, req);
                fields.push(object([("name", field.into()), ("type", ty)]));
            }
        }
        let record = create_avro_record(&name, ns, fields);
        self.collision |= !self.names.insert((ns.to_owned(), name));
        record
    }
}

pub(super) fn compile(dag: &Dag, root: Id) -> Option<Value> {
    if !admitted(dag, root, 0, &mut FxHashSet::default()) {
        return None;
    }
    let mut writer = Writer {
        dag,
        names: FxHashSet::default(),
        collision: false,
    };
    let mut record = writer.record(root, "document", "genson");
    if writer.collision {
        disambiguate_named_types(std::slice::from_mut(&mut record));
        adjust_resolved_dependencies(&mut record);
    }
    Some(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{infer_json_schema_from_strings, SchemaInferenceConfig};

    fn compare(rows: &[&str], accepted: bool) {
        let config = SchemaInferenceConfig {
            map_threshold: 1000,
            wrap_scalars: false,
            ..Default::default()
        };
        let reference = infer_json_schema_from_strings(rows, config.clone()).unwrap();
        let expected = reference.to_avro_schema("genson", Some(""), Some(""), false);
        let mut dag = Dag::new();
        let root = dag.intern_value(&reference.schema);
        let direct = compile(&dag, root);
        assert_eq!(direct.is_some(), accepted, "{}", reference.schema);
        if let Some(record) = direct {
            assert_eq!(record.to_string(), expected.to_string());
        }
        let result = infer_json_schema_from_strings(
            rows,
            SchemaInferenceConfig {
                avro: true,
                ..config
            },
        )
        .unwrap();
        assert_eq!(result.processed_count, reference.processed_count);
        assert_eq!(result.schema.to_string(), expected.to_string());
    }

    #[test]
    fn record_bytes() {
        compare(
            &[r#"{"a":true,"b":3.5,"c":null,"d":[],"e":[{"x":1}],"f":{},"g":""}"#],
            true,
        );
        compare(&[r#"{"a":1,"b":null,"c":"x"}"#, r#"{"a":null}"#], true);
        compare(
            &[r#"{"a-":{"x":2},"a_":{"x":1},"a_1":{"v":1},"中":{"a":1},"é":{"b":false}}"#],
            true,
        );
        compare(
            &[r#"{"":{"":1},"1-a":{"v":2},"type":{"required":false}}"#],
            true,
        );
    }

    #[test]
    fn maps_and_nullable_records() {
        let schema = serde_json::json!({
            "type": "object", "properties": {
                "map": {"type": "object", "additionalProperties": {
                    "type": "array", "items": {
                        "type": ["null","object"], "properties": {"a": {"type": "integer"}}
                    }
                }},
                "optional": {"type": ["string","null"]},
                "null": {"type": "null"}
            }
        });
        let mut dag = Dag::new();
        let root = dag.intern_value(&schema);
        let direct = compile(&dag, root).unwrap();
        let expected = crate::SchemaInferenceResult {
            schema,
            processed_count: 1,
        }
        .to_avro_schema("genson", Some(""), Some(""), false);
        assert_eq!(direct.to_string(), expected.to_string());
    }

    #[test]
    fn unsupported_shapes_use_the_converter() {
        compare(&[r##"{"a":{"#/$defs/x":1}}"##], false);
        compare(&[r#"{"v":"s"}"#, r#"{"v":3}"#], false);
        compare(&[r#"{"a":[]}"#, r#"{"a":null}"#], false);
        compare(&["{}"], false);
        let deep = format!(r#"{{"v":{}42{}}}"#, "[".repeat(36), "]".repeat(36));
        compare(&[&deep], false);
    }
}
