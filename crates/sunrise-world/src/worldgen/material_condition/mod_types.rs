//! Material condition and rule types a mod registers, handed over once at
//! startup and looked up while noise settings decode, after vanilla's kinds.
//! A decoded condition or rule runs on worldgen worker threads, so values are
//! immutable, allocation-light, and a pure function of the evaluation context.
use super::{Context, MaterialCondition, MaterialRule, MaterialSurfaceQueries};
use crate::registry::{BlockStateId, BlockStateJsonCodec};
use crate::worldgen::DecodeError;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use sunrise_core::position::BlockPos;

/// Surface inputs a mod condition or rule reads at one position: the same
/// position, density, biome, noise and surface depth the engine's own kinds
/// read.
pub trait ModMaterialEvalContext {
    /// The surface position being decided.
    fn position(&self) -> BlockPos;
    /// Preliminary surface density of the current column.
    fn density(&mut self) -> Result<f32, String>;
    /// Preliminary surface density of column `(x, z)`.
    fn density_at(&mut self, x: i32, z: i32) -> Result<f32, String>;
    /// Biome name at the current position.
    fn biome(&mut self) -> Result<Option<Arc<str>>, String>;
    /// Sample noise `name` at the current position.
    fn noise(&mut self, name: &str, is_3d: bool) -> Result<f64, String>;
    /// Vanilla `surface_depth` of the current column.
    fn surface_depth(&mut self) -> i32;
}

/// Decode-time lookups a mod type uses while noise settings load.
pub trait ModMaterialDecode {
    /// Decode a block state JSON value, refusing an unknown block id.
    fn decode_block_state(&self, json: &str) -> Result<BlockStateId, String>;
    /// Decode a nested material condition of any type, vanilla's or a mod's.
    fn condition(&self, json: &str) -> Result<MaterialCondition, String>;
    /// The block registry this decode reads, when one is bound.
    fn registry(&self) -> Option<&crate::registry::BlockRegistry> {
        None
    }
}

/// A material condition type's engine side.
pub trait ModMaterialConditionType: Send + Sync {
    /// Decode one condition from its JSON entry (`type` included).
    fn decode(
        &self,
        config: &serde_json::Value,
        context: &dyn ModMaterialDecode,
    ) -> Result<Arc<dyn ModMaterialCondition>, String>;
}

/// A decoded material condition of a mod's type.
pub trait ModMaterialCondition: std::any::Any + Send + Sync + std::fmt::Debug {
    /// Answer whether the condition holds at the context's position.
    fn test(&self, context: &mut dyn ModMaterialEvalContext) -> Result<bool, String>;
}

/// A material rule type's engine side.
pub trait ModMaterialRuleType: Send + Sync {
    /// Decode one rule from its JSON entry (`type` included).
    fn decode(
        &self,
        config: &serde_json::Value,
        context: &dyn ModMaterialDecode,
    ) -> Result<Arc<dyn ModMaterialRule>, String>;
}

/// A decoded material rule of a mod's type. `None` falls through to the next
/// rule in the sequence.
pub trait ModMaterialRule: std::any::Any + Send + Sync + std::fmt::Debug {
    /// Answer a block state, or `None` to fall through.
    fn apply(
        &self,
        context: &mut dyn ModMaterialEvalContext,
    ) -> Result<Option<BlockStateId>, String>;
}

/// Installed condition types, `modid:slope_condition` → type.
pub type ModMaterialConditionTypes = BTreeMap<String, Arc<dyn ModMaterialConditionType>>;
/// Installed rule types, `modid:ash_crust` → type.
pub type ModMaterialRuleTypes = BTreeMap<String, Arc<dyn ModMaterialRuleType>>;

static MOD_CONDITION_TYPES: OnceLock<ModMaterialConditionTypes> = OnceLock::new();
static MOD_RULE_TYPES: OnceLock<ModMaterialRuleTypes> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_CONDITION_TYPES: std::cell::RefCell<Option<ModMaterialConditionTypes>> =
        const { std::cell::RefCell::new(None) };
    static TEST_RULE_TYPES: std::cell::RefCell<Option<ModMaterialRuleTypes>> =
        const { std::cell::RefCell::new(None) };
}

/// Install the process-wide condition table once.
pub fn install_mod_material_condition_types(
    types: ModMaterialConditionTypes,
) -> Result<(), ModMaterialConditionTypes> {
    MOD_CONDITION_TYPES.set(types)
}

