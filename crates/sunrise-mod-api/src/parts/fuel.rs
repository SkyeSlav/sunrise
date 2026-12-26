//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

impl FuelsRegistrar for PartRegistrar {
    fn declare_fuel(
        &mut self,
        item: &str,
        burn_ticks: i32,
    ) -> Result<(), crate::FuelRegistrationError> {
        if !crate::registration_open() {
            self.refused.push(format!(
                "mod {} declares furnace fuel after registration froze",
                self.mod_id
            ));
            return Err(crate::FuelRegistrationError::Frozen);
        }
        let id = match self.declaration_id(item) {
            Ok(id) => id,
            Err(reason) => {
                self.refused.push(reason);
                return Err(crate::FuelRegistrationError::InvalidId);
            }
        };
        let result = (|| {
            if id.starts_with("minecraft:") || self.has_builtin_entry("minecraft:item", &id) {
                return Err(crate::FuelRegistrationError::VanillaItem);
            }
            if self.fuels.iter().any(|declared| declared.item == id) {
                return Err(crate::FuelRegistrationError::Duplicate);
            }
            if burn_ticks <= 0 {
                return Err(crate::FuelRegistrationError::NonPositive);
            }
            self.fuels.push(FuelDeclaration {
                mod_id: self.mod_id.to_owned(),
                item: id,
                burn_ticks,
            });
            Ok(())
        })();
        if let Err(error) = &result {
            self.refused
                .push(format!("mod {} fuel {item:?}: {error:?}", self.mod_id));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FuelRegistrationError;
    use crate::__private::RegistrationGuard;
    use crate::prelude::ItemsHost;

    fn registrar() -> (RegistrationGuard, PartRegistrar) {
        let guard = RegistrationGuard::open();
        (guard, PartRegistrar::new("mymod"))
    }

    /// Declarations qualify a bare path, keep a foreign namespace, and refuse
    /// duplicates, vanilla ids, malformed ids and non-positive ticks, naming the mod.
    #[test]
    fn fuel_declarations_validate() {
        let data = mod_vocab::__private::RegistrationData::new(
            [(
                "minecraft:item".into(),
                vec!["minecraft:coal".into(), "minecraft:stick".into()],
            )]
            .into(),
            Default::default(),
            crate::InstanceDirectory::from_path(std::path::Path::new("unused")).unwrap(),
            crate::RuntimeEnvironment::new(
                crate::Dist::Client,
                "26.3".into(),
                "test".into(),
                false,
            ),
        );
        crate::load_state::with_test_registration_data(data, || {
            let (_guard, mut registrar) = registrar();
            registrar.declare_fuel("peat", 1600).unwrap();
            registrar.declare_fuel("other:twig", 100).unwrap();
            assert_eq!(
                registrar.declare_fuel("peat", 200),
                Err(FuelRegistrationError::Duplicate)
            );
            assert_eq!(
                registrar.declare_fuel("minecraft:coal", 1600),
                Err(FuelRegistrationError::VanillaItem)
            );
            assert_eq!(
                registrar.declare_fuel("Not An Id", 100),
                Err(FuelRegistrationError::InvalidId)
            );
            assert_eq!(
                registrar.declare_fuel("dust", 0),
                Err(FuelRegistrationError::NonPositive)
            );
            assert_eq!(
                registrar.declare_fuel("dust", -20),
                Err(FuelRegistrationError::NonPositive)
            );
            assert_eq!(registrar.fuels.len(), 2);
            assert_eq!(
                (
                    registrar.fuels[0].mod_id.as_str(),
                    registrar.fuels[0].item.as_str(),
                    registrar.fuels[0].burn_ticks
                ),
                ("mymod", "mymod:peat", 1600)
            );
            assert_eq!(registrar.fuels[1].item, "other:twig");
            assert!(
                registrar
                    .refused
                    .iter()
                    .all(|refusal| refusal.contains("mod mymod"))
            );
        });
    }

    /// A declaration after startup registration closes refuses.
    #[test]
    fn fuel_declaration_after_registration_closes_refuses() {
        let mut registrar = PartRegistrar::new("mymod");
        assert_eq!(
            registrar.declare_fuel("peat", 1600),
            Err(FuelRegistrationError::Frozen)
        );
        assert!(registrar.fuels.is_empty());
    }

    /// After install, the fake host reads declared burn time through `item_burn_time`.
    #[test]
    fn fake_host_reads_declared_fuel() {
        struct FuelMod;
        #[mod_api::__subscriptions]
        impl Hooks for FuelMod {
            fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
                r.declare_fuel("peat", 1600).unwrap();
            }
        }
        crate::parts::tests::install_parts_fixture(&[ModEntry::new("mymod", Box::new(FuelMod))])
            .unwrap();
        let mut host = crate::testing::FakeHost::new();
        let peat = crate::Identifier::parse("mymod:peat").unwrap();
        host.registries.resolve_items([peat.clone()]).unwrap();
        let key = host.item_key(&peat).unwrap();
        assert_eq!(host.item_burn_time(key), Some(1600));
        host.registries.item_component(
            "mymod:peat",
            "minecraft:cooking_fuel",
            Tag::compound([
                ("burn_time", Tag::Int(50)),
                ("speed_multiplier", Tag::Float(1.0f32.to_bits())),
            ]),
        );
        assert_eq!(host.item_burn_time(key), Some(50));
    }
}
