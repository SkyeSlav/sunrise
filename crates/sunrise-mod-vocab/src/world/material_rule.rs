//! Material conditions (`minecraft:worldgen/material_condition`) and material
//! rules (`minecraft:worldgen/material_rule`) that decide a surface block. A
//! trait mod registers a condition type with
//! [`Registrar::register_material_condition_type`](crate::Registrar::register_material_condition_type)
//! and a rule type with
//! [`Registrar::register_material_rule_type`](crate::Registrar::register_material_rule_type).
//! Noise settings that name `"type": "modid:slope_condition"` or
//! `"type": "modid:ash_crust"` then decode by the mod's code and run beside
//! vanilla's kinds.
//!
//! As with structure processors, there is no `Host` here. Types decode once at
//! load. Evaluation runs on the worldgen worker threads, potentially millions
//! of times per chunk: a condition or rule is a pure function of the context
//! it is given, keeps no mutable state, allocates nothing per position, and is
//! `Send + Sync` because neighbouring chunks generate at once. A cache across
//! positions keys by chunk.
use crate::{BiomeKey, BlockKey, BlockMetadata, BlockState};
use std::any::Any;
use std::sync::Arc;
use sunrise_core::nbt::Tag;

/// A material condition or rule decode or evaluation failed. The game reports
/// the error with the registering type and refuses the noise settings, naming
/// the type, rather than substituting a vanilla kind.
// no wire: retains the native source chain for this in-process callback.
#[derive(Debug)]
// exhaustive: its field is private, so mods cannot build or destructure it
pub struct MaterialRuleError {
    source: Box<dyn std::error::Error + Send + Sync>,
}
impl MaterialRuleError {
    /// Preserve the original error for [`std::error::Error::source`].
    /// A boxed cause is stored as-is so its source chain stays intact.
    /// For a standalone message, use `std::io::Error::other(message)`.
    pub fn new(cause: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self {
            source: cause.into(),
        }
    }
}
impl std::fmt::Display for MaterialRuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}
impl std::error::Error for MaterialRuleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// A mod's material condition type: the codec of a surface condition. The game
/// keeps one instance per registered type. It must be deterministic and
/// stateless.
pub trait MaterialConditionType: Send + Sync + 'static {
    /// Decode one condition. `config` is the condition entry converted from
    /// the data pack's JSON to NBT, with `type` included. Bind block IDs,
    /// noise names and nested conditions here.
    ///
    /// Returning `Err` fails the noise settings' decode, naming the type.
    fn decode(
        &self,
        context: &dyn MaterialDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn MaterialCondition>, MaterialRuleError>;
}

/// A mod's material rule type: the codec of a surface rule. The game keeps
/// one instance per registered type. It must be deterministic and stateless.
pub trait MaterialRuleType: Send + Sync + 'static {
    /// Decode one rule. `config` is the rule entry converted from the data
    /// pack's JSON to NBT, with `type` included. Bind block IDs, noise names
    /// and nested rules here. A config naming a block no loaded pack declared
    /// refuses here, through [`MaterialDecodeContext::decode_block_state`].
    ///
    /// Returning `Err` fails the noise settings' decode, naming the type.
    fn decode(
        &self,
        context: &dyn MaterialDecodeContext,
        config: &Tag,
    ) -> Result<Arc<dyn MaterialRule>, MaterialRuleError>;
}

/// What [`MaterialConditionType::decode`] and [`MaterialRuleType::decode`] see
/// while noise settings load.
///
/// Block lookup uses the completed block registry of the load, which holds
/// every block a loaded mod declared. An id no such block has is refused. The
/// decode context does not keep a separate "declared by this mod" list: an
/// undeclared id is unknown to the registry and refuses the same way.
///
/// A condition type's decode context has nested [`Self::condition`] against
/// the condition definitions being loaded, including forward references, and
/// [`Self::rule`] for rule kinds that need neither block lookup nor the rule
/// library (`minecraft:bandlands`, `minecraft:sequence`, `minecraft:condition`,
/// and mod rules whose own decode needs no blocks). Kinds that need a missing
/// lookup refuse, naming what is unavailable. A rule type's decode context
/// keeps full nested decode, including named rule definitions and
/// `minecraft:ore_vein`.
pub trait MaterialDecodeContext {
    /// Immutable, load-owned block metadata.
    fn metadata(&self) -> &dyn BlockMetadata;
    /// The block's default state; resolve once at decode rather than per
    /// position.
    ///
    /// Returning `Err` fails the decode, naming the type. A condition type's
    /// decode has no worker resources, so this lookup refuses there.
    fn state(&self, block: BlockKey) -> Result<BlockState, MaterialRuleError>;
    /// A block state with partial properties; missing properties keep defaults.
    ///
    /// Returning `Err` fails the decode, naming the type. Missing worker
    /// resources or a missing block registry refuse; this does not fall back
    /// to [`Self::state`].
    fn state_with(
        &self,
        block: BlockKey,
        properties: &[(&str, &str)],
    ) -> Result<BlockState, MaterialRuleError>;
    /// Decode a vanilla block state (`"minecraft:stone"` or
    /// `{"id": "...", "properties": {...}}`), binding its block ID at load.
    /// Returns `Err` for a missing or unknown block ID.
    fn decode_block_state(&self, config: &Tag) -> Result<BlockState, MaterialRuleError>;
    /// Decode a nested material condition of any type, vanilla's or a mod's.
    /// Named condition references resolve against the definitions being loaded,
    /// including forward references. A cycle through a mod condition refuses.
    fn condition(&self, config: &Tag) -> Result<MaterialConditionRef, MaterialRuleError>;
    /// Decode a nested material rule. A rule type's context accepts every
    /// vanilla kind, a named rule definition, and mod rules. A condition
    /// type's context accepts kinds that need neither block lookup nor the
    /// rule library, and refuses the rest, naming what is unavailable.
    fn rule(&self, config: &Tag) -> Result<MaterialRuleRef, MaterialRuleError>;
}