/// Install the process-wide rule table once.
pub fn install_mod_material_rule_types(
    types: ModMaterialRuleTypes,
) -> Result<(), ModMaterialRuleTypes> {
    MOD_RULE_TYPES.set(types)
}

/// The installed condition type `id`.
pub fn mod_material_condition_type(id: &str) -> Option<Arc<dyn ModMaterialConditionType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_CONDITION_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    MOD_CONDITION_TYPES.get()?.get(id).cloned()
}

/// The installed rule type `id`.
pub fn mod_material_rule_type(id: &str) -> Option<Arc<dyn ModMaterialRuleType>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(found) =
        TEST_RULE_TYPES.with(|cell| cell.borrow().as_ref().map(|types| types.get(id).cloned()))
    {
        return found;
    }
    MOD_RULE_TYPES.get()?.get(id).cloned()
}

/// Runs `with` over a test's own material types.
#[cfg(any(test, feature = "test-support"))]
pub fn with_test_material_types<T>(
    conditions: &ModMaterialConditionTypes,
    rules: &ModMaterialRuleTypes,
    with: impl FnOnce() -> T,
) -> T {
    struct Guard {
        conditions: Option<ModMaterialConditionTypes>,
        rules: Option<ModMaterialRuleTypes>,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            TEST_CONDITION_TYPES.with(|cell| *cell.borrow_mut() = self.conditions.take());
            TEST_RULE_TYPES.with(|cell| *cell.borrow_mut() = self.rules.take());
        }
    }
    let prev_conditions =
        TEST_CONDITION_TYPES.with(|cell| cell.borrow_mut().replace(conditions.clone()));
    let prev_rules = TEST_RULE_TYPES.with(|cell| cell.borrow_mut().replace(rules.clone()));
    let _guard = Guard {
        conditions: prev_conditions,
        rules: prev_rules,
    };
    with()
}

/// Decode context over a block codec and the condition registry's decoder.
pub struct MaterialDecodeScope<'a> {
    blocks: Option<&'a BlockStateJsonCodec<'a>>,
    conditions: Option<&'a super::MaterialConditionRegistry>,
}
impl<'a> MaterialDecodeScope<'a> {
    /// Scope with optional block lookup and nested condition decode.
    pub fn new(
        blocks: Option<&'a BlockStateJsonCodec<'a>>,
        conditions: Option<&'a super::MaterialConditionRegistry>,
    ) -> Self {
        Self { blocks, conditions }
    }
}
impl ModMaterialDecode for MaterialDecodeScope<'_> {
    fn decode_block_state(&self, json: &str) -> Result<BlockStateId, String> {
        let Some(blocks) = self.blocks else {
            return Err("material block lookup is unavailable".into());
        };
        blocks.decode(json, false).map_err(|e| e.to_string())
    }
    fn condition(&self, json: &str) -> Result<MaterialCondition, String> {
        match self.conditions {
            Some(registry) => registry.decode(json).map_err(|e| e.to_string()),
            None => MaterialCondition::from_json(json).map_err(|e| e.to_string()),
        }
    }
    fn registry(&self) -> Option<&crate::registry::BlockRegistry> {
        self.blocks.map(BlockStateJsonCodec::registry)
    }
}

/// Decode a mod condition type named `kind`.
pub fn decode_mod_condition(
    kind: &str,
    config: &serde_json::Value,
    conditions: Option<&super::MaterialConditionRegistry>,
) -> Result<MaterialCondition, DecodeError> {
    let Some(ty) = mod_material_condition_type(kind) else {
        return Err(DecodeError::Registry(format!(
            "unknown material condition type {kind}"
        )));
    };
    let scope = MaterialDecodeScope::new(None, conditions);
    ty.decode(config, &scope)
        .map(|inner| MaterialCondition::Mod {
            id: kind.into(),
            inner,
        })
        .map_err(DecodeError::Registry)
}

/// Decode a mod rule type named `kind`.
pub fn decode_mod_rule(
    kind: &str,
    config: &serde_json::Value,
    blocks: &BlockStateJsonCodec<'_>,
    conditions: &super::MaterialConditionRegistry,
) -> Result<MaterialRule, DecodeError> {
    let Some(ty) = mod_material_rule_type(kind) else {
        return Err(DecodeError::Registry(format!(
            "unknown material rule type {kind}"
        )));
    };
    let scope = MaterialDecodeScope::new(Some(blocks), Some(conditions));
    ty.decode(config, &scope)
        .map(|inner| MaterialRule::Mod {
            id: kind.into(),
            inner,
        })
        .map_err(DecodeError::Registry)
}

