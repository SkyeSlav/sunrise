//! A component registered with `shared_value`, through real inventories of LAN guests.
use crate::game::native_guest_turn_tests::{add_fixture_guest_listening, with_guests};
use crate::game::server_side::{ServerAt, ServerAtRef, players::ServerPlayers};
use mod_api::{HostTransaction, ItemPlace, ItemStack, PlayerRef, ServerHost, Tag};
use sunrise_protocol::packets::play::Clientbound;

const GUEST: u32 = 14;
const CHARGE: &str = "test:charge";

struct Charge;
impl mod_api::Component for Charge {
    type Value = i32;
    fn id(&self) -> &str {
        CHARGE
    }
    fn decode(&self, value: &Tag) -> Option<i32> {
        match value {
            Tag::Int(value) => Some(*value),
            _ => None,
        }
    }
    fn encode(&self, value: i32) -> Tag {
        Tag::Int(value)
    }
}

/// Run a guest's tick sync and take the inventory slots it was sent.
fn sent(
    game: &mut crate::game::ServerGame<'_>,
    lp: &mut crate::game::server_side::ServerTurn,
    rx: &std::sync::mpsc::Receiver<sunrise_sim::lan::Out>,
) -> Vec<i16> {
    let level = lp.lv.hub_level();
    let hub = &mut game.server.lan.as_mut().unwrap().hub;
    let mut players = ServerPlayers::new(&mut game.server.players, &mut lp.common.pl, &mut lp.pl);
    hub.sync_guest_after_tick(level, GUEST, &mut players);
    rx.try_iter()
        .flat_map(|out| match out {
            sunrise_sim::lan::Out::Packet(body) => vec![body],
            sunrise_sim::lan::Out::Packets(bodies) => bodies,
            _ => Vec::new(),
        })
        .filter_map(|body| {
            let mut reader = sunrise_protocol::buf::Reader::new(&body);
            let id = reader.varint().unwrap();
            match Clientbound::decode(id, reader.rest()) {
                Ok(Clientbound::ContainerSetSlot(set)) => Some(set.slot),
                _ => None,
            }
        })
        .collect()
}

fn charge(host: &ServerAtRef<'_, '_>, player: PlayerRef, slot: u32) -> Option<i32> {
    player.with_inventory(host, |view| view.get(slot)?.get(&Charge))?
}

/// A mod changes the value through the slot's handle: every stack sharing it reads the change,
/// and no slot is sent until the component is set anew.
#[test]
#[ignore = "daily"]
fn a_mod_changes_a_shared_value_in_place_and_sends_no_slot_until_it_is_set_anew() {
    mod_api::testing::with_shared_components(&[CHARGE], || {
        with_guests(|game| {
            let rx = add_fixture_guest_listening(game, GUEST);
            game.with_turn(|game, lp| {
                let player = mod_api::Players::server_players(&ServerAtRef { g: game, lp })
                    .into_iter()
                    .find(|player| player.uuid() == u128::from(GUEST))
                    .unwrap();
                let key = mod_api::__private::item_key("minecraft:stone").unwrap();
                let mut stack = ItemStack::new(key, 5).unwrap();
                stack.set(&Charge, 1).unwrap();
                sent(game, lp, &rx);
                for slot in [10, 11] {
                    let mut host = ServerAt { g: game, lp };
                    player
                        .set_inventory_slot(&mut host, slot, Some(stack.clone()))
                        .unwrap();
                }
                assert_eq!(sent(game, lp, &rx), [10, 11]);

                let read = ServerAtRef { g: game, lp };
                let shared = player
                    .with_inventory(&read, |view| view.get(10)?.shared(&Charge))
                    .flatten()
                    .expect("the slot's shared value");
                shared
                    .mutate(&mut ServerAt { g: game, lp }, &Charge, |charge| *charge = 2)
                    .unwrap();
                let read = ServerAtRef { g: game, lp };
                for slot in [10, 11] {
                    assert_eq!(charge(&read, player, slot), Some(2), "slot {slot}");
                }
                assert_eq!(stack.get(&Charge), Some(2));
                assert!(sent(game, lp, &rx).is_empty());

                let place = ItemPlace::PlayerSlot {
                    player: u128::from(GUEST),
                    slot: 10,
                };
                let host: &mut dyn ServerHost = &mut ServerAt { g: game, lp };
                host.transaction(|host, tx| {
                    place.edit(host, tx, |editor| editor.set(&Charge, 3).unwrap())
                })
                .unwrap();
                assert_eq!(sent(game, lp, &rx), [10]);
                let read = ServerAtRef { g: game, lp };
                assert_eq!(charge(&read, player, 10), Some(3));
                assert_eq!(charge(&read, player, 11), Some(2), "it kept the old value");
            });
        });
    });
}

