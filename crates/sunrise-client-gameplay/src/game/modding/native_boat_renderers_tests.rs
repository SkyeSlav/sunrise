//! `register_entity_renderers` for boats, chest boats and rafts (#1296).
use super::native_entity_renderers::{EntityRendererTable, RegisteredEntityRenderer};
use mod_api::{
    BlockEntityDrawContext, EntityRenderState, EntityRenderer, Hooks, RegisterEntityRenderersEvent,
    RegistrationContext,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};
use sunrise_client::mesher::Vertex;
use sunrise_core::geometry::{Aabb, Vec3};
use sunrise_gameplay_common::game::boats_common::{Boat, HEIGHT, Status, WIDTH, boat_keys};
use sunrise_sim::mobs::anim::Poses;
use sunrise_sim::store::key::EntityKey;

/// One stone quad a block wide, `height` blocks above the entity.
fn raised_quad(draw: &mut dyn BlockEntityDrawContext, height: f32) {
    let (low, high) = (height, height + 1.0);
    let corners = [
        [0.0, high, 0.0],
        [0.0, low, 0.0],
        [1.0, low, 0.0],
        [1.0, high, 0.0],
    ];
    draw.quad("block/stone", corners, [0.0, 0.0, 16.0, 16.0], 0xFF_FFFF);
}

/// What the boat renderer last read, and whether it was asked.
#[derive(Default)]
struct Heard {
    state: Option<EntityRenderState>,
}

/// Draws a quad 100 blocks up and records the frame it read.
struct Hull(Arc<Mutex<Heard>>);
impl EntityRenderer for Hull {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        self.0.lock().unwrap().state = Some(entity.clone());
        raised_quad(draw, 100.0);
        Ok(())
    }
}

/// Refuses its first call with an `Err`, then draws a quad 400 blocks up; `calls` counts calls.
#[derive(Default)]
struct Flaky {
    calls: AtomicU32,
}
impl Flaky {
    fn calls(&self) -> u32 {
        self.calls.load(Ordering::Relaxed)
    }
}
impl EntityRenderer for Flaky {
    fn submit(
        &self,
        _: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let first = self.calls.fetch_add(1, Ordering::Relaxed) == 0;
        raised_quad(draw, 400.0);
        if first {
            return Err("refused its first frame".into());
        }
        Ok(())
    }
}

/// The camera, south of a boat at `FEET` and looking at it.
const CAMERA: glam::DVec3 = glam::DVec3::new(0.5, 64.0, -4.5);
/// The boat's floor position.
const FEET: [f64; 3] = [0.5, 64.0, 0.5];
/// Half the boat's width, as `AbstractBoat`'s bounding box.
const HALF: f32 = 0.6875;
/// The frame's partial tick, passed through to `EntityRenderState`.
const ALPHA: f64 = 0.5;

type VertexFields = ([f32; 3], [f32; 2], u32, u32, u32, [i8; 4], [f32; 2]);

/// How high above the entity a vertex position is, in blocks.
fn above_pos(pos: [f32; 3]) -> f32 {
    pos[1] - (FEET[1] - CAMERA.y) as f32
}

/// How high above the entity a vertex is, in blocks.
fn above(v: &Vertex) -> f32 {
    above_pos(v.pos)
}

/// How high above the entity a split vertex is, in blocks.
fn above_fields(v: &VertexFields) -> f32 {
    above_pos(v.0)
}

fn fields(v: &Vertex) -> VertexFields {
    (v.pos, v.uv, v.layer, v.color, v.light, v.normal, v.glint_uv)
}

/// The vertex's fields, for a byte-for-byte comparison (`Vertex` is not `PartialEq`).
fn verts(out: &[Vertex]) -> Vec<VertexFields> {
    out.iter().map(fields).collect()
}

/// The stock hull and renderer vertices, with the water mask separated by its layer.
fn hull_verts(out: &[Vertex]) -> Vec<VertexFields> {
    out.iter()
        .filter(|v| v.layer != sunrise_client::gfx::WATER_MASK_OVERLAY)
        .map(fields)
        .collect()
}

