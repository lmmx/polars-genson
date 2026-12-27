use crate::model::{
    default_array_kw_order, default_map_kw_order, default_record_kw_order, reorder_unions, Config,
    ForceKind, JSchema, TypeAtom,
};

/// Exact mirror of `is_object_type` (`map_inference.rs:225-233`).
pub fn is_object_type(ts: &[TypeAtom]) -> bool {
    matches!(
        ts,
        [TypeAtom::Object] | [TypeAtom::Null, TypeAtom::Object] | [TypeAtom::Object, TypeAtom::Null]
    )
}

/// Returns `Some(nullable)` iff `s` is a bare/empty object schema (fixes `model.rs:1681-1688`).
pub fn bare_object_nullable(s: &JSchema) -> Option<bool> {
    match s {
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Object] => Some(false),
        JSchema::TypeOnly(ts)
            if ts == &[TypeAtom::Null, TypeAtom::Object]
                || ts == &[TypeAtom::Object, TypeAtom::Null] =>
        {
            Some(true)
        }
        JSchema::Record {
            nullable,
            props: None,
            ..
        } => Some(*nullable),
        JSchema::Record {
            nullable,
            props: Some(ps),
            ..
        } if ps.is_empty() => Some(*nullable),
        _ => None,
    }
}

pub fn is_empty_record_schema_full(s: &JSchema) -> bool {
    bare_object_nullable(s).is_some()
}

pub fn is_object_schema_full(s: &JSchema) -> bool {
    matches!(s, JSchema::Record { props: Some(_), .. })
}

pub fn convert_bare_object_to_map(s: &JSchema) -> Option<JSchema> {
    bare_object_nullable(s).map(|nb| JSchema::Map {
        nullable: nb,
        values: Box::new(JSchema::TypeOnly(vec![TypeAtom::Null])),
        kw_order: default_map_kw_order(),
    })
}

fn schema_types_local(s: &JSchema) -> Vec<TypeAtom> {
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

fn base_type_atom_local(s: &JSchema) -> Option<TypeAtom> {
    match schema_types_local(s).as_slice() {
        [t] => Some(*t),
        [TypeAtom::Null, t] | [t, TypeAtom::Null] => Some(*t),
        _ => None,
    }
}

fn is_scalar_schema_local(s: &JSchema) -> bool {
    base_type_atom_local(s).is_some_and(TypeAtom::is_scalar)
}

fn is_null_schema_local(s: &JSchema) -> bool {
    matches!(s, JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null])
}

fn is_array_like(s: &JSchema) -> bool {
    matches!(s, JSchema::Array { .. })
        || matches!(s, JSchema::TypeOnly(ts) if ts == &[TypeAtom::Array])
}

fn has_single_type(s: &JSchema) -> bool {
    schema_types_local(s).len() == 1
}

fn non_empty_array_items(s: &JSchema) -> Option<JSchema> {
    match s {
        JSchema::Array {
            items: Some(it), ..
        } if !matches!(**it, JSchema::Empty) => Some((**it).clone()),
        _ => None,
    }
}

fn has_typed_null(s: &JSchema) -> bool {
    let ts = schema_types_local(s);
    ts.len() >= 2 && ts.contains(&TypeAtom::Null)
}

fn normalise_nullable_local(s: &JSchema) -> JSchema {
    s.clone()
}

fn non_null_view_local(s: &JSchema) -> JSchema {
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

/// Exact shipped `make_nullable` (`unification.rs:754-767`): leaves multi-type arrays unchanged.
pub fn make_nullable_shipped(s: &JSchema) -> JSchema {
    match s {
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null] => s.clone(),
        JSchema::TypeOnly(ts) if ts.len() == 1 => JSchema::TypeOnly(vec![TypeAtom::Null, ts[0]]),
        JSchema::TypeOnly(_) => s.clone(),
        JSchema::Array { items, kw_order, .. } => JSchema::Array {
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
        JSchema::MultiType { .. } => s.clone(),
        other => JSchema::AnyOf(vec![JSchema::TypeOnly(vec![TypeAtom::Null]), other.clone()]),
    }
}

/// Clean intended `make_nullable`: prepends `null` on multi-type arrays when absent.
pub fn make_nullable_clean(s: &JSchema) -> JSchema {
    match s {
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null] => s.clone(),
        JSchema::TypeOnly(ts) if ts.len() == 1 => JSchema::TypeOnly(vec![TypeAtom::Null, ts[0]]),
        JSchema::TypeOnly(ts) => {
            if ts.contains(&TypeAtom::Null) {
                s.clone()
            } else {
                let mut out = vec![TypeAtom::Null];
                out.extend_from_slice(ts);
                JSchema::TypeOnly(out)
            }
        }
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            kw_order,
        } => {
            if types.contains(&TypeAtom::Null) {
                s.clone()
            } else {
                let mut out = vec![TypeAtom::Null];
                out.extend_from_slice(types);
                JSchema::MultiType {
                    types: out,
                    props: props.clone(),
                    required: required.clone(),
                    items: items.clone(),
                    additional_props: additional_props.clone(),
                    kw_order: kw_order.clone(),
                }
            }
        }
        _ => make_nullable_shipped(s),
    }
}

fn make_nullable_with(clean_null: bool, s: &JSchema) -> JSchema {
    if clean_null {
        make_nullable_clean(s)
    } else {
        make_nullable_shipped(s)
    }
}

pub fn kinds_clash(cfg: &Config, kinds: &[TypeAtom]) -> bool {
    let has_num_or_bool = kinds
        .iter()
        .any(|t| matches!(t, TypeAtom::Integer | TypeAtom::Number | TypeAtom::Boolean));
    let coerced = cfg.coerce_strings && has_num_or_bool;
    let mut deduped: Vec<TypeAtom> = Vec::new();
    for &t in kinds {
        if t == TypeAtom::Null || (coerced && t == TypeAtom::String) {
            continue;
        }
        if !deduped.contains(&t) {
            deduped.push(t);
        }
    }
    deduped.len() >= 2
        && !deduped
            .iter()
            .all(|t| matches!(t, TypeAtom::Integer | TypeAtom::Number))
}

fn type_union_clashes(cfg: &Config, s: &JSchema) -> bool {
    match s {
        JSchema::TypeOnly(ts) => ts.len() >= 2 && kinds_clash(cfg, ts),
        JSchema::MultiType { types, .. } => types.len() >= 2 && kinds_clash(cfg, types),
        _ => false,
    }
}

