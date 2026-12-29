use ordermap::OrderMap;
use regex::Regex;
use rustc_hash::FxBuildHasher;
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;

type PropMap<V> = OrderMap<String, V, FxBuildHasher>;
type KeySet<T> = HashSet<T, FxBuildHasher>;

use rayon::prelude::*;
use serde_json::{json, Map, Value};

use crate::dag::{kw, Dag, Id};
use crate::genson_rs::interned::{RowStates, StateId};
use crate::genson_rs::node::{hash_value, DataType, DeferredStrategy, SchemaNode, PAR_MERGE_MIN};
use crate::genson_rs::strategy::base::SchemaStrategy;
use crate::genson_rs::strategy::{is_empty_object, keywords};

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectStrategy {
    // TODO: this is redeclared everywhere, how to avoid this?
    extra_keywords: Value,
    properties: PropMap<SchemaNode>,
    pattern_properties: PropMap<SchemaNode>,
    pattern_regexes: PatternRegexes,
    /// A map's value schema (`additionalProperties` as a schema), merged from every
    /// schema added like a property, not kept from the first as other keywords are
    additional_properties: Option<SchemaNode>,
    required_properties: Option<KeySet<String>>,
    include_empty_required: bool,
    /// For each property `absorb_deferred` left empty because an earlier one was given the
    /// same states: that one's index (`NOT_SAME` for the rest). The schema is written with
    /// the earlier one's; nothing else reads the properties after `absorb_deferred`.
    same_as: Vec<u32>,
    /// True only if `required_properties` was ever populated via `add_schema` / `add_schemas`
    /// (which may contain keys absent from `properties`). Transparent to `PartialEq`.
    #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
    required_from_schema: RequiredOrigin,
}

#[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
#[derive(Clone, Copy, Debug, Default)]
struct RequiredOrigin(bool);

