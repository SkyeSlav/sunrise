use super::*;
use crate::item_nbt::{item_from_nbt, item_to_nbt};
use crate::items::Items;
use mod_vocab::Component;
use mod_vocab::testing::{FakeHost, with_shared_components};

const ENGINE: &str = "test:engine";

/// An engine whose Java `equals` compares its serial alone.
struct Engine;
impl Component for Engine {
    type Value = (i32, i32);
    fn id(&self) -> &str {
        ENGINE
    }
    fn decode(&self, value: &Tag) -> Option<(i32, i32)> {
        match (value.get("serial"), value.get("energy")) {
            (Some(Tag::Int(serial)), Some(Tag::Int(energy))) => Some((*serial, *energy)),
            _ => None,
        }
    }
    fn encode(&self, (serial, energy): (i32, i32)) -> Tag {
        Tag::compound([("serial", Tag::Int(serial)), ("energy", Tag::Int(energy))])
    }
}

fn by_serial() -> EncodingKey {
    EncodingKey::fields(["serial"])
}

fn with_engines(key: EncodingKey, test: impl FnOnce(&Items)) {
    with_shared_components(&[ENGINE], || {
        with_cached_encodings_for_tests(&[(ENGINE, key)], || test(&Items::default()));
    });
}

fn engine(serial: i32, energy: i32) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stone", 1);
    stack
        .data_mut()
        .set_other(ENGINE, Some(Engine.encode((serial, energy))));
    stack
}

fn set_energy(stack: &ItemStack, energy: i32) {
    let shared = stack.data().unwrap().shared().get(ENGINE).unwrap();
    shared
        .mutate(&mut FakeHost::new(), &Engine, |value| value.1 = energy)
        .unwrap();
}

/// The energy that a save of `stack` writes, as the stack loaded from it reads it.
fn saved(stack: &ItemStack, items: &Items) -> i32 {
    let loaded = item_from_nbt(&item_to_nbt(stack, items), items).unwrap();
    let value = loaded.data().unwrap().value(ENGINE).unwrap().into_owned();
    Engine.decode(&value).unwrap().1
}

fn named(name: usize) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stone", 1);
    stack.data_mut().custom_name = Some(Tag::String(format!("{name}").as_str().into()));
    stack
}

#[test]
fn the_first_save_writes_the_value_and_later_ones_that_same_form() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        set_energy(&stack, 20);
        assert_eq!(saved(&stack, items), 20, "never saved before");
        set_energy(&stack, 30);
        assert_eq!(saved(&stack, items), 20, "saved, then changed in place");
        assert_eq!(saved(&stack.clone(), items), 20);
    });
}

#[test]
fn another_stack_with_the_same_key_writes_the_cached_form() {
    with_engines(by_serial(), |items| {
        assert_eq!(saved(&engine(1, 10), items), 10);
        assert_eq!(saved(&engine(1, 99), items), 10);
        assert_eq!(saved(&engine(2, 99), items), 99);
    });
}

#[test]
fn a_changed_key_misses_and_the_old_key_hits_again() {
    with_engines(EncodingKey::whole_value(), |items| {
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, items), 10);
        set_energy(&stack, 20);
        assert_eq!(saved(&stack, items), 20);
        assert_eq!(items.encoder_cache().len(), 2);
        assert_eq!(saved(&engine(1, 10), items), 10);
        assert_eq!(items.encoder_cache().len(), 3, "its entry's value changed");
        set_energy(&stack, 10);
        assert_eq!(saved(&stack, items), 10);
        assert_eq!(items.encoder_cache().len(), 3);
    });
}

