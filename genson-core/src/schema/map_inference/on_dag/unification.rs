//! `unification.rs` on a DAG: the same functions, case for case, on ids.
//!
//! Each pair is unified as `check_unifiable_schemas` unifies it, the way the borrowed
//! schemas of `unification.rs` are; its owned pairs (`unify_pair` and its kinds) give the
//! same schemas, as `test_owned_unification_matches_the_borrowed` checks. Ids are copied
//! rather than moved, so there is no owned way here.

use super::OnDag;
use crate::dag::{kw, Id, ObjBuf, Sym};
#[cfg(not(feature = "unify-dense-slab"))]
use rustc_hash::FxHashMap;

/// The scalar types, as in `unification.rs`.
const SCALAR_TYPES: [Sym; 4] = [kw::STRING, kw::NUMBER, kw::INTEGER, kw::BOOLEAN];

#[cfg(feature = "unify-dense-slab")]
#[inline(always)]
fn normalise_nullable_dag(dag: &crate::dag::Dag, mut schema: Id) -> Id {
    #[cfg(feature = "dag-typed-ir")]
    {
        while crate::dag::Dag::is_arena_id(schema) {
            let m = dag.meta(schema);
            if !m.is_nullable_wrapper() {
                return schema;
            }
            schema = m.nullable_inner;
        }
        return crate::dag::Dag::unwrap_nullable_arr_imm(schema);
    }
    #[cfg(not(feature = "dag-typed-ir"))]
    loop {
        let m = dag.meta(schema);
        if !m.is_nullable_wrapper() {
            return schema;
        }
        schema = m.nullable_inner;
    }
}

