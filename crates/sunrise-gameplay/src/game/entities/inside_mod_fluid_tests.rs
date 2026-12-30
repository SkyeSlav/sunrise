//! A mod fluid's `fluid_entity_inside` part reaches experience orbs, falling blocks, boats and minecarts through their real ticks, and a callback's `lava_hurt` runs `Entity.lavaHurt` on them.
use super::{CAULDRON, burns, entity_walk, in_level, kill_all, summon, tick_boats, tick_carts};
use super::{ServerGame, ServerTurn, run_fresh_cases};

/// Each callback the part's flush ran: the entity's type and what `lava_hurt` answered.
static LAVA_HURTS: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());

/// A part on a mod's fluid whose callback runs `Entity.lavaHurt` on the entity.
struct Oil;

#[mod_api::sunrise_part]
impl mod_api::FluidPart for Oil {
    fn fluid_entity_inside(
        &self,
        _: mod_api::LevelRandomSide<'_>,
        event: &mut mod_api::FluidEntityInsideEvent<'_>,
    ) {
        event.run_after(mod_api::InsideEffect::LavaIgnite, |view| {
            let landed = view.lava_hurt();
            assert_eq!(view.fire_ticks(), 0, "lava_hurt must not ignite");
            LAVA_HURTS
                .lock()
                .unwrap()
                .push((view.kind().to_owned(), landed));
        });
    }
}

#[mod_api::__subscriptions]
impl mod_api::Hooks for Oil {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        r.declare_world_fluid("oil", mod_api::WorldFluid::default());
        r.fluid_part("oily:oil", Oil);
    }
}

#[test]
#[ignore = "daily"]
fn a_mod_fluids_part_reaches_orbs_falling_blocks_boats_and_minecarts() {
    let name = std::thread::current();
    if run_fresh_cases(
        name.name().unwrap(),
        "SUNRISE_INSIDE_MOD_FLUID_CASE",
        &["sweep"],
    ) {
        return;
    }
    mod_platform::__private::test_platform::install();
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("oily", Box::new(Oil))].into();
    mod_platform::__private::install(mods.clone());
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    let root = sunrise_gameplay_common::game::mods::content_root(
        &crate::prepared_test_root::prepared_root(&[
            sunrise_core::prepared_test_support::SERVER_INPUTS,
            sunrise_core::prepared_test_support::WORLDGEN_INPUTS,
        ]),
        &Default::default(),
    )
    .unwrap();
    super::with_cauldron_in(root.prepared().into(), |game| {
        game.with_turn(|game, lp| {
            let oil = game.pack.assets.registry.default_state("oily:oil").unwrap();
            let [x, y, z] = CAULDRON;
            lp.common.lv.world.set(x, y, z, oil).unwrap();
            type Tick = fn(&mut ServerGame<'_>, &mut ServerTurn);
            let sand = r#"{BlockState:{Name:"minecraft:sand"},Time:1,NoGravity:1b}"#;
            // `FallingBlockEntity.hurtServer` always answers false, so its `lavaHurt` plays no burn sound.
            for (kind, nbt, tick, landed) in [
                (
                    "minecraft:experience_orb",
                    "{NoGravity:1b,Value:1s}",
                    entity_walk as Tick,
                    true,
                ),
                ("minecraft:falling_block", sand, entity_walk, false),
                ("minecraft:oak_boat", "{NoGravity:1b}", tick_boats, true),
                ("minecraft:minecart", "{NoGravity:1b}", tick_carts, true),
            ] {
                LAVA_HURTS.lock().unwrap().clear();
                summon(game, lp, kind, 64.25, nbt);
                let sounds = burns(game, lp, |game, lp| in_level(game, lp, tick));
                let hurts = std::mem::take(&mut *LAVA_HURTS.lock().unwrap());
                assert!(!hurts.is_empty(), "{kind} never reached the fluid's part");
                assert!(
                    hurts.iter().all(|hurt| *hurt == (kind.into(), landed)),
                    "{hurts:?}"
                );
                assert_eq!(sounds, if landed { hurts.len() } else { 0 }, "{kind}");
                kill_all(game, lp, kind);
            }
        });
    });
}