/// `Container.setItem` stores the stack it is given, so a later change of that stack's value shows in the slot even where the slot held an equal one.
#[test]
#[ignore = "daily"]
fn a_slot_takes_the_shared_value_of_an_equal_stack_written_to_it() {
    use crate::game::server_side::native_hooks_server::block_entity_tick::ResidentBlockEntityAccess;
    use sunrise_level::containers::{BlockEntity, ModBlockEntity, ModContainer};
    const AT: (i32, i32, i32) = (4, 65, 4);
    mod_api::testing::with_shared_components(&[CHARGE], || {
        with_guests(|game| {
            game.with_turn(|game, lp| {
                let chunk = std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0));
                let world = &mut lp.common.lv.world;
                world.chunks.insert((0, 0), chunk);
                let barrel = game.pack.assets.registry.default_state("minecraft:barrel");
                let barrel = barrel.unwrap();
                world.set(AT.0, AT.1, AT.2, barrel).unwrap();
                let machine = ModBlockEntity::new("test:machine".into(), Default::default());
                let machine = BlockEntity::Mod(Box::new(machine));
                world.block_entities.insert(AT, machine);
                let slots = ModContainer {
                    slots: 1,
                    ..Default::default()
                };
                let containers = [(barrel.0, std::sync::Arc::new(slots))];
                world
                    .block_entities
                    .set_mod_containers(containers.into_iter().collect());

                let key = mod_api::__private::item_key("minecraft:stone").unwrap();
                let stone = || {
                    let mut stack = ItemStack::new(key, 1).unwrap();
                    stack.set(&Charge, 1).unwrap();
                    stack
                };
                let (entity, state) = game.resident_block_entity_target(lp, AT).unwrap();
                for through_the_handle in [true, false] {
                    let mut write = |stack: ItemStack| {
                        if through_the_handle {
                            let host: &mut dyn ServerHost = &mut ServerAt { g: game, lp };
                            let write = host.transaction(|host, tx| {
                                entity.set_item_slot(host, tx, 0, Some(stack))
                            });
                            return write.unwrap();
                        }
                        let mut access =
                            ResidentBlockEntityAccess::for_handle(lp, game, entity, state);
                        mod_api::BlockEntityScope::new(&mut access)
                            .with_view(|mut view| view.set_item_slot(0, Some(stack)))
                            .unwrap()
                            .unwrap()
                    };
                    let (first, second) = (stone(), stone());
                    assert!(write(first.clone()));
                    assert!(!write(first), "the slot holds that very value");
                    assert!(write(second.clone()), "handle: {through_the_handle}");
                    let host = &mut ServerAt { g: game, lp };
                    let shared = second.shared(&Charge).unwrap();
                    shared.mutate(host, &Charge, |charge| *charge = 7).unwrap();
                    let Some(BlockEntity::Mod(machine)) =
                        lp.common.lv.world.block_entities.get(&AT)
                    else {
                        panic!("no machine");
                    };
                    let held = machine.items[0].as_ref().unwrap();
                    let value = held.data().unwrap().value(CHARGE).unwrap();
                    assert_eq!(*value, Tag::Int(7), "handle: {through_the_handle}");
                }
            });
        });
    });
}