#[test]
fn the_built_in_cached_components_push_the_oldest_entry_out() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, items), 10);
        set_energy(&stack, 20);
        for name in 1..CAPACITY {
            item_to_nbt(&named(name), items);
        }
        assert_eq!(items.encoder_cache().len(), CAPACITY);
        assert_eq!(saved(&stack, items), 10, "the last of 512, now the newest");
        for name in CAPACITY..2 * CAPACITY - 1 {
            item_to_nbt(&named(name), items);
        }
        assert_eq!(saved(&stack, items), 10);
        for name in 0..CAPACITY {
            item_to_nbt(&named(2 * CAPACITY + name), items);
        }
        assert_eq!(items.encoder_cache().len(), CAPACITY);
        assert_eq!(saved(&stack, items), 20, "512 others since its last use");
    });
}

#[test]
fn a_component_that_java_does_not_cache_takes_no_entry() {
    with_engines(by_serial(), |items| {
        let mut stack = ItemStack::new("minecraft:stone", 1);
        stack.data_mut().repair_cost = 3;
        stack.data_mut().set_other("test:plain", Some(Tag::Int(1)));
        item_to_nbt(&stack, items);
        assert_eq!(items.encoder_cache().len(), 0);
    });
}

#[test]
fn a_cleared_cache_writes_the_value_as_it_is() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        saved(&stack, items);
        set_energy(&stack, 20);
        let reloaded = items.clone();
        assert_eq!(saved(&stack, &reloaded), 10, "one cache per world");
        items.encoder_cache().clear();
        assert_eq!(saved(&stack, &reloaded), 20);
        assert_eq!(saved(&stack, &Items::default()), 20);
    });
}

#[test]
fn a_stack_inside_another_writes_its_cached_form() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        let mut chest = ItemStack::new("minecraft:chest", 1);
        chest.data_mut().container.push((3, stack.clone()));
        let energy = |chest: &ItemStack| {
            let loaded = item_from_nbt(&item_to_nbt(chest, items), items).unwrap();
            let nested = &loaded.data().unwrap().container[0];
            assert_eq!(nested.0, 3);
            let value = nested.1.data().unwrap().value(ENGINE).unwrap().into_owned();
            Engine.decode(&value).unwrap()
        };
        assert_eq!(energy(&chest), (1, 10));
        set_energy(&stack, 20);
        assert_eq!(energy(&chest), (1, 10));
        let mut bundle = ItemStack::new("minecraft:bundle", 1);
        bundle.data_mut().bundle_contents.push(stack.clone());
        let loaded = item_from_nbt(&item_to_nbt(&bundle, items), items).unwrap();
        let inside = &loaded.data().unwrap().bundle_contents[0];
        assert_eq!(inside, &engine(1, 10), "the stack's own entry");

        assert_eq!(energy(&chest), (1, 10));
        for name in 1..CAPACITY {
            item_to_nbt(&named(name), items);
        }
        set_energy(&stack, 30);
        assert_eq!(energy(&chest), (1, 10), "the chest's entry outlives it");
        assert_eq!(saved(&stack, items), 30);
        items.encoder_cache().clear();
        assert_eq!(energy(&chest), (1, 30));
    });
}

const STEW: &str = "test:stew";

/// A held stack, whose Java `equals` compares it all and whose `hashCode` leaves the count out. One of 0 is empty and saves as `{}`.
struct Stew;
impl Component for Stew {
    type Value = i32;
    fn id(&self) -> &str {
        STEW
    }
    fn decode(&self, value: &Tag) -> Option<i32> {
        match (value, value.get("count")) {
            (Tag::Compound(_), None) => Some(0),
            (_, Some(Tag::Int(count))) => Some(*count),
            _ => None,
        }
    }
    fn encode(&self, count: i32) -> Tag {
        if count == 0 {
            return Tag::Compound(Default::default());
        }
        Tag::compound([
            ("id", Tag::String("test:mushrooms".into())),
            ("components", Tag::compound([("hot", Tag::Int(1))])),
            ("count", Tag::Int(count)),
        ])
    }
}

fn stew(count: i32) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stone", 1);
    let value = Stew.encode(count);
    stack.data_mut().set_other(STEW, Some(value));
    stack
}