/// The water mask vertices, selected only by `WATER_MASK_OVERLAY`.
fn mask_verts(out: &[Vertex]) -> Vec<VertexFields> {
    out.iter()
        .filter(|v| v.layer == sunrise_client::gfx::WATER_MASK_OVERLAY)
        .map(fields)
        .collect()
}

/// Admits the boat replica under wire `wire` with a `Boat` body, as the packet path does.
fn admit_boat(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut crate::game::ClientTurn,
    wire: u32,
    wood: &str,
    chest: bool,
    configure: impl FnOnce(&mut Boat),
) -> EntityKey {
    let bounds = Aabb::new(
        Vec3::new(
            FEET[0] - f64::from(HALF),
            FEET[1],
            FEET[2] - f64::from(HALF),
        ),
        Vec3::new(
            FEET[0] + f64::from(HALF),
            FEET[1] + HEIGHT,
            FEET[2] + f64::from(HALF),
        ),
    );
    let kind = boat_keys(wood).expect("canonical boat wood")[usize::from(chest)];
    let at = Vec3::new(FEET[0], FEET[1], FEET[2]);
    let key = game.admit_object_replica(lp, wire, kind, at, [0.0, 0.0], bounds);
    let mut boat = Boat::new(wood.into(), at, 0.0);
    boat.chest = chest;
    configure(&mut boat);
    lp.common.lv.bodies.boats.insert(key, boat);
    key
}

/// The vertices one frame of boats draws for a single configured entity.
fn boat_frame_with(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut crate::game::ClientTurn,
    id: u32,
    wood: &str,
    chest: bool,
    configure: impl FnOnce(&mut Boat),
) -> Vec<Vertex> {
    lp.common.lv.bodies.clear();
    let key = admit_boat(game, lp, id, wood, chest, configure);
    let mut out = Vec::new();
    game.boat_geometry(lp, CAMERA, ALPHA, &mut out, &[key]);
    out
}

/// The vertices one frame of boats draws for a single default-state entity.
fn boat_frame(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut crate::game::ClientTurn,
    id: u32,
    wood: &str,
    chest: bool,
) -> Vec<Vertex> {
    boat_frame_with(game, lp, id, wood, chest, |_| {})
}

/// An independent baseline of the stock hull at the default fixture pose, not through `boat_geometry`.
fn expected_stock_hull(
    game: &crate::game::ClientGame<'_>,
    lp: &crate::game::ClientTurn,
    camera: glam::DVec3,
    wood: &str,
    chest: bool,
) -> Vec<Vertex> {
    let models = if chest {
        &game.client.boat_models.chest_models
    } else {
        &game.client.boat_models.models
    };
    let model = models.get(wood).expect("stock boat model");
    let folder = if chest { "chest_boat" } else { "boat" };
    let uv = game
        .client
        .gui
        .atlas
        .sprites
        .get(&format!("entity/{folder}/{wood}"))
        .map(|r| [r.u0, r.v0, r.u1, r.v1])
        .expect("stock boat sprite");
    let at = Vec3::new(FEET[0], FEET[1], FEET[2]);
    let p = glam::DVec3::from_array(FEET) - camera;
    let light = lp.common.lv.world.light(
        at.x.floor() as i32,
        (at.y + 0.3).floor() as i32,
        at.z.floor() as i32,
    );
    let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
    let base = glam::Mat4::from_translation(p.as_vec3() + glam::Vec3::new(0.0, 0.375, 0.0))
        * glam::Mat4::from_rotation_y(180.0 * sunrise_core::geometry::trig::DEG_TO_RAD)
        * glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0))
        * glam::Mat4::from_rotation_y(90.0 * sunrise_core::geometry::trig::DEG_TO_RAD);
    let mut out = Vec::new();
    sunrise_client::mobs::render::draw(
        model,
        base,
        &Poses::new(model),
        uv,
        0xFFFF_FFFF,
        packed,
        0,
        &mut out,
    );
    out
}