fn type_union_branches(s: &JSchema) -> Option<Vec<JSchema>> {
    let (types, props, req, items, ap) = match s {
        JSchema::TypeOnly(ts) => (ts, &None, &None, &None, &None),
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            ..
        } => (types, props, required, items, additional_props),
        _ => return None,
    };
    if types.iter().filter(|&&t| t != TypeAtom::Null).count() < 2 {
        return None;
    }
    let mut sorted = types.clone();
    sorted.sort_by_key(|t| t.rank());
    Some(
        sorted
            .into_iter()
            .map(|t| match t {
                TypeAtom::Object => {
                    if let Some(v) = ap {
                        JSchema::Map {
                            nullable: false,
                            values: Box::new((**v).clone()),
                            kw_order: default_map_kw_order(),
                        }
                    } else if let Some(ps) = props {
                        JSchema::Record {
                            nullable: false,
                            props: Some(ps.clone()),
                            required: req.clone(),
                            kw_order: default_record_kw_order(true, req.is_some()),
                        }
                    } else {
                        JSchema::TypeOnly(vec![TypeAtom::Object])
                    }
                }
                TypeAtom::Array => {
                    if let Some(it) = items {
                        JSchema::Array {
                            nullable: false,
                            items: Some(it.clone()),
                            kw_order: default_array_kw_order(true),
                        }
                    } else {
                        JSchema::TypeOnly(vec![TypeAtom::Array])
                    }
                }
                other => JSchema::TypeOnly(vec![other]),
            })
            .collect(),
    )
}

fn union_branches_aux(fuel: usize, cfg: &Config, s: &JSchema, out: &mut Vec<JSchema>) {
    if fuel == 0 {
        out.push(s.clone());
        return;
    }
    match s {
        JSchema::AnyOf(bs) => {
            for b in bs {
                union_branches_aux(fuel - 1, cfg, b, out);
            }
        }
        other if type_union_clashes(cfg, other) => {
            if let Some(brs) = type_union_branches(other) {
                out.extend(brs);
            } else {
                out.push(other.clone());
            }
        }
        other => out.push(other.clone()),
    }
}

fn without_null(s: &JSchema) -> (Option<JSchema>, bool) {
    let inner = normalise_nullable_local(s);
    let wrapped = inner != *s;
    match &inner {
        JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null] => (None, true),
        JSchema::TypeOnly(ts) if ts.contains(&TypeAtom::Null) => {
            let rest: Vec<TypeAtom> = ts.iter().copied().filter(|&t| t != TypeAtom::Null).collect();
            if rest.is_empty() {
                (None, true)
            } else {
                (Some(JSchema::TypeOnly(rest)), true)
            }
        }
        JSchema::Array {
            nullable: true,
            items,
            kw_order,
        } => (
            Some(JSchema::Array {
                nullable: false,
                items: items.clone(),
                kw_order: kw_order.clone(),
            }),
            true,
        ),
        JSchema::Record {
            nullable: true,
            props,
            required,
            kw_order,
        } => (
            Some(JSchema::Record {
                nullable: false,
                props: props.clone(),
                required: required.clone(),
                kw_order: kw_order.clone(),
            }),
            true,
        ),
        JSchema::Map {
            nullable: true,
            values,
            kw_order,
        } => (
            Some(JSchema::Map {
                nullable: false,
                values: values.clone(),
                kw_order: kw_order.clone(),
            }),
            true,
        ),
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            kw_order,
        } if types.contains(&TypeAtom::Null) => {
            let rest: Vec<TypeAtom> = types
                .iter()
                .copied()
                .filter(|&t| t != TypeAtom::Null)
                .collect();
            match rest.as_slice() {
                [] => (None, true),
                [TypeAtom::Object] => {
                    if let Some(v) = additional_props {
                        (
                            Some(JSchema::Map {
                                nullable: false,
                                values: Box::new((**v).clone()),
                                kw_order: default_map_kw_order(),
                            }),
                            true,
                        )
                    } else {
                        (
                            Some(JSchema::Record {
                                nullable: false,
                                props: props.clone(),
                                required: required.clone(),
                                kw_order: default_record_kw_order(
                                    props.is_some(),
                                    required.is_some(),
                                ),
                            }),
                            true,
                        )
                    }
                }
                [TypeAtom::Array] => (
                    Some(JSchema::Array {
                        nullable: false,
                        items: items.clone(),
                        kw_order: default_array_kw_order(items.is_some()),
                    }),
                    true,
                ),
                [t] => (Some(JSchema::TypeOnly(vec![*t])), true),
                _ => (
                    Some(JSchema::MultiType {
                        types: rest,
                        props: props.clone(),
                        required: required.clone(),
                        items: items.clone(),
                        additional_props: additional_props.clone(),
                        kw_order: kw_order.clone(),
                    }),
                    true,
                ),
            }
        }
        _ => (Some(inner), wrapped),
    }
}

fn contains_anyof(s: &JSchema) -> bool {
    match s {
        JSchema::AnyOf(_) => true,
        JSchema::Array {
            items: Some(it), ..
        } => contains_anyof(it),
        JSchema::Record {
            props: Some(ps), ..
        } => ps.iter().any(|(_, v)| contains_anyof(v)),
        JSchema::Map { values, .. } => contains_anyof(values),
        JSchema::MultiType {
            props,
            items,
            additional_props,
            ..
        } => {
            props
                .as_ref()
                .is_some_and(|ps| ps.iter().any(|(_, v)| contains_anyof(v)))
                || items.as_ref().is_some_and(|i| contains_anyof(i))
                || additional_props
                    .as_ref()
                    .is_some_and(|a| contains_anyof(a))
        }
        _ => false,
    }
}

fn schemas_compatible_full(clean_null: bool, a: &JSchema, b: &JSchema) -> Option<JSchema> {
    if a == b {
        Some(a.clone())
    } else if is_null_schema_local(a) {
        if is_null_schema_local(b) {
            Some(b.clone())
        } else {
            Some(make_nullable_with(clean_null, b))
        }
    } else if is_null_schema_local(b) {
        if is_null_schema_local(a) {
            Some(a.clone())
        } else {
            Some(make_nullable_with(clean_null, a))
        }
    } else if non_null_view_local(a) == non_null_view_local(b) {
        Some(make_nullable_with(clean_null, &non_null_view_local(a)))
    } else {
        None
    }
}

fn unify_scalar_schemas_full(clean_null: bool, schemas: &[JSchema]) -> Option<JSchema> {
    if schemas.is_empty() {
        return None;
    }
    let bts: Option<Vec<TypeAtom>> = schemas.iter().map(base_type_atom_local).collect();
    let bts = bts?;
    let first = *bts.first()?;
    if bts[1..].iter().all(|&t| t == first) {
        Some(make_nullable_with(
            clean_null,
            &JSchema::TypeOnly(vec![first]),
        ))
    } else {
        None
    }
}

