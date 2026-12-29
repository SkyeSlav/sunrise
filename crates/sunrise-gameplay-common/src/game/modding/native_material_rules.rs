//! Native worker adapters for API-owned material condition and rule types: the
//! engine's `ModMaterialConditionType` and `ModMaterialRuleType` around a mod's
//! `MaterialConditionType` and `MaterialRuleType`.
use super::api_values::block_state::Index;
use super::native_worldgen::WorkerResources;
use mod_api::{
    BiomeKey, BlockKey, BlockMetadata, BlockState, MaterialCondition, MaterialConditionRef,
    MaterialConditionType, MaterialDecodeContext, MaterialEvalContext, MaterialRule,
    MaterialRuleError, MaterialRuleRef, MaterialRuleType,
};
use std::any::Any;
use std::sync::Arc;
use sunrise_core::nbt::Tag;
use sunrise_world::registry::BlockStateId;
use sunrise_world::worldgen::material_condition::MaterialCondition as EngineCondition;
use sunrise_world::worldgen::material_condition::MaterialRule as EngineRule;
use sunrise_world::worldgen::material_condition::mod_types::{
    ModMaterialCondition, ModMaterialConditionType, ModMaterialConditionTypes, ModMaterialDecode,
    ModMaterialError, ModMaterialEvalContext, ModMaterialRule, ModMaterialRuleType,
    ModMaterialRuleTypes,
};

fn boxed(error: impl std::error::Error + Send + Sync + 'static) -> ModMaterialError {
    Box::new(error)
}

fn material_error(cause: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> MaterialRuleError {
    MaterialRuleError::new(cause)
}

fn message_error(message: impl ToString) -> MaterialRuleError {
    MaterialRuleError::new(std::io::Error::other(message.to_string()))
}

struct Decoding<'a> {
    engine: &'a dyn ModMaterialDecode,
    worker: Option<&'a WorkerResources>,
}
impl Decoding<'_> {
    fn worker(&self) -> Result<&WorkerResources, MaterialRuleError> {
        self.worker
            .ok_or_else(|| message_error("material block lookup needs prepared worker resources"))
    }
}
impl MaterialDecodeContext for Decoding<'_> {
    fn metadata(&self) -> &dyn BlockMetadata {
        self.worker
            .map(|worker| worker.metadata as &dyn BlockMetadata)
            .unwrap_or(&EmptyMetadata)
    }
    fn state(&self, block: BlockKey) -> Result<BlockState, MaterialRuleError> {
        Ok(self.worker()?.state(block))
    }
    fn state_with(
        &self,
        block: BlockKey,
        properties: &[(&str, &str)],
    ) -> Result<BlockState, MaterialRuleError> {
        let worker = self.worker()?;
        let Some(registry) = self.engine.registry() else {
            return Err(message_error(
                "material block lookup needs prepared worker resources",
            ));
        };
        Ok(worker.state_with(registry, block, properties))
    }
    fn decode_block_state(&self, config: &Tag) -> Result<BlockState, MaterialRuleError> {
        let value = sunrise_core::json_nbt::tag_to_json(config).map_err(material_error)?;
        let id = self
            .engine
            .decode_block_state(&value.to_string())
            .map_err(material_error)?;
        self.worker()?
            .index
            .to_api(id)
            .map_err(|e| message_error(format!("invalid block state: {e:?}")))
    }
    fn condition(&self, config: &Tag) -> Result<MaterialConditionRef, MaterialRuleError> {
        let value = sunrise_core::json_nbt::tag_to_json(config).map_err(material_error)?;
        let condition = self
            .engine
            .condition(&value.to_string())
            .map_err(material_error)?;
        Ok(condition_ref(condition))
    }
    fn rule(&self, config: &Tag) -> Result<MaterialRuleRef, MaterialRuleError> {
        let value = sunrise_core::json_nbt::tag_to_json(config).map_err(material_error)?;
        let rule = self
            .engine
            .rule(&value.to_string())
            .map_err(material_error)?;
        Ok(rule_ref(rule))
    }
}