fn set_count(stack: &ItemStack, count: i32) {
    let shared = stack.data().unwrap().shared().get(STEW).unwrap();
    shared
        .mutate(&mut FakeHost::new(), &Stew, |value| *value = count)
        .unwrap();
}

/// The count that a save of `stack` writes, as the stack loaded from it reads it.
fn saved_count(stack: &ItemStack, items: &Items) -> i32 {
    let loaded = item_from_nbt(&item_to_nbt(stack, items), items).unwrap();
    let value = loaded.data().unwrap().value(STEW).unwrap().into_owned();
    Stew.decode(&value).unwrap()
}

fn with_stews(key: EncodingKey, test: impl FnOnce(&Items)) {
    with_shared_components(&[STEW], || {
        with_cached_encodings_for_tests(&[(STEW, key)], || test(&Items::default()));
    });
}

fn hashed_without_count(equals: EncodingKey) -> EncodingKey {
    equals.hashed_by(["id", "components"])
}

/// An entry is found by the hash it was made with and compared as its value is now.
#[test]
fn a_field_that_only_equals_reads_is_compared_as_it_is_now() {
    let named = ["id", "components", "count"];
    for equals in [EncodingKey::whole_value(), EncodingKey::fields(named)] {
        with_stews(hashed_without_count(equals), |items| {
            let [first, three, two] = [4, 3, 2].map(stew);
            assert_eq!(saved_count(&first, items), 4);
            set_count(&first, 3);
            assert_eq!(saved_count(&first, items), 4, "saved before the change");
            assert_eq!(saved_count(&three, items), 4, "equals the changed value");
            assert_eq!(saved_count(&two, items), 2, "equals no entry");
            assert_eq!(items.encoder_cache().len(), 2);
            assert_eq!([3, 2].map(|count| saved_count(&stew(count), items)), [4, 2]);
            assert_eq!(saved_count(&stew(4), items), 4);
            assert_eq!(items.encoder_cache().len(), 3, "no entry equals 4 any more");
        });
    }
}

#[test]
fn the_newest_of_two_entries_that_came_to_be_equal_answers() {
    for (changed_first, expected) in [(true, 3), (false, 4)] {
        with_stews(hashed_without_count(EncodingKey::whole_value()), |items| {
            let [changed, three, two] = [4, 3, 2].map(stew);
            let [first, second] = if changed_first {
                [&changed, &three]
            } else {
                [&three, &changed]
            };
            for stack in [first, second, &two] {
                saved_count(stack, items);
            }
            set_count(&changed, 3);
            assert_eq!(saved_count(&changed, items), expected);
            assert_eq!(saved_count(&three, items), expected);
            assert_eq!(saved_count(&two, items), 2);
        });
    }
}

#[test]
fn a_changed_field_that_the_hash_reads_too_is_saved() {
    with_stews(EncodingKey::whole_value(), |items| {
        let first = stew(4);
        assert_eq!(saved_count(&first, items), 4);
        set_count(&first, 3);
        assert_eq!(saved_count(&first, items), 3);
        assert_eq!(saved_count(&stew(3), items), 3);
        assert_eq!(saved_count(&stew(2), items), 2);
    });
}

/// A hash computed in the constructor finds the entry of a stew that was emptied after its save, and none for one emptied before it.
#[test]
fn a_hash_made_at_creation_outlasts_a_change_of_what_it_reads() {
    let key = || hashed_without_count(EncodingKey::whole_value()).hashed_at_creation();
    with_stews(key(), |items| {
        let saved = stew(1);
        assert_eq!(saved_count(&saved, items), 1);
        set_count(&saved, 0);
        assert_eq!(saved_count(&saved, items), 1, "saved before it was emptied");
        assert_eq!(saved_count(&saved.clone(), items), 1);
        assert_eq!(items.encoder_cache().len(), 1);
        assert_eq!(saved_count(&stew(0), items), 0, "made empty: another hash");
        let same_hash = stew(1);
        set_count(&same_hash, 0);
        assert_eq!(saved_count(&same_hash, items), 1, "equals the emptied one");
    });
    with_stews(key(), |items| {
        let unsaved = stew(1);
        set_count(&unsaved, 0);
        assert_eq!(item_to_nbt(&unsaved, items), item_to_nbt(&stew(0), items));
        assert_eq!(saved_count(&unsaved, items), 0, "never saved as 1");
        set_count(&unsaved, 5);
        assert_eq!(saved_count(&unsaved, items), 0, "its entry keeps the hash");
    });
}