fn try_mixed_scalar_promo_full(a: &JSchema, b: &JSchema, field_name: &str) -> Option<JSchema> {
    let ta = base_type_atom_local(a)?;
    let tb = base_type_atom_local(b)?;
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

fn add_field_schema(fields: &mut Vec<(String, Vec<JSchema>)>, name: &str, sch: JSchema) {
    if let Some((_, vs)) = fields.iter_mut().find(|(k, _)| k == name) {
        vs.push(sch);
    } else {
        fields.push((name.to_string(), vec![sch]));
    }
}

fn inc_count(counts: &mut Vec<(String, usize)>, name: &str) {
    if let Some((_, c)) = counts.iter_mut().find(|(k, _)| k == name) {
        *c += 1;
    } else {
        counts.push((name.to_string(), 1));
    }
}

fn get_count(counts: &[(String, usize)], name: &str) -> usize {
    counts
        .iter()
        .find(|(k, _)| k == name)
        .map_or(0, |(_, c)| *c)
}

pub fn promotion_field_name(path: &[String]) -> String {
    path.iter()
        .rev()
        .find(|s| !s.is_empty() && s.as_str() != "items" && s.as_str() != "additionalProperties")
        .cloned()
        .unwrap_or_else(|| "value".to_string())
}

pub fn is_map_schema_full(s: &JSchema) -> bool {
    matches!(s, JSchema::Map { .. })
}

fn has_strict_array_type(s: &JSchema) -> bool {
    matches!(s, JSchema::Array { nullable: false, .. })
        || matches!(s, JSchema::TypeOnly(ts) if ts == &[TypeAtom::Array])
}

fn strict_array_items(s: &JSchema) -> Option<JSchema> {
    match s {
        JSchema::Array {
            nullable: false,
            items: Some(it),
            ..
        } => Some((**it).clone()),
        _ => None,
    }
}

fn is_null_values_local(s: &JSchema) -> bool {
    matches!(s, JSchema::TypeOnly(ts) if ts == &[TypeAtom::Null])
}

pub fn needs_scalar_promo(cfg: &Config, schemas: &[JSchema]) -> bool {
    cfg.wrap_scalars
        && ((schemas.iter().any(is_scalar_schema_local)
            && schemas.iter().any(is_object_schema_full))
            || (schemas.iter().any(is_array_like) && schemas.iter().any(|s| !is_array_like(s))))
}

fn unify_map_schemas_full(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if schemas.is_empty() || fuel == 0 {
        return None;
    }
    let aps: Option<Vec<JSchema>> = schemas
        .iter()
        .map(|s| match normalise_nullable_local(s) {
            JSchema::Map { values, .. } => Some(*values),
            _ => None,
        })
        .collect();
    let aps = aps?;
    let (nulls, typed): (Vec<JSchema>, Vec<JSchema>) =
        aps.into_iter().partition(is_null_values_local);
    let val = if typed.is_empty() {
        JSchema::TypeOnly(vec![TypeAtom::Null])
    } else {
        let u = check_unifiable_d3(fuel, cfg, clean_null, field_name, &typed)?;
        if nulls.is_empty() {
            u
        } else {
            make_nullable_with(clean_null, &u)
        }
    };
    Some(JSchema::Map {
        nullable: false,
        values: Box::new(val),
        kw_order: default_map_kw_order(),
    })
}

fn unify_maps_beside_null_values_full(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    a: &JSchema,
    b: &JSchema,
) -> Option<JSchema> {
    match (normalise_nullable_local(a), normalise_nullable_local(b)) {
        (
            JSchema::Map {
                nullable: nba,
                values: va,
                ..
            },
            JSchema::Map {
                nullable: nbb,
                values: vb,
                ..
            },
        ) => {
            if !(is_null_values_local(&va)
                || is_null_values_local(&vb)
                || non_null_view_local(&va) == non_null_view_local(&vb))
            {
                return None;
            }
            let m =
                unify_map_schemas_full(fuel, cfg, clean_null, field_name, &[a.clone(), b.clone()])?;
            Some(if nba || nbb {
                make_nullable_with(clean_null, &m)
            } else {
                m
            })
        }
        _ => None,
    }
}

fn unify_field_halves_full(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 {
        return None;
    }
    if schemas.len() < 10 {
        return unify_field_seq_d3(fuel, cfg, clean_null, field_name, schemas);
    }
    let mid = schemas.len() / 2;
    let l = unify_field_halves_full(fuel, cfg, clean_null, field_name, &schemas[..mid])?;
    let r = unify_field_halves_full(fuel, cfg, clean_null, field_name, &schemas[mid..])?;
    check_unifiable_d3(fuel, cfg, clean_null, field_name, &[l, r])
}

pub fn unify_field_schemas_full(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if needs_scalar_promo(cfg, schemas) || schemas.len() < 50 {
        unify_field_seq_d3(fuel, cfg, clean_null, field_name, schemas)
    } else {
        unify_field_halves_full(fuel, cfg, clean_null, field_name, schemas)
    }
}

fn check_unifiable_d3(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 || schemas.is_empty() {
        return None;
    }
    let f = fuel - 1;
    // 1. All arrays
    if schemas
        .iter()
        .all(|s| is_array_like(&normalise_nullable_local(s)))
    {
        let non_empty: Vec<JSchema> = schemas
            .iter()
            .filter_map(|s| non_empty_array_items(&normalise_nullable_local(s)))
            .collect();
        return match non_empty.as_slice() {
            [] => Some(JSchema::Array {
                nullable: false,
                items: None,
                kw_order: default_array_kw_order(false),
            }),
            [only] => Some(JSchema::Array {
                nullable: false,
                items: Some(Box::new(only.clone())),
                kw_order: default_array_kw_order(true),
            }),
            its => check_unifiable_item_d3(f, cfg, clean_null, field_name, its).map(|u| {
                JSchema::Array {
                    nullable: false,
                    items: Some(Box::new(u)),
                    kw_order: default_array_kw_order(true),
                }
            }),
        };
    }
    // 2. All maps or empty records (all empty records -> map(string))
    if schemas.iter().all(|s| {
        let sn = normalise_nullable_local(s);
        is_map_schema_full(&sn) || is_empty_record_schema_full(&sn)
    }) {
        let maps: Vec<JSchema> = schemas
            .iter()
            .filter(|s| is_map_schema_full(&normalise_nullable_local(s)))
            .cloned()
            .collect();
        if maps.is_empty() {
            return Some(JSchema::Map {
                nullable: false,
                values: Box::new(JSchema::TypeOnly(vec![TypeAtom::String])),
                kw_order: default_map_kw_order(),
            });
        }
        return unify_map_schemas_full(f, cfg, clean_null, field_name, &maps);
    }
    // 3. All records or empty records
    if schemas.iter().all(|s| {
        let sn = normalise_nullable_local(s);
        is_object_schema_full(&sn) || is_empty_record_schema_full(&sn)
    }) {
        let n = schemas.len();
        let mut fields: Vec<(String, Vec<JSchema>)> = Vec::new();
        let mut counts: Vec<(String, usize)> = Vec::new();
        let mut req_in: Vec<(String, usize)> = Vec::new();
        let mut deferred: Vec<(String, JSchema)> = Vec::new();
        for s in schemas {
            if let JSchema::Record {
                required: Some(rs), ..
            } = s
            {
                for k in rs {
                    inc_count(&mut req_in, k);
                }
            }
            let sn = normalise_nullable_local(s);
            let pl = match &sn {
                JSchema::Record {
                    props: Some(ps), ..
                } => ps.as_slice(),
                other if is_empty_record_schema_full(other) => &[],
                _ => return None,
            };
            for (k, v) in pl {
                inc_count(&mut counts, k);
                let vn = normalise_nullable_local(v);
                if let JSchema::AnyOf(bs) = &vn {
                    if let Some(u) = unify_anyof_full_aux(f, cfg, clean_null, k, bs) {
                        deferred.push((k.clone(), u));
                        continue;
                    }
                }
                add_field_schema(&mut fields, k, vn);
            }
        }
        for (k, u) in deferred {
            add_field_schema(&mut fields, &k, u);
        }
        let mut entries: Vec<(String, usize, usize, JSchema)> = Vec::new();
        for (k, vs) in fields {
            let u = unify_field_schemas_full(f, cfg, clean_null, &k, &vs)?;
            entries.push((k.clone(), get_count(&counts, &k), get_count(&req_in, &k), u));
        }
        let (in_all, in_some): (Vec<_>, Vec<_>) =
            entries.into_iter().partition(|(_, c, _, _)| *c == n);
        let req: Vec<String> = in_all
            .iter()
            .filter(|(_, _, rc, _)| *rc == n)
            .map(|(k, _, _, _)| k.clone())
            .collect();
        let mut props: Vec<(String, JSchema)> = in_all
            .into_iter()
            .map(|(k, _, rc, u)| {
                if rc == n {
                    (k, u)
                } else {
                    (k, make_nullable_with(clean_null, &u))
                }
            })
            .collect();
        props.extend(
            in_some
                .into_iter()
                .map(|(k, _, _, u)| (k, make_nullable_with(clean_null, &u))),
        );
        let has_r = !req.is_empty();
        return Some(JSchema::Record {
            nullable: false,
            props: Some(props),
            required: if has_r { Some(req) } else { None },
            kw_order: default_record_kw_order(true, has_r),
        });
    }
    // 4. All scalars
    if schemas
        .iter()
        .all(|s| is_scalar_schema_local(&normalise_nullable_local(s)))
    {
        let norm: Vec<JSchema> = schemas.iter().map(normalise_nullable_local).collect();
        return unify_scalar_schemas_full(clean_null, &norm);
    }
    None
}

fn check_unifiable_item_d3(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 {
        return None;
    }
    let f = fuel - 1;
    if let Some(u) = check_unifiable_d3(f, cfg, clean_null, field_name, schemas) {
        return Some(u);
    }
    let recs_and_scalars = schemas.iter().all(|s| {
        is_scalar_schema_local(s) || is_object_schema_full(s) || is_empty_record_schema_full(s)
    });
    let arrs_and_others =
        schemas.iter().any(is_array_like) && schemas.iter().any(|s| !is_array_like(s));
    if !(cfg.wrap_scalars && (recs_and_scalars || arrs_and_others)) {
        return None;
    }
    unify_anyof_full_aux(f, cfg, clean_null, field_name, schemas)
}

fn unify_field_seq_d3(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 {
        return None;
    }
    let f = fuel - 1;
    let (first, rest) = schemas.split_first()?;
    let mut acc = first.clone();
    for s in rest {
        if acc == *s {
            continue;
        }
        if let Some(u) = schemas_compatible_full(clean_null, &acc, s) {
            acc = u;
            continue;
        }
        if let Some(m) =
            unify_maps_beside_null_values_full(f, cfg, clean_null, field_name, &acc, s)
        {
            acc = m;
            continue;
        }
        let rec_like = |x: &JSchema| is_object_schema_full(x) || is_empty_record_schema_full(x);
        if (is_array_like(&acc) && is_array_like(s)) || (rec_like(&acc) && rec_like(s)) {
            acc = check_unifiable_d3(f, cfg, clean_null, field_name, &[acc, s.clone()])?;
            continue;
        }
        if !cfg.wrap_scalars {
            return None;
        }
        if is_object_schema_full(&acc) && is_scalar_schema_local(s) {
            let tb = base_type_atom_local(s)?;
            let wk = Config::promoted_scalar_key(field_name, tb.name());
            let prom = JSchema::Record {
                nullable: false,
                props: Some(vec![(wk, s.clone())]),
                required: None,
                kw_order: default_record_kw_order(true, false),
            };
            acc = match check_unifiable_d3(f, cfg, clean_null, field_name, &[acc, prom])? {
                JSchema::Record {
                    nullable, props, ..
                } => JSchema::Record {
                    nullable,
                    kw_order: default_record_kw_order(props.is_some(), false),
                    props,
                    required: None,
                },
                other => other,
            };
        } else if is_object_schema_full(s) && is_scalar_schema_local(&acc) {
            let ta = base_type_atom_local(&acc)?;
            let wk = Config::promoted_scalar_key(field_name, ta.name());
            let prom = JSchema::Record {
                nullable: false,
                props: Some(vec![(wk, acc)]),
                required: None,
                kw_order: default_record_kw_order(true, false),
            };
            acc = match check_unifiable_d3(f, cfg, clean_null, field_name, &[s.clone(), prom])? {
                JSchema::Record {
                    nullable, props, ..
                } => JSchema::Record {
                    nullable,
                    kw_order: default_record_kw_order(props.is_some(), false),
                    props,
                    required: None,
                },
                other => other,
            };
        } else if is_scalar_schema_local(&acc) && is_scalar_schema_local(s) {
            acc = try_mixed_scalar_promo_full(&acc, s, field_name)?;
        } else {
            acc = unify_anyof_full_aux(f, cfg, clean_null, field_name, &[acc, s.clone()])?;
        }
    }
    Some(acc)
}

fn unify_into_array_aux(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 {
        return None;
    }
    let f = fuel - 1;
    let mut arrs = Vec::new();
    let mut oth = Vec::new();
    let mut nullable = false;
    for s in schemas {
        let (sw, has_n) = without_null(s);
        nullable |= has_n;
        match sw {
            None => {}
            Some(s_inner) if !has_single_type(&s_inner) => return None,
            Some(s_inner) if is_array_like(&s_inner) => arrs.push(s_inner),
            Some(s_inner) => oth.push(s_inner),
        }
    }
    if arrs.is_empty() || oth.is_empty() {
        return None;
    }
    let mut null_items = false;
    let mut items: Vec<JSchema> = Vec::new();
    for a in &arrs {
        if let Some(it) = non_empty_array_items(a) {
            if is_null_schema_local(&it) {
                null_items = true;
            } else {
                items.push(it);
            }
        }
    }
    items.extend(oth);
    let unified = match items.as_slice() {
        [only] => only.clone(),
        _ => check_unifiable_d3(f, cfg, clean_null, "", &items)
            .or_else(|| unify_anyof_full_aux(f, cfg, clean_null, "", &items))?,
    };
    let it_inner = if null_items {
        make_nullable_with(clean_null, &unified)
    } else {
        unified
    };
    let arr = JSchema::Array {
        nullable: false,
        items: Some(Box::new(it_inner)),
        kw_order: default_array_kw_order(true),
    };
    Some(if nullable {
        JSchema::AnyOf(vec![arr, JSchema::TypeOnly(vec![TypeAtom::Null])])
    } else {
        arr
    })
}

fn unify_anyof_full_aux(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    schemas: &[JSchema],
) -> Option<JSchema> {
    if fuel == 0 || !cfg.wrap_scalars {
        return None;
    }
    let f = fuel - 1;
    let needs_flat = schemas
        .iter()
        .any(|s| matches!(s, JSchema::AnyOf(_)) || type_union_clashes(cfg, s));
    let flat_owned: Vec<JSchema>;
    let flat: &[JSchema] = if needs_flat {
        let mut out = Vec::new();
        for s in schemas {
            union_branches_aux(f + 1, cfg, s, &mut out);
        }
        flat_owned = out;
        &flat_owned
    } else {
        schemas
    };
    if let Some(arr) = unify_into_array_aux(f, cfg, clean_null, flat) {
        return Some(arr);
    }
    let nullable = flat.iter().any(is_null_schema_local);
    let non_null: Vec<JSchema> = flat
        .iter()
        .filter(|s| !is_null_schema_local(s))
        .cloned()
        .collect();
    if nullable && non_null.len() >= 2 {
        if let Some(u) = check_unifiable_d3(f, cfg, clean_null, field_name, &non_null) {
            return Some(make_nullable_with(clean_null, &u));
        }
    }
    let all_numeric = non_null.len() >= 2
        && non_null.iter().all(|s| {
            matches!(
                base_type_atom_local(s),
                Some(TypeAtom::Integer | TypeAtom::Number)
            )
        });
    if all_numeric {
        let any_null = nullable || non_null.iter().any(has_typed_null);
        let w = JSchema::TypeOnly(vec![TypeAtom::Number]);
        return Some(if any_null {
            make_nullable_with(clean_null, &w)
        } else {
            w
        });
    }
    let has_scalars = flat.iter().any(is_scalar_schema_local);
    let has_objects = flat
        .iter()
        .any(|s| is_object_schema_full(s) || is_empty_record_schema_full(s));
    let scalar_kinds: Vec<TypeAtom> = flat
        .iter()
        .filter_map(|s| {
            base_type_atom_local(&normalise_nullable_local(s)).filter(|t| t.is_scalar())
        })
        .collect();
    if !has_scalars || !(has_objects || kinds_clash(cfg, &scalar_kinds)) {
        return None;
    }
    let promoted: Option<Vec<JSchema>> = non_null
        .iter()
        .map(|s| {
            if !is_scalar_schema_local(s) {
                Some(s.clone())
            } else {
                let t = base_type_atom_local(s)?;
                let wk = Config::promoted_scalar_key(field_name, t.name());
                Some(JSchema::Record {
                    nullable: false,
                    props: Some(vec![(wk, s.clone())]),
                    required: None,
                    kw_order: default_record_kw_order(true, false),
                })
            }
        })
        .collect();
    let promoted = promoted?;
    check_unifiable_d3(f, cfg, clean_null, field_name, &promoted).map(|u| {
        if nullable {
            make_nullable_with(clean_null, &u)
        } else {
            u
        }
    })
}

fn unify_rewritten_into_array(
    cfg: &Config,
    clean_null: bool,
    branches: &[JSchema],
) -> Option<JSchema> {
    if !cfg.wrap_scalars {
        return None;
    }
    unify_into_array_aux(16, cfg, clean_null, branches)
}

fn process_anyof_unions_aux(
    fuel: usize,
    cfg: &Config,
    clean_null: bool,
    field_name: &str,
    s: &JSchema,
) -> JSchema {
    if fuel == 0 {
        return s.clone();
    }
    let f = fuel - 1;
    match s {
        JSchema::AnyOf(bs) => {
            if let Some(u) = unify_anyof_full_aux(16, cfg, clean_null, field_name, bs) {
                process_anyof_unions_aux(f, cfg, clean_null, field_name, &u)
            } else {
                JSchema::AnyOf(
                    bs.iter()
                        .map(|b| process_anyof_unions_aux(f, cfg, clean_null, field_name, b))
                        .collect(),
                )
            }
        }
        JSchema::Record {
            nullable,
            props: Some(ps),
            required,
            kw_order,
        } => JSchema::Record {
            nullable: *nullable,
            props: Some(
                ps.iter()
                    .map(|(k, v)| (k.clone(), process_anyof_unions_aux(f, cfg, clean_null, k, v)))
                    .collect(),
            ),
            required: required.clone(),
            kw_order: kw_order.clone(),
        },
        JSchema::Array {
            nullable,
            items: Some(it),
            kw_order,
        } => JSchema::Array {
            nullable: *nullable,
            items: Some(Box::new(process_anyof_unions_aux(
                f, cfg, clean_null, field_name, it,
            ))),
            kw_order: kw_order.clone(),
        },
        JSchema::Map {
            nullable,
            values,
            kw_order,
        } => JSchema::Map {
            nullable: *nullable,
            values: Box::new(process_anyof_unions_aux(
                f, cfg, clean_null, field_name, values,
            )),
            kw_order: kw_order.clone(),
        },
        other => other.clone(),
    }
}

fn identical_record_values_local(props: &[(String, JSchema)]) -> Option<JSchema> {
    let (_, first) = props.first()?;
    if props.len() > 1
        && matches!(first, JSchema::Record { props: Some(_), .. })
        && props[1..].iter().all(|(_, v)| v == first)
    {
        Some(first.clone())
    } else {
        None
    }
}

/// D3-stage `rewrite_objects_full` matching `Genson.Layer2.rewriteObjectsFullAux`.
/// (Extended in D4; frozen `model::finalize_shipped` remains untouched.)
/// Exact `unified_values` (`map_inference.rs:569-629`).
pub fn unified_values_full(
    cfg: &Config,
    clean_null: bool,
    field_name: Option<&str>,
    props: &[(String, JSchema)],
) -> Option<JSchema> {
    let (_, first) = props.first()?;
    let fv = non_null_view_local(first);
    let fname = field_name.unwrap_or("");
    let raw = if props[1..].iter().all(|(_, v)| non_null_view_local(v) == fv) {
        Some(fv)
    } else if !cfg.unify_maps {
        None
    } else if props.iter().any(|(k, _)| cfg.is_no_unify(k)) {
        None
    } else {
        let children: Vec<JSchema> = props.iter().map(|(_, v)| v.clone()).collect();
        if children.iter().all(has_strict_array_type) {
            let items: Option<Vec<JSchema>> = children.iter().map(strict_array_items).collect();
            let items = items?;
            let path = vec![fname.to_string()];
            check_unifiable_item_d3(16, cfg, clean_null, &promotion_field_name(&path), &items).map(
                |u| JSchema::Array {
                    nullable: false,
                    items: Some(Box::new(u)),
                    kw_order: default_array_kw_order(true),
                },
            )
        } else {
            let path = vec![fname.to_string()];
            check_unifiable_d3(16, cfg, clean_null, &promotion_field_name(&path), &children)
        }
    };
    raw.map(|v| {
        if contains_anyof(&v) {
            process_anyof_unions_aux(8, cfg, clean_null, fname, &v)
        } else {
            v
        }
    })
}

pub fn rewrite_objects_full_aux(
    fuel: usize,
    cfg: &Config,
    path: &[String],
    field_name: Option<&str>,
    is_root: bool,
    clean_null: bool,
    s: &JSchema,
) -> JSchema {
    if fuel == 0 {
        return s.clone();
    }
    let rw_props = |ps: &[(String, JSchema)]| -> Vec<(String, JSchema)> {
        ps.iter()
            .map(|(k, v)| {
                let mut child_path = path.to_vec();
                child_path.push(k.clone());
                (
                    k.clone(),
                    rewrite_objects_full_aux(
                        fuel - 1,
                        cfg,
                        &child_path,
                        Some(k),
                        false,
                        clean_null,
                        v,
                    ),
                )
            })
            .collect()
    };

    // `force_field_types` runs BEFORE bare-object rule (`map_inference.rs:285-327`)
    match field_name.and_then(|n| cfg.lookup_force(n)) {
        Some(ForceKind::Map) => {
            let mut child_path = path.to_vec();
            child_path.push("additionalProperties".to_string());
            let vals = match s {
                JSchema::Map { values, .. } => rewrite_objects_full_aux(
                    fuel - 1,
                    cfg,
                    &child_path,
                    None,
                    false,
                    clean_null,
                    values,
                ),
                _ => JSchema::TypeOnly(vec![TypeAtom::Null]),
            };
            let nullable = schema_types_local(s).contains(&TypeAtom::Null);
            return JSchema::Map {
                nullable,
                values: Box::new(vals),
                kw_order: default_map_kw_order(),
            };
        }
        Some(ForceKind::Record) => {
            return match s {
                JSchema::Record {
                    nullable,
                    props: Some(ps),
                    required,
                    kw_order,
                } => JSchema::Record {
                    nullable: *nullable,
                    props: Some(rw_props(ps)),
                    required: required.clone(),
                    kw_order: kw_order.clone(),
                },
                other => other.clone(),
            };
        }
        None => {}
    }

    // `force_scalar_promotion` for scalar values (`map_inference.rs:270-284`)
    if let Some(name) = field_name {
        if cfg.is_forced_scalar(name) {
            if let Some(t) = base_type_atom_local(s) {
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

    // `type_union_clashes` (`map_inference.rs:330-341`)
    if type_union_clashes(cfg, s) {
        if let Some(brs) = type_union_branches(s) {
            if let Some(u) =
                unify_anyof_full_aux(16, cfg, clean_null, field_name.unwrap_or(""), &brs)
            {
                return rewrite_objects_full_aux(
                    fuel - 1, cfg, path, field_name, is_root, clean_null, &u,
                );
            }
        }
    }

    if let JSchema::AnyOf(bl) = s {
        if let Some(u) = unify_anyof_full_aux(16, cfg, clean_null, field_name.unwrap_or(""), bl) {
            return rewrite_objects_full_aux(
                fuel - 1, cfg, path, field_name, is_root, clean_null, &u,
            );
        }
        let rw_branches: Vec<JSchema> = bl
            .iter()
            .map(|b| rewrite_objects_full_aux(fuel - 1, cfg, path, field_name, false, clean_null, b))
            .collect();
        if let Some(arr) = unify_rewritten_into_array(cfg, clean_null, &rw_branches) {
            return arr;
        }
        return JSchema::AnyOf(rw_branches);
    }

    // Bare-object rule (`map_inference.rs:377-398`):
    if cfg.map_threshold == 0 && !(is_root && cfg.no_root_map) && is_empty_record_schema_full(s) {
        if let Some(m) = convert_bare_object_to_map(s) {
            return m;
        }
    }

    match s {
        JSchema::Record {
            nullable,
            props: Some(ps),
            required,
            kw_order,
        } if !ps.is_empty() => {
            let parent_forced_rec = ps
                .iter()
                .any(|(k, _)| cfg.lookup_force_parent(k) == Some(ForceKind::Record));
            let holds_promoted = ps.iter().any(|(k, _)| cfg.is_forced_scalar(k));
            let is_promoted = field_name.is_some_and(|n| cfg.is_forced_scalar(n));
            if parent_forced_rec || holds_promoted || is_promoted {
                return JSchema::Record {
                    nullable: *nullable,
                    props: Some(rw_props(ps)),
                    required: required.clone(),
                    kw_order: kw_order.clone(),
                };
            }
            let may_be_map = ps.len() >= cfg.map_threshold && !(is_root && cfg.no_root_map);
            let mut ap_path = path.to_vec();
            ap_path.push("additionalProperties".to_string());
            if may_be_map {
                if let Some(v) = identical_record_values_local(ps) {
                    return JSchema::Map {
                        nullable: *nullable,
                        values: Box::new(rewrite_objects_full_aux(
                            fuel - 1, cfg, &ap_path, None, false, clean_null, &v,
                        )),
                        kw_order: default_map_kw_order(),
                    };
                }
            }
            let req_count = required.as_ref().map_or(0, Vec::len);
            let few_req = cfg.map_max_required_keys.is_none_or(|m| req_count <= m);
            if may_be_map && few_req {
                if let Some(v) = unified_values_full(cfg, clean_null, field_name, ps) {
                    return JSchema::Map {
                        nullable: false,
                        values: Box::new(rewrite_objects_full_aux(
                            fuel - 1, cfg, &ap_path, None, false, clean_null, &v,
                        )),
                        kw_order: default_map_kw_order(),
                    };
                }
            }
            JSchema::Record {
                nullable: *nullable,
                props: Some(rw_props(ps)),
                required: required.clone(),
                kw_order: kw_order.clone(),
            }
        }
        JSchema::Array {
            nullable,
            items: Some(it),
            kw_order,
        } => {
            let mut it_path = path.to_vec();
            it_path.push("items".to_string());
            JSchema::Array {
                nullable: *nullable,
                items: Some(Box::new(rewrite_objects_full_aux(
                    fuel - 1, cfg, &it_path, None, false, clean_null, it,
                ))),
                kw_order: kw_order.clone(),
            }
        }
        JSchema::Map {
            nullable,
            values,
            kw_order,
        } => {
            let mut ap_path = path.to_vec();
            ap_path.push("additionalProperties".to_string());
            JSchema::Map {
                nullable: *nullable,
                values: Box::new(rewrite_objects_full_aux(
                    fuel - 1, cfg, &ap_path, None, false, clean_null, values,
                )),
                kw_order: kw_order.clone(),
            }
        }
        JSchema::MultiType {
            types,
            props,
            required,
            items,
            additional_props,
            kw_order,
        } => {
            let mut it_path = path.to_vec();
            it_path.push("items".to_string());
            let mut ap_path = path.to_vec();
            ap_path.push("additionalProperties".to_string());
            JSchema::MultiType {
                types: types.clone(),
                props: props.as_ref().map(|ps| rw_props(ps)),
                required: required.clone(),
                items: items.as_ref().map(|it| {
                    Box::new(rewrite_objects_full_aux(
                        fuel - 1, cfg, &it_path, None, false, clean_null, it,
                    ))
                }),
                additional_props: additional_props.as_ref().map(|ap| {
                    Box::new(rewrite_objects_full_aux(
                        fuel - 1, cfg, &ap_path, None, false, clean_null, ap,
                    ))
                }),
                kw_order: kw_order.clone(),
            }
        }
        other => other.clone(),
    }
}

pub fn rewrite_objects_full(
    cfg: &Config,
    field_name: Option<&str>,
    is_root: bool,
    s: &JSchema,
    clean_null: bool,
) -> JSchema {
    rewrite_objects_full_aux(32, cfg, &[], field_name, is_root, clean_null, s)
}

pub fn finalize_full(cfg: &Config, s: &JSchema, clean_null: bool) -> JSchema {
    reorder_unions(&rewrite_objects_full(cfg, None, true, s, clean_null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        infer_with_raw_config, json_str_eq_val, normalize_schema_kw_order, parse_jval, JVal,
        Summary,
    };
    use genson_core::SchemaInferenceConfig;
    use serde::Deserialize;
    use serde_json::Value;
    use std::collections::{HashMap, HashSet};

    #[derive(Debug, Deserialize)]
    struct LeanL2File {
        vectors: Vec<LeanL2Vector>,
    }

    #[derive(Debug, Deserialize)]
    struct LeanL2Config {
        map_threshold: usize,
        map_max_required_keys: Option<usize>,
        unify_maps: bool,
        no_unify: Vec<String>,
        force_field_types: HashMap<String, String>,
        force_parent_field_types: HashMap<String, String>,
        force_scalar_promotion: Vec<String>,
        wrap_scalars: bool,
        coerce_strings: bool,
        wrap_root: Option<String>,
        no_root_map: bool,
    }

    impl LeanL2Config {
        fn to_model(&self) -> Config {
            let parse_fk = |s: &str| match s {
                "map" => ForceKind::Map,
                "record" => ForceKind::Record,
                other => panic!("unknown ForceKind: {other}"),
            };
            Config {
                map_threshold: self.map_threshold,
                map_max_required_keys: self.map_max_required_keys,
                unify_maps: self.unify_maps,
                no_unify: self.no_unify.clone(),
                force_field_types: self
                    .force_field_types
                    .iter()
                    .map(|(k, v)| (k.clone(), parse_fk(v)))
                    .collect(),
                force_parent_field_types: self
                    .force_parent_field_types
                    .iter()
                    .map(|(k, v)| (k.clone(), parse_fk(v)))
                    .collect(),
                force_scalar_promotion: self.force_scalar_promotion.clone(),
                wrap_scalars: self.wrap_scalars,
                coerce_strings: self.coerce_strings,
                wrap_root: self.wrap_root.clone(),
                no_root_map: self.no_root_map,
                schema_uri_auto: false,
            }
        }

        fn to_raw(&self) -> SchemaInferenceConfig {
            SchemaInferenceConfig {
                ignore_outer_array: false,
                delimiter: None,
                schema_uri: None,
                map_threshold: self.map_threshold,
                map_max_required_keys: self.map_max_required_keys,
                unify_maps: self.unify_maps,
                no_unify: self.no_unify.iter().cloned().collect::<HashSet<_>>(),
                force_field_types: self.force_field_types.clone(),
                force_parent_field_types: self.force_parent_field_types.clone(),
                force_scalar_promotion: self
                    .force_scalar_promotion
                    .iter()
                    .cloned()
                    .collect::<HashSet<_>>(),
                wrap_scalars: self.wrap_scalars,
                coerce_strings: self.coerce_strings,
                wrap_root: self.wrap_root.clone(),
                no_root_map: self.no_root_map,
                ..Default::default()
            }
        }
    }

    #[derive(Debug, Deserialize)]
    struct LeanL2Vector {
        id: String,
        #[allow(dead_code)]
        stage: String,
        docs: Vec<Value>,
        config: LeanL2Config,
        clean_null: bool,
        live_expected: bool,
        base_schema: String,
        full_schema: String,
    }

    #[test]
    fn layer2_vectors_match_rust_twin_and_live_genson_core() {
        let raw = std::fs::read_to_string("../../research/data/lean_layer2_vectors.json")
            .expect("read lean_layer2_vectors.json");
        let file: LeanL2File = serde_json::from_str(&raw).expect("parse lean_layer2_vectors.json");
        assert!(!file.vectors.is_empty());

        for v in &file.vectors {
            if v.docs.is_empty() {
                // schemaOverride vectors are proved directly in Lean (`Layer2Vectors.lean`).
                assert!(!v.live_expected, "{}: empty docs cannot run live", v.id);
                continue;
            }
            let doc_strs: Vec<String> = v
                .docs
                .iter()
                .map(|d| serde_json::to_string(d).unwrap())
                .collect();
            let jvals: Vec<JVal> = doc_strs
                .iter()
                .map(|s| parse_jval(s).expect("parse_jval"))
                .collect();
            let sum = Summary::fold(&jvals);
            let base = sum.to_base_schema();
            assert!(
                json_str_eq_val(
                    &v.base_schema,
                    &serde_json::from_str(&base.to_json_string()).unwrap()
                ),
                "{}: base_schema mismatch:\n  lean={}\n  rust={}",
                v.id,
                v.base_schema,
                base.to_json_string()
            );

            let cfg = v.config.to_model();
            let fin = finalize_full(&cfg, &base, v.clean_null);
            let fin_s = fin.to_json_string();
            assert_eq!(
                normalize_schema_kw_order(&fin_s),
                normalize_schema_kw_order(&v.full_schema),
                "{}: full_schema mismatch:\n  lean={}\n  rust={}",
                v.id,
                v.full_schema,
                fin_s
            );

            if v.live_expected {
                let doc_refs: Vec<&str> = doc_strs.iter().map(|s| s.as_str()).collect();
                for mode in ["0", "1"] {
                    let live = infer_with_raw_config(&doc_refs, v.config.to_raw(), mode)
                        .unwrap_or_else(|e| panic!("{}: live mode={} failed: {}", v.id, mode, e));
                    assert_eq!(
                        normalize_schema_kw_order(&live),
                        normalize_schema_kw_order(&v.full_schema),
                        "{}: live (GENSON_PARALLEL={}) mismatch:\n  lean={}\n  live={}",
                        v.id,
                        mode,
                        v.full_schema,
                        live
                    );
                }
            }
        }
    }

    fn first_diff_msg(a: &str, b: &str) -> String {
        let ab = a.as_bytes();
        let bb = b.as_bytes();
        let lim = ab.len().min(bb.len());
        let mut pos = 0;
        while pos < lim && ab[pos] == bb[pos] {
            pos += 1;
        }
        let start = pos.saturating_sub(24);
        let aend = (pos + 40).min(a.len());
        let bend = (pos + 40).min(b.len());
        let sa = &a[a.floor_char_boundary(start)..a.ceil_char_boundary(aend)];
        let sb = &b[b.floor_char_boundary(start)..b.ceil_char_boundary(bend)];
        format!("first diff @byte {}: full=`{}` vs live=`{}`", pos, sa, sb)
    }

    #[test]
    fn heldout_layer2_full_differential_report() {
        let specs: Vec<(&str, &str, &str, bool, bool)> = vec![
            ("claims_parquet", "../../bench/data/claims.parquet", "parquet:claims", true, false),
            ("labels_parquet", "../../bench/data/labels.parquet", "parquet:labels", false, true),
            ("claims_fixture_json", "../../genson-cli/tests/data/claims_fixture.json", "json", true, false),
            ("claims_fixture_x4_jsonl", "../../genson-cli/tests/data/claims_fixture_x4.jsonl", "jsonl", true, false),
            ("prune_sensors_jsonl", "../../genson-cli/tests/data/prune_sensors.jsonl", "jsonl", false, false),
            ("chunk_ddminv2_reduced_jsonl", "../../genson-cli/tests/data/claims/chunk_0-00024-of-00546_ddminv2_REDUCED.jsonl", "jsonl", true, false),
            ("chunk_x750_t30_rewritten_jsonl", "../../genson-cli/tests/data/claims/chunk_0-00024-of-00546_x750_t30_REDUCED_REWRITTEN.jsonl", "jsonl", true, false),
            ("x1818_L12_jsonl", "../../genson-cli/tests/data/claims/x1818_L12.jsonl", "jsonl", true, false),
        ];
        let claims_cfg = Config {
            map_threshold: 0,
            unify_maps: true,
            force_field_types: vec![("mainsnak".to_string(), ForceKind::Record)],
            force_scalar_promotion: vec![
                "mainsnak".to_string(),
                "datavalue".to_string(),
                "precision".to_string(),
                "latitude".to_string(),
                "longitude".to_string(),
            ],
            no_unify: vec!["qualifiers".to_string()],
            ..Default::default()
        };
        let claims_raw = SchemaInferenceConfig {
            schema_uri: None,
            map_threshold: 0,
            unify_maps: true,
            force_field_types: [("mainsnak".to_string(), "record".to_string())].into_iter().collect(),
            force_scalar_promotion: ["mainsnak", "datavalue", "precision", "latitude", "longitude"]
                .into_iter().map(str::to_string).collect(),
            no_unify: ["qualifiers"].into_iter().map(str::to_string).collect(),
            ..Default::default()
        };
        let mut exact_count = 0usize;
        let mut total_count = 0usize;
        for (id, path, kind, is_claims, is_labels) in specs {
            let docs: Vec<String> = if let Some(col) = kind.strip_prefix("parquet:") {
                genson_core::parquet::read_string_column(path, col).expect("read parquet")
            } else if kind == "json" {
                vec![std::fs::read_to_string(path).expect("read json")]
            } else {
                std::fs::read_to_string(path)
                    .expect("read jsonl")
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            let jvals: Vec<JVal> = docs.iter().map(|s| parse_jval(s).expect("parse_jval")).collect();
            let base = Summary::fold(&jvals).to_base_schema();
            let doc_refs: Vec<&str> = docs.iter().map(String::as_str).collect();

            let mut configs: Vec<(&str, Config, SchemaInferenceConfig, Option<JSchema>)> = vec![
                ("default", Config::default(), Config::default().to_genson_core(), None),
            ];
            if is_claims {
                configs.push(("wikidata_claims", claims_cfg.clone(), claims_raw.clone(), None));
            }
            if is_labels {
                let wrapped: Vec<JVal> = jvals
                    .iter()
                    .map(|d| JVal::Obj(vec![("labels".to_string(), d.clone())]))
                    .collect();
                let wbase = Summary::fold(&wrapped).to_base_schema();
                configs.push((
                    "wikidata_labels",
                    Config::default(),
                    SchemaInferenceConfig {
                        schema_uri: None,
                        wrap_root: Some("labels".to_string()),
                        ..Default::default()
                    },
                    Some(wbase),
                ));
            }
            for (cname, mcfg, rcfg, override_base) in configs {
                total_count += 1;
                let b = override_base.as_ref().unwrap_or(&base);
                let full_s = finalize_full(&mcfg, b, false).to_json_string();
                let live_seq = infer_with_raw_config(&doc_refs, rcfg.clone(), "0").expect("live seq");
                let live_par = infer_with_raw_config(&doc_refs, rcfg, "1").expect("live par");
                let full_n = normalize_schema_kw_order(&full_s);
                let seq_n = normalize_schema_kw_order(&live_seq);
                let par_n = normalize_schema_kw_order(&live_par);
                let exact_seq = full_s == live_seq;
                let kw_seq = full_n == seq_n;
                if kw_seq {
                    exact_count += 1;
                }
                println!(
                    "[HELDOUT_FULL] {:32} {:15} exact_seq={} kw_seq={} par_eq_seq(exact/kw)={}/{} bytes(full/seq/par)={}/{}/{}{}",
                    id, cname, exact_seq, kw_seq,
                    live_par == live_seq, par_n == seq_n,
                    full_s.len(), live_seq.len(), live_par.len(),
                    if kw_seq { String::new() } else { format!(" — {}", first_diff_msg(&full_n, &seq_n)) }
                );
            }
        }
        println!("[HELDOUT_FULL_SUMMARY] kw_norm_exact={}/{}", exact_count, total_count);
    }
}