pub(super) struct EvalView<'a, S> {
    context: &'a mut Context<S>,
}
impl<'a, S> EvalView<'a, S> {
    pub(super) fn new(context: &'a mut Context<S>) -> Self {
        Self { context }
    }
}
impl<S: MaterialSurfaceQueries> ModMaterialEvalContext for EvalView<'_, S> {
    fn position(&self) -> BlockPos {
        self.context.position
    }
    fn density(&mut self) -> Result<f32, String> {
        self.density_at(self.context.position.x, self.context.position.z)
    }
    fn density_at(&mut self, x: i32, z: i32) -> Result<f32, String> {
        self.context
            .surface
            .preliminary_surface(BlockPos::new(x, 0, z))
            .map_err(|e| e.to_string())
    }
    fn biome(&mut self) -> Result<Option<Arc<str>>, String> {
        self.context.biome().map_err(|e| e.to_string())
    }
    fn noise(&mut self, name: &str, is_3d: bool) -> Result<f64, String> {
        let index = self
            .context
            .bind_noise(name, is_3d)
            .map_err(|e| e.to_string())?;
        Ok(self.context.noise(index))
    }
    fn surface_depth(&mut self) -> i32 {
        self.context.depth
    }
}

/// Evaluate a mod condition against the worker context.
pub(super) fn test_mod_condition<S: MaterialSurfaceQueries>(
    inner: &dyn ModMaterialCondition,
    context: &mut Context<S>,
) -> Result<bool, super::MaterialRuleError> {
    let mut view = EvalView::new(context);
    inner
        .test(&mut view)
        .map_err(|_| super::MaterialRuleError::Mod)
}

