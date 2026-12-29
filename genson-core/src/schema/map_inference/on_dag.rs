//! The rewrite of `map_inference.rs` on a DAG of the merged schema, so that the schema is
//! never written out whole: the builder writes it as a DAG (`SchemaBuilder::to_dag`), in
//! which each distinct part is stored once, and only the rewritten schema becomes a `Value`.
//!
//! Each function here is the one of the same name in `map_inference.rs` (or
//! `unification.rs`, in `on_dag/unification.rs`), case for case, with ids for `Value`s:
//! - a schema is rewritten or unified once for each distinct schema it is, in each field
//!   and path it is met in, as each is a function of these (and the config);
//! - `Value` equality, which ignores the order of an object's keys, is `Dag::same`;
//! - what `map_inference.rs` does on the rayon pool is done here in turn, to the same result.
//!
//! Debugging takes the `Value` way, so that it reports as it did.

use crate::dag::{kw, Dag, Id, Obj, ObjBuf, Sym, Term};
use crate::schema::core::SchemaInferenceConfig;
use rustc_hash::FxHashMap;

mod unification;

/// No field name: the root, a list's items or a map's values.
const NO_FIELD: Sym = Sym::MAX;

/// Stack-framed field descriptor for U1 CSR dense-slab record unification.
#[cfg(feature = "unify-dense-slab")]
#[derive(Clone, Copy)]
pub(super) struct UField {
    pub(super) name: Sym,
    pub(super) req_count: u32,
    pub(super) len: u32,
    pub(super) slab_offset: u32,
    pub(super) slab_cursor: u32,
    pub(super) unified: Id,
}