/// Surface inputs the engine's own kinds read, handed to a mod condition or
/// rule at one position.
///
/// Evaluation is allocation-light, thread-safe, and a pure function of this
/// context: the same position and world state give the same answer. Do not
/// allocate, lock, or write world state here. A cache across positions keys
/// by chunk.
pub trait MaterialEvalContext {
    /// The surface position being decided, as `[x, y, z]`.
    fn position(&self) -> [i32; 3];
    /// The column's preliminary surface density (`WORLD_SURFACE_WG` estimate
    /// vanilla's `above_preliminary_surface` reads).
    ///
    /// Returning `Err` fails this evaluation, naming the type.
    fn density(&mut self) -> Result<f32, MaterialRuleError>;
    /// Preliminary surface density of column `(x, z)`, for a slope read.
    ///
    /// Returning `Err` fails this evaluation, naming the type.
    fn density_at(&mut self, x: i32, z: i32) -> Result<f32, MaterialRuleError>;
    /// The biome at the current position. `Ok(None)` only where the biome is
    /// genuinely absent.
    ///
    /// Returning `Err` fails this evaluation, naming the type.
    fn biome(&mut self) -> Result<Option<BiomeKey>, MaterialRuleError>;
    /// Sample noise `name` at the current position. `is_3d` matches vanilla's
    /// `noise_threshold`.
    ///
    /// Returning `Err` fails this evaluation, naming the type.
    fn noise(&mut self, name: &str, is_3d: bool) -> Result<f64, MaterialRuleError>;
    /// Vanilla's `surface_depth` of the current column.
    fn surface_depth(&mut self) -> i32;
    /// Evaluate a decoded nested condition at the current position. The
    /// nested form compiles on first use against this worker and reuses that
    /// compiled form later, including vertical-gradient randomness from the
    /// worker's root positional random. Returning `Err` fails this evaluation.
    fn test_condition(
        &mut self,
        condition: &MaterialConditionRef,
    ) -> Result<bool, MaterialRuleError>;
    /// Evaluate a decoded nested rule at the current position. `None` falls
    /// through. Nested `minecraft:ore_vein` binds its densities on first use
    /// through the same surface queries a top-level vein uses. Returning `Err`
    /// fails this evaluation.
    fn apply_rule(
        &mut self,
        rule: &MaterialRuleRef,
    ) -> Result<Option<BlockState>, MaterialRuleError>;
}

/// A decoded material condition of any type, vanilla's or a mod's: a handle
/// the game resolves with no lookup per position. Clone freely; clones share
/// one condition.
#[derive(Clone)]
#[non_exhaustive]
// no wire: a handle to a condition the game holds on the worldgen workers.
pub struct MaterialConditionRef {
    engine: Arc<dyn Any + Send + Sync>,
    mod_condition: Option<Arc<dyn MaterialCondition>>,
}
impl std::fmt::Debug for MaterialConditionRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialConditionRef")
            .field("mod_condition", &self.mod_condition)
            .finish_non_exhaustive()
    }
}
impl MaterialConditionRef {
    /// The condition as a mod's condition of type `T`, when it is one.
    /// Vanilla's conditions and other mod types give `None`.
    pub fn downcast_ref<T: MaterialCondition>(&self) -> Option<&T> {
        let condition: &dyn Any = self.mod_condition.as_deref()?;
        condition.downcast_ref()
    }
}

