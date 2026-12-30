use crate::game::native_entity_refs::tests::{
    prepare_entity_ticking_neighborhood, ruby_types_root_from, run_with_game_stack, with_game_at,
};
use std::sync::Arc;
use sunrise_core::{
    VANILLA_VERSION,
    nbt::parse_snbt,
    position::ChunkPos,
    prepared_profile::Manifest,
    prepared_test_support::{SERVER_INPUTS, WORLDGEN_INPUTS, require_inputs},
};
use sunrise_gameplay_common::game::test_fixtures::run_fresh_cases_at_prepared_root;
use sunrise_sim::{
    entity_nbt::{mob_from_nbt, mob_to_nbt},
    mobs::{
        finalize::{Attr, attribute_map, base_value},
        spawner::{Spawner, SpawnerExt},
        trial_spawner::{TrialSpawner, TrialSpawnerExt, TrialState},
    },
};

const CASE: &str = "SUNRISE_TEST_CUBE_TEMPLATE_REGRESSIONS";

#[test]
#[ignore = "daily"]
fn cube_templates_keep_spawn_clearance_and_saved_state() {
    const NAME: &str = "game::server_side::native_entities::cube_template_regression_tests::cube_templates_keep_spawn_clearance_and_saved_state";
    let needs = &[SERVER_INPUTS, WORLDGEN_INPUTS, &["gameplay-facts.json"]];
    let base = if let Some(root) = std::env::var_os("SUNRISE_TEST_SERVER_PROFILE") {
        let root = require_inputs(root.into(), needs);
        let manifest = Manifest::read(&root).expect("prepared server resource manifest");
        let problems = manifest.version_problems(&root, VANILLA_VERSION);
        assert!(problems.is_empty(), "{}", problems.join("; "));
        root
    } else {
        crate::prepared_test_root::prepared_root(needs)
    }
    .canonicalize()
    .unwrap();
    let root_env = [("SUNRISE_TEST_SERVER_PROFILE", base.to_str().unwrap())];
    if run_fresh_cases_at_prepared_root(NAME, CASE, &["cube"], 1, &root_env, &base) {
        return;
    }

    run_with_game_stack(move || {
        let scratch = tempfile::tempdir().unwrap();
        let root = ruby_types_root_from(
            &base,
            scratch.path(),
            &[
                ("slime", r#"{"template":"minecraft:slime"}"#),
                ("magmacube", r#"{"template":"minecraft:magma_cube"}"#),
            ],
        );
        with_game_at(root, |game| {
            game.with_turn(|game, lp| {
                check_spawner_clearance(game, lp);
                check_saved_cubes(game);
            });
        });
    });
}

fn check_spawner_clearance(
    game: &mut crate::game::ServerGame<'_>,
    lp: &mut crate::game::server_side::ServerTurn,
) {
    prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
    game.server.serving = Some(crate::game::server_side::integrated::Serving::fixture(0));
    crate::game::native_guest_turn_tests::place_host(game, lp);
    let registry = game.pack.assets.registry;
    let water = registry.default_state("minecraft:water").unwrap();

    for (index, (trial, id, size)) in [false, true]
        .into_iter()
        .flat_map(|trial| ["minecraft:slime", "ruby:slime"].map(|id| (trial, id)))
        .flat_map(|(trial, id)| [1, 3].map(|size| (trial, id, size)))
        .enumerate()
    {
        let x = 4 + 4 * index as i32;
        let center = f64::from(x) + 0.5;
        let key = (x, 64, 5);

        // The neighboring water is outside a size-one cube and inside a size-three cube.
        lp.common.lv.world.set(x + 1, 64, 8, water).unwrap();
        let spawn_data = format!(
            r#"{{entity:{{id:"{id}",Size:{},Pos:[{center}d,64.0d,8.5d]}}}}"#,
            size - 1
        );
        let before = lp.common.lv.bodies.mobs.iter().count();
        if trial {
            let fields = format!(
                "{{spawn_data:{spawn_data},normal_config:{{}},registered_players:[[I;0,0,0,99]]}}"
            );
            let tag = parse_snbt(&fields).unwrap().0;
            let mut spawner = TrialSpawner::load(&tag, None);
            game.server_tick_trial_spawner(lp, key, &mut spawner, TrialState::Active, false)
                .unwrap();
        } else {
            let fields = format!(
                "{{SpawnData:{spawn_data},Delay:0s,SpawnCount:1s,RequiredPlayerRange:64s}}"
            );
            let tag = parse_snbt(&fields).unwrap().0;
            let mut spawner = Spawner::load(&tag);
            game.server_tick_spawner(lp, key, &mut spawner).unwrap();
        }
        let after = lp.common.lv.bodies.mobs.iter().count();
        assert_eq!(
            after - before,
            usize::from(size == 1),
            "trial={trial} {id} size {size}"
        );
        println!("ROOM {trial} {id} {size} {}", after - before);
    }
}

fn check_saved_cubes(game: &crate::game::ServerGame<'_>) {
    let types = game.res.mob_types();
    let registry = game.pack.assets.registry;
    // Supply the declared attribute rows for the fixture's content ids so
    // the lazy map can read their persisted bases through the normal path.
    let catalog = Arc::new(
        game.motion
            .attributes()
            .with_entity_row("ruby:slime", "minecraft:slime", &[])
            .unwrap()
            .with_entity_row("ruby:magmacube", "minecraft:magma_cube", &[])
            .unwrap(),
    );
    let items = game.res.items();
    for (id, armor) in [
        ("minecraft:slime", 0.0),
        ("ruby:slime", 0.0),
        ("minecraft:magma_cube", 381.0),
        ("ruby:magmacube", 381.0),
    ] {
        let fields = format!(r#"{{id:"{id}",Size:126,wasOnGround:1b}}"#);
        let tag = parse_snbt(&fields).unwrap().0;
        let (base, mob, synced) = mob_from_nbt(&tag, types, 1, Some(registry)).unwrap();
        assert_eq!(
            (
                base_value(&mob, Attr::MaxHealth),
                base_value(&mob, Attr::Armor)
            ),
            (16129.0, armor),
            "{id}"
        );

        let saved = mob_to_nbt(
            &mob,
            &base,
            synced.read(),
            None,
            Some(registry),
            |_| None,
            items,
        );
        let (_, mut loaded, _) = mob_from_nbt(&saved, types, 2, Some(registry)).unwrap();
        assert_eq!(loaded.kind.id, id);
        assert_eq!(
            saved.get("Size"),
            Some(&sunrise_core::nbt::Tag::Int(126)),
            "{id}"
        );
        assert_eq!(
            saved.get("wasOnGround"),
            Some(&sunrise_core::nbt::Tag::Byte(1)),
            "{id}"
        );
        assert_eq!((loaded.extra.size, loaded.extra.flag2), (127, true), "{id}");
        assert_eq!(
            (
                base_value(&loaded, Attr::MaxHealth),
                base_value(&loaded, Attr::Armor)
            ),
            (16129.0, armor),
            "{id}"
        );

        // The native attribute API lazily builds its map from the saved bases.
        let live = attribute_map(&mut loaded, &catalog).unwrap();
        let health = live
            .base_value(catalog.id("minecraft:max_health").unwrap())
            .unwrap();
        let armor_base = live
            .base_value(catalog.id("minecraft:armor").unwrap())
            .unwrap();
        assert_eq!((health, armor_base), (16129.0, armor), "{id}");
        println!("SAVE {id} 126 true 127 {health} {armor_base}");
    }
}