/// The hash fields default to those `equals` compares.
#[test]
fn a_whole_value_can_keep_the_hash_of_its_creation() {
    with_stews(EncodingKey::whole_value().hashed_at_creation(), |items| {
        let first = stew(4);
        assert_eq!(saved_count(&first, items), 4);
        set_count(&first, 3);
        assert_eq!(saved_count(&first, items), 4);
        assert_eq!(saved_count(&stew(3), items), 3, "made with another hash");
    });
}

/// Without the option, a change of what the hash reads leaves the old entry behind.
#[test]
fn a_live_hash_misses_the_entry_after_a_change_of_what_it_reads() {
    with_stews(hashed_without_count(EncodingKey::whole_value()), |items| {
        let first = stew(1);
        assert_eq!(saved_count(&first, items), 1);
        set_count(&first, 0);
        assert_eq!(saved_count(&first, items), 0);
        assert_eq!(items.encoder_cache().len(), 2);
    });
}

fn chest_of(stack: &ItemStack) -> ItemStack {
    let mut chest = ItemStack::new("minecraft:chest", 1);
    chest.data_mut().container = vec![(0, stack.clone())].into();
    chest
}

fn bundle_of(stack: &ItemStack) -> ItemStack {
    let mut bundle = ItemStack::new("minecraft:bundle", 1);
    bundle.data_mut().bundle_contents.push(stack.clone());
    bundle
}

/// The stack inside `holder`, a chest or a bundle, as the holder loaded from its save has it.
fn saved_inside(holder: &ItemStack, items: &Items) -> ItemStack {
    let loaded = item_from_nbt(&item_to_nbt(holder, items), items).unwrap();
    let data = loaded.data().unwrap();
    let inside = data.container.first().map(|(_, stack)| stack);
    inside.or(data.bundle_contents.first()).unwrap().clone()
}

fn count_of(stack: &ItemStack) -> i32 {
    let value = stack.data().unwrap().value(STEW).unwrap();
    Stew.decode(&value).unwrap()
}

fn energy_of(stack: &ItemStack) -> i32 {
    let value = stack.data().unwrap().value(ENGINE).unwrap();
    Engine.decode(&value).unwrap().1
}

/// `ItemContainerContents` hashes its stacks in its constructor, `BundleContents` whenever asked.
#[test]
fn a_chest_keeps_the_hash_of_its_creation_and_a_bundle_hashes_live() {
    let live = || hashed_without_count(EncodingKey::whole_value());
    let counts = |key: EncodingKey, holder: fn(&ItemStack) -> ItemStack| {
        let mut out = [0; 2];
        with_stews(key, |items| {
            let stew = stew(1);
            let holder = holder(&stew);
            for (count, out) in [1, 0].into_iter().zip(&mut out) {
                set_count(&stew, count);
                *out = count_of(&saved_inside(&holder, items));
            }
        });
        out
    };
    assert_eq!(counts(live().hashed_at_creation(), chest_of), [1, 1]);
    assert_eq!(counts(live(), chest_of), [1, 1]);
    assert_eq!(counts(live().hashed_at_creation(), bundle_of), [1, 1]);
    assert_eq!(counts(live(), bundle_of), [1, 0]);
    let boxed = |stew: &ItemStack| bundle_of(&chest_of(stew));
    with_stews(live(), |items| {
        let stew = stew(1);
        let bundle = boxed(&stew);
        saved_inside(&bundle, items);
        set_count(&stew, 0);
        let chest = saved_inside(&bundle, items);
        assert_eq!(count_of(&chest.container()[0].1), 1, "the chest's own hash");
    });
}