/// Construct the handle the game answers nested condition decodes with.
// hidden: only the game's adapter builds a condition handle; mods receive one from decode.
#[doc(hidden)]
pub fn material_condition_ref(
    engine: Arc<dyn Any + Send + Sync>,
    mod_condition: Option<Arc<dyn MaterialCondition>>,
) -> MaterialConditionRef {
    MaterialConditionRef {
        engine,
        mod_condition,
    }
}

/// The game's own condition behind a handle.
// hidden: only the game's adapter reads its condition back from a handle.
#[doc(hidden)]
pub fn material_condition_payload(condition: &MaterialConditionRef) -> &Arc<dyn Any + Send + Sync> {
    &condition.engine
}

/// A decoded material rule of any type, vanilla's or a mod's: a handle the
/// game resolves with no lookup per position. Clone freely; clones share one
/// rule.
#[derive(Clone)]
#[non_exhaustive]
// no wire: a handle to a rule the game holds on the worldgen workers.
pub struct MaterialRuleRef {
    engine: Arc<dyn Any + Send + Sync>,
    mod_rule: Option<Arc<dyn MaterialRule>>,
}
impl std::fmt::Debug for MaterialRuleRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialRuleRef")
            .field("mod_rule", &self.mod_rule)
            .finish_non_exhaustive()
    }
}
impl MaterialRuleRef {
    /// The rule as a mod's rule of type `T`, when it is one. Vanilla's rules
    /// and other mod types give `None`.
    pub fn downcast_ref<T: MaterialRule>(&self) -> Option<&T> {
        let rule: &dyn Any = self.mod_rule.as_deref()?;
        rule.downcast_ref()
    }
}

/// Construct the handle the game answers nested rule decodes with.
// hidden: only the game's adapter builds a rule handle; mods receive one from decode.
#[doc(hidden)]
pub fn material_rule_ref(
    engine: Arc<dyn Any + Send + Sync>,
    mod_rule: Option<Arc<dyn MaterialRule>>,
) -> MaterialRuleRef {
    MaterialRuleRef { engine, mod_rule }
}

/// The game's own rule behind a handle.
// hidden: only the game's adapter reads its rule back from a handle.
#[doc(hidden)]
pub fn material_rule_payload(rule: &MaterialRuleRef) -> &Arc<dyn Any + Send + Sync> {
    &rule.engine
}

/// A decoded material condition of a mod's type. Runs on worldgen worker
/// threads, so it must be immutable, allocation-light, and a pure function of
/// the context.
pub trait MaterialCondition: Any + Send + Sync + std::fmt::Debug {
    /// Answer whether the condition holds at the context's position.
    ///
    /// The same context twice gives the same answer. Returning `Err` fails
    /// this evaluation, naming the type.
    fn test(&self, context: &mut dyn MaterialEvalContext) -> Result<bool, MaterialRuleError>;
}

/// A decoded material rule of a mod's type. Runs on worldgen worker threads,
/// so it must be immutable, allocation-light, and a pure function of the
/// context.
pub trait MaterialRule: Any + Send + Sync + std::fmt::Debug {
    /// Answer a block state for the context's position, or `None` to fall
    /// through to the next rule in the sequence, as vanilla sequence rules
    /// compose.
    ///
    /// The same context twice gives the same answer. Returning `Err` fails
    /// this evaluation, naming the type.
    fn apply(
        &self,
        context: &mut dyn MaterialEvalContext,
    ) -> Result<Option<BlockState>, MaterialRuleError>;
}

/// A registered API behaviour; the game builds its engine adapter at startup.
pub(crate) struct MaterialConditionTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) mod_id: &'static str,
    pub(crate) ty: Arc<dyn MaterialConditionType>,
}

/// A registered API behaviour; the game builds its engine adapter at startup.
pub(crate) struct MaterialRuleTypeInfo {
    pub(crate) id: Box<str>,
    pub(crate) mod_id: &'static str,
    pub(crate) ty: Arc<dyn MaterialRuleType>,
}

/// Registered material condition types, for the hidden game integration
/// boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn material_condition_type_declarations()
-> Vec<(String, &'static str, Arc<dyn MaterialConditionType>)> {
    crate::parts::installed_material_condition_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.mod_id, info.ty.clone()))
        .collect()
}

/// Registered material rule types, for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered behaviours; mods declare them through the registrar.
#[doc(hidden)]
pub fn material_rule_type_declarations() -> Vec<(String, &'static str, Arc<dyn MaterialRuleType>)> {
    crate::parts::installed_material_rule_type_list()
        .iter()
        .map(|info| (info.id.to_string(), info.mod_id, info.ty.clone()))
        .collect()
}
