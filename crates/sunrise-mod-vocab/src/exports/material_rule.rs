pub use world::material_rule::{
    MaterialCondition, MaterialConditionRef, MaterialConditionType, MaterialDecodeContext,
    MaterialEvalContext, MaterialRule, MaterialRuleError, MaterialRuleRef, MaterialRuleType,
};
mod __private {
    /// The registered material condition and rule types, and the handles the
    /// game's adapter builds and reads back.
    pub use crate::world::material_rule::{
        material_condition_payload, material_condition_ref, material_condition_type_declarations,
        material_rule_payload, material_rule_ref, material_rule_type_declarations,
    };
}