/// A chest set anew, or loaded, is another object: it hashes its stacks as they are then.
#[test]
fn a_chest_filled_after_the_change_has_another_hash() {
    let live = hashed_without_count(EncodingKey::whole_value());
    with_stews(live, |items| {
        let stew = stew(1);
        let first = chest_of(&stew);
        assert_eq!(count_of(&saved_inside(&first, items)), 1);
        set_count(&stew, 0);
        assert_eq!(count_of(&saved_inside(&chest_of(&stew), items)), 0);
        assert_eq!(count_of(&saved_inside(&first.clone(), items)), 1, "a copy");
        assert_eq!(first, chest_of(&stew), "the hash is no part of equality");
    });
}

/// Java caches `container` and `bundle_contents` whatever they hold, so a value that is only
/// shared is saved there in its first form, and outside them as it is.
#[test]
fn a_shared_value_inside_a_chest_is_cached_without_an_opt_in() {
    with_shared_components(&[ENGINE], || {
        let items = Items::default();
        let stack = engine(1, 10);
        let (chest, bundle) = (chest_of(&stack), bundle_of(&stack));
        for holder in [&chest, &bundle] {
            assert_eq!(energy_of(&saved_inside(holder, &items)), 10);
        }
        set_energy(&stack, 20);
        assert_eq!(energy_of(&saved_inside(&chest, &items)), 10);
        assert_eq!(energy_of(&saved_inside(&bundle, &items)), 20, "hashed live");
        assert_eq!(saved(&stack, &items), 20);
        items.encoder_cache().clear();
        assert_eq!(energy_of(&saved_inside(&chest, &items)), 20);
    });
}

/// `encoding_key` alone: chests compare by it what they hold, and the component itself is not
/// cached.
#[test]
fn an_encoding_key_without_the_cache_decides_what_equal_chests_save() {
    let named = ComponentType::new(ENGINE).encoding_key(by_serial());
    with_component_types_for_tests(vec![named], || {
        let items = Items::default();
        for (stack, inside, alone) in [
            (engine(1, 10), 10, 10),
            (engine(1, 99), 10, 99),
            (engine(2, 99), 99, 99),
        ] {
            assert_eq!(energy_of(&saved_inside(&chest_of(&stack), &items)), inside);
            assert_eq!(saved(&stack, &items), alone);
        }
    });
}

#[test]
fn a_live_encode_neither_reads_nor_fills_the_cache() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        assert_eq!(encoding_live(|| saved(&stack, items)), 10);
        assert_eq!(items.encoder_cache().len(), 0);
        saved(&stack, items);
        set_energy(&stack, 20);
        assert_eq!(encoding_live(|| saved(&stack, items)), 20);
        assert_eq!(items.encoder_cache().len(), 1);
        assert_eq!(saved(&stack, items), 10);
    });
}

/// The hash a player's slot check compares for `stack`, where a value's hash is its energy.
fn click_hash(player: &mut ComponentHashes, stack: &ItemStack, items: &Items) -> i32 {
    let mut hash = energy_of(stack);
    let known = player.kept(stack, items, [(ENGINE, &mut hash)], |form, id| {
        assert_eq!(id, ENGINE);
        Some(energy_of(form))
    });
    assert!(known);
    hash
}

#[test]
fn a_player_keeps_the_hash_of_a_value_changed_in_place() {
    with_engines(by_serial(), |items| {
        let [mut first, mut second] = <[ComponentHashes; 2]>::default();
        let stack = engine(1, 10);
        assert_eq!(click_hash(&mut first, &stack, items), 10);
        set_energy(&stack, 20);
        assert_eq!(click_hash(&mut first, &stack, items), 10);
        assert_eq!(
            click_hash(&mut second, &stack, items),
            10,
            "the cached codec"
        );
        items.encoder_cache().clear();
        assert_eq!(
            click_hash(&mut first, &stack, items),
            10,
            "the player's own"
        );
        let mut third = ComponentHashes::default();
        assert_eq!(click_hash(&mut third, &stack, items), 20);
    });
    with_engines(EncodingKey::whole_value(), |items| {
        let mut player = ComponentHashes::default();
        let stack = engine(1, 10);
        assert_eq!(click_hash(&mut player, &stack, items), 10);
        set_energy(&stack, 20);
        assert_eq!(click_hash(&mut player, &stack, items), 20, "another key");
    });
}

