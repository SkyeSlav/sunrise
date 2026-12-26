//! Exports of `crate::parts` items defined in `parts/fuel.rs`.
pub use parts::FuelRegistrationError;
mod __private {
    pub use crate::parts::{FuelDeclaration, declared_fuel_burn_ticks, fuel_declarations};
}