struct EmptyMetadata;
impl BlockMetadata for EmptyMetadata {
    fn name(&self, _: BlockKey) -> Result<&str, mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
    fn key(&self, _: &str) -> Option<BlockKey> {
        None
    }
    fn default_state(&self, _: BlockKey) -> Result<BlockState, mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
    fn state_definition(
        &self,
        _: BlockKey,
    ) -> Result<mod_api::StateProperties<'_>, mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
    fn property(&self, _: BlockState, _: &str) -> Result<Option<&str>, mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
    fn with(
        &self,
        _: BlockState,
        _: &str,
        _: &str,
    ) -> Result<BlockState, mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
    fn of(
        &self,
        _: BlockKey,
        _: &[mod_api::StateConstraint],
    ) -> Result<BlockState, mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
    fn visit_properties(
        &self,
        _: BlockState,
        _: &mut dyn FnMut(&str, &str),
    ) -> Result<(), mod_api::BlockStateError> {
        Err(mod_api::BlockStateError::Unavailable)
    }
}

fn worker_for(context: &dyn ModMaterialDecode) -> Option<&WorkerResources> {
    context
        .registry()
        .and_then(|registry| WorkerResources::get(registry).ok())
}

fn condition_ref(condition: EngineCondition) -> MaterialConditionRef {
    let condition = Arc::new(condition);
    let mod_condition = match condition.as_ref() {
        EngineCondition::Mod { inner, .. } => {
            let inner: &dyn Any = &**inner;
            inner
                .downcast_ref::<ModCondition>()
                .map(|c| c.inner.clone())
        }
        _ => None,
    };
    let payload: Arc<dyn Any + Send + Sync> = Arc::new(condition);
    mod_api::__private::material_condition_ref(payload, mod_condition)
}

fn rule_ref(rule: EngineRule) -> MaterialRuleRef {
    let rule = Arc::new(rule);
    let mod_rule = match rule.as_ref() {
        EngineRule::Mod { inner, .. } => {
            let inner: &dyn Any = &**inner;
            inner.downcast_ref::<ModRule>().map(|r| r.inner.clone())
        }
        EngineRule::Deferred(cell) => cell.filled().and_then(|filled| match filled {
            EngineRule::Mod { inner, .. } => {
                let inner: &dyn Any = &**inner;
                inner.downcast_ref::<ModRule>().map(|r| r.inner.clone())
            }
            _ => None,
        }),
        _ => None,
    };
    let payload: Arc<dyn Any + Send + Sync> = Arc::new(rule);
    mod_api::__private::material_rule_ref(payload, mod_rule)
}

struct ConditionType {
    inner: Arc<dyn MaterialConditionType>,
}
impl ModMaterialConditionType for ConditionType {
    fn decode(
        &self,
        config: &serde_json::Value,
        context: &dyn ModMaterialDecode,
    ) -> Result<Arc<dyn ModMaterialCondition>, ModMaterialError> {
        let tag = sunrise_core::json_nbt::json_to_tag(config).map_err(boxed)?;
        let worker = worker_for(context);
        let decoding = Decoding {
            engine: context,
            worker,
        };
        let inner = self.inner.decode(&decoding, &tag).map_err(boxed)?;
        Ok(Arc::new(ModCondition {
            inner,
            index: worker.map(|worker| worker.index.clone()),
        }))
    }
}

struct RuleType {
    inner: Arc<dyn MaterialRuleType>,
}
impl ModMaterialRuleType for RuleType {
    fn decode(
        &self,
        config: &serde_json::Value,
        context: &dyn ModMaterialDecode,
    ) -> Result<Arc<dyn ModMaterialRule>, ModMaterialError> {
        let tag = sunrise_core::json_nbt::json_to_tag(config).map_err(boxed)?;
        let worker = worker_for(context);
        let decoding = Decoding {
            engine: context,
            worker,
        };
        let inner = self.inner.decode(&decoding, &tag).map_err(boxed)?;
        Ok(Arc::new(ModRule {
            inner,
            index: worker.map(|worker| worker.index.clone()),
        }))
    }
}

struct ModCondition {
    inner: Arc<dyn MaterialCondition>,
    index: Option<Arc<Index>>,
}
impl std::fmt::Debug for ModCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModCondition")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}
impl ModMaterialCondition for ModCondition {
    fn test(&self, context: &mut dyn ModMaterialEvalContext) -> Result<bool, ModMaterialError> {
        let mut view = EvalView {
            inner: context,
            index: self.index.as_deref(),
        };
        self.inner.test(&mut view).map_err(boxed)
    }
}