/// `EncoderCache.Key` holds the `DynamicOps`, so the form a save found first is not hashed.
#[test]
fn a_hash_and_a_save_are_two_entries() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, items), 10);
        set_energy(&stack, 20);
        assert_eq!(
            click_hash(&mut ComponentHashes::default(), &stack, items),
            20
        );
        assert_eq!(saved(&stack, items), 10);
        assert_eq!(items.encoder_cache().len(), 2);
    });
}

/// A codec that is not cached is hashed as it is, and the player's own cache still keeps it.
#[test]
fn a_player_keeps_256_hashes_of_components_that_did_not_opt_in_too() {
    let named = ComponentType::new(ENGINE).encoding_key(by_serial());
    with_shared_components(&[ENGINE], || {
        with_component_types_for_tests(vec![named], || {
            let items = Items::default();
            let mut player = ComponentHashes::default();
            let stack = engine(1, 10);
            assert_eq!(click_hash(&mut player, &stack, &items), 10);
            set_energy(&stack, 20);
            let mut other = ComponentHashes::default();
            assert_eq!(click_hash(&mut other, &stack, &items), 20);
            for serial in 2..=256 {
                click_hash(&mut player, &engine(serial, 0), &items);
            }
            assert_eq!(
                click_hash(&mut player, &stack, &items),
                10,
                "the last of 256"
            );
            for serial in 257..=512 {
                click_hash(&mut player, &engine(serial, 0), &items);
            }
            assert_eq!(click_hash(&mut player, &stack, &items), 20);
            assert_eq!(items.encoder_cache().len(), 0);
        });
    });
}

/// A chest's own entry hashes and compares the values inside it as their Java methods do.
#[test]
fn a_value_inside_a_held_stack_is_compared_as_it_is_now() {
    with_stews(hashed_without_count(EncodingKey::whole_value()), |items| {
        let chest = |stack: &ItemStack| {
            let mut chest = ItemStack::new("minecraft:chest", 1);
            chest.data_mut().container.push((0, stack.clone()));
            chest
        };
        let count = |chest: &ItemStack| {
            let loaded = item_from_nbt(&item_to_nbt(chest, items), items).unwrap();
            let nested = &loaded.data().unwrap().container[0].1;
            let value = nested.data().unwrap().value(STEW).unwrap().into_owned();
            Stew.decode(&value).unwrap()
        };
        let first = stew(4);
        assert_eq!(count(&chest(&first)), 4);
        set_count(&first, 3);
        let entries = items.encoder_cache().len();
        assert_eq!(count(&chest(&first)), 4);
        assert_eq!(count(&chest(&stew(3))), 4);
        assert_eq!(
            items.encoder_cache().len(),
            entries,
            "the chest's own entry"
        );
        assert_eq!(count(&chest(&stew(2))), 2);
    });
}

#[test]
fn a_value_that_is_not_shared_is_cached_by_its_key_too() {
    with_cached_encodings_for_tests(&[(ENGINE, by_serial())], || {
        let items = Items::default();
        assert_eq!(saved(&engine(1, 10), &items), 10);
        assert_eq!(saved(&engine(1, 20), &items), 10);
    });
}