impl OnDag<'_> {
    fn is_null(&self, id: Id) -> bool {
        self.dag.is_sym(id, kw::NULL)
    }

    /// `normalise_nullable`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn normalise_nullable(&self, mut schema: Id) -> Id {
        while let Some(&[a, b]) = self.dag.as_array(schema) {
            if self.is_null(a) {
                schema = b;
            } else if self.is_null(b) {
                schema = a;
            } else {
                break;
            }
        }
        schema
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    pub(super) fn normalise_nullable(&self, mut schema: Id) -> Id {
        loop {
            let m = self.dag.meta(schema);
            if !m.is_nullable_wrapper() {
                return schema;
            }
            schema = m.nullable_inner;
        }
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    pub(super) fn normalise_nullable(&self, mut schema: Id) -> Id {
        while crate::dag::Dag::is_arena_id(schema) {
            let m = self.dag.meta(schema);
            if !m.is_nullable_wrapper() {
                return schema;
            }
            schema = m.nullable_inner;
        }
        crate::dag::Dag::unwrap_nullable_arr_imm(schema)
    }

    /// `nullable_type`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn nullable_type(&self, schema: Id) -> Option<Id> {
        let types = self.dag.as_array(self.dag.get(schema, kw::TYPE)?)?;
        if types.len() == 2 && types.iter().any(|&t| self.is_null(t)) {
            types.iter().copied().find(|&t| !self.is_null(t))
        } else {
            None
        }
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    fn nullable_type(&self, schema: Id) -> Option<Id> {
        let m = self.dag.meta(schema);
        (m.tag == 6 && m.nullable_inner != crate::dag::UNSET).then_some(m.nullable_inner)
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    fn nullable_type(&self, schema: Id) -> Option<Id> {
        self.dag.nullable_type_fast(schema)
    }

    /// `base_type`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn base_type(&self, schema: Id) -> Option<Sym> {
        let t = self.dag.get(schema, kw::TYPE)?;
        match self.dag.as_sym(t) {
            Some(t) => Some(t),
            None => self.dag.as_sym(self.nullable_type(schema)?),
        }
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    fn base_type(&self, schema: Id) -> Option<Sym> {
        let b = self.dag.meta(schema).base_type_sym;
        (b != crate::dag::UNSET).then_some(b)
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    fn base_type(&self, schema: Id) -> Option<Sym> {
        self.dag.base_type_fast(schema)
    }

    /// `get_scalar_type_name`
    #[inline(always)]
    fn scalar_type_name(&self, schema: Id) -> Option<Sym> {
        self.base_type(schema).filter(|t| SCALAR_TYPES.contains(t))
    }

    /// `is_scalar_schema`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn is_scalar(&self, schema: Id) -> bool {
        self.scalar_type_name(self.normalise_nullable(schema))
            .is_some()
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    pub(super) fn is_scalar(&self, schema: Id) -> bool {
        self.dag
            .meta(self.normalise_nullable(schema))
            .is_scalar_direct()
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    pub(super) fn is_scalar(&self, schema: Id) -> bool {
        self.dag
            .is_scalar_direct_fast(self.normalise_nullable(schema))
    }

    /// `is_array_schema`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn is_array(&self, schema: Id) -> bool {
        self.base_type(self.normalise_nullable(schema)) == Some(kw::ARRAY)
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    fn is_array(&self, schema: Id) -> bool {
        self.dag
            .meta(self.normalise_nullable(schema))
            .is_array_direct()
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    fn is_array(&self, schema: Id) -> bool {
        self.dag
            .is_array_direct_fast(self.normalise_nullable(schema))
    }

    /// `is_object_schema`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn is_record(&self, schema: Id) -> bool {
        self.base_type(schema) == Some(kw::OBJECT) && self.dag.get(schema, kw::PROPERTIES).is_some()
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    pub(super) fn is_record(&self, schema: Id) -> bool {
        self.dag.meta(schema).is_record()
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    pub(super) fn is_record(&self, schema: Id) -> bool {
        self.dag.is_record_fast(schema)
    }

    /// `is_map_schema`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn is_map(&self, schema: Id) -> bool {
        self.base_type(schema) == Some(kw::OBJECT)
            && self.dag.get(schema, kw::ADDITIONAL_PROPERTIES).is_some()
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    fn is_map(&self, schema: Id) -> bool {
        self.dag.meta(schema).is_map()
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    fn is_map(&self, schema: Id) -> bool {
        self.dag.is_map_fast(schema)
    }

    /// `is_empty_record_schema`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn is_empty_record(&self, schema: Id) -> bool {
        if self.base_type(schema) != Some(kw::OBJECT) {
            return false;
        }
        let values = self.dag.get(schema, kw::ADDITIONAL_PROPERTIES);
        if values.is_some_and(|v| {
            self.dag.as_object(v).is_some()
                || matches!(self.dag.term(v), crate::dag::Term::Bool(true))
        }) {
            return false;
        }
        match self.dag.get(schema, kw::PROPERTIES) {
            None => true,
            Some(properties) => self.dag.as_object(properties).is_some_and(|p| p.is_empty()),
        }
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    fn is_empty_record(&self, schema: Id) -> bool {
        self.dag.meta(schema).is_empty_record()
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    fn is_empty_record(&self, schema: Id) -> bool {
        self.dag.is_empty_record_fast(schema)
    }

    /// A schema with its `type` replaced (in place) by `t`.
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn with_type(&mut self, schema: Id, t: Id) -> Id {
        let Some(obj) = self.dag.as_object(schema) else {
            return schema;
        };
        let mut obj = ObjBuf::of(obj);
        obj.insert(kw::TYPE, t);
        obj.build(&mut self.dag)
    }

    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    #[inline(always)]
    fn with_type(&mut self, schema: Id, t: Id) -> Id {
        self.dag.with_key_direct(schema, kw::TYPE, t)
    }

    /// `null_and`: `["null", t]`, or a list of types `t` with `null` put first in it.
    fn null_and(&mut self, t: Id) -> Id {
        let null = self.dag.string(kw::NULL);
        match self.dag.as_array(t).map(<[Id]>::to_vec) {
            Some(types) if types.iter().any(|&t| self.is_null(t)) => t,
            Some(types) => {
                let types: Vec<Id> = std::iter::once(null).chain(types).collect();
                self.dag.array(&types)
            }
            None => self.dag.array(&[null, t]),
        }
    }

    /// `NonNullView::to_value` of `non_null_view`: two schemas' views are equal when these
    /// are the same, as `Value`s.
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn non_null(&mut self, schema: Id) -> Id {
        if let Some(&known) = self.non_null.get(&schema) {
            return known;
        }
        let view = match self.dag.as_array(schema) {
            Some(pair) if pair.len() == 2 && pair.iter().any(|&v| self.is_null(v)) => {
                pair.iter().copied().find(|&v| !self.is_null(v))
            }
            _ => None,
        };
        let view = match view {
            Some(inner) => inner,
            None => match self.nullable_type(schema) {
                Some(t) => self.with_type(schema, t),
                None => schema,
            },
        };
        self.non_null.insert(schema, view);
        view
    }

    #[cfg(feature = "compile-typed-dag")]
    pub(super) fn non_null(&mut self, schema: Id) -> Id {
        let idx = schema as usize;
        if let Some(&known) = self.non_null_vec.get(idx) {
            if known != crate::dag::UNSET {
                return known;
            }
        }
        let m = self.dag.meta(schema);
        let view = if m.tag == 5
            && m.is_nullable_wrapper()
            && m.nullable_inner != self.dag.str_null()
        {
            m.nullable_inner
        } else if let Some(t) = self.nullable_type(schema) {
            self.with_type(schema, t)
        } else {
            schema
        };
        if self.non_null_vec.len() <= idx {
            self.non_null_vec.resize(idx + 1, crate::dag::UNSET);
        }
        self.non_null_vec[idx] = view;
        view
    }

    #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
    pub(super) fn non_null(&mut self, schema: Id) -> Id {
        if let Some(imm) = crate::dag::Dag::try_non_null_imm(schema) {
            return imm;
        }
        #[cfg(feature = "dag-typed-ir")]
        if let Some(rec) = self.dag.try_non_null_record(schema) {
            return rec;
        }
        debug_assert!(crate::dag::Dag::is_arena_id(schema));
        let idx = schema as usize;
        if let Some(&known) = self.non_null_vec.get(idx) {
            if known != crate::dag::UNSET {
                return known;
            }
        }
        let m = self.dag.meta(schema);
        let view = if m.tag == 5
            && m.is_nullable_wrapper()
            && m.nullable_inner != self.dag.str_null()
        {
            m.nullable_inner
        } else if let Some(t) = self.nullable_type(schema) {
            self.with_type(schema, t)
        } else {
            schema
        };
        if self.non_null_vec.len() <= idx {
            self.non_null_vec.resize(idx + 1, crate::dag::UNSET);
        }
        self.non_null_vec[idx] = view;
        view
    }

    /// `try_make_nullable_union`
    #[inline]
    fn try_make_nullable_union(&mut self, a: Id, b: Id) -> Option<Id> {
        #[cfg(feature = "dag-typed-ir")]
        if !self.is_null_schema(a) {
            return None;
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        if !self.is_null(self.dag.get(a, kw::TYPE)?) {
            return None;
        }
        let other = self.dag.get(b, kw::TYPE).filter(|&t| !self.is_null(t))?;
        #[cfg(feature = "dag-typed-ir")]
        if !self.dag.is_object(b) {
            return None;
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        self.dag.as_object(b)?;
        let types = self.null_and(other);
        Some(self.with_type(b, types))
    }

    /// `schemas_compatible_unequal`
    fn schemas_compatible_unequal(&mut self, existing: Id, new: Id) -> Option<Id> {
        if let Some(result) = self
            .try_make_nullable_union(existing, new)
            .or_else(|| self.try_make_nullable_union(new, existing))
        {
            return Some(result);
        }
        let (existing_type, new_type) = (self.nullable_type(existing), self.nullable_type(new));
        existing_type.or(new_type)?;
        let existing_view = match existing_type {
            Some(t) => self.with_type(existing, t),
            None => existing,
        };
        let new_view = match new_type {
            Some(t) => self.with_type(new, t),
            None => new,
        };
        if !self.dag.same(existing_view, new_view) {
            return None;
        }
        match self.dag.get(existing_view, kw::TYPE) {
            Some(inner) => {
                let types = self.null_and(inner);
                Some(self.with_type(existing_view, types))
            }
            None => Some(existing_view),
        }
    }

    /// Normalize a raw entry field/path symbol into the exact quotient modulo `promotion_field_name`:
    /// `kw::EMPTY` if the symbol has no non-empty segment other than `"items"` / `"additionalProperties"`,
    /// otherwise the `Sym` of the last such `.`-separated segment.
    #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
    #[inline(always)]
    pub(super) fn normalize_promo(&mut self, sym: Sym) -> Sym {
        if sym == kw::EMPTY || sym == kw::ITEMS || sym == kw::ADDITIONAL_PROPERTIES {
            return kw::EMPTY;
        }
        if !self.dag.sym_has_dot(sym) {
            return sym;
        }
        self.join_with_dots(kw::EMPTY, sym)
    }

    #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
    #[cold]
    fn join_with_dots(&mut self, promo: Sym, field: Sym) -> Sym {
        let seg = self
            .dag
            .name(field)
            .rsplit('.')
            .find(|s| !s.is_empty() && *s != "items" && *s != "additionalProperties")
            .map(str::to_string);
        match seg {
            Some(s) => self.dag.sym(&s),
            None => promo,
        }
    }

    /// `path.field`, as `format!("{path}.{field}")`.
    /// Under `dag-typed-ir` + `unify-dense-slab`, `path` is maintained in its exact quotient
    /// modulo `promotion_field_name` (`H(p.f) == H(f).or(H(p))`), eliminating string formatting,
    /// `self.paths` map lookups, and `self.pairs` fragmentation across identical sub-paths.
    #[inline(always)]
    pub(super) fn join(&mut self, path: Sym, field: Sym) -> Sym {
        #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
        {
            if field == kw::EMPTY || field == kw::ITEMS || field == kw::ADDITIONAL_PROPERTIES {
                return path;
            }
            if !self.dag.sym_has_dot(field) {
                return field;
            }
            return self.join_with_dots(path, field);
        }
        #[cfg(not(all(feature = "dag-typed-ir", feature = "unify-dense-slab")))]
        {
            if let Some(&joined) = self.paths.get(&(path, field)) {
                return joined;
            }
            let joined = format!("{}.{}", self.dag.name(path), self.dag.name(field));
            let joined = self.dag.sym(&joined);
            self.paths.insert((path, field), joined);
            joined
        }
    }

    /// `make_promoted_scalar_key`
    pub(super) fn promoted_key(&mut self, field: Sym, scalar_type: Sym) -> Sym {
        let key = crate::schema::make_promoted_scalar_key(
            self.dag.name(field),
            self.dag.name(scalar_type),
        );
        self.dag.sym(&key)
    }

    /// `{"type": "object", "properties": {<key>: schema}}`
    pub(super) fn record_of(&mut self, key: Sym, schema: Id) -> Id {
        let object = self.dag.string(kw::OBJECT);
        let properties = self.dag.object(&[(key, schema)]);
        self.dag
            .object(&[(kw::TYPE, object), (kw::PROPERTIES, properties)])
    }

    /// `{"type": t}`
    #[inline]
    pub(super) fn typed(&mut self, t: Sym) -> Id {
        #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
        {
            self.dag.typed(t)
        }
        #[cfg(not(any(feature = "dag-compact", feature = "dag-typed-ir")))]
        {
            let t = self.dag.string(t);
            self.dag.object(&[(kw::TYPE, t)])
        }
    }

    /// `promotion_field_name`
    fn promotion_field_name(&mut self, path: Sym) -> Sym {
        #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
        {
            if path == kw::EMPTY {
                return self.dag.sym("value");
            }
            return path;
        }
        #[cfg(not(all(feature = "dag-typed-ir", feature = "unify-dense-slab")))]
        {
            let name = self
                .dag
                .name(path)
                .rsplit('.')
                .find(|s| !s.is_empty() && *s != "items" && *s != "additionalProperties")
                .unwrap_or("value")
                .to_string();
            self.dag.sym(&name)
        }
    }

    /// `try_scalar_promotion`
    fn try_scalar_promotion(
        &mut self,
        object_schema: Id,
        scalar_schema: Id,
        field: Sym,
        path: Sym,
    ) -> Option<Id> {
        let scalar_type = self.scalar_type_name(scalar_schema)?;
        let key = self.promoted_key(field, scalar_type);
        let promoted = self.record_of(key, scalar_schema);
        let field_path = self.join(path, field);
        let result = self.check_unifiable_schemas(&[object_schema, promoted], field_path)?;
        #[cfg(feature = "dag-typed-ir")]
        if crate::dag::Dag::is_rec_id(result) {
            return Some(self.dag.without_required_record(result));
        }
        Some(match self.dag.as_object(result) {
            Some(obj) => {
                let mut obj = ObjBuf::of(obj);
                obj.shift_remove(kw::REQUIRED);
                obj.build(&mut self.dag)
            }
            None => result,
        })
    }

    /// `extract_field_from_nullable_schema`
    #[inline(always)]
    fn extract(&self, schema: Id, keyword: Sym) -> Option<Id> {
        self.dag.get(self.normalise_nullable(schema), keyword)
    }

    /// `unify_array_schemas`
    fn unify_array_schemas(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        if schemas.is_empty() {
            return None;
        }
        #[cfg(feature = "dag-typed-ir")]
        if let &[a, b] = schemas {
            let mut buf = [0u32; 2];
            let mut n = 0usize;
            for s in [a, b] {
                if let Some(item) = self.extract(s, kw::ITEMS) {
                    if !self.dag.is_empty_object(item) {
                        buf[n] = item;
                        n += 1;
                    }
                }
            }
            let array = self.dag.string(kw::ARRAY);
            let items = match n {
                0 => return Some(self.dag.object(&[(kw::TYPE, array)])),
                1 => buf[0],
                _ => {
                    let items_path = self.join(path, kw::ITEMS);
                    self.check_unifiable_item_schemas(&buf[..2], items_path)?
                }
            };
            return Some(self.dag.object(&[(kw::TYPE, array), (kw::ITEMS, items)]));
        }
        let items: Vec<Id> = schemas
            .iter()
            .filter_map(|&schema| self.extract(schema, kw::ITEMS))
            .filter(|&items| {
                #[cfg(feature = "dag-typed-ir")]
                {
                    !self.dag.is_empty_object(items)
                }
                #[cfg(not(feature = "dag-typed-ir"))]
                {
                    self.dag.as_object(items).is_none_or(|o| !o.is_empty())
                }
            })
            .collect();
        let array = self.dag.string(kw::ARRAY);
        let items = match items.as_slice() {
            [] => return Some(self.dag.object(&[(kw::TYPE, array)])),
            [only] => *only,
            _ => {
                let items_path = self.join(path, kw::ITEMS);
                self.check_unifiable_item_schemas(&items, items_path)?
            }
        };
        Some(self.dag.object(&[(kw::TYPE, array), (kw::ITEMS, items)]))
    }

    /// `unify_scalar_schemas`
    fn unify_scalar_schemas(&mut self, schemas: &[Id]) -> Option<Id> {
        let mut base_types = schemas.iter().filter_map(|&schema| self.base_type(schema));
        let first = base_types.next()?;
        if base_types.any(|t| t != first) {
            return None;
        }
        let first = self.dag.string(first);
        let types = self.null_and(first);
        Some(self.dag.object(&[(kw::TYPE, types)]))
    }

    /// `unify_map_schemas`
    fn unify_map_schemas(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        let values: Vec<Id> = schemas
            .iter()
            .map(|&schema| self.extract(schema, kw::ADDITIONAL_PROPERTIES))
            .collect::<Option<_>>()?;
        let null = self.typed(kw::NULL);
        let (mut nulls, mut typed) = (false, Vec::new());
        for v in values {
            match self.dag.same(v, null) {
                true => nulls = true,
                false => typed.push(v),
            }
        }
        let values_path = self.join(path, kw::ADDITIONAL_PROPERTIES);
        let values = match typed.as_slice() {
            [] => null,
            _ => {
                let values = self.check_unifiable_schemas(&typed, values_path)?;
                match nulls {
                    true => self.make_nullable(values),
                    false => values,
                }
            }
        };
        let object = self.dag.string(kw::OBJECT);
        Some(
            self.dag
                .object(&[(kw::TYPE, object), (kw::ADDITIONAL_PROPERTIES, values)]),
        )
    }

    /// `unify_field_schemas_sequential`
    #[cfg(not(feature = "unify-dense-slab"))]
    fn unify_field_schemas_sequential(
        &mut self,
        field: Sym,
        schemas: &[Id],
        path: Sym,
    ) -> Option<Id> {
        let (&first, rest) = schemas.split_first()?;
        #[cfg(not(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        )))]
        let field_path = self.join(path, field);
        #[cfg(any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        ))]
        let mut field_path: Option<Sym> = None;
        let mut unified = first;
        for &new in rest {
            if self.dag.same(unified, new) {
                continue;
            }
            #[cfg(any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            ))]
            let fp = *field_path.get_or_insert_with(|| self.join(path, field));
            #[cfg(not(any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            )))]
            let fp = field_path;
            unified = self.unify_field_pair(unified, new, field, fp, path)?;
        }
        Some(unified)
    }

    /// `unify_maps_beside_null_values`
    fn unify_maps_beside_null_values(&mut self, a: Id, b: Id, path: Sym) -> Option<Id> {
        if !(self.is_map(a) && self.is_map(b)) {
            return None;
        }
        let a_values = self.extract(a, kw::ADDITIONAL_PROPERTIES)?;
        let b_values = self.extract(b, kw::ADDITIONAL_PROPERTIES)?;
        let null = self.typed(kw::NULL);
        let (a_view, b_view) = (self.non_null(a_values), self.non_null(b_values));
        if !(self.dag.same(a_values, null)
            || self.dag.same(b_values, null)
            || self.dag.same(a_view, b_view))
        {
            return None;
        }
        let map = self.unify_map_schemas(&[a, b], path)?;
        Some(match self.nullable_type(a).or(self.nullable_type(b)) {
            Some(_) => self.make_nullable(map),
            None => map,
        })
    }

    /// `unify_forced_maps`
    fn unify_forced_maps(&mut self, a: Id, b: Id, field: Sym) -> Option<Id> {
        #[cfg(feature = "unify-dense-slab")]
        let is_forced_map = self.force_field_type_sym(field) == Some("map");
        #[cfg(not(feature = "unify-dense-slab"))]
        let is_forced_map = self
            .config
            .force_field_types
            .get(self.dag.name(field))
            .is_some_and(|t| t == "map");
        if !is_forced_map || !(self.is_map(a) && self.is_map(b)) {
            return None;
        }
        let values = [
            self.extract(a, kw::ADDITIONAL_PROPERTIES)?,
            self.extract(b, kw::ADDITIONAL_PROPERTIES)?,
        ];
        let values = self.map_value_schema(&values, false, Some(field));
        let object = self.dag.string(kw::OBJECT);
        let map = self
            .dag
            .object(&[(kw::TYPE, object), (kw::ADDITIONAL_PROPERTIES, values)]);
        Some(match self.nullable_type(a).or(self.nullable_type(b)) {
            Some(_) => self.make_nullable(map),
            None => map,
        })
    }

    /// `unify_field_pair`
    fn unify_field_pair(
        &mut self,
        unified: Id,
        new: Id,
        field: Sym,
        field_path: Sym,
        path: Sym,
    ) -> Option<Id> {
        #[cfg(feature = "dag-typed-ir")]
        if crate::dag::Dag::is_rec_id(unified) && crate::dag::Dag::is_rec_id(new) {
            let u_null = self.dag.rec_is_nullable(unified);
            let n_null = self.dag.rec_is_nullable(new);
            if u_null || n_null {
                let u_view = if u_null {
                    self.dag.try_non_null_record(unified).unwrap()
                } else {
                    unified
                };
                let n_view = if n_null {
                    self.dag.try_non_null_record(new).unwrap()
                } else {
                    new
                };
                if self.dag.same(u_view, n_view) {
                    return Some(self.dag.try_make_nullable_record(u_view).unwrap());
                }
            }
            return self.unify_pair(unified, new, field_path);
        }
        if let Some(compatible) = self.schemas_compatible_unequal(unified, new) {
            return Some(compatible);
        }
        if let Some(map) = self.unify_maps_beside_null_values(unified, new, field_path) {
            return Some(map);
        }
        if let Some(map) = self.unify_forced_maps(unified, new, field) {
            return Some(map);
        }
        let record_like = |on: &Self, s: Id| on.is_record(s) || on.is_empty_record(s);
        if (self.is_array(unified) && self.is_array(new))
            || (record_like(self, unified) && record_like(self, new))
        {
            return self.unify_pair(unified, new, field_path);
        }
        if !self.config.wrap_scalars {
            return None;
        }
        if self.is_record(unified) && self.is_scalar(new) {
            self.try_scalar_promotion(unified, new, field, path)
        } else if self.is_record(new) && self.is_scalar(unified) {
            self.try_scalar_promotion(new, unified, field, path)
        } else if self.is_scalar(unified) && self.is_scalar(new) {
            self.try_mixed_scalar_promotion(unified, new, field)
        } else {
            // An array beside a record or scalar: one array holding them, as for a union
            self.unify_anyof_schemas(&[unified, new], field)
        }
    }

    /// `check_unifiable_schemas` of a pair, remembered: unifying is a function of the two
    /// schemas and the path, and the folds below meet the same pairs again and again.
    fn unify_pair(&mut self, a: Id, b: Id, path: Sym) -> Option<Id> {
        if let Some(&known) = self.pairs.get(&(a, b, path)) {
            return known;
        }
        let unified = self.check_unifiable_schemas(&[a, b], path);
        self.pairs.insert((a, b, path), unified);
        unified
    }

    /// `unify_field_schemas_parallel`, here in turn: the same halves, the same result.
    #[cfg(not(feature = "unify-dense-slab"))]
    fn unify_field_schemas_halves(&mut self, field: Sym, schemas: &[Id], path: Sym) -> Option<Id> {
        if schemas.len() < 10 {
            return self.unify_field_schemas_sequential(field, schemas, path);
        }
        let (left, right) = schemas.split_at(schemas.len() / 2);
        let left = self.unify_field_schemas_halves(field, left, path);
        let right = self.unify_field_schemas_halves(field, right, path);
        let field_path = self.join(path, field);
        self.unify_pair(left?, right?, field_path)
    }

    /// `unify_field_schemas`
    #[cfg(not(feature = "unify-dense-slab"))]
    fn unify_field_schemas(&mut self, field: Sym, schemas: &[Id], path: Sym) -> Option<Id> {
        let needs_scalar_promo = self.config.wrap_scalars
            && ((schemas.iter().any(|&s| self.is_scalar(s))
                && schemas.iter().any(|&s| self.is_record(s)))
                || (schemas.iter().any(|&s| self.is_array(s))
                    && schemas.iter().any(|&s| !self.is_array(s))));
        if needs_scalar_promo || schemas.len() < 50 {
            self.unify_field_schemas_sequential(field, schemas, path)
        } else {
            self.unify_field_schemas_halves(field, schemas, path)
        }
    }

    /// Exact specialized 2-record unification reusing `pair_scratch` and `dag` stack frames.
    /// Falls back to general `unify_record_schemas` if any field contains `anyOf` (preserving
    /// `unified_anyofs` deferral order) or if a record has > 32 properties (avoiding quadratic scan).
    #[cfg(all(
        any(
            feature = "compile-typed-dag",
            feature = "dag-compact",
            feature = "dag-typed-ir"
        ),
        not(feature = "unify-dense-slab")
    ))]
    fn unify_two_records(&mut self, a: Id, b: Id, path: Sym) -> Option<Id> {
        #[cfg(feature = "dag-typed-ir")]
        let (na, nb, len_a, len_b) = {
            let na = self.normalise_nullable(a);
            let nb = self.normalise_nullable(b);
            let la = match self.dag.record_props(na) {
                Some(pv) => pv.len(),
                None if self.is_empty_record(a) => 0,
                None => return None,
            };
            let lb = match self.dag.record_props(nb) {
                Some(pv) => pv.len(),
                None if self.is_empty_record(b) => 0,
                None => return None,
            };
            (na, nb, la, lb)
        };
        #[cfg(not(feature = "dag-typed-ir"))]
        let props_a_id = match self.extract(a, kw::PROPERTIES) {
            Some(p) if self.dag.as_object(p).is_some() => Some(p),
            _ if self.is_empty_record(a) => None,
            _ => return None,
        };
        #[cfg(not(feature = "dag-typed-ir"))]
        let props_b_id = match self.extract(b, kw::PROPERTIES) {
            Some(p) if self.dag.as_object(p).is_some() => Some(p),
            _ if self.is_empty_record(b) => None,
            _ => return None,
        };
        #[cfg(not(feature = "dag-typed-ir"))]
        let len_a = props_a_id.and_then(|p| self.dag.as_object(p)).map_or(0, |o| o.len());
        #[cfg(not(feature = "dag-typed-ir"))]
        let len_b = props_b_id.and_then(|p| self.dag.as_object(p)).map_or(0, |o| o.len());
        if len_a > 32 && len_b > 32 {
            return self.unify_record_schemas_general(&[a, b], path);
        }

        let frame_a = self.pair_scratch.len();
        let mut has_anyof = false;
        #[cfg(feature = "dag-typed-ir")]
        {
            if let Some(pv) = self.dag.record_props(na) {
                let dag = &self.dag;
                let ps = &mut self.pair_scratch;
                pv.for_each(|k, v| {
                    if has_anyof {
                        return;
                    }
                    let mut nv = v;
                    while dag.meta(nv).is_nullable_wrapper() {
                        nv = dag.meta(nv).nullable_inner;
                    }
                    if dag.meta(nv).any_of_id != crate::dag::UNSET {
                        has_anyof = true;
                        return;
                    }
                    ps.push((k, nv));
                });
            }
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        if let Some(pa) = props_a_id {
            if let Some(obj) = self.dag.as_object(pa) {
                for (k, v) in obj.iter() {
                    let nv = self.normalise_nullable(v);
                    if self.dag.meta(nv).any_of_id != crate::dag::UNSET {
                        has_anyof = true;
                        break;
                    }
                    self.pair_scratch.push((k, nv));
                }
            }
        }
        if has_anyof {
            self.pair_scratch.truncate(frame_a);
            return self.unify_record_schemas_general(&[a, b], path);
        }
        let end_a = self.pair_scratch.len();
        #[cfg(feature = "dag-typed-ir")]
        {
            if let Some(pv) = self.dag.record_props(nb) {
                let dag = &self.dag;
                let ps = &mut self.pair_scratch;
                pv.for_each(|k, v| {
                    if has_anyof {
                        return;
                    }
                    let mut nv = v;
                    while dag.meta(nv).is_nullable_wrapper() {
                        nv = dag.meta(nv).nullable_inner;
                    }
                    if dag.meta(nv).any_of_id != crate::dag::UNSET {
                        has_anyof = true;
                        return;
                    }
                    ps.push((k, nv));
                });
            }
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        if let Some(pb) = props_b_id {
            if let Some(obj) = self.dag.as_object(pb) {
                for (k, v) in obj.iter() {
                    let nv = self.normalise_nullable(v);
                    if self.dag.meta(nv).any_of_id != crate::dag::UNSET {
                        has_anyof = true;
                        break;
                    }
                    self.pair_scratch.push((k, nv));
                }
            }
        }
        if has_anyof {
            self.pair_scratch.truncate(frame_a);
            return self.unify_record_schemas_general(&[a, b], path);
        }
        let end_b = self.pair_scratch.len();

        let out_start = end_b;
        let mut in_all_count = 0usize;
        for i in frame_a..end_a {
            let (name, fa) = self.pair_scratch[i];
            let mut found_b: Option<Id> = None;
            for j in end_a..end_b {
                if self.pair_scratch[j].0 == name {
                    found_b = Some(self.pair_scratch[j].1);
                    break;
                }
            }
            if let Some(fb) = found_b {
                let unified = if self.dag.same(fa, fb) {
                    fa
                } else {
                    let fp = self.join(path, name);
                    match self.unify_field_pair(fa, fb, name, fp, path) {
                        Some(u) => u,
                        None => {
                            self.pair_scratch.truncate(frame_a);
                            return None;
                        }
                    }
                };
                self.pair_scratch.push((name, unified));
                in_all_count += 1;
            }
        }
        let in_all_end = out_start + in_all_count;
        for i in frame_a..end_a {
            let (name, fa) = self.pair_scratch[i];
            let mut in_b = false;
            for j in end_a..end_b {
                if self.pair_scratch[j].0 == name {
                    in_b = true;
                    break;
                }
            }
            if !in_b {
                self.pair_scratch.push((name, fa));
            }
        }
        for j in end_a..end_b {
            let (name, fb) = self.pair_scratch[j];
            let mut in_a = false;
            for i in frame_a..end_a {
                if self.pair_scratch[i].0 == name {
                    in_a = true;
                    break;
                }
            }
            if !in_a {
                self.pair_scratch.push((name, fb));
            }
        }
        let out_end = self.pair_scratch.len();

        #[cfg(not(feature = "dag-typed-ir"))]
        let req_a = self.extract(a, kw::REQUIRED);
        #[cfg(not(feature = "dag-typed-ir"))]
        let req_b = self.extract(b, kw::REQUIRED);
        #[cfg(not(feature = "dag-typed-ir"))]
        let req_count_in = |req_id: Option<Id>, name: Sym, dag: &crate::dag::Dag| -> usize {
            let Some(rid) = req_id else { return 0 };
            let Some(arr) = dag.as_array(rid) else { return 0 };
            let mut c = 0usize;
            for &item in arr {
                if dag.as_sym(item) == Some(name) {
                    c += 1;
                }
            }
            c
        };

        let props_start = self.dag.entries.len();
        #[cfg(feature = "dag-typed-ir")]
        let req_items_start = self.dag.rec_req_scratch.len();
        #[cfg(not(feature = "dag-typed-ir"))]
        let req_items_start = self.dag.items.len();
        for idx in out_start..in_all_end {
            let (name, fs) = self.pair_scratch[idx];
            #[cfg(feature = "dag-typed-ir")]
            let rc = {
                let mut c = 0usize;
                self.dag.for_each_record_req(na, |s| {
                    if s == name {
                        c += 1;
                    }
                });
                self.dag.for_each_record_req(nb, |s| {
                    if s == name {
                        c += 1;
                    }
                });
                c
            };
            #[cfg(not(feature = "dag-typed-ir"))]
            let rc = req_count_in(req_a, name, &self.dag) + req_count_in(req_b, name, &self.dag);
            if rc == 2 {
                #[cfg(feature = "dag-typed-ir")]
                self.dag.rec_req_scratch.push(name);
                #[cfg(not(feature = "dag-typed-ir"))]
                {
                    let name_str_id = self.dag.string(name);
                    self.dag.items.push(name_str_id);
                }
                self.dag.entries.push((name, fs));
            } else {
                let nulled = self.make_nullable(fs);
                self.dag.entries.push((name, nulled));
            }
        }
        for idx in in_all_end..out_end {
            let (name, fs) = self.pair_scratch[idx];
            let nulled = self.make_nullable(fs);
            self.dag.entries.push((name, nulled));
        }
        self.pair_scratch.truncate(frame_a);

        #[cfg(feature = "dag-typed-ir")]
        {
            Some(self.dag.intern_record_explicit(props_start, req_items_start))
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        {
            let has_req = self.dag.items.len() > req_items_start;
            let req_arr_id = if has_req {
                Some(self.dag.array_from(req_items_start))
            } else {
                None
            };
            let properties = self.dag.object_from(props_start);
            let object = self.dag.string(kw::OBJECT);
            let obj_start = self.dag.entries.len();
            self.dag.entries.push((kw::TYPE, object));
            self.dag.entries.push((kw::PROPERTIES, properties));
            if let Some(ra) = req_arr_id {
                self.dag.entries.push((kw::REQUIRED, ra));
            }
            Some(self.dag.object_from(obj_start))
        }
    }

    #[cfg(feature = "unify-dense-slab")]
    #[inline]
    fn begin_sym_stamp(&mut self) -> u32 {
        let need = self.dag.num_syms();
        if self.sym_slot.len() < need {
            self.sym_slot.resize(need, (0, 0));
        }
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.sym_slot.fill((0, 0));
            self.stamp = 1;
        }
        self.stamp
    }

    /// U1 O(|props_a| + |props_b| + |req_a| + |req_b|) zero-allocation stamped 2-record unification.
    /// Delegates to `unify_record_schemas_slab` if either record contains `anyOf` or synthetic duplicate keys.
    #[cfg(feature = "unify-dense-slab")]
    fn unify_two_records_slab(&mut self, a: Id, b: Id, path: Sym) -> Option<Id> {
        #[cfg(feature = "dag-typed-ir")]
        if self.dag.contains_anyof_fast(a) || self.dag.contains_anyof_fast(b) {
            return self.unify_record_schemas_slab(&[a, b], path);
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        if self.dag.meta(a).contains_anyof() || self.dag.meta(b).contains_anyof() {
            return self.unify_record_schemas_slab(&[a, b], path);
        }
        let na = normalise_nullable_dag(&self.dag, a);
        let nb = normalise_nullable_dag(&self.dag, b);
        #[cfg(feature = "dag-typed-ir")]
        {
            if !crate::dag::Dag::is_rec_id(na)
                && self.dag.record_props(na).is_none()
                && !self.is_empty_record(a)
            {
                return None;
            }
            if !crate::dag::Dag::is_rec_id(nb)
                && self.dag.record_props(nb).is_none()
                && !self.is_empty_record(b)
            {
                return None;
            }
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        let props_a_id = match self.dag.get(na, kw::PROPERTIES) {
            Some(p) if self.dag.as_object(p).is_some() => Some(p),
            _ if self.is_empty_record(a) => None,
            _ => return None,
        };
        #[cfg(not(feature = "dag-typed-ir"))]
        let props_b_id = match self.dag.get(nb, kw::PROPERTIES) {
            Some(p) if self.dag.as_object(p).is_some() => Some(p),
            _ if self.is_empty_record(b) => None,
            _ => return None,
        };

        let my_stamp = self.begin_sym_stamp();
        let frame = self.u_pair2.len();
        let mut dup_key = false;
        let end_a;
        {
            let dag = &self.dag;
            let sym_slot = &mut self.sym_slot;
            let u_pair2 = &mut self.u_pair2;
            #[cfg(feature = "dag-typed-ir")]
            {
                match dag.record_props(na) {
                    Some(crate::dag::PropsView::Rec(slice)) => {
                        u_pair2.reserve(slice.len());
                        for &(k, v) in slice {
                            let ks = k as usize;
                            if sym_slot[ks].0 == my_stamp {
                                dup_key = true;
                                break;
                            }
                            let idx = u_pair2.len() as u32;
                            sym_slot[ks] = (my_stamp, idx);
                            let nv = normalise_nullable_dag(dag, v);
                            u_pair2.push((k, nv, crate::dag::UNSET, 0));
                        }
                    }
                    Some(crate::dag::PropsView::Obj(obj)) => {
                        for (k, v) in obj.iter() {
                            let ks = k as usize;
                            if sym_slot[ks].0 == my_stamp {
                                dup_key = true;
                                break;
                            }
                            let idx = u_pair2.len() as u32;
                            sym_slot[ks] = (my_stamp, idx);
                            let nv = normalise_nullable_dag(dag, v);
                            u_pair2.push((k, nv, crate::dag::UNSET, 0));
                        }
                    }
                    None => {}
                }
                end_a = u_pair2.len();
                if !dup_key {
                    match dag.record_props(nb) {
                        Some(crate::dag::PropsView::Rec(slice)) => {
                            for &(k, v) in slice {
                                let ks = k as usize;
                                let nv = normalise_nullable_dag(dag, v);
                                if sym_slot[ks].0 == my_stamp {
                                    let idx = sym_slot[ks].1 as usize;
                                    if u_pair2[idx].2 != crate::dag::UNSET {
                                        dup_key = true;
                                        break;
                                    }
                                    u_pair2[idx].2 = nv;
                                } else {
                                    let idx = u_pair2.len() as u32;
                                    sym_slot[ks] = (my_stamp, idx);
                                    u_pair2.push((k, crate::dag::UNSET, nv, 0));
                                }
                            }
                        }
                        Some(crate::dag::PropsView::Obj(obj)) => {
                            for (k, v) in obj.iter() {
                                let ks = k as usize;
                                let nv = normalise_nullable_dag(dag, v);
                                if sym_slot[ks].0 == my_stamp {
                                    let idx = sym_slot[ks].1 as usize;
                                    if u_pair2[idx].2 != crate::dag::UNSET {
                                        dup_key = true;
                                        break;
                                    }
                                    u_pair2[idx].2 = nv;
                                } else {
                                    let idx = u_pair2.len() as u32;
                                    sym_slot[ks] = (my_stamp, idx);
                                    u_pair2.push((k, crate::dag::UNSET, nv, 0));
                                }
                            }
                        }
                        None => {}
                    }
                }
                if !dup_key {
                    for rec in [na, nb] {
                        dag.for_each_record_req(rec, |sym| {
                            let ss = sym as usize;
                            if sym_slot[ss].0 == my_stamp {
                                let idx = sym_slot[ss].1 as usize;
                                u_pair2[idx].3 += 1;
                            }
                        });
                    }
                }
            }
            #[cfg(not(feature = "dag-typed-ir"))]
            {
                if let Some(pa) = props_a_id {
                    if let Some(obj) = dag.as_object(pa) {
                        for (k, v) in obj.iter() {
                            let ks = k as usize;
                            if sym_slot[ks].0 == my_stamp {
                                dup_key = true;
                                break;
                            }
                            let idx = u_pair2.len() as u32;
                            sym_slot[ks] = (my_stamp, idx);
                            let nv = normalise_nullable_dag(dag, v);
                            u_pair2.push((k, nv, crate::dag::UNSET, 0));
                        }
                    }
                }
                end_a = u_pair2.len();
                if !dup_key {
                    if let Some(pb) = props_b_id {
                        if let Some(obj) = dag.as_object(pb) {
                            for (k, v) in obj.iter() {
                                let ks = k as usize;
                                let nv = normalise_nullable_dag(dag, v);
                                if sym_slot[ks].0 == my_stamp {
                                    let idx = sym_slot[ks].1 as usize;
                                    if u_pair2[idx].2 != crate::dag::UNSET {
                                        dup_key = true;
                                        break;
                                    }
                                    u_pair2[idx].2 = nv;
                                } else {
                                    let idx = u_pair2.len() as u32;
                                    sym_slot[ks] = (my_stamp, idx);
                                    u_pair2.push((k, crate::dag::UNSET, nv, 0));
                                }
                            }
                        }
                    }
                }
                if !dup_key {
                    for req_opt in [dag.get(na, kw::REQUIRED), dag.get(nb, kw::REQUIRED)] {
                        if let Some(rid) = req_opt {
                            if let Some(arr) = dag.as_array(rid) {
                                for &item in arr {
                                    if let Some(sym) = dag.as_sym(item) {
                                        let ss = sym as usize;
                                        if sym_slot[ss].0 == my_stamp {
                                            let idx = sym_slot[ss].1 as usize;
                                            u_pair2[idx].3 += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if dup_key {
            self.u_pair2.truncate(frame);
            return self.unify_record_schemas_slab(&[a, b], path);
        }
        let end = self.u_pair2.len();

        // `sym_slot` is no longer read after this point; recursive calls are safe.
        for i in frame..end_a {
            let (name, fa, fb, _) = self.u_pair2[i];
            if fb == crate::dag::UNSET {
                continue;
            }
            if !self.dag.same(fa, fb) {
                let fp = self.join(path, name);
                match self.unify_field_pair(fa, fb, name, fp, path) {
                    Some(u) => self.u_pair2[i].1 = u,
                    None => {
                        self.u_pair2.truncate(frame);
                        return None;
                    }
                }
            }
        }

        let props_start = self.dag.entries.len();
        #[cfg(feature = "dag-typed-ir")]
        let req_start = self.dag.rec_req_scratch.len();
        #[cfg(not(feature = "dag-typed-ir"))]
        let req_start = self.dag.items.len();
        for i in frame..end_a {
            let (name, fs, fb, rc) = self.u_pair2[i];
            if fb == crate::dag::UNSET {
                continue;
            }
            if rc == 2 {
                #[cfg(feature = "dag-typed-ir")]
                self.dag.rec_req_scratch.push(name);
                #[cfg(not(feature = "dag-typed-ir"))]
                {
                    let s = self.dag.string(name);
                    self.dag.items.push(s);
                }
                self.dag.entries.push((name, fs));
            } else {
                let nulled = self.make_nullable(fs);
                self.dag.entries.push((name, nulled));
            }
        }
        for i in frame..end_a {
            let (name, fs, fb, _) = self.u_pair2[i];
            if fb == crate::dag::UNSET {
                let nulled = self.make_nullable(fs);
                self.dag.entries.push((name, nulled));
            }
        }
        for i in end_a..end {
            let (name, _, fb, _) = self.u_pair2[i];
            let nulled = self.make_nullable(fb);
            self.dag.entries.push((name, nulled));
        }
        self.u_pair2.truncate(frame);

        #[cfg(feature = "dag-typed-ir")]
        {
            Some(self.dag.intern_record_explicit(props_start, req_start))
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        {
            let req_arr_id = if self.dag.items.len() > req_start {
                Some(self.dag.array_from(req_start))
            } else {
                None
            };
            let properties = self.dag.object_from(props_start);
            let object = self.dag.string(kw::OBJECT);
            let obj_start = self.dag.entries.len();
            self.dag.entries.push((kw::TYPE, object));
            self.dag.entries.push((kw::PROPERTIES, properties));
            if let Some(ra) = req_arr_id {
                self.dag.entries.push((kw::REQUIRED, ra));
            }
            Some(self.dag.object_from(obj_start))
        }
    }

    #[cfg(feature = "unify-dense-slab")]
    fn unify_field_schemas_seq_slab(
        &mut self,
        field: Sym,
        off: usize,
        len: usize,
        path: Sym,
    ) -> Option<Id> {
        if len == 0 {
            return None;
        }
        let mut field_path: Option<Sym> = None;
        let mut unified = self.u_slab[off];
        for k in 1..len {
            let new = self.u_slab[off + k];
            if self.dag.same(unified, new) {
                continue;
            }
            let fp = *field_path.get_or_insert_with(|| self.join(path, field));
            unified = self.unify_field_pair(unified, new, field, fp, path)?;
        }
        Some(unified)
    }

    #[cfg(feature = "unify-dense-slab")]
    fn unify_field_schemas_halves_slab(
        &mut self,
        field: Sym,
        off: usize,
        len: usize,
        path: Sym,
    ) -> Option<Id> {
        if len < 10 {
            return self.unify_field_schemas_seq_slab(field, off, len, path);
        }
        let mid = len / 2;
        let left = self.unify_field_schemas_halves_slab(field, off, mid, path);
        let right = self.unify_field_schemas_halves_slab(field, off + mid, len - mid, path);
        let field_path = self.join(path, field);
        self.unify_pair(left?, right?, field_path)
    }

    #[cfg(feature = "unify-dense-slab")]
    fn unify_field_schemas_slab(
        &mut self,
        field: Sym,
        off: usize,
        len: usize,
        path: Sym,
    ) -> Option<Id> {
        if len < 50 {
            return self.unify_field_schemas_seq_slab(field, off, len, path);
        }
        if self.config.wrap_scalars {
            let (mut has_scalar, mut has_record, mut has_array, mut has_non_array) =
                (false, false, false, false);
            for k in 0..len {
                let s = self.u_slab[off + k];
                has_scalar |= self.is_scalar(s);
                has_record |= self.is_record(s);
                let arr = self.is_array(s);
                has_array |= arr;
                has_non_array |= !arr;
                if (has_scalar && has_record) || (has_array && has_non_array) {
                    return self.unify_field_schemas_seq_slab(field, off, len, path);
                }
            }
        }
        self.unify_field_schemas_halves_slab(field, off, len, path)
    }

    /// U1 zero-`FxHashMap` two-pass CSR dense-slab record unification for arbitrary `N`.
    #[cfg(feature = "unify-dense-slab")]
    fn unify_record_schemas_slab(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        // Pass 0 (only if any input schema contains anyOf): pre-resolve top-level field anyOfs
        // BEFORE acquiring `sym_slot` stamp, preserving exact deferral order and recursion safety.
        let anyofs_frame = self.u_anyofs.len();
        let any_has_anyof = schemas.iter().any(|&s| self.dag.meta(s).contains_anyof());
        if any_has_anyof {
            for (s_idx, &schema) in schemas.iter().enumerate() {
                let ns = normalise_nullable_dag(&self.dag, schema);
                #[cfg(feature = "dag-typed-ir")]
                let scratch_frame = {
                    let Some(pv) = self.dag.record_props(ns) else {
                        if self.is_empty_record(schema) {
                            continue;
                        }
                        self.u_anyofs.truncate(anyofs_frame);
                        return None;
                    };
                    if !self.dag.meta(ns).contains_anyof() {
                        continue;
                    }
                    let sf = self.pair_scratch.len();
                    pv.for_each(|k, v| self.pair_scratch.push((k, v)));
                    sf
                };
                #[cfg(not(feature = "dag-typed-ir"))]
                let scratch_frame = {
                    let props_id = match self.dag.get(ns, kw::PROPERTIES) {
                        Some(p) if self.dag.as_object(p).is_some() => p,
                        _ if self.is_empty_record(schema) => continue,
                        _ => {
                            self.u_anyofs.truncate(anyofs_frame);
                            return None;
                        }
                    };
                    if !self.dag.meta(props_id).contains_anyof() {
                        continue;
                    }
                    let sf = self.pair_scratch.len();
                    self.pair_scratch
                        .extend(self.dag.as_object(props_id).unwrap().iter());
                    sf
                };
                let scratch_end = self.pair_scratch.len();
                for p_idx in 0..(scratch_end - scratch_frame) {
                    let (name, field_schema) = self.pair_scratch[scratch_frame + p_idx];
                    let nv = self.normalise_nullable(field_schema);
                    let ao_id = self.dag.meta(nv).any_of_id;
                    if ao_id != crate::dag::UNSET {
                        if let Some(arr) = self.dag.as_array(ao_id).map(<[Id]>::to_vec) {
                            if let Some(unified) = self.unify_anyof_schemas(&arr, name) {
                                self.u_anyofs
                                    .push((s_idx as u32, p_idx as u32, name, unified));
                            }
                        }
                    }
                }
                self.pair_scratch.truncate(scratch_frame);
            }
        }
        let anyofs_end = self.u_anyofs.len();

        let my_stamp = self.begin_sym_stamp();
        let fields_frame = self.u_fields.len();
        let mut invalid = false;
        let mut slab_frame = self.u_slab.len();
        {
            let dag = &self.dag;
            let sym_slot = &mut self.sym_slot;
            let u_fields = &mut self.u_fields;
            let u_slab = &mut self.u_slab;
            let u_anyofs = &self.u_anyofs;

            // Pass 1a: discover non-anyOf fields in first-seen order and count occurrences.
            let mut ao_cur = anyofs_frame;
            for (s_idx, &schema) in schemas.iter().enumerate() {
                let ns = normalise_nullable_dag(dag, schema);
                #[cfg(feature = "dag-typed-ir")]
                {
                    let Some(props) = dag.record_props(ns) else {
                        if dag.meta(schema).is_empty_record() {
                            continue;
                        }
                        invalid = true;
                        break;
                    };
                    let s_u32 = s_idx as u32;
                    props.for_each_indexed(|p_idx, name, _| {
                        if ao_cur < anyofs_end
                            && u_anyofs[ao_cur].0 == s_u32
                            && u_anyofs[ao_cur].1 == (p_idx as u32)
                        {
                            ao_cur += 1;
                            return;
                        }
                        let ns_idx = name as usize;
                        if sym_slot[ns_idx].0 == my_stamp {
                            let slot = sym_slot[ns_idx].1 as usize;
                            u_fields[slot].len += 1;
                        } else {
                            let slot = u_fields.len() as u32;
                            sym_slot[ns_idx] = (my_stamp, slot);
                            u_fields.push(super::UField {
                                name,
                                req_count: 0,
                                len: 1,
                                slab_offset: 0,
                                slab_cursor: 0,
                                unified: crate::dag::UNSET,
                            });
                        }
                    });
                }
                #[cfg(not(feature = "dag-typed-ir"))]
                {
                    let props_opt = match dag.get(ns, kw::PROPERTIES) {
                        Some(p) => match dag.as_object(p) {
                            Some(obj) => Some(obj),
                            None if dag.meta(schema).is_empty_record() => None,
                            None => {
                                invalid = true;
                                break;
                            }
                        },
                        None if dag.meta(schema).is_empty_record() => None,
                        None => {
                            invalid = true;
                            break;
                        }
                    };
                    if let Some(props) = props_opt {
                        let s_u32 = s_idx as u32;
                        for (p_idx, (name, _)) in props.iter().enumerate() {
                            if ao_cur < anyofs_end
                                && u_anyofs[ao_cur].0 == s_u32
                                && u_anyofs[ao_cur].1 == (p_idx as u32)
                            {
                                ao_cur += 1;
                                continue;
                            }
                            let ns_idx = name as usize;
                            if sym_slot[ns_idx].0 == my_stamp {
                                let slot = sym_slot[ns_idx].1 as usize;
                                u_fields[slot].len += 1;
                            } else {
                                let slot = u_fields.len() as u32;
                                sym_slot[ns_idx] = (my_stamp, slot);
                                u_fields.push(super::UField {
                                    name,
                                    req_count: 0,
                                    len: 1,
                                    slab_offset: 0,
                                    slab_cursor: 0,
                                    unified: crate::dag::UNSET,
                                });
                            }
                        }
                    }
                }
            }
            if !invalid {
                // Pass 1b: deferred unified anyOf fields (preserves exact `unified_anyofs` order).
                for k in anyofs_frame..anyofs_end {
                    let name = u_anyofs[k].2;
                    let ns_idx = name as usize;
                    if sym_slot[ns_idx].0 == my_stamp {
                        let slot = sym_slot[ns_idx].1 as usize;
                        u_fields[slot].len += 1;
                    } else {
                        let slot = u_fields.len() as u32;
                        sym_slot[ns_idx] = (my_stamp, slot);
                        u_fields.push(super::UField {
                            name,
                            req_count: 0,
                            len: 1,
                            slab_offset: 0,
                            slab_cursor: 0,
                            unified: crate::dag::UNSET,
                        });
                    }
                }
                // Pass 1c: accumulate `required_in` counts in O(sum |required|).
                for &schema in schemas {
                    let ns = normalise_nullable_dag(dag, schema);
                    #[cfg(feature = "dag-typed-ir")]
                    dag.for_each_record_req(ns, |sym| {
                        let ss = sym as usize;
                        if sym_slot[ss].0 == my_stamp {
                            let slot = sym_slot[ss].1 as usize;
                            u_fields[slot].req_count += 1;
                        }
                    });
                    #[cfg(not(feature = "dag-typed-ir"))]
                    if let Some(req_id) = dag.get(ns, kw::REQUIRED) {
                        if let Some(arr) = dag.as_array(req_id) {
                            for &item in arr {
                                if let Some(sym) = dag.as_sym(item) {
                                    let ss = sym as usize;
                                    if sym_slot[ss].0 == my_stamp {
                                        let slot = sym_slot[ss].1 as usize;
                                        u_fields[slot].req_count += 1;
                                    }
                                }
                            }
                        }
                    }
                }

                // Prefix-sum slab offsets for CSR layout.
                slab_frame = u_slab.len();
                let mut total = 0usize;
                for uf in &mut u_fields[fields_frame..] {
                    let off = (slab_frame + total) as u32;
                    uf.slab_offset = off;
                    uf.slab_cursor = off;
                    total += uf.len as usize;
                }
                u_slab.resize(slab_frame + total, crate::dag::UNSET);

                // Pass 2a: scatter non-anyOf normalized schemas into CSR slab.
                let mut ao_cur = anyofs_frame;
                for (s_idx, &schema) in schemas.iter().enumerate() {
                    let ns = normalise_nullable_dag(dag, schema);
                    #[cfg(feature = "dag-typed-ir")]
                    if let Some(props) = dag.record_props(ns) {
                        let s_u32 = s_idx as u32;
                        props.for_each_indexed(|p_idx, name, field_schema| {
                            if ao_cur < anyofs_end
                                && u_anyofs[ao_cur].0 == s_u32
                                && u_anyofs[ao_cur].1 == (p_idx as u32)
                            {
                                ao_cur += 1;
                                return;
                            }
                            let slot = sym_slot[name as usize].1 as usize;
                            let pos = u_fields[slot].slab_cursor as usize;
                            u_fields[slot].slab_cursor += 1;
                            u_slab[pos] = normalise_nullable_dag(dag, field_schema);
                        });
                    }
                    #[cfg(not(feature = "dag-typed-ir"))]
                    if let Some(props) = dag.get(ns, kw::PROPERTIES).and_then(|p| dag.as_object(p))
                    {
                        let s_u32 = s_idx as u32;
                        for (p_idx, (name, field_schema)) in props.iter().enumerate() {
                            if ao_cur < anyofs_end
                                && u_anyofs[ao_cur].0 == s_u32
                                && u_anyofs[ao_cur].1 == (p_idx as u32)
                            {
                                ao_cur += 1;
                                continue;
                            }
                            let slot = sym_slot[name as usize].1 as usize;
                            let pos = u_fields[slot].slab_cursor as usize;
                            u_fields[slot].slab_cursor += 1;
                            u_slab[pos] = normalise_nullable_dag(dag, field_schema);
                        }
                    }
                }
                // Pass 2b: scatter deferred unified anyOf schemas at tail of each field's slice.
                for k in anyofs_frame..anyofs_end {
                    let (_, _, name, unified) = u_anyofs[k];
                    let slot = sym_slot[name as usize].1 as usize;
                    let pos = u_fields[slot].slab_cursor as usize;
                    u_fields[slot].slab_cursor += 1;
                    u_slab[pos] = unified;
                }
            }
        }
        self.u_anyofs.truncate(anyofs_frame);
        if invalid {
            self.u_fields.truncate(fields_frame);
            return None;
        }
        let fields_end = self.u_fields.len();

        // Pass 3: unify each field's slice (`sym_slot` is no longer read; recursion is safe).
        let merge_start = (self.config.profile && schemas.len() > 50)
            .then(std::time::Instant::now);
        for i in fields_frame..fields_end {
            let name = self.u_fields[i].name;
            let off = self.u_fields[i].slab_offset as usize;
            let len = self.u_fields[i].len as usize;
            let Some(u) = self.unify_field_schemas_slab(name, off, len, path) else {
                self.u_fields.truncate(fields_frame);
                self.u_slab.truncate(slab_frame);
                return None;
            };
            self.u_fields[i].unified = u;
        }
        if let Some(ms) = merge_start {
            anstream::eprintln!("  Merge loop took {:?}", ms.elapsed());
        }

        // Pass 4: emit `in_all` then `in_some` directly.
        let n = schemas.len() as u32;
        let props_start = self.dag.entries.len();
        #[cfg(feature = "dag-typed-ir")]
        let req_start = self.dag.rec_req_scratch.len();
        #[cfg(not(feature = "dag-typed-ir"))]
        let req_start = self.dag.items.len();
        for i in fields_frame..fields_end {
            let f = self.u_fields[i];
            if f.len == n {
                if f.req_count == n {
                    #[cfg(feature = "dag-typed-ir")]
                    self.dag.rec_req_scratch.push(f.name);
                    #[cfg(not(feature = "dag-typed-ir"))]
                    {
                        let s = self.dag.string(f.name);
                        self.dag.items.push(s);
                    }
                    self.dag.entries.push((f.name, f.unified));
                } else {
                    let nulled = self.make_nullable(f.unified);
                    self.dag.entries.push((f.name, nulled));
                }
            }
        }
        for i in fields_frame..fields_end {
            let f = self.u_fields[i];
            if f.len != n {
                let nulled = self.make_nullable(f.unified);
                self.dag.entries.push((f.name, nulled));
            }
        }
        self.u_fields.truncate(fields_frame);
        self.u_slab.truncate(slab_frame);

        #[cfg(feature = "dag-typed-ir")]
        {
            Some(self.dag.intern_record_explicit(props_start, req_start))
        }
        #[cfg(not(feature = "dag-typed-ir"))]
        {
            let req_arr_id = if self.dag.items.len() > req_start {
                Some(self.dag.array_from(req_start))
            } else {
                None
            };
            let properties = self.dag.object_from(props_start);
            let object = self.dag.string(kw::OBJECT);
            let obj_start = self.dag.entries.len();
            self.dag.entries.push((kw::TYPE, object));
            self.dag.entries.push((kw::PROPERTIES, properties));
            if let Some(ra) = req_arr_id {
                self.dag.entries.push((kw::REQUIRED, ra));
            }
            Some(self.dag.object_from(obj_start))
        }
    }

    /// `unify_record_schemas`
    fn unify_record_schemas(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        #[cfg(feature = "unify-dense-slab")]
        {
            if let &[a, b] = schemas {
                return self.unify_two_records_slab(a, b, path);
            }
            return self.unify_record_schemas_slab(schemas, path);
        }
        #[cfg(all(
            any(
                feature = "compile-typed-dag",
                feature = "dag-compact",
                feature = "dag-typed-ir"
            ),
            not(feature = "unify-dense-slab")
        ))]
        if let &[a, b] = schemas {
            return self.unify_two_records(a, b, path);
        }
        #[cfg(not(feature = "unify-dense-slab"))]
        self.unify_record_schemas_general(schemas, path)
    }

    #[cfg(not(feature = "unify-dense-slab"))]
    fn unify_record_schemas_general(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        // Each field's schemas in order of first appearance, and where each field is
        let mut fields: Vec<(Sym, Vec<Id>)> = Vec::new();
        let mut at: FxHashMap<Sym, usize> = FxHashMap::default();
        let mut counts: FxHashMap<Sym, usize> = FxHashMap::default();
        let mut required_in: FxHashMap<Sym, usize> = FxHashMap::default();
        let mut unified_anyofs: Vec<(Sym, Id)> = Vec::new();
        let push =
            |fields: &mut Vec<(Sym, Vec<Id>)>, at: &mut FxHashMap<Sym, usize>, name, schema| {
                let i = *at.entry(name).or_insert_with(|| {
                    fields.push((name, Vec::new()));
                    fields.len() - 1
                });
                fields[i].1.push(schema);
            };
        for &schema in schemas {
            #[cfg(feature = "dag-typed-ir")]
            let properties = {
                let ns = self.normalise_nullable(schema);
                self.dag.for_each_record_req(ns, |name| {
                    *required_in.entry(name).or_default() += 1;
                });
                match self.dag.record_props(ns) {
                    Some(pv) => pv.to_vec(),
                    None if self.is_empty_record(schema) => Vec::new(),
                    None => return None,
                }
            };
            #[cfg(not(feature = "dag-typed-ir"))]
            let properties = {
                if let Some(required) = self.extract(schema, kw::REQUIRED) {
                    if let Some(names) = self.dag.as_array(required) {
                        for name in names.iter().filter_map(|&n| self.dag.as_sym(n)) {
                            *required_in.entry(name).or_default() += 1;
                        }
                    }
                }
                match self.extract(schema, kw::PROPERTIES) {
                    Some(properties) if self.dag.as_object(properties).is_some() => {
                        self.dag.as_object(properties).unwrap().to_vec()
                    }
                    _ if self.is_empty_record(schema) => Vec::new(),
                    _ => return None,
                }
            };
            for (name, field_schema) in properties {
                *counts.entry(name).or_default() += 1;
                let field_schema = self.normalise_nullable(field_schema);
                if let Some(any_of) = self.dag.get(field_schema, kw::ANY_OF) {
                    if let Some(any_of) = self.dag.as_array(any_of).map(<[Id]>::to_vec) {
                        if let Some(unified) = self.unify_anyof_schemas(&any_of, name) {
                            unified_anyofs.push((name, unified));
                            continue;
                        }
                    }
                }
                push(&mut fields, &mut at, name, field_schema);
            }
        }
        for (name, unified) in unified_anyofs {
            push(&mut fields, &mut at, name, unified);
        }

        let merge_start = (self.config.profile && schemas.len() > 50)
            .then(std::time::Instant::now);
        let mut unified = Vec::with_capacity(fields.len());
        for (name, field_schemas) in &fields {
            unified.push(self.unify_field_schemas(*name, field_schemas, path)?);
        }
        if let Some(ms) = merge_start {
            anstream::eprintln!("  Merge loop took {:?}", ms.elapsed());
        }

        // Fields in every record first, then the rest; a field every record requires is kept
        // as it is and required, any other made nullable
        let n = schemas.len();
        let required_by_all = |name: Sym| required_in.get(&name) == Some(&n);
        let (in_all, in_some): (Vec<_>, Vec<_>) = fields
            .iter()
            .zip(unified)
            .map(|((name, _), field_schema)| (*name, field_schema))
            .partition(|(name, _)| counts[name] == n);
        let mut required = Vec::new();
        let mut properties = Vec::with_capacity(in_all.len() + in_some.len());
        for (name, field_schema) in in_all {
            if required_by_all(name) {
                required.push(name);
                properties.push((name, field_schema));
            } else {
                properties.push((name, self.make_nullable(field_schema)));
            }
        }
        for (name, field_schema) in in_some {
            properties.push((name, self.make_nullable(field_schema)));
        }
        let object = self.dag.string(kw::OBJECT);
        let properties = self.dag.object(&properties);
        let mut result = vec![(kw::TYPE, object), (kw::PROPERTIES, properties)];
        if !required.is_empty() {
            let names: Vec<Id> = required
                .into_iter()
                .map(|name| self.dag.string(name))
                .collect();
            result.push((kw::REQUIRED, self.dag.array(&names)));
        }
        Some(self.dag.object(&result))
    }

    /// `make_nullable`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn make_nullable(&mut self, schema: Id) -> Id {
        match self.dag.get(schema, kw::TYPE) {
            Some(t) if self.dag.as_sym(t).is_some_and(|t| t != kw::NULL) => {
                let types = self.null_and(t);
                self.with_type(schema, types)
            }
            Some(t) if self.dag.as_sym(t).is_some() || self.dag.as_array(t).is_some() => schema,
            _ => {
                let null = self.typed(kw::NULL);
                let any_of = self.dag.array(&[null, schema]);
                self.dag.object(&[(kw::ANY_OF, any_of)])
            }
        }
    }

    #[cfg(feature = "compile-typed-dag")]
    pub(super) fn make_nullable(&mut self, schema: Id) -> Id {
        let idx = schema as usize;
        if let Some(&known) = self.make_nullable_vec.get(idx) {
            if known != crate::dag::UNSET {
                return known;
            }
        }
        let out = match self.dag.get(schema, kw::TYPE) {
            Some(t) if self.dag.as_sym(t).is_some_and(|t| t != kw::NULL) => {
                let types = self.null_and(t);
                self.with_type(schema, types)
            }
            Some(t) if self.dag.as_sym(t).is_some() || self.dag.as_array(t).is_some() => schema,
            _ => {
                let null = self.typed(kw::NULL);
                let any_of = self.dag.array(&[null, schema]);
                self.dag.object(&[(kw::ANY_OF, any_of)])
            }
        };
        if self.make_nullable_vec.len() <= idx {
            self.make_nullable_vec.resize(idx + 1, crate::dag::UNSET);
        }
        self.make_nullable_vec[idx] = out;
        out
    }

    #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
    #[inline(always)]
    pub(super) fn make_nullable(&mut self, schema: Id) -> Id {
        if let Some(imm) = crate::dag::Dag::try_make_nullable_imm(schema) {
            return imm;
        }
        #[cfg(feature = "dag-typed-ir")]
        if let Some(rec) = self.dag.try_make_nullable_record(schema) {
            return rec;
        }
        if crate::dag::Dag::is_arena_id(schema) {
            let idx = schema as usize;
            if let Some(&known) = self.make_nullable_vec.get(idx) {
                if known != crate::dag::UNSET {
                    return known;
                }
            }
        }
        self.make_nullable_slow(schema)
    }

    #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
    #[cold]
    fn make_nullable_slow(&mut self, schema: Id) -> Id {
        let is_arena = crate::dag::Dag::is_arena_id(schema);
        let m = self.dag.meta(schema);
        let out = if m.tag == 6 && m.type_id != crate::dag::UNSET {
            let t = m.type_id;
            if self.dag.as_sym(t).is_some_and(|s| s != kw::NULL) {
                let types = self.null_and(t);
                self.with_type(schema, types)
            } else if self.dag.as_sym(t).is_some() || self.dag.as_array(t).is_some() {
                schema
            } else {
                let null = self.typed(kw::NULL);
                let any_of = self.dag.array(&[null, schema]);
                self.dag.object(&[(kw::ANY_OF, any_of)])
            }
        } else {
            let null = self.typed(kw::NULL);
            let any_of = self.dag.array(&[null, schema]);
            self.dag.object(&[(kw::ANY_OF, any_of)])
        };
        if is_arena {
            let idx = schema as usize;
            if self.make_nullable_vec.len() <= idx {
                self.make_nullable_vec.resize(idx + 1, crate::dag::UNSET);
            }
            self.make_nullable_vec[idx] = out;
        }
        out
    }

    /// `try_mixed_scalar_promotion`
    fn try_mixed_scalar_promotion(&mut self, existing: Id, new: Id, field: Sym) -> Option<Id> {
        let existing_type = self.scalar_type_name(existing)?;
        let new_type = self.scalar_type_name(new)?;
        if existing_type == new_type {
            return None;
        }
        let existing_key = self.promoted_key(field, existing_type);
        let new_key = self.promoted_key(field, new_type);
        let object = self.dag.string(kw::OBJECT);
        let properties = self.dag.object(&[(existing_key, existing), (new_key, new)]);
        Some(
            self.dag
                .object(&[(kw::TYPE, object), (kw::PROPERTIES, properties)]),
        )
    }

    /// `unify_rewritten_into_array`
    pub(super) fn unify_rewritten_into_array(&mut self, branches: &[Id]) -> Option<Id> {
        if !self.config.wrap_scalars {
            return None;
        }
        self.unify_into_array(branches)
    }

    /// `without_null`
    fn without_null(&mut self, schema: Id) -> (Option<Id>, bool) {
        let inner = self.normalise_nullable(schema);
        let wrapped = inner != schema;
        let Some(t) = self.dag.get(inner, kw::TYPE) else {
            return (Some(inner), wrapped);
        };
        if self.is_null(t) {
            return (None, true);
        }
        let Some(types) = self.dag.as_array(t) else {
            return (Some(inner), wrapped);
        };
        if !types.iter().any(|&t| self.is_null(t)) {
            return (Some(inner), wrapped);
        }
        let rest: Vec<Id> = types
            .iter()
            .copied()
            .filter(|&t| !self.is_null(t))
            .collect();
        let t = match rest.as_slice() {
            [] => return (None, true),
            [only] => *only,
            _ => self.dag.array(&rest),
        };
        (Some(self.with_type(inner, t)), true)
    }

    /// `unify_into_array`
    fn unify_into_array(&mut self, schemas: &[Id]) -> Option<Id> {
        let (mut arrays, mut others, mut nullable) = (Vec::new(), Vec::new(), false);
        for &schema in schemas {
            let (schema, null) = self.without_null(schema);
            nullable |= null;
            match schema {
                Some(schema)
                    if self
                        .dag
                        .get(schema, kw::TYPE)
                        .is_none_or(|t| self.dag.as_sym(t).is_none()) =>
                {
                    return None
                }
                Some(schema) if self.is_array(schema) => arrays.push(schema),
                Some(schema) => others.push(schema),
                None => {}
            }
        }
        if arrays.is_empty() || others.is_empty() {
            return None;
        }
        let mut null_items = false;
        let mut items: Vec<Id> = Vec::new();
        for items_of in arrays
            .iter()
            .filter_map(|&schema| self.dag.get(schema, kw::ITEMS))
            .filter(|&items| {
                #[cfg(feature = "dag-typed-ir")]
                {
                    !self.dag.is_empty_object(items)
                }
                #[cfg(not(feature = "dag-typed-ir"))]
                {
                    self.dag.as_object(items).is_none_or(|o| !o.is_empty())
                }
            })
        {
            if self.is_null_schema(items_of) {
                null_items = true;
            } else {
                items.push(items_of);
            }
        }
        items.extend(others);
        let items = match items.as_slice() {
            [only] => *only,
            _ => match self.check_unifiable_schemas(&items, kw::EMPTY) {
                Some(unified) => unified,
                None => self.unify_anyof_schemas(&items, kw::EMPTY)?,
            },
        };
        let items = if null_items {
            self.make_nullable(items)
        } else {
            items
        };
        let array = self.dag.string(kw::ARRAY);
        let array = self.dag.object(&[(kw::TYPE, array), (kw::ITEMS, items)]);
        if !nullable {
            return Some(array);
        }
        let null = self.typed(kw::NULL);
        let branches = self.dag.array(&[array, null]);
        Some(self.dag.object(&[(kw::ANY_OF, branches)]))
    }

    /// `type_union_clashes`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn type_union_clashes(&self, schema: Id) -> bool {
        let Some(types) = self
            .dag
            .get(schema, kw::TYPE)
            .and_then(|t| self.dag.as_array(t))
        else {
            return false;
        };
        let kinds: Vec<Sym> = types.iter().filter_map(|&t| self.dag.as_sym(t)).collect();
        self.kinds_clash(kinds)
    }

    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    pub(super) fn type_union_clashes(&self, schema: Id) -> bool {
        let m = self.dag.meta(schema);
        if m.type_id == crate::dag::UNSET {
            return false;
        }
        let Some(types) = self.dag.as_array(m.type_id) else {
            return false;
        };
        self.kinds_clash(types.iter().filter_map(|&t| self.dag.as_sym(t)))
    }

    /// `kinds_clash`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    fn kinds_clash(&self, kinds: impl IntoIterator<Item = Sym>) -> bool {
        let kinds: std::collections::BTreeSet<Sym> = kinds.into_iter().collect();
        let coerced = self.config.coerce_strings
            && kinds
                .iter()
                .any(|&t| t == kw::INTEGER || t == kw::NUMBER || t == kw::BOOLEAN);
        let kinds: Vec<Sym> = kinds
            .into_iter()
            .filter(|&t| t != kw::NULL && !(coerced && t == kw::STRING))
            .collect();
        kinds.len() >= 2 && !kinds.iter().all(|&t| t == kw::INTEGER || t == kw::NUMBER)
    }

    #[cfg(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    ))]
    fn kinds_clash(&self, kinds: impl IntoIterator<Item = Sym>) -> bool {
        // Bit assignments: NULL skipped, STRING=0, INTEGER=1, NUMBER=2, BOOLEAN=3, ARRAY=4, OBJECT=5.
        let mut mask: u8 = 0;
        let mut extra_count: u8 = 0;
        let mut extra_sym: Sym = 0;
        for t in kinds {
            match t {
                kw::NULL => {}
                kw::STRING => mask |= 1 << 0,
                kw::INTEGER => mask |= 1 << 1,
                kw::NUMBER => mask |= 1 << 2,
                kw::BOOLEAN => mask |= 1 << 3,
                kw::ARRAY => mask |= 1 << 4,
                kw::OBJECT => mask |= 1 << 5,
                other => {
                    if extra_count == 0 {
                        extra_sym = other;
                        extra_count = 1;
                    } else if other != extra_sym {
                        // Two distinct non-null non-standard types unconditionally clash.
                        return true;
                    }
                }
            }
        }
        let coerced = self.config.coerce_strings && (mask & ((1 << 1) | (1 << 2) | (1 << 3))) != 0;
        if coerced {
            mask &= !(1 << 0);
        }
        let total = mask.count_ones() + extra_count as u32;
        total >= 2 && !(extra_count == 0 && (mask & !((1 << 1) | (1 << 2))) == 0)
    }

    /// `type_union_branches`
    pub(super) fn type_union_branches(&mut self, schema: Id) -> Option<Vec<Id>> {
        let types = self.dag.as_array(self.dag.get(schema, kw::TYPE)?)?;
        let mut types: Vec<Sym> = types
            .iter()
            .map(|&t| self.dag.as_sym(t))
            .collect::<Option<_>>()?;
        if types.iter().filter(|&&t| t != kw::NULL).count() < 2 {
            return None;
        }
        types.sort_by_key(|&t| crate::schema::type_string_rank(self.dag.name(t)));
        let branches = types
            .into_iter()
            .map(|t| {
                let keys: &[Sym] = if t == kw::OBJECT {
                    &[kw::PROPERTIES, kw::REQUIRED, kw::ADDITIONAL_PROPERTIES]
                } else if t == kw::ARRAY {
                    &[kw::ITEMS]
                } else {
                    &[]
                };
                let mut fields = vec![(kw::TYPE, self.dag.string(t))];
                fields.extend(
                    keys.iter()
                        .filter_map(|&key| Some((key, self.dag.get(schema, key)?))),
                );
                self.dag.object(&fields)
            })
            .collect();
        Some(branches)
    }

    /// `is_null_schema`
    #[cfg(not(any(
        feature = "compile-typed-dag",
        feature = "dag-compact",
        feature = "dag-typed-ir"
    )))]
    pub(super) fn is_null_schema(&self, schema: Id) -> bool {
        self.dag
            .get(schema, kw::TYPE)
            .is_some_and(|t| self.is_null(t))
    }

    #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
    #[inline(always)]
    pub(super) fn is_null_schema(&self, schema: Id) -> bool {
        self.dag.meta(schema).is_null_schema()
    }

    #[cfg(feature = "dag-typed-ir")]
    #[inline(always)]
    pub(super) fn is_null_schema(&self, schema: Id) -> bool {
        self.dag.is_null_schema_fast(schema)
    }

    /// `scalar_kinds_clash`
    fn scalar_kinds_clash(&self, schemas: &[Id]) -> bool {
        let kinds: Vec<Sym> = schemas
            .iter()
            .filter_map(|&s| self.scalar_type_name(self.normalise_nullable(s)))
            .collect();
        self.kinds_clash(kinds)
    }

    /// `unify_anyof_schemas`
    pub(super) fn unify_anyof_schemas(&mut self, schemas: &[Id], field: Sym) -> Option<Id> {
        if !self.config.wrap_scalars {
            return None;
        }
        let is_union =
            |on: &Self, s: Id| on.dag.get(s, kw::ANY_OF).is_some() || on.type_union_clashes(s);
        let split: Option<Vec<Id>> = if schemas.iter().any(|&s| is_union(self, s)) {
            let mut split = Vec::new();
            for &s in schemas {
                self.union_branches(s, &mut split);
            }
            Some(split)
        } else {
            None
        };
        let schemas = split.as_deref().unwrap_or(schemas);
        if let Some(array) = self.unify_into_array(schemas) {
            return Some(array);
        }
        let nullable = schemas.iter().any(|&s| self.is_null_schema(s));
        let non_null: Vec<Id> = schemas
            .iter()
            .copied()
            .filter(|&s| !self.is_null_schema(s))
            .collect();
        if nullable && non_null.len() >= 2 {
            #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
            let u_field = self.normalize_promo(field);
            #[cfg(not(all(feature = "dag-typed-ir", feature = "unify-dense-slab")))]
            let u_field = field;
            if let Some(unified) = self.check_unifiable_schemas(&non_null, u_field) {
                return Some(self.make_nullable(unified));
            }
        }
        let number = |on: &Self, s: Id| matches!(on.base_type(s), Some(kw::INTEGER | kw::NUMBER));
        if non_null.len() >= 2 && non_null.iter().all(|&s| number(self, s)) {
            let typed_null = |on: &Self, s: Id| {
                on.dag
                    .get(s, kw::TYPE)
                    .and_then(|t| on.dag.as_array(t))
                    .is_some_and(|t| t.iter().any(|&t| on.is_null(t)))
            };
            let widened = self.typed(kw::NUMBER);
            return Some(
                if nullable || non_null.iter().any(|&s| typed_null(self, s)) {
                    self.make_nullable(widened)
                } else {
                    widened
                },
            );
        }
        let has_scalars = schemas.iter().any(|&s| self.is_scalar(s));
        let has_objects = schemas
            .iter()
            .any(|&s| self.is_record(s) || self.is_empty_record(s));
        if !has_scalars || !(has_objects || self.scalar_kinds_clash(schemas)) {
            return None;
        }
        let branches: Vec<Id> = schemas
            .iter()
            .copied()
            .filter(|&schema| !self.is_null_schema(schema))
            .collect();
        let promoted: Vec<Id> = branches
            .iter()
            .map(|&schema| {
                if !self.is_scalar(schema) {
                    return Some(schema);
                }
                let scalar_type = self.scalar_type_name(schema)?;
                let key = self.promoted_key(field, scalar_type);
                Some(self.record_of(key, schema))
            })
            .collect::<Option<_>>()?;
        #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
        let u_field = self.normalize_promo(field);
        #[cfg(not(all(feature = "dag-typed-ir", feature = "unify-dense-slab")))]
        let u_field = field;
        let unified = self.check_unifiable_schemas(&promoted, u_field)?;
        Some(if nullable {
            self.make_nullable(unified)
        } else {
            unified
        })
    }

    /// `union_branches`
    fn union_branches(&mut self, schema: Id, out: &mut Vec<Id>) {
        if let Some(any_of) = self
            .dag
            .get(schema, kw::ANY_OF)
            .and_then(|a| self.dag.as_array(a))
            .map(<[Id]>::to_vec)
        {
            for branch in any_of {
                self.union_branches(branch, out);
            }
            return;
        }
        let branches = self
            .type_union_clashes(schema)
            .then(|| self.type_union_branches(schema))
            .flatten();
        match branches {
            Some(branches) => out.extend(branches),
            None => out.push(schema),
        }
    }

    /// `check_unifiable_schemas`
    pub(super) fn check_unifiable_schemas(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        if schemas.is_empty() {
            return None;
        }
        #[cfg(all(feature = "dag-typed-ir", feature = "unify-dense-slab"))]
        if let &[a, b] = schemas {
            if crate::dag::Dag::is_rec_id(a) && crate::dag::Dag::is_rec_id(b) {
                return self.unify_two_records_slab(a, b, path);
            }
            if self.is_array(a) && self.is_array(b) {
                return self.unify_array_schemas(schemas, path);
            }
        }
        if schemas.iter().all(|&s| self.is_array(s)) {
            return self.unify_array_schemas(schemas, path);
        }
        if schemas
            .iter()
            .all(|&s| self.is_map(s) || self.is_empty_record(s))
        {
            let maps: Vec<Id> = schemas
                .iter()
                .copied()
                .filter(|&s| self.is_map(s))
                .collect();
            if maps.is_empty() {
                let object = self.dag.string(kw::OBJECT);
                let string = self.typed(kw::STRING);
                return Some(
                    self.dag
                        .object(&[(kw::TYPE, object), (kw::ADDITIONAL_PROPERTIES, string)]),
                );
            }
            return self.unify_map_schemas(&maps, path);
        }
        if schemas
            .iter()
            .all(|&s| self.is_record(s) || self.is_empty_record(s))
        {
            return self.unify_record_schemas(schemas, path);
        }
        if schemas.iter().all(|&s| self.is_scalar(s)) {
            return self.unify_scalar_schemas(schemas);
        }
        None
    }

    /// `check_unifiable_item_schemas`
    pub(super) fn check_unifiable_item_schemas(&mut self, schemas: &[Id], path: Sym) -> Option<Id> {
        if let Some(unified) = self.check_unifiable_schemas(schemas, path) {
            return Some(unified);
        }
        let records_and_scalars = schemas
            .iter()
            .all(|&s| self.is_scalar(s) || self.is_record(s) || self.is_empty_record(s));
        let arrays_and_others =
            schemas.iter().any(|&s| self.is_array(s)) && schemas.iter().any(|&s| !self.is_array(s));
        if !(self.config.wrap_scalars && (records_and_scalars || arrays_and_others)) {
            return None;
        }
        let field = self.promotion_field_name(path);
        self.unify_anyof_schemas(schemas, field)
    }
}