struct ModRule {
    inner: Arc<dyn MaterialRule>,
    index: Option<Arc<Index>>,
}
impl std::fmt::Debug for ModRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModRule")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}
impl ModMaterialRule for ModRule {
    fn apply(
        &self,
        context: &mut dyn ModMaterialEvalContext,
    ) -> Result<Option<BlockStateId>, ModMaterialError> {
        let mut view = EvalView {
            inner: context,
            index: self.index.as_deref(),
        };
        let Some(state) = self.inner.apply(&mut view).map_err(boxed)? else {
            return Ok(None);
        };
        let Some(index) = &self.index else {
            return Err(boxed(std::io::Error::other(
                "mod material rule answered a block state without prepared worker resources",
            )));
        };
        index
            .to_engine(state)
            .map(Some)
            .map_err(|e| boxed(std::io::Error::other(format!("invalid block state: {e:?}"))))
    }
}

struct EvalView<'a> {
    inner: &'a mut dyn ModMaterialEvalContext,
    index: Option<&'a Index>,
}
impl MaterialEvalContext for EvalView<'_> {
    fn position(&self) -> [i32; 3] {
        let p = self.inner.position();
        [p.x, p.y, p.z]
    }
    fn density(&mut self) -> Result<f32, MaterialRuleError> {
        self.inner.density().map_err(material_error)
    }
    fn density_at(&mut self, x: i32, z: i32) -> Result<f32, MaterialRuleError> {
        self.inner.density_at(x, z).map_err(material_error)
    }
    fn biome(&mut self) -> Result<Option<BiomeKey>, MaterialRuleError> {
        match self.inner.biome().map_err(material_error)? {
            None => Ok(None),
            Some(name) => Ok(Some(BiomeKey::parse(&name).map_err(material_error)?)),
        }
    }
    fn noise(&mut self, name: &str, is_3d: bool) -> Result<f64, MaterialRuleError> {
        self.inner.noise(name, is_3d).map_err(material_error)
    }
    fn surface_depth(&mut self) -> i32 {
        self.inner.surface_depth()
    }
    fn test_condition(
        &mut self,
        condition: &MaterialConditionRef,
    ) -> Result<bool, MaterialRuleError> {
        let payload = mod_api::__private::material_condition_payload(condition);
        let condition = payload
            .downcast_ref::<Arc<EngineCondition>>()
            .ok_or_else(|| {
                message_error("nested material condition payload is not an engine condition")
            })?;
        self.inner.test_condition(condition).map_err(material_error)
    }
    fn apply_rule(
        &mut self,
        rule: &MaterialRuleRef,
    ) -> Result<Option<BlockState>, MaterialRuleError> {
        let payload = mod_api::__private::material_rule_payload(rule);
        let rule = payload
            .downcast_ref::<Arc<EngineRule>>()
            .ok_or_else(|| message_error("nested material rule payload is not an engine rule"))?;
        let Some(state) = self.inner.apply_rule(rule).map_err(material_error)? else {
            return Ok(None);
        };
        let Some(index) = self.index else {
            return Err(message_error(
                "nested material rule answered a block state without prepared worker resources",
            ));
        };
        index
            .to_api(state)
            .map(Some)
            .map_err(|e| message_error(format!("invalid block state: {e:?}")))
    }
}

/// Registered API condition declarations become engine adapters once.
pub fn installed_material_condition_types() -> ModMaterialConditionTypes {
    mod_api::__private::material_condition_type_declarations()
        .into_iter()
        .map(|(id, _mod_id, inner)| {
            let ty: Arc<dyn ModMaterialConditionType> = Arc::new(ConditionType { inner });
            (id, ty)
        })
        .collect()
}