fn assert_stock_hull(
    game: &mut crate::game::ClientGame<'_>,
    lp: &mut crate::game::ClientTurn,
    wood: &str,
    chest: bool,
    drawn: &[Vertex],
) {
    assert!(
        !drawn.is_empty(),
        "the default fixture draws its stock hull: {drawn:?}"
    );
    assert_eq!(
        hull_verts(drawn),
        verts(&expected_stock_hull(game, lp, CAMERA, wood, chest)),
        "the non-mask vertices match the independent stock hull baseline"
    );
    assert!(
        hull_verts(drawn).iter().all(|v| v.2 == 0),
        "hull vertices use layer 0, not the mask layer: {drawn:?}"
    );
    assert!(
        !mask_verts(drawn).is_empty(),
        "the stock water patch still draws for a boat above water: {drawn:?}"
    );
    assert!(
        drawn.iter().all(|v| above(v) < 2.0),
        "the hull and patch stay near the entity: {drawn:?}"
    );
}

#[test]
fn boat_registrations_resolve_to_their_canonical_slots() {
    struct Mark;
    impl EntityRenderer for Mark {
        fn submit(
            &self,
            _: &EntityRenderState,
            _: &mut dyn BlockEntityDrawContext,
        ) -> Result<(), String> {
            Ok(())
        }
    }
    let registered = std::collections::BTreeMap::from([
        (
            "minecraft:oak_boat".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:oak_chest_boat".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:spruce_boat".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:spruce_chest_boat".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:bamboo_raft".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:bamboo_chest_raft".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:dark_oak_chest_boat".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
        (
            "minecraft:poplar_boat".to_owned(),
            RegisteredEntityRenderer::new(Arc::new(Mark), None),
        ),
    ]);
    let (table, unknown) = EntityRendererTable::resolve(
        &registered,
        &[],
        &Default::default(),
        &sunrise_gameplay_common::game::general::GeneralTypeCatalog::freeze(&[]).unwrap(),
        |id| {
            [
                "minecraft:oak_boat",
                "minecraft:oak_chest_boat",
                "minecraft:spruce_boat",
                "minecraft:spruce_chest_boat",
                "minecraft:bamboo_raft",
                "minecraft:bamboo_chest_raft",
                "minecraft:dark_oak_chest_boat",
                "minecraft:poplar_boat",
                "minecraft:acacia_boat",
                "minecraft:painting",
            ]
            .contains(&id)
        },
    );
    assert!(table.boat("oak", false).is_some());
    assert!(table.boat("oak", true).is_some());
    assert!(table.boat("spruce", false).is_some());
    assert!(table.boat("spruce", true).is_some());
    assert!(table.boat("bamboo", false).is_some());
    assert!(table.boat("bamboo", true).is_some());
    assert!(table.boat("dark_oak", true).is_some());
    assert!(table.boat("dark_oak", false).is_none());
    assert!(table.boat("poplar", false).is_some());
    assert!(table.boat("poplar", true).is_none());
    assert!(table.boat("acacia", false).is_none());
    assert!(table.boat("nope", false).is_none());
    assert_eq!(unknown, Vec::<String>::new());
}

/// Runs `check` on a client game with prepared resources and the scene's boat renderer.
fn in_scene(
    test: &str,
    check: impl FnOnce(
        &mut crate::game::ClientGame<'_>,
        &mut crate::game::ClientTurn,
        &Arc<Mutex<Heard>>,
        &Flaky,
    ),
) {
    if super::native_entity_refs::tests::run_fresh_cases(
        &format!("game::native_boat_renderers_tests::{test}"),
        "SUNRISE_BOAT_RENDERERS_CHILD",
        &["scene"],
    ) {
        return;
    }
    let heard = Arc::new(Mutex::new(Heard::default()));
    let flaky = Arc::new(Flaky::default());
    struct CallScene(Arc<Mutex<Heard>>);
    #[mod_api::__subscriptions]
    impl Hooks for CallScene {
        fn register_entity_renderers(
            &self,
            _: &RegistrationContext,
            event: &mut RegisterEntityRenderersEvent<'_>,
        ) {
            event
                .renderers
                .register("minecraft:oak_boat".into(), Arc::new(Hull(self.0.clone())));
        }
    }
    struct RefuseScene(Arc<Flaky>);
    #[mod_api::__subscriptions]
    impl Hooks for RefuseScene {
        fn register_entity_renderers(
            &self,
            _: &RegistrationContext,
            event: &mut RegisterEntityRenderersEvent<'_>,
        ) {
            event
                .renderers
                .register("minecraft:oak_boat".into(), self.0.clone());
        }
    }
    let mods = if test.starts_with("a_failed") {
        vec![mod_api::ModEntry::new(
            "scene",
            Box::new(RefuseScene(flaky.clone())),
        )]
        .into()
    } else {
        vec![mod_api::ModEntry::new(
            "scene",
            Box::new(CallScene(heard.clone())),
        )]
        .into()
    };
    mod_platform::testing::with_mods(mods, || {
        crate::game::client_side::mods_client::register_entity_renderers(
            sunrise_gameplay_common::game::execution_role::ExecutionRole::Client,
        );
        super::native_entity_refs::tests::with_client_game(|game| {
            game.with_here(|game, lp| {
                game.resolve_entity_renderers(lp);
                check(game, lp, &heard, &flaky);
            })
        });
    });
}

fn assert_raised_quad(drawn: &[Vertex], height: f32) {
    let hull = hull_verts(drawn);
    assert_eq!(
        hull.len(),
        4,
        "one renderer quad and no stock hull: {drawn:?}"
    );
    assert!(
        hull.iter()
            .all(|v| (height..=height + 1.0).contains(&above_fields(v))),
        "the renderer quad is {height} blocks above the boat: {drawn:?}"
    );
}

#[test]
#[ignore = "daily"]
fn a_registered_boat_draws_its_renderer_in_place_of_the_hull() {
    in_scene(
        "a_registered_boat_draws_its_renderer_in_place_of_the_hull",
        |game, lp, heard, _| {
            let drawn = boat_frame_with(game, lp, 91, "oak", false, |boat| {
                boat.age = 6;
                boat.hurt_time = 3;
                boat.damage = 2.0;
                boat.hurt_dir = -1;
                boat.bubble_angle_old = 2.0;
                boat.bubble_angle = 6.0;
                boat.paddling = [true, false];
                boat.paddle_controller = true;
                boat.paddles = [std::f32::consts::PI / 4.0, 0.0];
            });
            assert_raised_quad(&drawn, 100.0);
            assert!(
                !mask_verts(&drawn).is_empty(),
                "the water patch is route finishing: {drawn:?}"
            );
            assert!(
                mask_verts(&drawn).iter().all(|v| above_fields(v) < 2.0),
                "the water patch still draws near the boat: {drawn:?}"
            );
            let state = heard
                .lock()
                .unwrap()
                .state
                .take()
                .expect("the renderer was asked");
            assert_eq!(state.id, 91);
            assert_eq!(state.partial, 0.5);
            assert_eq!(state.age, 6.5);
            assert_eq!(state.yaw, 0.0);
            assert_eq!(state.pitch, 0.0);
            assert_eq!(state.size, [WIDTH as f32, HEIGHT as f32]);
            assert_eq!(state.eye_height, 0.5625);
            assert!(state.living().is_none());
            let boat = state.boat().expect("boat state");
            assert_eq!(boat.hurt, 2.5);
            assert_eq!(boat.damage, 1.5);
            assert_eq!(boat.hurt_dir, -1);
            assert_eq!(boat.bubble_angle, 4.0);
            assert!(
                (boat.rowing_time[0] - 3.0 * std::f32::consts::PI / 16.0).abs() < 1.0e-5,
                "left paddle phase: {:?}",
                boat.rowing_time
            );
            assert_eq!(boat.rowing_time[1], 0.0);
            assert!(!boat.under_water);

            // Another boat type with no renderer stays on the stock route and never asks it.
            let spruce = boat_frame(game, lp, 92, "spruce", false);
            assert_stock_hull(game, lp, "spruce", false, &spruce);
            assert!(
                heard.lock().unwrap().state.is_none(),
                "an unregistered variant does not dispatch to the oak renderer"
            );
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_submerged_boat_reads_its_state_and_skips_the_water_patch() {
    in_scene(
        "a_submerged_boat_reads_its_state_and_skips_the_water_patch",
        |game, lp, heard, _| {
            let drawn = boat_frame_with(game, lp, 94, "oak", false, |boat| {
                boat.status = Status::UnderWater;
                boat.bubble_angle_old = 1.0;
                boat.bubble_angle = 3.0;
                boat.paddling = [false, true];
                boat.paddle_controller = true;
                boat.paddles = [0.0, std::f32::consts::PI / 4.0];
            });
            assert_raised_quad(&drawn, 100.0);
            assert!(
                mask_verts(&drawn).is_empty(),
                "no water patch under water: {drawn:?}"
            );
            let state = heard
                .lock()
                .unwrap()
                .state
                .take()
                .expect("the renderer was asked");
            let boat = state.boat().expect("boat state");
            assert_eq!(boat.bubble_angle, 2.0);
            assert_eq!(boat.rowing_time[0], 0.0);
            assert!(
                (boat.rowing_time[1] - 3.0 * std::f32::consts::PI / 16.0).abs() < 1.0e-5,
                "right paddle phase: {:?}",
                boat.rowing_time
            );
            assert!(boat.under_water);
        },
    );
}

/// With no renderer, the hull matches an independent baseline and the water mask is separate.
#[test]
#[ignore = "daily"]
fn an_unregistered_boat_is_byte_identical_to_the_vanilla_route() {
    if super::native_entity_refs::tests::run_fresh_cases(
        "game::native_boat_renderers_tests::an_unregistered_boat_is_byte_identical_to_the_vanilla_route",
        "SUNRISE_BOAT_RENDERERS_PLAIN",
        &["plain"],
    ) {
        return;
    }
    super::native_entity_refs::tests::with_client_game(|game| {
        game.with_here(|game, lp| {
            game.resolve_entity_renderers(lp);
            let first = boat_frame(game, lp, 92, "oak", false);
            assert_stock_hull(game, lp, "oak", false, &first);
            let second = boat_frame(game, lp, 92, "oak", false);
            assert_eq!(
                verts(&first),
                verts(&second),
                "two frames of the same boat match byte for byte"
            );
        })
    });
}

/// A renderer returning `Err` falls back to the hull for that frame only.
#[test]
#[ignore = "daily"]
fn a_failed_boat_renderer_falls_back_to_the_hull_for_that_frame_only() {
    in_scene(
        "a_failed_boat_renderer_falls_back_to_the_hull_for_that_frame_only",
        |game, lp, _, flaky| {
            let drawn = boat_frame(game, lp, 93, "oak", false);
            assert_stock_hull(game, lp, "oak", false, &drawn);
            assert_eq!(flaky.calls(), 1);

            let drawn = boat_frame(game, lp, 93, "oak", false);
            assert_eq!(flaky.calls(), 2, "asked again on the next frame");
            assert_raised_quad(&drawn, 400.0);
            assert!(
                !mask_verts(&drawn).is_empty(),
                "the water patch still draws after the replacement hull: {drawn:?}"
            );
            assert!(
                mask_verts(&drawn).iter().all(|v| above_fields(v) < 2.0),
                "the water patch stays near the boat: {drawn:?}"
            );

            crate::game::client_side::model_baking_completed_tests::reload(game, lp);
            let drawn = boat_frame(game, lp, 93, "oak", false);
            assert_eq!(flaky.calls(), 3, "the reload resolved it again");
            assert_raised_quad(&drawn, 400.0);
            assert!(
                !mask_verts(&drawn).is_empty(),
                "the water patch still draws after the reload: {drawn:?}"
            );
        },
    );
}