#[test]
fn without_an_opt_in_every_save_writes_the_value() {
    let items = Items::default();
    item_to_nbt(&named(1), &items);
    assert_eq!(
        items.encoder_cache().len(),
        0,
        "nothing can change in place"
    );
    with_shared_components(&[ENGINE], || {
        let items = Items::default();
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, &items), 10);
        set_energy(&stack, 20);
        assert_eq!(saved(&stack, &items), 20);
        assert_eq!(items.encoder_cache().len(), 0);
    });
}

/// Java's equal keys encode alike for its own components, so the cache changes no other save.
#[test]
fn other_components_save_as_they_do_without_the_cache() {
    let mut stack = named(1);
    let data = stack.data_mut();
    data.enchantments = vec![("minecraft:unbreaking".into(), 3)];
    data.repair_cost = 2;
    data.set_other("test:plain", Some(Tag::Int(4)));
    let mut inner = named(2);
    inner.data_mut().set_other("test:plain", Some(Tag::Int(5)));
    data.container = vec![(0, inner.clone()), (7, named(3))].into();
    data.charged.push(inner.clone());
    data.bundle_contents.push(inner);
    let plain = item_to_nbt(&stack, &Items::default());
    with_engines(by_serial(), |items| {
        assert_eq!(item_to_nbt(&stack, items), plain);
        assert_eq!(item_to_nbt(&stack, items), plain, "from the cache");
        assert_ne!(items.encoder_cache().len(), 0);
    });
}

/// The one stack in a mod's bundle after it was inserted, saved with another energy before.
fn through_a_pouch(mut stack: ItemStack, items: &Items) -> ItemStack {
    use crate::bundle::{BundleSpec, CustomBundleContents};
    let mut pouch = ItemStack::new("runes:pouch", 1);
    let contents = |pouch: &ItemStack| {
        let spec = BundleSpec::custom("runes:pouch_contents", 1);
        CustomBundleContents::of(items, pouch, spec).unwrap()
    };
    let mut filled = contents(&pouch);
    assert_eq!(filled.try_insert(items, &mut stack, true), 1);
    filled.store(items, &mut pouch);
    let mut emptied = contents(&pouch);
    let taken = emptied.extract_front(items, 1).unwrap();
    emptied.store(items, &mut pouch);
    assert!(contents(&pouch).items().is_empty());
    taken
}

#[test]
fn a_mods_bundle_holds_its_stacks_as_they_are() {
    with_engines(by_serial(), |_| {
        let items = &crate::bundle::custom_bundle_tests::test_catalog("encoder-cache");
        let stack = engine(1, 10);
        assert_eq!(saved(&stack, items), 10);
        set_energy(&stack, 30);
        assert_eq!(energy_of(&through_a_pouch(stack, items)), 30);
        assert_eq!(energy_of(&through_a_pouch(engine(1, 99), items)), 99);
        assert_eq!(energy_of(&through_a_pouch(engine(2, 5), items)), 5);
        assert_eq!(items.encoder_cache().len(), 1, "only the save");
    });
}

/// A stack in a text is encoded each time the text is written, and never before.
#[test]
fn a_shown_stack_is_encoded_when_its_text_is_written() {
    with_engines(by_serial(), |items| {
        let stack = engine(1, 10);
        let live = encoding_live(|| encode_components(&stack, items)).unwrap();
        let write = encode_components_when_written(&stack, items, &live).unwrap();
        let written = || write().unwrap().get(ENGINE).and_then(|v| Engine.decode(v));
        set_energy(&stack, 20);
        assert_eq!(items.encoder_cache().len(), 0);
        assert_eq!(encoding_live(written), Some((1, 20)));
        assert_eq!(items.encoder_cache().len(), 0);
        assert_eq!(written(), Some((1, 20)));
        set_energy(&stack, 30);
        assert_eq!(written(), Some((1, 20)));
        assert_eq!(saved(&stack, items), 20, "a save finds the written form");
        assert_eq!(encoding_live(written), Some((1, 30)));
    });
    let stack = engine(1, 10);
    let live = encode_components(&stack, &Items::default()).unwrap();
    assert!(encode_components_when_written(&stack, &Items::default(), &live).is_none());
}