/// A DAG of the merged schema and what its rewrite has found so far.
pub(crate) struct OnDag<'c> {
    pub(crate) dag: Dag,
    config: &'c SchemaInferenceConfig,
    /// `non_null` of each schema asked for
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    non_null: FxHashMap<Id, Id>,
    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    non_null_vec: Vec<Id>,
    /// `make_nullable` of each schema asked for (dense cache by arena `Id`)
    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    make_nullable_vec: Vec<Id>,
    /// `contains_anyof` of each schema asked for
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    any_of: FxHashMap<Id, bool>,
    /// `rewrite_objects` of each schema, in each field and position met
    rewritten: FxHashMap<(Id, Sym, bool), Id>,
    /// `check_unifiable_schemas` of each pair unified, at each path
    pairs: FxHashMap<(Id, Id, Sym), Option<Id>>,
    /// Each path joined with a field
    paths: FxHashMap<(Sym, Sym), Sym>,
    /// Reusable stack-framed scratch for `(Sym, Id)` entries in record unification
    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    pair_scratch: Vec<(Sym, Id)>,
    /// U1 dense-slab unification state (all empty until needed: zero small-schema cost)
    #[cfg(feature = "unify-dense-slab")]
    sym_slot: Vec<(u32, u32)>,
    #[cfg(feature = "unify-dense-slab")]
    stamp: u32,
    #[cfg(feature = "unify-dense-slab")]
    u_fields: Vec<UField>,
    #[cfg(feature = "unify-dense-slab")]
    u_slab: Vec<Id>,
    #[cfg(feature = "unify-dense-slab")]
    u_pair2: Vec<(Sym, Id, Id, u32)>,
    #[cfg(feature = "unify-dense-slab")]
    u_anyofs: Vec<(u32, u32, Sym, Id)>,
    /// Lazily resolved Sym tables for config overrides (zero SipHash in F2b)
    #[cfg(feature = "unify-dense-slab")]
    cfg_resolved_limit: usize,
    #[cfg(feature = "unify-dense-slab")]
    cfg_force_field: Vec<(Sym, &'c str)>,
    #[cfg(feature = "unify-dense-slab")]
    cfg_force_parent: Vec<(Sym, &'c str)>,
    #[cfg(feature = "unify-dense-slab")]
    cfg_force_scalar: Vec<Sym>,
    #[cfg(feature = "unify-dense-slab")]
    cfg_no_unify: Vec<Sym>,
}

impl<'c> OnDag<'c> {
    pub(crate) fn new(dag: Dag, config: &'c SchemaInferenceConfig) -> Self {
        OnDag {
            dag,
            config,
            #[cfg(not(any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            )))]
            non_null: FxHashMap::default(),
            #[cfg(any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            ))]
            non_null_vec: Vec::new(),
            #[cfg(any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            ))]
            make_nullable_vec: Vec::new(),
            #[cfg(not(any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            )))]
            any_of: FxHashMap::default(),
            rewritten: FxHashMap::default(),
            pairs: FxHashMap::default(),
            paths: FxHashMap::default(),
            #[cfg(feature = "compile-typed-dag")]
            pair_scratch: Vec::with_capacity(64),
            #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
            pair_scratch: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            sym_slot: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            stamp: 0,
            #[cfg(feature = "unify-dense-slab")]
            u_fields: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            u_slab: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            u_pair2: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            u_anyofs: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            cfg_resolved_limit: 0,
            #[cfg(feature = "unify-dense-slab")]
            cfg_force_field: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            cfg_force_parent: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            cfg_force_scalar: Vec::new(),
            #[cfg(feature = "unify-dense-slab")]
            cfg_no_unify: Vec::new(),
        }
    }

    #[cfg(feature = "unify-dense-slab")]
    fn ensure_config_syms(&mut self) {
        if self.cfg_resolved_limit != 0 {
            return;
        }
        let cfg = self.config;
        if cfg.force_field_types.is_empty()
            && cfg.force_parent_field_types.is_empty()
            && cfg.force_scalar_promotion.is_empty()
            && cfg.no_unify.is_empty()
        {
            self.cfg_resolved_limit = usize::MAX;
            return;
        }
        for (k, v) in &cfg.force_field_types {
            if let Some(s) = self.dag.lookup_sym(k) {
                self.cfg_force_field.push((s, v.as_str()));
            }
        }
        for (k, v) in &cfg.force_parent_field_types {
            if let Some(s) = self.dag.lookup_sym(k) {
                self.cfg_force_parent.push((s, v.as_str()));
            }
        }
        for k in &cfg.force_scalar_promotion {
            if let Some(s) = self.dag.lookup_sym(k) {
                self.cfg_force_scalar.push(s);
            }
        }
        for k in &cfg.no_unify {
            if let Some(s) = self.dag.lookup_sym(k) {
                self.cfg_no_unify.push(s);
            }
        }
        self.cfg_resolved_limit = self.dag.num_syms();
    }

    #[cfg(feature = "unify-dense-slab")]
    #[inline]
    pub(super) fn force_field_type_sym(&self, field: Sym) -> Option<&'c str> {
        if self.config.force_field_types.is_empty() {
            return None;
        }
        if (field as usize) < self.cfg_resolved_limit {
            for &(s, t) in &self.cfg_force_field {
                if s == field {
                    return Some(t);
                }
            }
            return None;
        }
        self.config
            .force_field_types
            .get(self.dag.name(field))
            .map(String::as_str)
    }

    #[cfg(feature = "unify-dense-slab")]
    #[inline]
    fn is_forced_scalar_sym(&self, field: Sym) -> bool {
        if self.config.force_scalar_promotion.is_empty() {
            return false;
        }
        if (field as usize) < self.cfg_resolved_limit {
            return self.cfg_force_scalar.contains(&field);
        }
        self.config
            .force_scalar_promotion
            .contains(self.dag.name(field))
    }

    #[cfg(not(feature = "unify-dense-slab"))]
    fn field_name(&self, field: Option<Sym>) -> Option<&str> {
        field.map(|f| self.dag.name(f))
    }

    #[cfg(not(feature = "unify-dense-slab"))]
    fn is_forced_scalar(&self, name: &str) -> bool {
        self.config.force_scalar_promotion.contains(name)
    }

    #[cfg(feature = "dag-typed-ir")]
    fn in_no_unify_slice(&self, props: &[(Sym, Id)]) -> bool {
        if self.config.no_unify.is_empty() {
            return false;
        }
        #[cfg(feature = "unify-dense-slab")]
        {
            return props.iter().any(|&(k, _)| {
                if (k as usize) < self.cfg_resolved_limit {
                    self.cfg_no_unify.contains(&k)
                } else {
                    self.config.no_unify.contains(self.dag.name(k))
                }
            });
        }
        #[cfg(not(feature = "unify-dense-slab"))]
        props
            .iter()
            .any(|&(k, _)| self.config.no_unify.contains(self.dag.name(k)))
    }

    fn in_no_unify(&self, props: Obj<'_>) -> bool {
        if self.config.no_unify.is_empty() {
            return false;
        }
        #[cfg(feature = "unify-dense-slab")]
        {
            return props.keys().any(|k| {
                if (k as usize) < self.cfg_resolved_limit {
                    self.cfg_no_unify.contains(&k)
                } else {
                    self.config.no_unify.contains(self.dag.name(k))
                }
            });
        }
        #[cfg(not(feature = "unify-dense-slab"))]
        props
            .keys()
            .any(|k| self.config.no_unify.contains(self.dag.name(k)))
    }

    /// `contains_anyof`
    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    #[inline(always)]
    fn contains_anyof(&mut self, value: Id) -> bool {
        self.dag.meta(value).contains_anyof()
    }

    /// `contains_anyof`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn contains_anyof(&mut self, value: Id) -> bool {
        if let Some(&known) = self.any_of.get(&value) {
            return known;
        }
        let contains = match self.dag.term(value) {
            Term::Object(obj) => {
                obj.keys().any(|k| k == kw::ANY_OF) || {
                    let values: Vec<Id> = obj.values().collect();
                    values.into_iter().any(|v| self.contains_anyof(v))
                }
            }
            Term::Array(items) => {
                let items = items.to_vec();
                items.into_iter().any(|v| self.contains_anyof(v))
            }
            _ => false,
        };
        self.any_of.insert(value, contains);
        contains
    }

    #[inline(always)]
    fn is_dag_object(&self, id: Id) -> bool {
        #[cfg(feature = "dag-typed-ir")]
        {
            self.dag.is_object(id)
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        {
            self.dag.as_object(id).is_some()
        }
    }

    /// `forced_map_value_schema`
    pub(crate) fn forced_map_value_schema(&mut self, obj: &ObjBuf, field: Option<Sym>) -> Id {
        if let Some(values) = obj
            .get(kw::ADDITIONAL_PROPERTIES)
            .filter(|&v| self.is_dag_object(v))
        {
            return values;
        }
        if let Some(branches) = obj
            .get(kw::ANY_OF)
            .and_then(|a| self.dag.as_array(a))
            .map(<[Id]>::to_vec)
        {
            let (mut values, mut no_unify) = (Vec::new(), false);
            for branch in branches {
                let t = self
                    .dag
                    .get(branch, kw::TYPE)
                    .and_then(|t| self.dag.as_sym(t));
                match t {
                    Some(kw::NULL) => {}
                    Some(kw::OBJECT) => {
                        #[cfg(feature = "dag-typed-ir")]
                        {
                            match self.dag.record_props(branch) {
                                Some(crate::dag::PropsView::Rec(slice)) => {
                                    no_unify |= self.in_no_unify_slice(slice);
                                    values.extend(slice.iter().map(|&(_, v)| v));
                                }
                                Some(crate::dag::PropsView::Obj(props)) => {
                                    no_unify |= self.in_no_unify(props);
                                    values.extend(props.values());
                                }
                                None => values.extend(
                                    self.dag
                                        .get(branch, kw::ADDITIONAL_PROPERTIES)
                                        .filter(|&v| self.is_dag_object(v)),
                                ),
                            }
                        }
                        #[cfg(not(feature = "dag-typed-ir"))]
                        match self
                            .dag
                            .get(branch, kw::PROPERTIES)
                            .and_then(|p| self.dag.as_object(p))
                        {
                            Some(props) => {
                                no_unify |= self.in_no_unify(props);
                                values.extend(props.values());
                            }
                            None => values.extend(
                                self.dag
                                    .get(branch, kw::ADDITIONAL_PROPERTIES)
                                    .filter(|&v| self.dag.as_object(v).is_some()),
                            ),
                        }
                    }
                    _ => values.push(branch),
                }
            }
            return self.map_value_schema(&values, no_unify, field);
        }
        let props = obj.get(kw::PROPERTIES).and_then(|p| self.dag.as_object(p));
        let no_unify = props.is_some_and(|p| self.in_no_unify(p));
        let mut values: Vec<Id> = props.into_iter().flat_map(|p| p.values()).collect();
        let types = obj.get(kw::TYPE).map(|t| match self.dag.as_array(t) {
            Some(types) => types.to_vec(),
            None => vec![t],
        });
        for t in types.into_iter().flatten() {
            if !(self.dag.is_sym(t, kw::NULL) || self.dag.is_sym(t, kw::OBJECT)) {
                let items = obj.get(kw::ITEMS).filter(|_| self.dag.is_sym(t, kw::ARRAY));
                values.push(match items {
                    Some(items) => self.dag.object(&[(kw::TYPE, t), (kw::ITEMS, items)]),
                    None => self.dag.object(&[(kw::TYPE, t)]),
                });
            }
        }
        self.map_value_schema(&values, no_unify, field)
    }

    /// `map_value_schema`
    fn map_value_schema(&mut self, values: &[Id], no_unify: bool, field: Option<Sym>) -> Id {
        let nullable = values.iter().any(|&v| self.is_null_schema(v));
        let values: Vec<Id> = values
            .iter()
            .copied()
            .filter(|&v| !self.is_null_schema(v))
            .collect();
        let Some(&first) = values.first() else {
            return self.typed(kw::NULL);
        };
        let first = self.non_null(first);
        let unified = if values.iter().all(|&v| {
            let view = self.non_null(v);
            self.dag.same(view, first)
        }) {
            first
        } else if no_unify {
            return self.typed(kw::STRING);
        } else {
            let path = field.unwrap_or(kw::EMPTY);
            #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
            let u_path = self.normalize_promo(path);
            #[cfg(not(all(feature = "dag-typed-ir", feature = "unify-dense-slab")))]
            let u_path = path;
            let unified = self
                .check_unifiable_schemas(&values, u_path)
                .or_else(|| self.unify_anyof_schemas(&values, path));
            // Values whose types clash within them unify only once rewritten
            let unified = unified.or_else(|| {
                let rewritten: Vec<Id> = values
                    .iter()
                    .map(|&v| self.rewrite_objects(v, None, false))
                    .collect();
                self.check_unifiable_schemas(&rewritten, u_path)
                    .or_else(|| self.unify_anyof_schemas(&rewritten, path))
            });
            match unified {
                Some(unified) => unified,
                None => return self.typed(kw::STRING),
            }
        };
        if nullable {
            self.make_nullable(unified)
        } else {
            unified
        }
    }

    /// `process_anyof_unions`
    fn process_anyof_unions(&mut self, schema: Id, field: Sym) -> Id {
        #[cfg(feature = "dag-typed-ir")]
        if Dag::is_rec_id(schema) {
            if !self.dag.meta(schema).contains_anyof() {
                return schema;
            }
            let frame = self.pair_scratch.len();
            self.pair_scratch
                .extend_from_slice(self.dag.rec_props_slice(schema));
            let end = self.pair_scratch.len();
            let mut changed = false;
            for i in frame..end {
                let (k, v) = self.pair_scratch[i];
                let nv = self.process_anyof_unions(v, k);
                if nv != v {
                    self.pair_scratch[i].1 = nv;
                    changed = true;
                }
            }
            let out = if changed {
                let start = self.dag.entries.len();
                self.dag
                    .entries
                    .extend_from_slice(&self.pair_scratch[frame..end]);
                self.dag.intern_record_rebuilt(schema, start)
            } else {
                schema
            };
            self.pair_scratch.truncate(frame);
            return out;
        }
        match self.dag.term(schema) {
            Term::Object(obj) => {
                let mut obj = ObjBuf::of(obj);
                if let Some(any_of) = obj
                    .get(kw::ANY_OF)
                    .and_then(|a| self.dag.as_array(a))
                    .map(<[Id]>::to_vec)
                {
                    if let Some(unified) = self.unify_anyof_schemas(&any_of, field) {
                        return self.process_anyof_unions(unified, field);
                    }
                }
                if let Some(props) = obj.get(kw::PROPERTIES) {
                    if let Some(entries) = self.dag.as_object(props).map(Obj::to_vec) {
                        let entries: Vec<(Sym, Id)> = entries
                            .into_iter()
                            .map(|(k, v)| (k, self.process_anyof_unions(v, k)))
                            .collect();
                        let props = self.dag.object(&entries);
                        obj.insert(kw::PROPERTIES, props);
                    }
                } else {
                    for entry in &mut obj.0 {
                        entry.1 = self.process_anyof_unions(entry.1, field);
                    }
                }
                obj.build(&mut self.dag)
            }
            Term::Array(items) => {
                let items: Vec<Id> = items.to_vec();
                let items: Vec<Id> = items
                    .into_iter()
                    .map(|v| self.process_anyof_unions(v, field))
                    .collect();
                self.dag.array(&items)
            }
            _ => schema,
        }
    }

    /// `is_object_type`
    fn is_object_type(&self, t: Option<Id>) -> bool {
        let Some(t) = t else { return false };
        match self.dag.term(t) {
            Term::String(s) => s == kw::OBJECT,
            Term::Array(ts) => {
                ts.len() == 2
                    && ts.iter().any(|&t| self.dag.is_sym(t, kw::NULL))
                    && ts.iter().any(|&t| self.dag.is_sym(t, kw::OBJECT))
            }
            _ => false,
        }
    }

    /// `check_force_parent_field_types`, of an object's `properties`
    fn check_force_parent_field_types(&self, props: Obj<'_>) -> Option<&'c str> {
        let config = self.config;
        if config.force_parent_field_types.is_empty() {
            return None;
        }
        #[cfg(feature = "unify-dense-slab")]
        {
            if self.cfg_force_parent.len() == config.force_parent_field_types.len()
                || self.dag.num_syms() == self.cfg_resolved_limit
            {
                for &(sym, forced_parent_type) in &self.cfg_force_parent {
                    if props.keys().any(|k| k == sym) {
                        return Some(forced_parent_type);
                    }
                }
                return None;
            }
        }
        for (prop_key, forced_parent_type) in &config.force_parent_field_types {
            if props.keys().any(|k| self.dag.name(k) == prop_key) {
                return Some(forced_parent_type.as_str());
            }
        }
        None
    }

    /// `rewrite_objects`, returning the rewritten schema.
    pub(crate) fn rewrite_objects(&mut self, schema: Id, field: Option<Sym>, is_root: bool) -> Id {
        #[cfg(feature = "unify-dense-slab")]
        if self.cfg_resolved_limit == 0 {
            self.ensure_config_syms();
        }
        let key = (schema, field.unwrap_or(NO_FIELD), is_root);
        if let Some(&known) = self.rewritten.get(&key) {
            return known;
        }
        let rewritten = self.rewrite_objects_anew(schema, field, is_root);
        self.rewritten.insert(key, rewritten);
        rewritten
    }

    fn rewrite_objects_anew(&mut self, schema: Id, field: Option<Sym>, is_root: bool) -> Id {
        let config = self.config;
        if !config.force_scalar_promotion.is_empty() {
            if let Some(promoted) = self.promote_forced_scalar(schema, field) {
                return promoted;
            }
        }
        #[cfg(feature = "compile-typed-dag")]
        {
            let m = self.dag.meta(schema);
            // Fast path: scalar/null/bool/number/string non-object non-array leaves
            if m.tag < 5 {
                return schema;
            }
            // Fast path: plain scalar schema `{"type": "string"|"integer"|"number"|"boolean"|"null"}`
            // or `{"type": ["null", T]}` with no extra keys, no force_field_types match, no clash, no anyOf.
            if m.tag == 6
                && m.props_id == crate::dag::UNSET
                && m.items_id == crate::dag::UNSET
                && m.any_of_id == crate::dag::UNSET
                && m.add_props_id == crate::dag::UNSET
                && (m.base_type_sym != kw::OBJECT)
                && (m.base_type_sym != crate::dag::UNSET)
                && self
                    .field_name(field)
                    .and_then(|name| config.force_field_types.get(name))
                    .is_none()
            {
                if let Some(obj) = self.dag.as_object(schema) {
                    if obj.len() == 1 && obj.first().is_some_and(|(k, _)| k == kw::TYPE) {
                        return schema;
                    }
                }
            }
        }
        #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
        {
            let m = self.dag.meta(schema);
            if m.tag < 5 {
                return schema;
            }
            if m.is_plain_scalar_obj() {
                #[cfg(feature = "unify-dense-slab")]
                let has_forced = field.is_some_and(|f| self.force_field_type_sym(f).is_some());
                #[cfg(not(feature = "unify-dense-slab"))]
                let has_forced = self
                    .field_name(field)
                    .and_then(|name| config.force_field_types.get(name))
                    .is_some();
                if !has_forced {
                    return schema;
                }
            }
        }
        #[cfg(feature = "dag-typed-ir")]
        if Dag::is_rec_id(schema) {
            return self.rewrite_record_anew(schema, field, is_root);
        }
        let mut obj = match self.dag.term(schema) {
            Term::Object(obj) => ObjBuf::of(obj),
            Term::Array(items) => {
                let items: Vec<Id> = items.to_vec();
                let items: Vec<Id> = items
                    .into_iter()
                    .map(|item| self.rewrite_objects(item, None, false))
                    .collect();
                return self.dag.array(&items);
            }
            _ => return schema,
        };

        // --- Forced overrides by field name ---
        #[cfg(feature = "unify-dense-slab")]
        let forced = field.and_then(|f| self.force_field_type_sym(f));
        #[cfg(not(feature = "unify-dense-slab"))]
        let forced = self
            .field_name(field)
            .and_then(|name| config.force_field_types.get(name))
            .map(String::as_str);
        if let Some(forced) = forced {
            match forced {
                "map" => {
                    let values = self.forced_map_value_schema(&obj, field);
                    let values = self.rewrite_objects(values, None, false);
                    obj.shift_remove(kw::PROPERTIES);
                    obj.shift_remove(kw::REQUIRED);
                    obj.shift_remove(kw::ITEMS);
                    // Typed an object, nullable where it was, as `rewrite_objects`
                    let nullable = obj
                        .get(kw::TYPE)
                        .and_then(|t| self.dag.as_array(t))
                        .is_some_and(|ts| ts.iter().any(|&t| self.dag.is_sym(t, kw::NULL)));
                    let object = self.dag.string(kw::OBJECT);
                    let t = match nullable {
                        true => {
                            let null = self.dag.string(kw::NULL);
                            self.dag.array(&[null, object])
                        }
                        false => object,
                    };
                    obj.insert(kw::TYPE, t);
                    obj.insert(kw::ADDITIONAL_PROPERTIES, values);
                    return obj.build(&mut self.dag);
                }
                "record" => {
                    self.rewrite_fields(&mut obj);
                    return obj.build(&mut self.dag);
                }
                _ => {}
            }
        }

        // --- A schema of several types that clash: rewritten as an `anyOf` of its types ---
        if self.type_union_clashes(schema) {
            if let Some(branches) = self.type_union_branches(schema) {
                if let Some(unified) =
                    self.unify_anyof_schemas(&branches, field.unwrap_or(kw::EMPTY))
                {
                    return self.rewrite_objects(unified, field, is_root);
                }
            }
        }

        // --- anyOf unions: scalars among records are promoted (when `wrap_scalars` is set) ---
        if let Some(any_of) = obj
            .get(kw::ANY_OF)
            .and_then(|a| self.dag.as_array(a))
            .map(<[Id]>::to_vec)
        {
            if let Some(unified) = self.unify_anyof_schemas(&any_of, field.unwrap_or(kw::EMPTY)) {
                return self.rewrite_objects(unified, field, is_root);
            }
            let branches: Vec<Id> = any_of
                .into_iter()
                .map(|branch| self.rewrite_objects(branch, field, false))
                .collect();
            // An array's items may unify with the other branches only once rewritten
            if let Some(array) = self.unify_rewritten_into_array(&branches) {
                return array;
            }
            let branches = self.dag.array(&branches);
            obj.insert(kw::ANY_OF, branches);
        }

        // --- An object empty in every row, where every object is a map candidate ---
        if config.map_threshold == 0
            && !(is_root && config.no_root_map)
            && self.is_object_type(obj.get(kw::TYPE))
            && obj.get(kw::ADDITIONAL_PROPERTIES).is_none()
            && obj
                .get(kw::PROPERTIES)
                .and_then(|p| self.dag.as_object(p))
                .is_none_or(|p| p.is_empty())
        {
            obj.shift_remove(kw::PROPERTIES);
            obj.shift_remove(kw::REQUIRED);
            let null = self.typed(kw::NULL);
            obj.insert(kw::ADDITIONAL_PROPERTIES, null);
            return obj.build(&mut self.dag);
        }

        // --- Heuristic rewrite ---
        if let Some(props_id) = obj
            .get(kw::PROPERTIES)
            .filter(|&p| self.dag.as_object(p).is_some())
        {
            let props = self.dag.as_object(props_id).unwrap();
            if self.check_force_parent_field_types(props) == Some("record") {
                self.rewrite_fields(&mut obj);
                return obj.build(&mut self.dag);
            }
            #[cfg(feature = "unify-dense-slab")]
            let holds_promoted = !config.force_scalar_promotion.is_empty()
                && props.keys().any(|k| self.is_forced_scalar_sym(k));
            #[cfg(not(feature = "unify-dense-slab"))]
            let holds_promoted = props
                .keys()
                .any(|k| self.is_forced_scalar(self.dag.name(k)));
            #[cfg(feature = "unify-dense-slab")]
            let field_promoted = field.is_some_and(|f| self.is_forced_scalar_sym(f));
            #[cfg(not(feature = "unify-dense-slab"))]
            let field_promoted = self
                .field_name(field)
                .is_some_and(|f| self.is_forced_scalar(f));
            if field_promoted || holds_promoted {
                self.rewrite_fields(&mut obj);
                return obj.build(&mut self.dag);
            }
            if let Some(values) = obj.get(kw::ADDITIONAL_PROPERTIES) {
                if props.is_empty() {
                    let values = self.rewrite_objects(values, None, false);
                    obj.insert(kw::ADDITIONAL_PROPERTIES, values);
                    return obj.build(&mut self.dag);
                }
            }

            let may_be_map =
                props.len() >= config.map_threshold && !(is_root && config.no_root_map);
            if let Some(values) = may_be_map
                .then(|| self.identical_record_values(props_id))
                .flatten()
            {
                obj.shift_remove(kw::PROPERTIES);
                obj.shift_remove(kw::REQUIRED);
                let values = self.rewrite_objects(values, None, false);
                obj.insert(kw::ADDITIONAL_PROPERTIES, values);
                return obj.build(&mut self.dag);
            }
            let required_key_count = obj
                .get(kw::REQUIRED)
                .and_then(|r| self.dag.as_array(r))
                .map_or(0, |r| r.len());
            let few_required = config
                .map_max_required_keys
                .is_none_or(|max| required_key_count <= max);
            if may_be_map && few_required {
                if let Some(values) = self.unified_values(props_id, field) {
                    obj.shift_remove(kw::PROPERTIES);
                    obj.shift_remove(kw::REQUIRED);
                    let object = self.dag.string(kw::OBJECT);
                    obj.insert(kw::TYPE, object);
                    let values = self.rewrite_objects(values, None, false);
                    obj.insert(kw::ADDITIONAL_PROPERTIES, values);
                    return obj.build(&mut self.dag);
                }
            }
        }

        // A field forced to some other type is left as it is
        if forced.is_some() {
            return obj.build(&mut self.dag);
        }
        // --- Recurse into nested values ---
        self.rewrite_fields(&mut obj);
        for i in 0..obj.0.len() {
            let (k, v) = obj.0[i];
            if matches!(
                k,
                kw::PROPERTIES
                    | kw::ITEMS
                    | kw::TYPE
                    | kw::REQUIRED
                    | kw::SCHEMA
                    | kw::NAMESPACE
                    | kw::NAME
            ) {
                continue;
            }
            if self.is_dag_object(v) {
                obj.0[i].1 = self.rewrite_objects(v, Some(k), false);
            }
        }
        obj.build(&mut self.dag)
    }

    #[cfg(feature = "dag-typed-ir")]
    fn check_force_parent_field_types_slice(&self, props: &[(Sym, Id)]) -> Option<&'c str> {
        let config = self.config;
        if config.force_parent_field_types.is_empty() {
            return None;
        }
        #[cfg(feature = "unify-dense-slab")]
        {
            if self.cfg_force_parent.len() == config.force_parent_field_types.len()
                || self.dag.num_syms() == self.cfg_resolved_limit
            {
                for &(sym, forced_parent_type) in &self.cfg_force_parent {
                    if props.iter().any(|&(k, _)| k == sym) {
                        return Some(forced_parent_type);
                    }
                }
                return None;
            }
        }
        for (prop_key, forced_parent_type) in &config.force_parent_field_types {
            if props.iter().any(|&(k, _)| self.dag.name(k) == prop_key) {
                return Some(forced_parent_type.as_str());
            }
        }
        None
    }

    /// Zero-`ObjBuf` rewrite path for first-class `RecordTerm`s (`dag-typed-ir`).
    #[cfg(feature = "dag-typed-ir")]
    fn rewrite_record_anew(&mut self, schema: Id, field: Option<Sym>, is_root: bool) -> Id {
        let config = self.config;
        #[cfg(feature = "unify-dense-slab")]
        let forced = field.and_then(|f| self.force_field_type_sym(f));
        #[cfg(not(feature = "unify-dense-slab"))]
        let forced = self
            .field_name(field)
            .and_then(|name| config.force_field_types.get(name))
            .map(String::as_str);
        if let Some(f) = forced {
            match f {
                "map" => {
                    let mat = self.dag.materialize_record_shallow(schema);
                    return self.rewrite_objects_anew(mat, field, is_root);
                }
                "record" => {
                    return self.rewrite_record_fields(schema);
                }
                _ => {}
            }
        }
        let props = self.dag.rec_props_slice(schema);
        if self.check_force_parent_field_types_slice(props) == Some("record") {
            return self.rewrite_record_fields(schema);
        }
        #[cfg(feature = "unify-dense-slab")]
        let holds_promoted = !config.force_scalar_promotion.is_empty()
            && props.iter().any(|&(k, _)| self.is_forced_scalar_sym(k));
        #[cfg(not(feature = "unify-dense-slab"))]
        let holds_promoted = props
            .iter()
            .any(|&(k, _)| self.is_forced_scalar(self.dag.name(k)));
        #[cfg(feature = "unify-dense-slab")]
        let field_promoted = field.is_some_and(|f| self.is_forced_scalar_sym(f));
        #[cfg(not(feature = "unify-dense-slab"))]
        let field_promoted = self
            .field_name(field)
            .is_some_and(|f| self.is_forced_scalar(f));
        if field_promoted || holds_promoted {
            return self.rewrite_record_fields(schema);
        }

        let may_be_map =
            props.len() >= config.map_threshold && !(is_root && config.no_root_map);
        if may_be_map {
            if let Some(values) = self.identical_record_values_rec(schema) {
                let type_id = self.dag.get(schema, kw::TYPE).unwrap();
                let values = self.rewrite_objects(values, None, false);
                return self
                    .dag
                    .object(&[(kw::TYPE, type_id), (kw::ADDITIONAL_PROPERTIES, values)]);
            }
            let required_key_count = self.dag.record_req_len(schema);
            let few_required = config
                .map_max_required_keys
                .is_none_or(|max| required_key_count <= max);
            if few_required {
                if let Some(values) = self.unified_values_rec(schema, field) {
                    let object = self.dag.string(kw::OBJECT);
                    let values = self.rewrite_objects(values, None, false);
                    return self
                        .dag
                        .object(&[(kw::TYPE, object), (kw::ADDITIONAL_PROPERTIES, values)]);
                }
            }
        }
        if forced.is_some() {
            return schema;
        }
        self.rewrite_record_fields(schema)
    }

    #[cfg(feature = "dag-typed-ir")]
    fn rewrite_record_fields(&mut self, schema: Id) -> Id {
        let frame = self.pair_scratch.len();
        self.pair_scratch
            .extend_from_slice(self.dag.rec_props_slice(schema));
        let end = self.pair_scratch.len();
        let mut changed = false;
        for i in frame..end {
            let (k, v) = self.pair_scratch[i];
            let nv = self.rewrite_objects(v, Some(k), false);
            if nv != v {
                self.pair_scratch[i].1 = nv;
                changed = true;
            }
        }
        let out = if changed {
            let start = self.dag.entries.len();
            self.dag
                .entries
                .extend_from_slice(&self.pair_scratch[frame..end]);
            self.dag.intern_record_rebuilt(schema, start)
        } else {
            schema
        };
        self.pair_scratch.truncate(frame);
        out
    }

    #[cfg(feature = "dag-typed-ir")]
    fn identical_record_values_rec(&mut self, schema: Id) -> Option<Id> {
        let props = self.dag.rec_props_slice(schema);
        if props.len() <= 1 {
            return None;
        }
        let first = props[0].1;
        let fm = self.dag.meta(first);
        if !(fm.type_id != crate::dag::UNSET
            && self.dag.is_sym(fm.type_id, kw::OBJECT)
            && fm.is_record())
        {
            return None;
        }
        if props.iter().all(|&(_, v)| v == first) {
            return Some(first);
        }
        let values: Vec<Id> = props.iter().map(|&(_, v)| v).collect();
        values[1..]
            .iter()
            .all(|&v| self.dag.same(v, first))
            .then_some(first)
    }

    #[cfg(feature = "dag-typed-ir")]
    fn unified_values_rec(&mut self, schema: Id, field: Option<Sym>) -> Option<Id> {
        let props = self.dag.rec_props_slice(schema);
        if props.is_empty() {
            return None;
        }
        let no_unify = self.in_no_unify_slice(props);
        let children: Vec<Id> = props.iter().map(|&(_, v)| v).collect();
        self.unified_values_children(&children, no_unify, field)
    }

    /// `rewrite_fields`
    fn rewrite_fields(&mut self, obj: &mut ObjBuf) {
        #[cfg(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        ))]
        {
            if let Some(props_id) = obj.get(kw::PROPERTIES) {
                if let Some(props_obj) = self.dag.as_object(props_id) {
                    let frame = self.pair_scratch.len();
                    self.pair_scratch.extend(props_obj.iter());
                    let end = self.pair_scratch.len();
                    let mut changed = false;
                    for i in frame..end {
                        let (k, v) = self.pair_scratch[i];
                        let nv = self.rewrite_objects(v, Some(k), false);
                        if nv != v {
                            self.pair_scratch[i].1 = nv;
                            changed = true;
                        }
                    }
                    if changed {
                        let start = self.dag.entries.len();
                        self.dag
                            .entries
                            .extend_from_slice(&self.pair_scratch[frame..end]);
                        let props = self.dag.object_from(start);
                        obj.insert(kw::PROPERTIES, props);
                    }
                    self.pair_scratch.truncate(frame);
                }
            }
            if let Some(items) = obj.get(kw::ITEMS) {
                let new_items = self.rewrite_objects(items, None, false);
                if new_items != items {
                    obj.insert(kw::ITEMS, new_items);
                }
            }
            return;
        }
        #[cfg(not(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        )))]
        {
            if let Some(entries) = obj
                .get(kw::PROPERTIES)
                .and_then(|p| self.dag.as_object(p))
                .map(Obj::to_vec)
            {
                let entries: Vec<(Sym, Id)> = entries
                    .into_iter()
                    .map(|(k, v)| (k, self.rewrite_objects(v, Some(k), false)))
                    .collect();
                let props = self.dag.object(&entries);
                obj.insert(kw::PROPERTIES, props);
            }
            if let Some(items) = obj.get(kw::ITEMS) {
                let items = self.rewrite_objects(items, None, false);
                obj.insert(kw::ITEMS, items);
            }
        }
    }

    /// `promote_forced_scalar`: the promoted schema, if promoted.
    fn promote_forced_scalar(&mut self, schema: Id, field: Option<Sym>) -> Option<Id> {
        let name = field?;
        #[cfg(feature = "unify-dense-slab")]
        if !self.is_forced_scalar_sym(name) || self.force_field_type_sym(name).is_some() {
            return None;
        }
        #[cfg(not(feature = "unify-dense-slab"))]
        {
            let name_str = self.dag.name(name);
            if !self.is_forced_scalar(name_str)
                || self.config.force_field_types.contains_key(name_str)
            {
                return None;
            }
        }
        let t = self.dag.get(schema, kw::TYPE)?;
        let scalar_type = match self.dag.term(t) {
            Term::String(t) => Some(t),
            Term::Array(types)
                if types.len() == 2 && types.iter().any(|&t| self.dag.is_sym(t, kw::NULL)) =>
            {
                types
                    .iter()
                    .copied()
                    .find(|&t| !self.dag.is_sym(t, kw::NULL))
                    .and_then(|t| self.dag.as_sym(t))
            }
            _ => None,
        }
        .filter(|t| matches!(*t, kw::STRING | kw::INTEGER | kw::NUMBER | kw::BOOLEAN))?;
        let key = self.promoted_key(name, scalar_type);
        Some(self.record_of(key, schema))
    }

    /// `identical_record_values`
    fn identical_record_values(&mut self, props: Id) -> Option<Id> {
        #[cfg(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        ))]
        {
            let props_obj = self.dag.as_object(props)?;
            if props_obj.len() <= 1 {
                return None;
            }
            let first = props_obj.first()?.1;
            let fm = self.dag.meta(first);
            if !(fm.type_id != crate::dag::UNSET
                && self.dag.is_sym(fm.type_id, kw::OBJECT)
                && fm.is_record())
            {
                return None;
            }
            // Fast path: all identical Id (zero allocation!)
            if props_obj.values().all(|v| v == first) {
                return Some(first);
            }
            let values: Vec<Id> = props_obj.values().collect();
            return values[1..]
                .iter()
                .all(|&v| self.dag.same(v, first))
                .then_some(first);
        }
        #[cfg(not(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        )))]
        {
            let values: Vec<Id> = self.dag.as_object(props)?.values().collect();
            let &first = values.first()?;
            let is_record = self
                .dag
                .get(first, kw::TYPE)
                .is_some_and(|t| self.dag.is_sym(t, kw::OBJECT))
                && self.dag.get(first, kw::PROPERTIES).is_some();
            (is_record && values.len() > 1 && values[1..].iter().all(|&v| self.dag.same(v, first)))
                .then_some(first)
        }
    }

    /// `unified_values`
    fn unified_values(&mut self, props: Id, field: Option<Sym>) -> Option<Id> {
        let props_obj = self.dag.as_object(props)?;
        let children: Vec<Id> = props_obj.values().collect();
        let no_unify = self.in_no_unify(props_obj);
        self.unified_values_children(&children, no_unify, field)
    }

    fn unified_values_children(
        &mut self,
        children: &[Id],
        no_unify: bool,
        field: Option<Sym>,
    ) -> Option<Id> {
        let &first = children.first()?;
        let first = self.non_null(first);
        let homog_start = (self.config.profile && children.len() > 50)
            .then(std::time::Instant::now);
        let homogeneous = children.iter().all(|&child| {
            let view = self.non_null(child);
            self.dag.same(view, first)
        });
        let mut unified = if homogeneous {
            Some(first)
        } else if !self.config.unify_maps || no_unify {
            None
        } else {
            let raw_path = field.unwrap_or(kw::EMPTY);
            #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
            let path = self.normalize_promo(raw_path);
            #[cfg(not(all(feature = "dag-typed-ir", feature = "unify-dense-slab")))]
            let path = raw_path;
            let unify_start = (self.config.profile && children.len() > 50)
                .then(std::time::Instant::now);
            let all_arrays = children.iter().all(|&s| {
                self.dag
                    .get(s, kw::TYPE)
                    .is_some_and(|t| self.dag.is_sym(t, kw::ARRAY))
            });
            let unified = if all_arrays {
                // Arrays: their items are unified, and every array must have them
                let items: Option<Vec<Id>> = children
                    .iter()
                    .map(|&s| self.dag.get(s, kw::ITEMS))
                    .collect();
                items
                    .and_then(|items| self.check_unifiable_item_schemas(&items, path))
                    .map(|items| {
                        let array = self.dag.string(kw::ARRAY);
                        self.dag.object(&[(kw::TYPE, array), (kw::ITEMS, items)])
                    })
            } else {
                self.check_unifiable_schemas(children, path)
            };
            if let Some(us) = unify_start {
                anstream::eprintln!(
                    "Unification of {} child schemas took {:?}",
                    children.len(),
                    us.elapsed()
                );
            }
            unified
        };
        if let Some(hs) = homog_start {
            anstream::eprintln!(
                "Homogeneity check on {} schemas took {:?}",
                children.len(),
                hs.elapsed()
            );
        }
        if let Some(schema) = unified.filter(|&schema| self.contains_anyof(schema)) {
            unified = Some(self.process_anyof_unions(schema, field.unwrap_or(kw::EMPTY)));
        }
        unified
    }

    /// `preprocess_map_values`
    fn preprocess_map_values(&mut self, obj: &mut ObjBuf) {
        if let Some(entries) = obj
            .get(kw::PROPERTIES)
            .and_then(|p| self.dag.as_object(p))
            .map(Obj::to_vec)
        {
            let entries: Vec<(Sym, Id)> = entries
                .into_iter()
                .map(|(key, value)| (key, self.preprocess_force_field_types(value)))
                .collect();
            let props = self.dag.object(&entries);
            obj.insert(kw::PROPERTIES, props);
        }
        if let Some(items) = obj.get(kw::ITEMS) {
            let items = self.preprocess_force_field_types(items);
            obj.insert(kw::ITEMS, items);
        }
        if let Some(branches) = obj
            .get(kw::ANY_OF)
            .and_then(|a| self.dag.as_array(a))
            .map(<[Id]>::to_vec)
        {
            let branches: Vec<Id> = branches
                .into_iter()
                .map(|branch| {
                    #[cfg(feature = "dag-typed-ir")]
                    let branch = self.dag.materialize_record_shallow(branch);
                    match self.dag.as_object(branch).map(ObjBuf::of) {
                        Some(mut b) if b.contains(kw::PROPERTIES) => {
                            self.preprocess_map_values(&mut b);
                            b.build(&mut self.dag)
                        }
                        _ => self.preprocess_force_field_types(branch),
                    }
                })
                .collect();
            let branches = self.dag.array(&branches);
            obj.insert(kw::ANY_OF, branches);
        }
    }

    /// `preprocess_force_field_types`
    pub(crate) fn preprocess_force_field_types(&mut self, schema: Id) -> Id {
        #[cfg(feature = "unify-dense-slab")]
        if self.cfg_resolved_limit == 0 {
            self.ensure_config_syms();
        }
        #[cfg(feature = "dag-typed-ir")]
        let schema = self.dag.materialize_record_shallow(schema);
        #[cfg(not(feature = "unify-dense-slab"))]
        let config = self.config;
        match self.dag.term(schema) {
            Term::Object(obj) => {
                let mut obj = ObjBuf::of(obj);
                if let Some(entries) = obj
                    .get(kw::PROPERTIES)
                    .and_then(|p| self.dag.as_object(p))
                    .map(Obj::to_vec)
                {
                    let entries: Vec<(Sym, Id)> = entries
                        .into_iter()
                        .map(|(name, mut field_schema)| {
                            #[cfg(feature = "unify-dense-slab")]
                            let forced = self.force_field_type_sym(name);
                            #[cfg(not(feature = "unify-dense-slab"))]
                            let forced = config
                                .force_field_types
                                .get(self.dag.name(name))
                                .map(String::as_str);
                            if forced == Some("map") {
                                field_schema = self.convert_to_map(field_schema, name);
                            }
                            (name, self.preprocess_force_field_types(field_schema))
                        })
                        .collect();
                    let props = self.dag.object(&entries);
                    obj.insert(kw::PROPERTIES, props);
                }
                for keyword in [kw::ITEMS, kw::ADDITIONAL_PROPERTIES] {
                    if let Some(value) = obj.get(keyword) {
                        let value = self.preprocess_force_field_types(value);
                        obj.insert(keyword, value);
                    }
                }
                if let Some(any_of) = obj
                    .get(kw::ANY_OF)
                    .and_then(|a| self.dag.as_array(a))
                    .map(<[Id]>::to_vec)
                {
                    let any_of: Vec<Id> = any_of
                        .into_iter()
                        .map(|item| self.preprocess_force_field_types(item))
                        .collect();
                    let any_of = self.dag.array(&any_of);
                    obj.insert(kw::ANY_OF, any_of);
                }
                obj.build(&mut self.dag)
            }
            Term::Array(items) => {
                let items: Vec<Id> = items.to_vec();
                let items: Vec<Id> = items
                    .into_iter()
                    .map(|item| self.preprocess_force_field_types(item))
                    .collect();
                self.dag.array(&items)
            }
            _ => schema,
        }
    }

    /// `convert_to_map`
    fn convert_to_map(&mut self, schema: Id, field: Sym) -> Id {
        #[cfg(feature = "dag-typed-ir")]
        let schema = self.dag.materialize_record_shallow(schema);
        let null_object = |on: &mut Self| {
            let null = on.dag.string(kw::NULL);
            let object = on.dag.string(kw::OBJECT);
            on.dag.array(&[null, object])
        };
        if let Some(items) = self.dag.as_array(schema) {
            let has_null = items.iter().any(|&v| {
                self.dag.is_sym(v, kw::NULL)
                    || self
                        .dag
                        .get(v, kw::TYPE)
                        .is_some_and(|t| self.dag.is_sym(t, kw::NULL))
            });
            let t = if has_null {
                null_object(self)
            } else {
                self.dag.string(kw::OBJECT)
            };
            let string = self.typed(kw::STRING);
            return self
                .dag
                .object(&[(kw::TYPE, t), (kw::ADDITIONAL_PROPERTIES, string)]);
        }
        let Some(obj) = self.dag.as_object(schema) else {
            return schema;
        };
        let mut obj = ObjBuf::of(obj);
        if obj.contains(kw::ADDITIONAL_PROPERTIES) {
            return schema;
        }
        self.preprocess_map_values(&mut obj);
        let is_nullable = obj
            .get(kw::TYPE)
            .and_then(|t| self.dag.as_array(t))
            .is_some_and(|ts| ts.iter().any(|&t| self.dag.is_sym(t, kw::NULL)));
        let values = self.forced_map_value_schema(&obj, Some(field));
        obj.shift_remove(kw::PROPERTIES);
        obj.shift_remove(kw::REQUIRED);
        obj.shift_remove(kw::ANY_OF);
        obj.shift_remove(kw::ITEMS);
        let t = if is_nullable {
            null_object(self)
        } else {
            self.dag.string(kw::OBJECT)
        };
        obj.insert(kw::TYPE, t);
        obj.insert(kw::ADDITIONAL_PROPERTIES, values);
        obj.build(&mut self.dag)
    }

    #[cfg(all(
        feature = "finalise-bench",
        not(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        ))
    ))]
    pub(crate) fn stats(&self) -> (usize, usize, usize, usize, usize) {
        (
            self.non_null.len(),
            self.any_of.len(),
            self.rewritten.len(),
            self.pairs.len(),
            self.paths.len(),
        )
    }

    #[cfg(all(
        feature = "finalise-bench",
        any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        )
    ))]
    pub(crate) fn stats(&self) -> (usize, usize, usize, usize, usize) {
        let set = |v: &Vec<Id>| v.iter().filter(|&&x| x != crate::dag::UNSET).count();
        (
            set(&self.non_null_vec),
            set(&self.make_nullable_vec),
            self.rewritten.len(),
            self.pairs.len(),
            self.paths.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    include!("../../tests/on_dag.rs");
}