/// Evaluate a mod rule against the worker context.
pub(super) fn apply_mod_rule<S: MaterialSurfaceQueries>(
    inner: &dyn ModMaterialRule,
    context: &mut Context<S>,
) -> Result<Option<BlockStateId>, super::MaterialRuleError> {
    let mut view = EvalView::new(context);
    inner
        .apply(&mut view)
        .map_err(|_| super::MaterialRuleError::Mod)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DATA_VERSION;
    use crate::registry::BlockRegistry;
    use crate::worldgen::anchor::WorldGenerationContext;
    use crate::worldgen::density::DensityRegistry;
    use crate::worldgen::material_condition::{
        MaterialConditionRegistry, MaterialConditions, MaterialRuleLibrary, MaterialSurfaceQueries,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use sunrise_core::nbt::Tag;
    use sunrise_core::random::{LegacyRandom, RandomSource};

    struct Surface {
        depth: i32,
    }
    impl MaterialSurfaceQueries for Surface {
        fn preliminary_surface(
            &mut self,
            p: BlockPos,
        ) -> Result<f32, crate::worldgen::material_condition::MaterialRuleError> {
            Ok(p.x as f32)
        }
        fn biome(
            &mut self,
            _: BlockPos,
        ) -> Result<Option<Arc<str>>, crate::worldgen::material_condition::MaterialRuleError>
        {
            Ok(Some(Arc::from("minecraft:plains")))
        }
        fn bind_noise(
            &mut self,
            _: &str,
        ) -> Result<Arc<dyn sunrise_core::noise::Noise>, DecodeError> {
            Ok(Arc::new(HighNoise))
        }
        fn surface_depth(&mut self, _: i32, _: i32) -> i32 {
            self.depth
        }
        fn surface_secondary(&mut self, _: i32, _: i32) -> f64 {
            0.0
        }
    }
    #[derive(Debug)]
    struct HighNoise;
    impl sunrise_core::noise::Noise for HighNoise {
        fn range(&self) -> Result<[f32; 2], sunrise_core::noise::NanRange> {
            Ok([1.0, 1.0])
        }
        fn get2(&self, _: f64, _: f64) -> f32 {
            1.0
        }
        fn get3(&self, _: f64, _: f64, _: f64) -> f32 {
            1.0
        }
    }

    /// Slope is gentle when neighbouring preliminary-surface samples differ by
    /// at most `max_step`.
    #[derive(Debug)]
    struct Slope {
        max_step: f32,
    }
    impl ModMaterialCondition for Slope {
        fn test(&self, context: &mut dyn ModMaterialEvalContext) -> Result<bool, String> {
            let [x, _, z] = {
                let p = context.position();
                [p.x, p.y, p.z]
            };
            let here = context.density()?;
            let east = context.density_at(x + 1, z)?;
            Ok((east - here).abs() <= self.max_step)
        }
    }
    struct SlopeType;
    impl ModMaterialConditionType for SlopeType {
        fn decode(
            &self,
            config: &serde_json::Value,
            _: &dyn ModMaterialDecode,
        ) -> Result<Arc<dyn ModMaterialCondition>, String> {
            let max_step = config
                .get("max_step")
                .and_then(|v| v.as_f64())
                .unwrap_or(2.0) as f32;
            Ok(Arc::new(Slope { max_step }))
        }
    }

    /// Ash when the named noise is high and the slope condition holds;
    /// otherwise fall through.
    #[derive(Debug)]
    struct Ash {
        block: BlockStateId,
        noise: String,
        threshold: f64,
        slope: Arc<dyn ModMaterialCondition>,
    }
    impl ModMaterialRule for Ash {
        fn apply(
            &self,
            context: &mut dyn ModMaterialEvalContext,
        ) -> Result<Option<BlockStateId>, String> {
            if context.noise(&self.noise, false)? < self.threshold {
                return Ok(None);
            }
            if !self.slope.test(context)? {
                return Ok(None);
            }
            Ok(Some(self.block))
        }
    }
    struct AshType;
    impl ModMaterialRuleType for AshType {
        fn decode(
            &self,
            config: &serde_json::Value,
            context: &dyn ModMaterialDecode,
        ) -> Result<Arc<dyn ModMaterialRule>, String> {
            let block = context.decode_block_state(
                &config
                    .get("result_state")
                    .ok_or("missing result_state")?
                    .to_string(),
            )?;
            let noise = config
                .get("noise")
                .and_then(|v| v.as_str())
                .unwrap_or("minecraft:surface")
                .to_owned();
            let threshold = config
                .get("threshold")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let max_step = config
                .get("max_step")
                .and_then(|v| v.as_f64())
                .unwrap_or(2.0) as f32;
            Ok(Arc::new(Ash {
                block,
                noise,
                threshold,
                slope: Arc::new(Slope { max_step }),
            }))
        }
    }

    fn blocks() -> BlockStateJsonCodec<'static> {
        let registry = BlockRegistry::from_nbt(&Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            (
                "states",
                Tag::List(vec![
                    Tag::compound([("id", Tag::String("minecraft:stone".into()))]),
                    Tag::compound([("id", Tag::String("minecraft:dirt".into()))]),
                ]),
            ),
            (
                "defaults",
                Tag::compound([
                    ("minecraft:stone", Tag::Int(0)),
                    ("minecraft:dirt", Tag::Int(1)),
                ]),
            ),
        ]))
        .unwrap();
        BlockStateJsonCodec::new(Box::leak(Box::new(registry)), BTreeSet::new()).unwrap()
    }

    fn install() -> (ModMaterialConditionTypes, ModMaterialRuleTypes) {
        let mut conditions = ModMaterialConditionTypes::new();
        conditions.insert("example:slope_condition".into(), Arc::new(SlopeType));
        let mut rules = ModMaterialRuleTypes::new();
        rules.insert("example:ash_crust".into(), Arc::new(AshType));
        (conditions, rules)
    }

    #[test]
    fn slope_condition_and_ash_rule_decode_evaluate_and_fall_through() {
        let blocks = blocks();
        let (conditions, rules) = install();
        with_test_material_types(&conditions, &rules, || {
            let condition = MaterialConditionRegistry::default()
                .decode(r#"{"type":"example:slope_condition","max_step":2}"#)
                .unwrap();
            let unknown = MaterialConditionRegistry::default()
                .decode(r#"{"type":"example:missing_condition"}"#)
                .unwrap_err();
            assert!(
                unknown.to_string().contains("example:missing_condition"),
                "{unknown}"
            );

            let definitions = BTreeMap::from([(
                "example:surface".to_owned(),
                r#"{"type":"sequence","sequence":[{"type":"example:ash_crust","result_state":"minecraft:dirt","noise":"minecraft:surface","threshold":0.5},{"type":"block","result_state":"minecraft:stone"}]}"#
                    .to_owned(),
            )]);
            let mut library = MaterialRuleLibrary::from_json(
                &definitions,
                &MaterialConditionRegistry::default(),
                &blocks,
                DensityRegistry::from_json(&BTreeMap::new(), &BTreeMap::new()).unwrap(),
                0,
                false,
            )
            .unwrap();
            let missing_block = BTreeMap::from([(
                "example:bad".to_owned(),
                r#"{"type":"example:ash_crust","result_state":"example:ash"}"#.to_owned(),
            )]);
            let refused = MaterialRuleLibrary::from_json(
                &missing_block,
                &MaterialConditionRegistry::default(),
                &blocks,
                DensityRegistry::from_json(&BTreeMap::new(), &BTreeMap::new()).unwrap(),
                0,
                false,
            )
            .unwrap_err();
            assert!(
                refused.to_string().contains("unknown block")
                    || refused.to_string().contains("example:ash"),
                "{refused}"
            );

            let mut random = LegacyRandom::new(0);
            let mut worker = MaterialConditions::<LegacyRandom, _>::new(
                WorldGenerationContext::new(-64, 384, 63),
                random.fork_positional(),
                Surface { depth: 3 },
            );
            let condition_index = worker.add(condition).unwrap();
            worker.update_xz(0, 0, 0, 0);
            worker.update_y(0, 0, 0, 64);
            let first = worker.test(condition_index).unwrap();
            let second = worker.test(condition_index).unwrap();
            assert_eq!(first, second);
            // preliminary_surface is x, so x=0 vs x=1 differs by 1: gentle.
            assert!(first);
            worker.update_xz(0, 0, 0, 0);
            // Force a steep neighbour by using a type with max_step 0.
            let steep = MaterialConditionRegistry::default()
                .decode(r#"{"type":"example:slope_condition","max_step":0}"#)
                .unwrap();
            let steep_index = worker.add(steep).unwrap();
            worker.update_xz(0, 0, 0, 0);
            worker.update_y(0, 0, 0, 64);
            assert!(!worker.test(steep_index).unwrap());

            let rule = library.rule("example:surface").unwrap();
            let rule_index = worker.add_rule(rule).unwrap();
            worker.update_xz(0, 0, 0, 0);
            worker.update_y(0, 0, 0, 64);
            let placed = worker
                .try_apply(rule_index, BlockPos::new(0, 64, 0))
                .unwrap();
            assert_eq!(placed, Some(BlockStateId(1)));
            let again = worker
                .try_apply(rule_index, BlockPos::new(0, 64, 0))
                .unwrap();
            assert_eq!(placed, again);

            let fall = BTreeMap::from([(
                "example:surface".to_owned(),
                r#"{"type":"sequence","sequence":[{"type":"example:ash_crust","result_state":"minecraft:dirt","noise":"minecraft:surface","threshold":0.5,"max_step":0},{"type":"block","result_state":"minecraft:stone"}]}"#
                    .to_owned(),
            )]);
            let mut fall_library = MaterialRuleLibrary::from_json(
                &fall,
                &MaterialConditionRegistry::default(),
                &blocks,
                DensityRegistry::from_json(&BTreeMap::new(), &BTreeMap::new()).unwrap(),
                0,
                false,
            )
            .unwrap();
            let fall_index = worker
                .add_rule(fall_library.rule("example:surface").unwrap())
                .unwrap();
            worker.update_xz(0, 0, 0, 0);
            worker.update_y(0, 0, 0, 64);
            assert_eq!(
                worker
                    .try_apply(fall_index, BlockPos::new(0, 64, 0))
                    .unwrap(),
                Some(BlockStateId(0))
            );
        });
    }

    #[test]
    fn missing_mod_type_refuses_naming_the_type() {
        let err = MaterialConditionRegistry::default()
            .decode(r#"{"type":"gone:slope_condition"}"#)
            .unwrap_err();
        assert!(err.to_string().contains("gone:slope_condition"), "{err}");
        let blocks = blocks();
        let definitions = BTreeMap::from([(
            "gone:surface".to_owned(),
            r#"{"type":"gone:ash_crust","result_state":"minecraft:stone"}"#.to_owned(),
        )]);
        let err = MaterialRuleLibrary::from_json(
            &definitions,
            &MaterialConditionRegistry::default(),
            &blocks,
            DensityRegistry::from_json(&BTreeMap::new(), &BTreeMap::new()).unwrap(),
            0,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("gone:ash_crust"), "{err}");
    }
}
