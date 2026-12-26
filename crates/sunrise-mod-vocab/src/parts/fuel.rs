use super::*;

/// An item a mod declared as furnace fuel, as cooking paths read it after load.
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: only registration builds it; the game reads it
#[derive(sunrise_mod_api_macros::Wire)]
pub struct FuelDeclaration {
    /// The declaring mod's id.
    pub mod_id: String,
    /// The item's namespaced id (`mymod:peat`).
    pub item: String,
    /// How many ticks one item burns in a furnace, smoker or blast furnace.
    pub burn_ticks: i32,
}

/// The furnace fuels mods declared.
pub fn fuel_declarations() -> &'static [FuelDeclaration] {
    installed().map_or(&[], |installed| &installed.fuels)
}

/// Declared burn time in ticks for `item`, or `None` when no mod declared it.
///
/// Cooking paths call this only after the stack and the item prototype have no
/// `minecraft:cooking_fuel` component, so a data-pack or stack component wins.
pub fn declared_fuel_burn_ticks(item: &str) -> Option<i32> {
    fuel_declarations()
        .iter()
        .find(|declared| declared.item == item)
        .map(|declared| declared.burn_ticks)
}

/// Why a mod's furnace fuel declaration was refused
/// ([`Registrar::declare_fuel`](FuelsRegistrar::declare_fuel)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum FuelRegistrationError {
    /// Startup registration is closed.
    Frozen,
    /// The item id is malformed or empty.
    InvalidId,
    /// Another declaration already covers the item.
    Duplicate,
    /// Vanilla `minecraft:` item ids keep vanilla fuel.
    VanillaItem,
    /// `burn_ticks` is zero or negative.
    NonPositive,
}

/// Registration of furnace fuels ([`Registrar::declare_fuel`](FuelsRegistrar::declare_fuel)).
pub trait FuelsRegistrar {
    /// Declare `item` as furnace fuel that burns for `burn_ticks` ticks
    /// (NeoForge's furnace fuel registration). A bare `item` uses this mod's
    /// namespace (`peat` of `mymod` is `mymod:peat`), while an explicit valid
    /// `namespace:path` keeps its namespace. The same `&str` shape as
    /// [`ItemsRegistrar::item_key`](crate::ItemsRegistrar::item_key) is used
    /// because item keys resolve after registration.
    ///
    /// Call this from [`Hooks::register`](crate::Hooks::register). A call after
    /// startup registration closes refuses with [`FuelRegistrationError::Frozen`].
    ///
    /// Precedence when a cooking path reads fuel:
    /// 1. An explicit `minecraft:cooking_fuel` component on the stack, including
    ///    a removal, wins.
    /// 2. The item prototype's `minecraft:cooking_fuel` (vanilla or a data pack)
    ///    wins over a declaration.
    /// 3. A declaration applies when neither of those is present.
    /// 4. Otherwise the item is not fuel.
    ///
    /// Declared fuel uses speed multiplier `1.0`. Furnace, smoker and blast
    /// furnace ignition, the furnace menu fuel slot, and machine-container fuel
    /// checks all read the stack cooking-fuel lookup, which consults this table.
    /// [`ItemsHost::item_burn_time`](crate::ItemsHost::item_burn_time)
    /// returns the prototype component when present, otherwise the declared
    /// ticks.
    ///
    /// Both sides load the same mods at startup, so both see the same
    /// declarations. There is no separate fuel sync packet.
    ///
    /// Campfires have no fuel slot and do not read cooking fuel; lighting a
    /// campfire is unchanged. Recipe-book `AnyFuel` ghosts and furnace
    /// minecarts still use the prototype component, or coal and charcoal for
    /// the cart, and do not read a declaration.
    ///
    /// A malformed id, a duplicate of this mod's or another's declaration, a
    /// `minecraft:` item id, a non-positive `burn_ticks`, or a call after
    /// registration closes refuses, naming the mod.
    fn declare_fuel(
        &mut self,
        item: &str,
        burn_ticks: i32,
    ) -> Result<(), crate::FuelRegistrationError>;
}