/// Registered API rule declarations become engine adapters once.
pub fn installed_material_rule_types() -> ModMaterialRuleTypes {
    mod_api::__private::material_rule_type_declarations()
        .into_iter()
        .map(|(id, _mod_id, inner)| {
            let ty: Arc<dyn ModMaterialRuleType> = Arc::new(RuleType { inner });
            (id, ty)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_world::registry::BlockStateId;
    use sunrise_world::worldgen::material_condition::MaterialCondition as EngineCondition;
    use sunrise_world::worldgen::material_condition::MaterialRule as EngineRule;

    struct StubDecode;
    impl ModMaterialDecode for StubDecode {
        fn decode_block_state(&self, _: &str) -> Result<BlockStateId, ModMaterialError> {
            Err(boxed(std::io::Error::other("no blocks")))
        }
        fn condition(&self, _: &str) -> Result<EngineCondition, ModMaterialError> {
            Err(boxed(std::io::Error::other("no conditions")))
        }
        fn rule(&self, _: &str) -> Result<EngineRule, ModMaterialError> {
            Err(boxed(std::io::Error::other("no rules")))
        }
    }

    struct FailEval {
        biome_name: Option<&'static str>,
    }
    impl ModMaterialEvalContext for FailEval {
        fn position(&self) -> sunrise_core::position::BlockPos {
            sunrise_core::position::BlockPos::new(0, 0, 0)
        }
        fn density(&mut self) -> Result<f32, ModMaterialError> {
            Err(boxed(std::io::Error::other("density failed")))
        }
        fn density_at(&mut self, _: i32, _: i32) -> Result<f32, ModMaterialError> {
            Err(boxed(std::io::Error::other("density_at failed")))
        }
        fn biome(&mut self) -> Result<Option<Arc<str>>, ModMaterialError> {
            match self.biome_name {
                Some(name) => Ok(Some(Arc::from(name))),
                None => Err(boxed(std::io::Error::other("biome failed"))),
            }
        }
        fn noise(&mut self, _: &str, _: bool) -> Result<f64, ModMaterialError> {
            Err(boxed(std::io::Error::other("noise failed")))
        }
        fn surface_depth(&mut self) -> i32 {
            0
        }
        fn test_condition(&mut self, _: &Arc<EngineCondition>) -> Result<bool, ModMaterialError> {
            Err(boxed(std::io::Error::other("no nested condition")))
        }
        fn apply_rule(
            &mut self,
            _: &Arc<EngineRule>,
        ) -> Result<Option<BlockStateId>, ModMaterialError> {
            Err(boxed(std::io::Error::other("no nested rule")))
        }
    }

    #[derive(Debug)]
    struct StateOnDecode;
    impl MaterialConditionType for StateOnDecode {
        fn decode(
            &self,
            context: &dyn MaterialDecodeContext,
            _: &Tag,
        ) -> Result<Arc<dyn MaterialCondition>, MaterialRuleError> {
            let _ = context.state(mod_api::__private::parts_installation::block_key(0))?;
            let _ =
                context.state_with(mod_api::__private::parts_installation::block_key(0), &[])?;
            Err(MaterialRuleError::new(std::io::Error::other(
                "state should have refused",
            )))
        }
    }

    #[test]
    fn decode_state_without_worker_resources_returns_err() {
        let adapter = ConditionType {
            inner: Arc::new(StateOnDecode),
        };
        let err = adapter
            .decode(&serde_json::json!({"type": "example:state"}), &StubDecode)
            .unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains("worker resources") || text.contains("prepared worker"),
            "{text}"
        );
    }

    #[test]
    fn eval_reads_propagate_inner_errors() {
        let mut fail = FailEval { biome_name: None };
        let mut view = EvalView {
            inner: &mut fail,
            index: None,
        };
        assert!(
            view.density()
                .unwrap_err()
                .to_string()
                .contains("density failed")
        );
        assert!(
            view.density_at(1, 0)
                .unwrap_err()
                .to_string()
                .contains("density_at failed")
        );
        assert!(
            view.biome()
                .unwrap_err()
                .to_string()
                .contains("biome failed")
        );
        assert!(
            view.noise("minecraft:surface", false)
                .unwrap_err()
                .to_string()
                .contains("noise failed")
        );

        let mut bad_name = FailEval {
            biome_name: Some("NOT A BIOME"),
        };
        let mut view = EvalView {
            inner: &mut bad_name,
            index: None,
        };
        assert!(view.biome().is_err());
    }
}
