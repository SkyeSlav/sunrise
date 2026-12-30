//! `current_contextual_bar()` reads the HUD's contextual-bar choice. Bundles need "hooks": @API:current_contextual_bar@.

/// Which bar sits above the hotbar (`Hud.ContextualInfo`): the jump bar, the locator bar, the experience bar, or none; the read is the HUD's own choice, the same value the `minecraft:contextual_info_bar` layer body branches on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum ContextualBar {
    /// No contextual bar: no waypoints, no jumpable mount, and no experience bar to show (creative or spectator), or no client world.
    #[default]
    Empty,
    /// The experience bar and level number.
    Experience,
    /// The locator bar (tracked waypoints).
    Locator,
    /// The jump bar of the mount the player controls.
    JumpableVehicle,
}