#[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
impl PartialEq for RequiredOrigin {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A property not left empty by `absorb_deferred`, in `ObjectStrategy::same_as`.
const NOT_SAME: u32 = u32::MAX;

/// The compiled `patternProperties` patterns, in the order of `pattern_properties` (which
/// only grows), compiled when first matched against.
#[derive(Clone, Debug, Default)]
struct PatternRegexes(Vec<Regex>);

impl PatternRegexes {
    fn compiled(&mut self, patterns: &PropMap<SchemaNode>) -> &[Regex] {
        for pattern in patterns.keys().skip(self.0.len()) {
            self.0.push(Regex::new(pattern).unwrap());
        }
        &self.0
    }
}

/// Derived from `pattern_properties`, so it takes no part in comparing strategies.
impl PartialEq for PatternRegexes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl ObjectStrategy {
    pub fn new() -> Self {
        ObjectStrategy {
            extra_keywords: json!({}),
            properties: PropMap::default(),
            pattern_properties: PropMap::default(),
            pattern_regexes: PatternRegexes::default(),
            additional_properties: None,
            required_properties: None,
            include_empty_required: false,
            same_as: Vec::new(),
            #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
            required_from_schema: RequiredOrigin(false),
        }
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn properties_map(&self) -> &PropMap<SchemaNode> {
        &self.properties
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn pattern_properties_map(&self) -> &PropMap<SchemaNode> {
        &self.pattern_properties
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn additional_properties_node(&self) -> Option<&SchemaNode> {
        self.additional_properties.as_ref()
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn required_properties_set(&self) -> Option<&KeySet<String>> {
        self.required_properties.as_ref()
    }

    #[cfg(feature = "finalise-bench")]
    pub(crate) fn same_as_slice(&self) -> &[u32] {
        &self.same_as
    }
}

impl SchemaStrategy for ObjectStrategy {
    fn get_extra_keywords_mut(&mut self) -> &mut Value {
        &mut self.extra_keywords
    }

    fn get_extra_keywords(&self) -> &Value {
        &self.extra_keywords
    }

    /// Like the default, but `properties`, `patternProperties` and `required` only reserve
    /// their key position: `to_schema` overwrites or removes them, and a deep copy of the
    /// first sub-schema at every object level is quadratic in depth.
    fn add_extra_keywords(&mut self, schema: &Value) {
        let (Value::Object(schema), Value::Object(keywords)) = (schema, &mut self.extra_keywords)
        else {
            return;
        };
        for (key, value) in schema {
            if key == "type" || keywords.contains_key(key) {
                continue;
            }
            let value = match key.as_str() {
                // An empty map in the builder means the first one seen was empty
                "properties" | "patternProperties" | "additionalProperties"
                    if value.is_object() =>
                {
                    json!({})
                }
                "required" => Value::Null,
                _ => value.clone(),
            };
            keywords.insert(key.clone(), value);
        }
    }

    fn match_schema(schema: &Value) -> bool {
        schema["type"] == "object"
    }

    fn match_object(object: crate::genson_rs::JsonValue) -> bool {
        object.is_object()
    }

    fn add_object(&mut self, object: crate::genson_rs::JsonValue) {
        // Without pattern properties every key is a plain property, so skip the per-object
        // key set and the repeated lookups.
        if self.pattern_properties.is_empty() {
            if let Some(object) = object.as_object() {
                for (prop, subobj) in object.iter() {
                    if let Some(node) = self.properties.get_mut(prop) {
                        node.add_object(DataType::Object(subobj));
                    } else {
                        let mut node = SchemaNode::new();
                        node.add_object(DataType::Object(subobj));
                        self.properties.insert(prop.to_string(), node);
                    }
                }
                match &mut self.required_properties {
                    None => {
                        self.required_properties =
                            Some(object.keys().map(|p| p.to_string()).collect());
                    }
                    Some(req) => {
                        if !req.is_empty() {
                            let keys: KeySet<&str> = object.keys().collect();
                            req.retain(|p| keys.contains(p.as_str()));
                        }
                    }
                }
                return;
            }
        }

        let mut properties: KeySet<&str> = KeySet::default();
        if let Some(object) = object.as_object() {
            object.iter().for_each(|(prop, subobj)| {
                let mut matched = false;
                if !self.properties.contains_key(prop) {
                    let regexes = self.pattern_regexes.compiled(&self.pattern_properties);
                    if let Some((node, _)) = self
                        .pattern_properties
                        .values_mut()
                        .zip(regexes)
                        .find(|(_, regex)| regex.is_match(prop))
                    {
                        matched = true;
                        node.add_object(DataType::Object(subobj));
                    }
                }

                if !matched {
                    properties.insert(prop);
                    if !self.properties.contains_key(prop) {
                        self.properties.insert(prop.to_string(), SchemaNode::new());
                    }
                    self.properties
                        .get_mut(prop)
                        .unwrap()
                        .add_object(DataType::Object(subobj));
                }
            });
        }

        if self.required_properties.is_none() {
            self.required_properties = Some(properties.iter().map(|p| p.to_string()).collect());
        } else if let Some(req) = &mut self.required_properties {
            // take the intersection
            if !req.is_empty() {
                req.retain(|p| properties.contains(p.as_str()));
            }
        }
    }

    fn add_schema(&mut self, schema: &Value) {
        if let Value::Object(schema_object) = schema {
            self.add_extra_keywords(schema);

            // properties updater updates the internal properties and pattern_properties with the schema_object,
            // creating schema node as needed for each property
            let properties_updater = |properties: &mut PropMap<SchemaNode>,
                                      schema_object: &Map<String, Value>,
                                      prop_key: &str| {
                if let Some(schema_properties) = schema_object[prop_key].as_object() {
                    schema_properties.iter().for_each(|(prop, sub_schema)| {
                        if let Some(sub_node) = properties.get_mut(prop.as_str()) {
                            sub_node.add_schema(DataType::Schema(sub_schema));
                        } else {
                            let sub_node = properties.entry(prop.to_string()).or_default();
                            sub_node.add_schema(DataType::Schema(sub_schema));
                        }
                    });
                }
            };

            if schema_object.contains_key("properties") {
                properties_updater(&mut self.properties, schema_object, "properties");
            }
            if schema_object.contains_key("patternProperties") {
                properties_updater(
                    &mut self.pattern_properties,
                    schema_object,
                    "patternProperties",
                );
            }
            if let Some(values) = schema_object.get("additionalProperties") {
                if values.is_object() {
                    self.additional_properties
                        .get_or_insert_with(SchemaNode::new)
                        .add_schema(DataType::Schema(values));
                }
            }
            self.merge_required(schema_object);
        } else {
            panic!("Invalid schema type - must be a valid JSON object")
        }
    }

    /// Optimized batch schema merging for objects
    /// Collects all properties from all schemas first, then merges each property once
    fn add_schemas(&mut self, schemas: &[&Value]) {
        // Phase 1: Collect all properties and required sets from all schemas
        let mut property_groups: PropMap<Vec<&Value>> = PropMap::default();
        let mut pattern_property_groups: PropMap<Vec<&Value>> = PropMap::default();
        let mut additional_properties: Vec<&Value> = Vec::new();
        let mut all_required_sets: Vec<KeySet<String>> = Vec::new();

        for schema in schemas {
            if let Value::Object(schema_obj) = schema {
                self.add_extra_keywords(schema);

                // Collect regular properties
                if let Some(Value::Object(props)) = schema_obj.get("properties") {
                    for (prop_name, sub_schema) in props {
                        property_groups
                            .entry(prop_name.clone())
                            .or_default()
                            .push(sub_schema);
                    }
                }

                // Collect pattern properties
                if let Some(Value::Object(patterns)) = schema_obj.get("patternProperties") {
                    for (pattern, sub_schema) in patterns {
                        pattern_property_groups
                            .entry(pattern.clone())
                            .or_default()
                            .push(sub_schema);
                    }
                }

                // Collect map value schemas
                if let Some(values) = schema_obj.get("additionalProperties") {
                    if values.is_object() {
                        additional_properties.push(values);
                    }
                }

                // Collect required fields
                if let Some(Value::Array(required)) = schema_obj.get("required") {
                    if required.is_empty() {
                        self.include_empty_required = true;
                    }
                    let required_set: KeySet<String> = required
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect();
                    all_required_sets.push(required_set);
                }
            }
        }

        // Phase 2: Merge properties in parallel if there are enough properties
        if property_groups.len() > 3 {
            // Each property's schemas merge into the node it already has (one is added, in
            // order, where it has none), so that a property held before keeps its schema
            for prop_name in property_groups.keys() {
                if !self.properties.contains_key(prop_name) {
                    self.properties.insert(prop_name.clone(), SchemaNode::new());
                }
            }
            let mut groups: HashMap<String, Vec<&Value>, FxBuildHasher> =
                property_groups.into_iter().collect();
            let work: Vec<(&mut SchemaNode, Vec<&Value>)> = self
                .properties
                .iter_mut()
                .filter_map(|(name, node)| groups.remove(name).map(|s| (node, s)))
                .collect();
            work.into_par_iter().for_each(|(node, sub_schemas)| {
                node.add_schemas(&sub_schemas);
            });
        } else {
            // Sequential for small property counts
            for (prop_name, sub_schemas) in property_groups {
                let node = self.properties.entry(prop_name).or_default();
                node.add_schemas(&sub_schemas);
            }
        }

        // Phase 3: Merge pattern properties (usually few, so sequential is fine)
        for (pattern, sub_schemas) in pattern_property_groups {
            let node = self.pattern_properties.entry(pattern).or_default();
            node.add_schemas(&sub_schemas);
        }

        // Phase 3b: Merge map value schemas
        if !additional_properties.is_empty() {
            self.additional_properties
                .get_or_insert_with(SchemaNode::new)
                .add_schemas(&additional_properties);
        }

        // Phase 4: Merge required fields (intersection of all sets)
        if !all_required_sets.is_empty() {
            #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
            {
                self.required_from_schema.0 = true;
            }
            let final_required = all_required_sets
                .into_iter()
                .reduce(|acc, set| acc.intersection(&set).cloned().collect())
                .unwrap_or_default();

            if self.required_properties.is_none() {
                self.required_properties = Some(final_required);
            } else if let Some(req) = &mut self.required_properties {
                req.retain(|p| final_required.contains(p));
            }
        }
    }

    fn to_schema(&self) -> Value {
        let mut schema = self.extra_keywords.clone();
        schema["type"] = "object".into();
        if !self.properties.is_empty() {
            schema["properties"] = self.properties_to_schema(&self.properties, &self.same_as);
        }
        if !self.pattern_properties.is_empty() {
            schema["patternProperties"] = self.properties_to_schema(&self.pattern_properties, &[]);
        }
        if let Some(values) = &self.additional_properties {
            schema["additionalProperties"] = values.to_schema();
        }
        if self.required_properties.is_some() || self.include_empty_required {
            let mut required_props: Vec<String>;
            if let Some(required_properties) = &self.required_properties {
                required_props = required_properties.iter().map(|p| p.to_string()).collect();
            } else {
                required_props = vec![];
            }
            required_props.sort();

            if !required_props.is_empty() || self.include_empty_required {
                schema["required"] = required_props.into();
            } else {
                // this is done in case there's a conflict with the required properties
                // from extra keywords
                schema.as_object_mut().unwrap().shift_remove("required");
            }
        } else {
            schema.as_object_mut().unwrap().shift_remove("required");
        }
        schema
    }
}

impl ObjectStrategy {
    /// Whether `to_schema` writes `required`: when some key is required, or an empty
    /// `required` was asked for.
    fn writes_required(&self) -> bool {
        self.include_empty_required
            || self
                .required_properties
                .as_ref()
                .is_some_and(|r| !r.is_empty())
    }

    /// Whether `to_schema` writes its own value for `key`, in place of any extra keyword.
    fn writes(&self, key: &str) -> bool {
        match key {
            "properties" => !self.properties.is_empty(),
            "patternProperties" => !self.pattern_properties.is_empty(),
            "additionalProperties" => self.additional_properties.is_some(),
            "required" => self.writes_required(),
            _ => false,
        }
    }

    /// The keys of `to_schema`'s output besides `type`, in their order: the extra keywords,
    /// then the structural keywords written that are not among them.
    fn schema_keys(&self) -> Vec<&str> {
        let Value::Object(keywords) = &self.extra_keywords else {
            unreachable!("extra keywords are always an object")
        };
        let written = [
            "properties",
            "patternProperties",
            "additionalProperties",
            "required",
        ]
        .into_iter()
        .filter(|key| self.writes(key) && !keywords.contains_key(*key));
        keywords
            .keys()
            .map(String::as_str)
            .filter(|key| *key != "required" || self.writes_required())
            .chain(written)
            .collect()
    }

    /// Whether `to_schema` gives nothing but `{"type": "object"}`.
    pub(crate) fn is_bare(&self) -> bool {
        self.schema_keys().is_empty()
    }

    /// Merge `other` into this strategy, with the same result as
    /// `self.add_schema(&other.to_schema())` (but see `SchemaNode::absorb` on `required`):
    /// properties new to this strategy are moved in, the rest merge node by node.
    pub(crate) fn absorb(&mut self, mut other: ObjectStrategy) {
        self.absorb_keywords_and_required(&mut other);
        absorb_properties(&mut self.properties, other.properties);
        absorb_properties(&mut self.pattern_properties, other.pattern_properties);
        if let Some(values) = other.additional_properties {
            match &mut self.additional_properties {
                Some(own) => own.absorb(values),
                None => self.additional_properties = Some(SchemaNode::round_tripped(values)),
            }
        }
    }

    /// `absorb` of the object an interned state stands for: the keywords its schema writes
    /// (`properties`, and `required` where it requires a key), the intersection of the
    /// `required` sets, and its properties, merged into the same-named nodes or added
    /// round-tripped (absorbed into a new node), as `absorb_properties` adds them.
    pub(crate) fn absorb_interned(&mut self, rows: &RowStates, obj: u32) {
        self.absorb_interned_keywords(rows, obj);
        for &(key, state) in rows.obj(obj).props.iter() {
            let name = rows.key(key);
            match self.properties.get_mut(name) {
                Some(node) => node.absorb_interned(rows, state),
                None => {
                    let mut node = SchemaNode::new();
                    node.absorb_interned(rows, state);
                    self.properties.insert(name.to_string(), node);
                }
            }
        }
    }

    /// `absorb_interned`, with each property's absorb added to `deferred`: a new property's
    /// node is added (empty) where `absorb_interned` adds it, and its states absorbed later.
    pub(crate) fn absorb_interned_deferred<'a>(
        &mut self,
        rows: &'a RowStates,
        obj: u32,
        deferred: &mut DeferredStrategy<'a>,
    ) {
        self.absorb_interned_keywords(rows, obj);
        if !matches!(deferred, DeferredStrategy::Object(_)) {
            *deferred = DeferredStrategy::Object(Vec::new());
        }
        let DeferredStrategy::Object(groups) = deferred else {
            unreachable!()
        };
        for &(key, state) in rows.obj(obj).props.iter() {
            let name = rows.key(key);
            let at = match self.properties.get_index_of(name) {
                Some(at) => at,
                None => {
                    self.properties.insert(name.to_string(), SchemaNode::new());
                    self.properties.len() - 1
                }
            };
            if groups.len() <= at {
                groups.resize_with(at + 1, Vec::new);
            }
            groups[at].push((rows, state));
        }
    }

    /// The property absorbs `absorb_interned_deferred` held back, each property's node
    /// taking its states in their order, the properties on their own threads.
    pub(crate) fn absorb_deferred(&mut self, groups: Vec<Vec<(&RowStates, StateId)>>) {
        self.same_as = Self::same_states(&self.properties, &groups);
        let same_as = &self.same_as;
        let work: Vec<(&mut SchemaNode, Vec<(&RowStates, StateId)>)> = self
            .properties
            .values_mut()
            .zip(groups)
            .enumerate()
            .filter(|(i, (_, states))| !states.is_empty() && same_as[*i] == NOT_SAME)
            .map(|(_, work)| work)
            .collect();
        if work.len() > 1
            && work.iter().map(|(_, states)| states.len()).sum::<usize>() >= PAR_MERGE_MIN
        {
            work.into_par_iter()
                .for_each(|(node, states)| node.absorb_interned_all(&states));
        } else {
            for (node, states) in work {
                node.absorb_interned_all(&states);
            }
        }
    }

    /// For each property given the same states as an earlier one (once each, in the same
    /// order, which is all a node's absorbing reads), that one's index: an empty node given
    /// those states becomes the same subtree. `NOT_SAME` for the rest.
    fn same_states(
        properties: &PropMap<SchemaNode>,
        groups: &[Vec<(&RowStates, StateId)>],
    ) -> Vec<u32> {
        let mut same_as = vec![NOT_SAME; properties.len()];
        if groups.iter().filter(|states| !states.is_empty()).count() < 2 {
            return same_as;
        }
        let mut first: rustc_hash::FxHashMap<Vec<u64>, u32> = Default::default();
        let mut seen: rustc_hash::FxHashSet<u64> = Default::default();
        for (i, (node, states)) in properties.values().zip(groups).enumerate() {
            if states.is_empty() || !node.is_empty() {
                continue;
            }
            seen.clear();
            let distinct: Vec<u64> = states
                .iter()
                .map(|&(rows, state)| rows.identity(state))
                .filter(|&identity| seen.insert(identity))
                .collect();
            match first.entry(distinct) {
                std::collections::hash_map::Entry::Occupied(earlier) => same_as[i] = *earlier.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(i as u32);
                }
            }
        }
        same_as
    }

    /// The part of `absorb_interned` besides the child nodes: the keyword placeholders and
    /// the intersection of the `required` sets.
    fn absorb_interned_keywords(&mut self, rows: &RowStates, obj: u32) {
        let other = rows.obj(obj);
        if let Value::Object(own) = &mut self.extra_keywords {
            // A strategy holds a few keywords: looked for in turn, not by hash
            let has = |own: &Map<String, Value>, key: &str| own.keys().any(|k| k == key);
            if !other.props.is_empty() && !has(own, "properties") {
                own.insert("properties".to_string(), json!({}));
            }
            if !other.required.is_empty() && !has(own, "required") {
                own.insert("required".to_string(), Value::Null);
            }
        }
        let required = || {
            other
                .required
                .iter()
                .map(move |&i| rows.key(other.props[i as usize].0))
        };
        match &mut self.required_properties {
            None => self.required_properties = Some(required().map(str::to_string).collect()),
            Some(own) if !own.is_empty() => {
                let keys: KeySet<&str> = required().collect();
                own.retain(|p| keys.contains(p.as_str()));
            }
            Some(_) => {}
        }
    }

    /// `absorb` each of `others` in turn, with each property's nodes merged on its own
    /// thread (the properties are independent subtrees, and each still takes its nodes in
    /// order).
    pub(crate) fn absorb_all(&mut self, others: Vec<ObjectStrategy>) {
        let mut groups: HashMap<String, Vec<SchemaNode>, FxBuildHasher> = HashMap::default();
        let mut values: Vec<SchemaNode> = Vec::new();
        for mut other in others {
            self.absorb_keywords_and_required(&mut other);
            for (name, node) in other.properties {
                if !self.properties.contains_key(&name) {
                    // Absorbed into a new node, as `absorb` would round-trip it
                    self.properties.insert(name.clone(), SchemaNode::new());
                }
                groups.entry(name).or_default().push(node);
            }
            absorb_properties(&mut self.pattern_properties, other.pattern_properties);
            values.extend(other.additional_properties);
        }
        let work: Vec<(&mut SchemaNode, Vec<SchemaNode>)> = self
            .properties
            .iter_mut()
            .filter_map(|(name, node)| groups.remove(name).map(|nodes| (node, nodes)))
            .collect();
        work.into_par_iter()
            .for_each(|(node, nodes)| node.absorb_all(nodes));
        if !values.is_empty() {
            self.additional_properties
                .get_or_insert_with(SchemaNode::new)
                .absorb_all(values);
        }
    }

    /// The part of `absorb` besides the child nodes: the keywords `add_extra_keywords`
    /// records from `other`'s schema, and the intersection of the `required` sets.
    fn absorb_keywords_and_required(&mut self, other: &mut ObjectStrategy) {
        if let Value::Object(own) = &mut self.extra_keywords {
            // Only a key this strategy has not recorded is added, so only those are built
            for key in other.schema_keys() {
                if own.contains_key(key) {
                    continue;
                }
                let placeholder = match key {
                    "properties" | "patternProperties" | "additionalProperties"
                        if other.writes(key) || other.extra_keywords[key].is_object() =>
                    {
                        json!({})
                    }
                    "required" => Value::Null,
                    _ => other.extra_keywords[key].clone(),
                };
                own.insert(key.to_string(), placeholder);
            }
        }

        #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
        {
            self.required_from_schema.0 |= other.required_from_schema.0;
        }
        // The keys present in every object `other` has seen: those are what limits this
        // strategy's `required`, including when there are none (which `to_schema` does not
        // write, so merging the schema value would take no account of it)
        let required = match other.required_properties.take() {
            Some(required) => required,
            None if other.include_empty_required => KeySet::default(),
            None => return,
        };
        if required.is_empty() && other.include_empty_required {
            self.include_empty_required = true;
        }
        match &mut self.required_properties {
            None => self.required_properties = Some(required),
            Some(own) => own.retain(|p| required.contains(p)),
        }
    }

    /// Make a tree built from one row's interned states the one the row's own builder
    /// builds, for a tree read other than by writing its schema (a forced map rewritten in
    /// it, then it absorbed into another): each property `absorb_deferred` left empty, for
    /// an earlier one given the same states, made a copy of that one, and without the
    /// `properties` and `required` placeholders `absorb_interned_keywords` keeps (which
    /// order the keywords a merge of rows writes, ahead of `type`), all the way down.
    pub(crate) fn unintern(&mut self) {
        if let Value::Object(keywords) = &mut self.extra_keywords {
            keywords.retain(|key, value| match key.as_str() {
                "properties" => !is_empty_object(value),
                "required" => !value.is_null(),
                _ => true,
            });
        }
        let same_as = std::mem::take(&mut self.same_as);
        for (i, &same) in same_as.iter().enumerate() {
            if same != NOT_SAME {
                let copy = self.properties[same as usize].clone();
                self.properties[i] = copy;
            }
        }
        for node in self.properties.values_mut() {
            node.unintern();
        }
        for node in self.pattern_properties.values_mut() {
            node.unintern();
        }
        if let Some(values) = &mut self.additional_properties {
            values.unintern();
        }
    }

    /// See `SchemaNode::visit_properties_mut`.
    pub(crate) fn visit_properties_mut<F>(&mut self, f: &mut F)
    where
        F: FnMut(&str, &mut SchemaNode) -> bool,
    {
        for (name, node) in self.properties.iter_mut() {
            if f(name, node) {
                node.visit_properties_mut(f);
            }
        }
        if let Some(values) = &mut self.additional_properties {
            values.visit_properties_mut(f);
        }
    }

    /// Feed `hasher` what identifies `to_schema`'s output, without building it: the
    /// keywords in order, with the child nodes' own hashes in place of their schemas.
    pub(crate) fn hash_schema<H: Hasher>(&self, hasher: &mut H) {
        for key in self.schema_keys() {
            hasher.write(key.as_bytes());
            hasher.write_u8(0xff);
            match key {
                "properties" | "patternProperties" if self.writes(key) => {
                    let properties = if key == "properties" {
                        &self.properties
                    } else {
                        &self.pattern_properties
                    };
                    hasher.write_usize(properties.len());
                    for (name, node) in properties {
                        hasher.write(name.as_bytes());
                        hasher.write_u8(0xff);
                        node.hash_schema(hasher);
                    }
                }
                "additionalProperties" if self.writes(key) => {
                    if let Some(values) = &self.additional_properties {
                        values.hash_schema(hasher);
                    }
                }
                "required" => {
                    let mut required: Vec<&str> = self
                        .required_properties
                        .iter()
                        .flatten()
                        .map(String::as_str)
                        .collect();
                    required.sort_unstable();
                    hasher.write_usize(required.len());
                    for name in required {
                        hasher.write(name.as_bytes());
                        hasher.write_u8(0xff);
                    }
                }
                _ => hash_value(&self.extra_keywords[key], hasher),
            }
        }
    }

    /// Intersect the `required` set with the schema object's `required` array.
    fn merge_required(&mut self, schema_object: &Map<String, Value>) {
        if schema_object.contains_key("required") {
            if let Value::Array(required_fields) = &schema_object["required"] {
                #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
                {
                    self.required_from_schema.0 = true;
                }
                if required_fields.is_empty() {
                    // if the input schema object has required fields being empty, that means
                    // including empty required fields in the schema is the desired behavior
                    // and should be followed
                    self.include_empty_required = true;
                }
                if self.required_properties.is_none() {
                    let required_fields_set: KeySet<String> = required_fields
                        .iter()
                        .map(|v| v.as_str().unwrap().to_string())
                        .collect();
                    self.required_properties = Some(required_fields_set);
                } else if let Some(req) = &mut self.required_properties {
                    // take the intersection
                    let incoming: KeySet<&str> =
                        required_fields.iter().filter_map(|v| v.as_str()).collect();
                    req.retain(|p| incoming.contains(p.as_str()));
                }
            }
        }
    }

    /// Merge `schemas` in order, same result as calling `add_schema` on each in turn, but
    /// with each property's node merged on its own thread (the properties are independent
    /// subtrees, and every node still sees its sub-schemas in order).
    pub(crate) fn add_schemas_par(&mut self, schemas: &[&Value]) {
        if schemas
            .iter()
            .any(|schema| schema.get("patternProperties").is_some())
        {
            schemas.iter().for_each(|schema| self.add_schema(schema));
            return;
        }

        let mut groups: HashMap<&str, Vec<&Value>, FxBuildHasher> = HashMap::default();
        let mut additional_properties: Vec<&Value> = Vec::new();
        for schema in schemas {
            let Value::Object(schema_object) = schema else {
                panic!("Invalid schema type - must be a valid JSON object")
            };
            self.add_extra_keywords(schema);
            if let Some(Value::Object(props)) = schema_object.get("properties") {
                for (prop, sub_schema) in props {
                    if !self.properties.contains_key(prop.as_str()) {
                        self.properties.insert(prop.clone(), SchemaNode::new());
                    }
                    groups.entry(prop.as_str()).or_default().push(sub_schema);
                }
            }
            if let Some(values) = schema_object.get("additionalProperties") {
                if values.is_object() {
                    additional_properties.push(values);
                }
            }
            self.merge_required(schema_object);
        }
        if !additional_properties.is_empty() {
            self.additional_properties
                .get_or_insert_with(SchemaNode::new)
                .add_schemas_par(&additional_properties);
        }

        self.properties.par_iter_mut().for_each(|(prop, node)| {
            if let Some(sub_schemas) = groups.get(prop.as_str()) {
                node.add_schemas_par(sub_schemas);
            }
        });
    }
}

/// Merge each of `other`'s property nodes into the same-named one in `properties`, or add it
/// (round-tripped, as `add_schema` would build it) after the existing ones.
fn absorb_properties(properties: &mut PropMap<SchemaNode>, other: PropMap<SchemaNode>) {
    for (name, node) in other {
        match properties.get_mut(&name) {
            Some(own) => own.absorb(node),
            None => {
                properties.insert(name, SchemaNode::round_tripped(node));
            }
        }
    }
}

/// Properties from which an object writes its properties' schemas in parallel.
const PAR_TO_SCHEMA_MIN: usize = 16;

impl ObjectStrategy {
    /// Classify interned placeholder-only `extra_keywords` to bypass `ObjBuf` & `intern_value`.
    /// Returns:
    /// - `Some(0)` for `{}` (empty) -> `[type, properties?, pattern?, add_props?, required?]`
    /// - `Some(1)` for `{"properties": {}, "required": null}` -> `[properties, required?, type]`
    /// - `Some(2)` for `{"properties": {}}` -> `[properties, type, required?]`
    /// - `None` for any other extra keywords -> exact general `to_dag_with_keywords`.
    #[cfg(any(feature = "dag-compact", feature = "dag-typed-ir"))]
    #[inline]
    fn placeholder_order(&self) -> Option<u8> {
        let Value::Object(map) = &self.extra_keywords else {
            return None;
        };
        match map.len() {
            0 => Some(0),
            1 if !self.properties.is_empty()
                && self.pattern_properties.is_empty()
                && self.additional_properties.is_none() =>
            {
                let (k, v) = map.iter().next()?;
                if k == "properties" && is_empty_object(v) {
                    Some(2)
                } else {
                    None
                }
            }
            2 if !self.properties.is_empty()
                && self.pattern_properties.is_empty()
                && self.additional_properties.is_none() =>
            {
                let mut it = map.iter();
                let (k0, v0) = it.next()?;
                let (k1, v1) = it.next()?;
                if k0 == "properties" && is_empty_object(v0) && k1 == "required" && v1.is_null() {
                    Some(1)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// `to_schema` as a DAG.
    pub(crate) fn to_dag(&self, dag: &mut Dag) -> Id {
        #[cfg(feature = "dag-compact")]
        {
            return self.to_dag_compact(dag);
        }
        #[cfg(feature = "dag-typed-ir")]
        {
            return self.to_dag_typed_ir(dag);
        }
        #[cfg(not(any(feature = "dag-compact", feature = "dag-typed-ir")))]
        {
            if !is_empty_object(&self.extra_keywords) {
                return self.to_dag_with_keywords(dag);
            }
            // Without extra keywords, the schema's keywords in `to_schema`'s order
            let start = dag.entries.len();
            let object = dag.string(kw::OBJECT);
            dag.entries.push((kw::TYPE, object));
            #[cfg(feature = "compile-typed-dag")]
            let props_id = if !self.properties.is_empty() {
                let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
                dag.entries.push((kw::PROPERTIES, properties));
                Some(properties)
            } else {
                None
            };
            #[cfg(not(feature = "compile-typed-dag"))]
            if !self.properties.is_empty() {
                let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
                dag.entries.push((kw::PROPERTIES, properties));
            }
            if !self.pattern_properties.is_empty() {
                let patterns = Self::properties_to_dag(&self.pattern_properties, &[], dag);
                dag.entries.push((kw::PATTERN_PROPERTIES, patterns));
            }
            if let Some(values) = &self.additional_properties {
                let values = values.to_dag(dag);
                dag.entries.push((kw::ADDITIONAL_PROPERTIES, values));
            }
            #[cfg(feature = "compile-typed-dag")]
            let req_id = self.required_to_dag_fast(props_id, dag);
            #[cfg(not(feature = "compile-typed-dag"))]
            let req_id = self.required_to_dag(dag);
            if let Some(required) = req_id {
                dag.entries.push((kw::REQUIRED, required));
            }
            dag.object_from(start)
        }
    }

    #[cfg(feature = "dag-compact")]
    fn to_dag_compact(&self, dag: &mut Dag) -> Id {
        let Some(order) = self.placeholder_order() else {
            return self.to_dag_with_keywords(dag);
        };
        let object = dag.string(kw::OBJECT);
        if order == 0 {
            let start = dag.entries.len();
            dag.entries.push((kw::TYPE, object));
            let props_id = if !self.properties.is_empty() {
                let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
                dag.entries.push((kw::PROPERTIES, properties));
                Some(properties)
            } else {
                None
            };
            if !self.pattern_properties.is_empty() {
                let patterns = Self::properties_to_dag(&self.pattern_properties, &[], dag);
                dag.entries.push((kw::PATTERN_PROPERTIES, patterns));
            }
            if let Some(values) = &self.additional_properties {
                let values = values.to_dag(dag);
                dag.entries.push((kw::ADDITIONAL_PROPERTIES, values));
            }
            if let Some(required) = self.required_to_dag_compact(props_id, dag) {
                dag.entries.push((kw::REQUIRED, required));
            }
            return dag.object_from(start);
        }
        // Interned placeholder-only fast paths (zero ObjBuf, zero intern_value!)
        let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
        let req_id = self.required_to_dag_compact(Some(properties), dag);
        let start = dag.entries.len();
        dag.entries.push((kw::PROPERTIES, properties));
        if order == 1 {
            if let Some(required) = req_id {
                dag.entries.push((kw::REQUIRED, required));
            }
            dag.entries.push((kw::TYPE, object));
        } else {
            // order == 2: {"properties": {}} -> [properties, type, required?]
            dag.entries.push((kw::TYPE, object));
            if let Some(required) = req_id {
                dag.entries.push((kw::REQUIRED, required));
            }
        }
        dag.object_from(start)
    }

    #[cfg(feature = "dag-typed-ir")]
    fn to_dag_typed_ir(&self, dag: &mut Dag) -> Id {
        let Some(order) = self.placeholder_order() else {
            return self.to_dag_with_keywords(dag);
        };
        if self.properties.is_empty()
            || !self.pattern_properties.is_empty()
            || self.additional_properties.is_some()
        {
            let start = dag.entries.len();
            let object = dag.string(kw::OBJECT);
            dag.entries.push((kw::TYPE, object));
            if !self.properties.is_empty() {
                let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
                dag.entries.push((kw::PROPERTIES, properties));
            }
            if !self.pattern_properties.is_empty() {
                let patterns = Self::properties_to_dag(&self.pattern_properties, &[], dag);
                dag.entries.push((kw::PATTERN_PROPERTIES, patterns));
            }
            if let Some(values) = &self.additional_properties {
                let values = values.to_dag(dag);
                dag.entries.push((kw::ADDITIONAL_PROPERTIES, values));
            }
            if let Some(required) = self.required_to_dag(dag) {
                dag.entries.push((kw::REQUIRED, required));
            }
            return dag.object_from(start);
        }
        let start = dag.entries.len();
        for (i, (name, node)) in self.properties.iter().enumerate() {
            let schema = match self.same_as.get(i) {
                Some(&earlier) if earlier != NOT_SAME => dag.entries[start + earlier as usize].1,
                _ => node.to_dag(dag),
            };
            let sym = dag.sym(name);
            dag.entries.push((sym, schema));
        }
        let (req_kind, req_a, req_b) = match self.required_properties.as_ref() {
            None => {
                if self.include_empty_required {
                    (crate::dag::REQ_EMPTY, 0, 0)
                } else {
                    (crate::dag::REQ_NONE, 0, 0)
                }
            }
            Some(req) if req.is_empty() => {
                if self.include_empty_required {
                    (crate::dag::REQ_EMPTY, 0, 0)
                } else {
                    (crate::dag::REQ_NONE, 0, 0)
                }
            }
            Some(req) => {
                let plen = self.properties.len();
                if !self.required_from_schema.0 && req.len() == plen {
                    (crate::dag::REQ_ALL_SORTED, 0, 0)
                } else if plen <= 64 {
                    let mut mask: u64 = 0;
                    let mut matched = 0usize;
                    for (i, (name, _)) in self.properties.iter().enumerate() {
                        if req.contains(name.as_str()) {
                            mask |= 1u64 << i;
                            matched += 1;
                        }
                    }
                    if matched == req.len() {
                        if matched == plen {
                            (crate::dag::REQ_ALL_SORTED, 0, 0)
                        } else {
                            (
                                crate::dag::REQ_MASK64_SORTED,
                                mask as u32,
                                (mask >> 32) as u32,
                            )
                        }
                    } else {
                        let rs = dag.rec_req_scratch.len();
                        for name in req {
                            let s = dag.sym(name);
                            dag.rec_req_scratch.push(s);
                        }
                        (
                            crate::dag::REQ_SLICE_SORTED,
                            rs as u32,
                            (dag.rec_req_scratch.len() - rs) as u32,
                        )
                    }
                } else {
                    let rs = dag.rec_req_scratch.len();
                    let mut filled = false;
                    if req.len() * 4 >= plen {
                        for (i, (name, _)) in self.properties.iter().enumerate() {
                            if req.contains(name.as_str()) {
                                dag.rec_req_scratch.push(dag.entries[start + i].0);
                            }
                        }
                        if dag.rec_req_scratch.len() - rs == req.len() {
                            filled = true;
                        } else {
                            dag.rec_req_scratch.truncate(rs);
                        }
                    }
                    if !filled {
                        for name in req {
                            let s = dag.sym(name);
                            dag.rec_req_scratch.push(s);
                        }
                    }
                    (
                        crate::dag::REQ_SLICE_SORTED,
                        rs as u32,
                        (dag.rec_req_scratch.len() - rs) as u32,
                    )
                }
            }
        };
        dag.intern_record_from_entries(start, req_kind, req_a, req_b, order, false)
    }

    #[cfg(feature = "dag-compact")]
    fn required_to_dag_compact(&self, props_id: Option<Id>, dag: &mut Dag) -> Option<Id> {
        let required = self.required_properties.as_ref();
        if required.is_none_or(|r| r.is_empty()) && !self.include_empty_required {
            return None;
        }
        let Some(req) = required else {
            return Some(dag.array(&[]));
        };
        if req.is_empty() {
            return Some(dag.array(&[]));
        }
        if req.len() == 1 {
            let only = req.iter().next().unwrap();
            let id = dag.str(only);
            return Some(dag.array(&[id]));
        }
        let mut pairs = std::mem::take(&mut dag.req_sort_scratch);
        pairs.clear();
        pairs.reserve(req.len());

        let mut filled = false;
        if let Some(pid) = props_id {
            if let Some(props_obj) = dag.as_object(pid) {
                if props_obj.len() == self.properties.len() {
                    if !self.required_from_schema.0 && req.len() == self.properties.len() {
                        // Proven req == properties: zero req.contains hash probes!
                        for (sym, _) in props_obj.iter() {
                            pairs.push((dag.sym_prefix(sym), sym));
                        }
                        filled = true;
                    } else if req.len() * 4 >= self.properties.len() {
                        for ((name, _), (sym, _)) in self.properties.iter().zip(props_obj.iter()) {
                            if req.contains(name.as_str()) {
                                pairs.push((dag.sym_prefix(sym), sym));
                            }
                        }
                        if pairs.len() == req.len() {
                            filled = true;
                        } else {
                            pairs.clear();
                        }
                    }
                }
            }
        }
        if !filled {
            for name in req {
                let sym = dag.sym(name);
                pairs.push((dag.sym_prefix(sym), sym));
            }
        }
        pairs.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| dag.cmp_sym_tiebreak(a.1, b.1))
        });
        let start = dag.items.len();
        dag.items.reserve(pairs.len());
        for &(_, sym) in &pairs {
            let sid = dag.string(sym);
            dag.items.push(sid);
        }
        dag.req_sort_scratch = pairs;
        Some(dag.array_from(start))
    }

    /// `to_dag` of an object with extra keywords, which its keywords are inserted into.
    fn to_dag_with_keywords(&self, dag: &mut Dag) -> Id {
        let mut schema = keywords(&self.extra_keywords, dag);
        let object = dag.string(kw::OBJECT);
        schema.insert(kw::TYPE, object);
        #[cfg(any(feature = "compile-typed-dag", feature = "dag-compact"))]
        let props_id = if !self.properties.is_empty() {
            let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
            schema.insert(kw::PROPERTIES, properties);
            Some(properties)
        } else {
            None
        };
        #[cfg(not(any(feature = "compile-typed-dag", feature = "dag-compact")))]
        if !self.properties.is_empty() {
            let properties = Self::properties_to_dag(&self.properties, &self.same_as, dag);
            schema.insert(kw::PROPERTIES, properties);
        }
        if !self.pattern_properties.is_empty() {
            let patterns = Self::properties_to_dag(&self.pattern_properties, &[], dag);
            schema.insert(kw::PATTERN_PROPERTIES, patterns);
        }
        if let Some(values) = &self.additional_properties {
            let values = values.to_dag(dag);
            schema.insert(kw::ADDITIONAL_PROPERTIES, values);
        }
        #[cfg(feature = "compile-typed-dag")]
        let req_id = self.required_to_dag_fast(props_id, dag);
        #[cfg(feature = "dag-compact")]
        let req_id = self.required_to_dag_compact(props_id, dag);
        #[cfg(not(any(feature = "compile-typed-dag", feature = "dag-compact")))]
        let req_id = self.required_to_dag(dag);
        match req_id {
            Some(required) => schema.insert(kw::REQUIRED, required),
            None => schema.shift_remove(kw::REQUIRED),
        }
        schema.build(dag)
    }

    /// Fast `required_to_dag` for `compile-typed-dag`: reuses already-interned `Sym`s from
    /// `properties` and sorts `&str` directly without double-indirection through `terms[id][1]`.
    #[cfg(feature = "compile-typed-dag")]
    fn required_to_dag_fast(&self, props_id: Option<Id>, dag: &mut Dag) -> Option<Id> {
        let required = self.required_properties.as_ref();
        if required.is_none_or(|r| r.is_empty()) && !self.include_empty_required {
            return None;
        }
        let Some(req) = required else {
            return Some(dag.array(&[]));
        };
        if req.is_empty() {
            return Some(dag.array(&[]));
        }
        if req.len() == 1 {
            let only = req.iter().next().unwrap();
            let id = dag.str(only);
            return Some(dag.array(&[id]));
        }
        // Fast path: when all required keys come from `self.properties`, reuse the already-
        // interned `Sym`s from `props_id` (zero redundant `dag.sym` lookups!) and sort by `&str`.
        if let Some(pid) = props_id {
            if let Some(props_obj) = dag.as_object(pid) {
                if props_obj.len() == self.properties.len() && req.len() * 4 >= self.properties.len() {
                    let mut pairs: Vec<(&str, crate::dag::Sym)> = Vec::with_capacity(req.len());
                    for ((name, _), (sym, _)) in self.properties.iter().zip(props_obj.iter()) {
                        if req.contains(name.as_str()) {
                            pairs.push((name.as_str(), sym));
                        }
                    }
                    if pairs.len() == req.len() {
                        pairs.sort_unstable_by(|a, b| a.0.cmp(b.0));
                        let start = dag.items.len();
                        dag.items.reserve(pairs.len());
                        for (_, sym) in pairs {
                            let sid = dag.string(sym);
                            dag.items.push(sid);
                        }
                        return Some(dag.array_from(start));
                    }
                }
            }
        }
        let mut names: Vec<&str> = req.iter().map(String::as_str).collect();
        names.sort_unstable();
        let start = dag.items.len();
        dag.items.reserve(names.len());
        for name in names {
            let sid = dag.str(name);
            dag.items.push(sid);
        }
        Some(dag.array_from(start))
    }

    /// The `required` that `to_schema` writes (its names sorted), if it writes one.
    #[cfg(not(feature = "dag-compact"))]
    fn required_to_dag(&self, dag: &mut Dag) -> Option<Id> {
        let required = self.required_properties.as_ref();
        if required.is_none_or(|r| r.is_empty()) && !self.include_empty_required {
            return None;
        }
        let start = dag.items.len();
        for name in required.into_iter().flatten() {
            let name = dag.sym(name);
            let name = dag.string(name);
            dag.items.push(name);
        }
        dag.sort_string_items(start);
        Some(dag.array_from(start))
    }

    fn properties_to_dag(properties: &PropMap<SchemaNode>, same_as: &[u32], dag: &mut Dag) -> Id {
        let start = dag.entries.len();
        for (i, (name, node)) in properties.iter().enumerate() {
            let schema = match same_as.get(i) {
                Some(&earlier) if earlier != NOT_SAME => dag.entries[start + earlier as usize].1,
                _ => node.to_dag(dag),
            };
            let name = dag.sym(name);
            dag.entries.push((name, schema));
        }
        dag.object_from(start)
    }

    fn properties_to_schema(&self, properties: &PropMap<SchemaNode>, same_as: &[u32]) -> Value {
        // Each property's schema is written on its own, so many are written in parallel
        // (in order); one left empty as the same as an earlier one is a copy of its schema
        let earlier = |i: usize| same_as.get(i).copied().filter(|&e| e != NOT_SAME);
        let schema =
            |(i, node): (usize, &SchemaNode)| earlier(i).is_none().then(|| node.to_schema());
        let schemas: Vec<Option<Value>> = if properties.len() >= PAR_TO_SCHEMA_MIN {
            properties
                .values()
                .collect::<Vec<_>>()
                .into_par_iter()
                .enumerate()
                .map(schema)
                .collect()
        } else {
            properties.values().enumerate().map(schema).collect()
        };
        let mut written: Vec<Value> = Vec::with_capacity(properties.len());
        for (i, schema) in schemas.into_iter().enumerate() {
            written.push(match earlier(i) {
                Some(e) => written[e as usize].clone(),
                None => schema.unwrap(),
            });
        }
        let mut schema_properties = Map::with_capacity(properties.len());
        for (prop, schema) in properties.keys().zip(written) {
            schema_properties.insert(prop.clone(), schema);
        }
        Value::Object(schema_properties)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_objects(strategy: &mut ObjectStrategy, objects: &[&str]) {
        for object in objects {
            let mut bytes = object.as_bytes().to_vec();
            let tape = simd_json::to_tape(&mut bytes).unwrap();
            strategy.add_object(tape.as_value());
        }
    }

    /// Keys matching a `patternProperties` pattern merge into that pattern's node (the
    /// first pattern matching, in the order the patterns were added), the rest into
    /// `properties`, and a pattern added after some objects applies to the objects after it.
    #[test]
    fn test_pattern_properties_take_matching_keys() {
        let mut strategy = ObjectStrategy::new();
        strategy.add_schema(&json!({
            "type": "object",
            "patternProperties": {
                "^P[0-9]+$": {"type": "array", "items": {"type": "integer"}},
                "^P": {"type": "string"}
            }
        }));
        add_objects(&mut strategy, &[r#"{"P31": [1], "label": "x"}"#]);
        strategy.add_schema(&json!({
            "type": "object",
            "patternProperties": {"^Q[0-9]+$": {"type": "boolean"}}
        }));
        add_objects(
            &mut strategy,
            &[r#"{"P279": [2], "Px": "y", "Q5": true, "label": "z"}"#],
        );
        let schema = strategy.to_schema();
        assert_eq!(
            schema["patternProperties"],
            json!({
                "^P[0-9]+$": {"type": "array", "items": {"type": "integer"}},
                "^P": {"type": "string"},
                "^Q[0-9]+$": {"type": "boolean"}
            })
        );
        assert_eq!(schema["properties"], json!({"label": {"type": "string"}}));
        assert_eq!(schema["required"], json!(["label"]));
    }

    #[test]
    fn test_ordermap_equality_differs_from_indexmap() {
        // Two ObjectStrategies with same keys/values in different order
        let mut strat1 = ObjectStrategy::new();
        strat1.properties.insert("a".to_string(), SchemaNode::new());
        strat1.properties.insert("b".to_string(), SchemaNode::new());

        let mut strat2 = ObjectStrategy::new();
        strat2.properties.insert("b".to_string(), SchemaNode::new());
        strat2.properties.insert("a".to_string(), SchemaNode::new());

        let keys1: Vec<_> = strat1.properties.keys().collect();
        let keys2: Vec<_> = strat2.properties.keys().collect();
        anstream::println!("keys1 = {:?}", keys1);
        anstream::println!("keys2 = {:?}", keys2);

        // The keys are the same set, but in different order.
        // With OrderMap, properties != properties because order matters.
        // With IndexMap, they would compare equal.
        assert_ne!(
            strat1.properties, strat2.properties,
            "OrderMap should treat maps with different insertion order as unequal"
        );
    }

    #[test]
    fn test_to_dag_foreign_required_and_extra_keywords_parity() {
        // PO-3: add_schema with foreign required keys where req.len() == properties.len()
        // must NOT take the ReqRepr::All shortcut and must emit exact byte-for-byte JSON parity.
        let cases = [
            json!({
                "type": "object",
                "properties": {"a": {"type": "integer"}, "b": {"type": "string"}},
                "required": ["a", "ghost"]
            }),
            json!({
                "type": "object",
                "properties": {"z": {"type": "integer"}, "a": {"type": "string"}},
                "required": ["ghost1", "ghost2"]
            }),
            json!({
                "type": "object",
                "required": ["only_ghost"]
            }),
            json!({
                "type": "object",
                "properties": {"x": {"type": "boolean"}},
                "required": []
            }),
            json!({
                "type": "object",
                "title": "custom",
                "properties": {"b": {"type": "string"}, "a": {"type": "integer"}},
                "required": ["b", "a"]
            }),
        ];
        for (idx, schema) in cases.iter().enumerate() {
            let mut strat = ObjectStrategy::new();
            strat.add_schema(schema);
            let expected = serde_json::to_string(&strat.to_schema()).unwrap();
            let mut dag = Dag::new();
            let id = strat.to_dag(&mut dag);
            let actual = serde_json::to_string(&dag.to_value(id)).unwrap();
            assert_eq!(actual, expected, "case {idx} to_dag parity mismatch");

            // Also verify absorb propagates required_from_schema cleanly.
            let mut absorbed = ObjectStrategy::new();
            absorbed.absorb(strat);
            let expected2 = serde_json::to_string(&absorbed.to_schema()).unwrap();
            let mut dag2 = Dag::new();
            let id2 = absorbed.to_dag(&mut dag2);
            let actual2 = serde_json::to_string(&dag2.to_value(id2)).unwrap();
            assert_eq!(actual2, expected2, "case {idx} absorbed to_dag parity mismatch");
        }
    }
}
