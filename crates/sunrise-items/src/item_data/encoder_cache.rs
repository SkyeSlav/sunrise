//! `EncoderCache`: the encoded form of recently saved component values.
use super::*;
use mod_vocab::{__private::first_shared_value, ComponentType, EncodingKey};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, OnceLock, PoisonError};
use sunrise_core::fast_hash::FxHashMap;

/// `DataComponents.ENCODER_CACHE`'s size.
const CAPACITY: usize = 512;

/// The built-in components registered with `DataComponentType.Builder.cacheEncoding`, sorted.
const CACHED_BUILT_INS: [&str; 54] = [
    "minecraft:attack_range",
    "minecraft:attribute_modifiers",
    "minecraft:banner_patterns",
    "minecraft:bees",
    "minecraft:block_state",
    "minecraft:block_transformer",
    "minecraft:blocks_attacks",
    "minecraft:break_sound",
    "minecraft:bundle_contents",
    "minecraft:can_break",
    "minecraft:can_place_on",
    "minecraft:charged_projectiles",
    "minecraft:consumable",
    "minecraft:container",
    "minecraft:custom_name",
    "minecraft:damage_resistant",
    "minecraft:death_protection",
    "minecraft:debug_stick_state",
    "minecraft:enchantable",
    "minecraft:enchantments",
    "minecraft:equippable",
    "minecraft:firework_explosion",
    "minecraft:fireworks",
    "minecraft:food",
    "minecraft:instrument",
    "minecraft:item_model",
    "minecraft:item_name",
    "minecraft:kinetic_weapon",
    "minecraft:lodestone_tracker",
    "minecraft:lore",
    "minecraft:map_decorations",
    "minecraft:piercing_weapon",
    "minecraft:pot_decorations",
    "minecraft:potion_contents",
    "minecraft:potion_duration_scale",
    "minecraft:profile",
    "minecraft:provides_banner_patterns",
    "minecraft:provides_trim_material",
    "minecraft:recipes",
    "minecraft:repairable",
    "minecraft:sign_text_back",
    "minecraft:sign_text_front",
    "minecraft:stored_enchantments",
    "minecraft:sulfur_cube_content",
    "minecraft:suspicious_stew_effects",
    "minecraft:tool",
    "minecraft:tooltip_display",
    "minecraft:tooltip_style",
    "minecraft:trim",
    "minecraft:use_cooldown",
    "minecraft:use_remainder",
    "minecraft:weapon",
    "minecraft:writable_book_content",
    "minecraft:written_book_content",
];

/// The cached components that hold stacks.
const HOLD_STACKS: [&str; 4] = [
    "minecraft:bundle_contents",
    "minecraft:charged_projectiles",
    "minecraft:container",
    "minecraft:pot_decorations",
];

static COMPONENT_TYPES: OnceLock<Vec<ComponentType>> = OnceLock::new();

std::thread_local! {
    static LIVE: Cell<bool> = const { Cell::new(false) };
    #[cfg(any(test, feature = "test-support"))]
    static TEST_TYPES: std::cell::RefCell<Option<Vec<ComponentType>>> =
        const { std::cell::RefCell::new(None) };
}

/// Freeze the registered component types that the encoder cache treats apart.
pub fn install_component_types(mut types: Vec<ComponentType>) {
    types.retain(|known| known.cached_encoding || known.encoding_key != EncodingKey::default());
    if !types.is_empty() {
        let _ = COMPONENT_TYPES.set(types);
    }
}

fn with_registered<R>(read: impl FnOnce(&[ComponentType]) -> R) -> R {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(types) = TEST_TYPES.with_borrow(Clone::clone) {
        return read(&types);
    }
    read(COMPONENT_TYPES.get().map_or(&[], Vec::as_slice))
}

/// Run `f` with `types` as this thread's registered component types.
#[cfg(any(test, feature = "test-support"))]
pub fn with_component_types_for_tests<R>(types: Vec<ComponentType>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Vec<ComponentType>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_TYPES.set(self.0.take());
        }
    }
    let _restore = Restore(TEST_TYPES.replace(Some(types)));
    f()
}

/// Run `f` with `types` as this thread's components registered with `cached_encoding`.
#[cfg(any(test, feature = "test-support"))]
pub fn with_cached_encodings_for_tests<R>(
    types: &[(&str, EncodingKey)],
    f: impl FnOnce() -> R,
) -> R {
    let cached = |(id, key): &(&str, EncodingKey)| {
        ComponentType::new(*id)
            .encoding_key(key.clone())
            .cached_encoding()
    };
    with_component_types_for_tests(types.iter().map(cached).collect(), f)
}

/// Run `f`, which encodes stacks where Java reads them without saving: they are written as they
/// are now, and the encoder cache is neither read nor filled.
pub fn encoding_live<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIVE.set(self.0);
        }
    }
    let _restore = Restore(LIVE.replace(true));
    f()
}

/// Which method of a component's Java value a key stands for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    Equals,
    HashCode,
}

/// What `reads` takes of `value`.
fn key_of(value: &Tag, key: &EncodingKey, reads: Reads) -> Tag {
    let names = match reads {
        Reads::Equals => key.equals_fields(),
        Reads::HashCode => key.hash_fields(),
    };
    match (names, value) {
        (Some(names), Tag::Compound(fields)) => Tag::Compound(
            names
                .iter()
                .filter_map(|name| Some((name.as_str().into(), fields.get_str(name)?.clone())))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// What `equals` compares of the component `id`, whose value is `value`.
fn equals_key(id: &str, value: &Tag) -> Tag {
    with_registered(|types| match types.iter().find(|known| known.id == id) {
        Some(known) => key_of(value, &known.encoding_key, Reads::Equals),
        None => value.clone(),
    })
}

/// What `hashCode` takes of the component `id` of `stack`, whose value is `value`, where that is
/// not what `equals` compares.
fn hash_key(stack: &ItemStack, id: &str, value: &Tag) -> Option<Tag> {
    with_registered(|types| {
        let known = types.iter().find(|known| known.id == id)?;
        let shared = stack.data().and_then(|data| data.shared.get(id));
        let first = shared
            .filter(|_| known.encoding_key.is_hashed_at_creation())
            .map(first_shared_value);
        let value = first.as_ref().unwrap_or(value);
        Some(key_of(value, &known.encoding_key, Reads::HashCode))
    })
}

/// Whether the component `id` is registered with `cached_encoding`.
fn is_cached(id: &str) -> bool {
    with_registered(|types| {
        types
            .iter()
            .any(|known| known.cached_encoding && known.id == id)
    })
}

/// What `ItemContainerContents`' constructor hashes of `slots`, where a shared value inside can
/// change later.
pub(super) fn container_hash_key(slots: &[(u8, ItemStack)]) -> Option<Tag> {
    let changes = has_shared_components() && slots.iter().any(|(_, stack)| holds_shared(stack));
    changes.then(|| container_tag(slots, &|nested| keyed_template(nested, Reads::HashCode)))
}

/// Whether `stack`, or one inside it, holds a shared value, which can change while it is borrowed.
pub fn holds_shared(stack: &ItemStack) -> bool {
    stack.data().is_some_and(|data| {
        !data.shared.is_empty()
            || data
                .effect_templates()
                .any(|(_, inside)| holds_shared(inside))
    })
}

/// Which `DynamicOps` encoded a form. `EncoderCache.Key` compares them, so a hash and a save of
/// one value are two entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Ops {
    Nbt,
    Hash,
}

/// The value an entry was made for: Java's key refers to the object, so it changes with it.
#[derive(Debug)]
enum Cached {
    Shared(SharedComponent),
    /// The stack whose component holds other stacks, and so their shared values.
    Holder(Box<ItemStack>),
    Key(Tag),
}

#[derive(Debug)]
struct Entry<E> {
    used: u64,
    ops: Ops,
    id: Box<str>,
    value: Cached,
    encoded: E,
}

impl<E> Entry<E> {
    fn matches(&self, id: &str, find: &Find) -> bool {
        &*self.id == id
            && self.ops == find.ops
            && match &self.value {
                Cached::Shared(shared) => equals_key(id, &shared.value()) == find.key,
                Cached::Holder(stack) => {
                    holder_key(stack, id, Reads::Equals).as_ref() == Some(&find.key)
                }
                Cached::Key(cached) => cached == &find.key,
            }
    }
}

/// What finds a component's entry.
struct Find {
    ops: Ops,
    hash: u64,
    key: Tag,
}

impl Find {
    /// For the component `id` of `stack`, whose value in a [`keyed_patch`] is `value`.
    fn new(ops: Ops, stack: &ItemStack, id: &str, value: &Tag) -> Self {
        let (key, hashed) = if HOLD_STACKS.contains(&id) {
            (value.clone(), holder_key(stack, id, Reads::HashCode))
        } else {
            (equals_key(id, value), hash_key(stack, id, value))
        };
        let mut hasher = DefaultHasher::new();
        (ops, id, hashed.as_ref().unwrap_or(&key)).hash(&mut hasher);
        Self {
            ops,
            hash: hasher.finish(),
            key,
        }
    }
}

/// The `SIZE` entries used last.
#[derive(Debug)]
struct Entries<E, const SIZE: usize> {
    /// By the key's hash when the entry was made.
    by_hash: FxHashMap<u64, Vec<Entry<E>>>, // LOOKUP
    /// Last use to hash, oldest first.
    by_use: BTreeMap<u64, u64>, // ORDER: EncoderCache.cache, least recently used first
    uses: u64,
}

impl<E, const SIZE: usize> Default for Entries<E, SIZE> {
    fn default() -> Self {
        Self {
            by_hash: Default::default(),
            by_use: Default::default(),
            uses: 0,
        }
    }
}

impl<E: Clone, const SIZE: usize> Entries<E, SIZE> {
    fn get(&mut self, id: &str, find: &Find) -> Option<E> {
        let entry = self
            .by_hash
            .get_mut(&find.hash)?
            .iter_mut()
            .rev() // Guava chains a new entry first, so it answers for an older one that came to equal it.
            .find(|entry| entry.matches(id, find))?;
        self.uses += 1;
        self.by_use.remove(&entry.used);
        self.by_use.insert(self.uses, find.hash);
        entry.used = self.uses;
        Some(entry.encoded.clone())
    }

    fn insert(&mut self, stack: &ItemStack, id: &str, find: Find, encoded: E) {
        let shared = stack.data().and_then(|data| data.shared.get(id));
        let value = match shared {
            Some(shared) => Cached::Shared(shared.clone()),
            None if HOLD_STACKS.contains(&id) => Cached::Holder(Box::new(stack.clone())),
            None => Cached::Key(find.key),
        };
        self.uses += 1;
        self.by_use.insert(self.uses, find.hash);
        self.by_hash.entry(find.hash).or_default().push(Entry {
            used: self.uses,
            ops: find.ops,
            id: id.into(),
            value,
            encoded,
        });
        if self.by_use.len() > SIZE
            && let Some((used, hash)) = self.by_use.pop_first()
            && let Some(entries) = self.by_hash.get_mut(&hash)
        {
            entries.retain(|entry| entry.used != used);
            if entries.is_empty() {
                self.by_hash.remove(&hash);
            }
        }
    }
}

/// `net.minecraft.util.EncoderCache`, for the stacks one world saves. Without a shared value or a
/// registered [`EncodingKey`] equal keys encode alike, so it takes no part. The built-in
/// components that Java caches share its 512 entries.
#[derive(Debug, Default)]
pub struct EncoderCache(Mutex<Entries<Tag, CAPACITY>>);

impl EncoderCache {
    /// Whether a cached form can differ from the value, outside [`encoding_live`].
    pub fn takes_part() -> bool {
        !LIVE.get() && (has_shared_components() || with_registered(|types| !types.is_empty()))
    }

    /// Forget every encoding: another world's registries are other `RegistryOps`, so none of its
    /// saves finds them in Java.
    pub fn clear(&self) {
        *self.entries() = Entries::default();
    }

    /// How many encodings are kept.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.entries().by_use.len()
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Entries<Tag, CAPACITY>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Turn a [`keyed_patch`] of `stack` into its saved form.
    pub(super) fn encode_patch(&self, stack: &ItemStack, patch: &mut Tag) {
        self.encode_all(Ops::Nbt, stack, patch);
    }

    fn encode_all(&self, ops: Ops, stack: &ItemStack, patch: &mut Tag) {
        if let Tag::Compound(entries) = patch {
            entries.for_each_mut(|id, value| self.encode(ops, stack, &id.to_string_lossy(), value));
        }
    }

    fn encode(&self, ops: Ops, stack: &ItemStack, id: &str, value: &mut Tag) {
        if !is_cached(id) && CACHED_BUILT_INS.binary_search(&id).is_err() {
            return;
        }
        let find = Find::new(ops, stack, id, value);
        let known = self.entries().get(id, &find);
        if let Some(encoded) = known {
            *value = encoded;
            return;
        }
        if let Some(encoded) = self.encode_nested(ops, stack, id) {
            *value = encoded;
        }
        self.entries().insert(stack, id, find, value.clone());
    }

    /// The encoded form of a component that holds stacks, whose own components are cached too.
    fn encode_nested(&self, ops: Ops, stack: &ItemStack, id: &str) -> Option<Tag> {
        if !HOLD_STACKS.contains(&id) {
            return None;
        }
        let nested = |nested: &ItemStack| {
            let mut patch = keyed_patch(nested, Reads::Equals);
            if let Some(patch) = &mut patch {
                self.encode_all(ops, nested, patch);
            }
            template_tag(nested, patch)
        };
        encode_persistent_components(stack, false, &|known| known == id, &nested)?
            .get(id)
            .cloned()
    }
}

/// `ServerPlayer.containerSynchronizer`'s cache: the hashes of the 256 component values of one
/// player's slots compared last with what the client claims to see.
#[derive(Debug, Default)]
pub struct ComponentHashes(Entries<i32, 256>);

impl ComponentHashes {
    /// Replace the live hashes of components of `stack` by those Java compares: the one kept for an
    /// equal value, else that of the form the cached codec gives. `rehash` hashes the component of
    /// a stack that carries that form. False where it cannot.
    pub fn kept<'a>(
        &mut self,
        stack: &ItemStack,
        items: &crate::items::Items,
        hashes: impl IntoIterator<Item = (&'a str, &'a mut i32)>,
        mut rehash: impl FnMut(&ItemStack, &str) -> Option<i32>,
    ) -> bool {
        let Some(values) = keyed_patch(stack, Reads::Equals) else {
            return true;
        };
        let live = component_snapshot(stack);
        for (id, hash) in hashes {
            let Some(value) = values.get(id) else {
                continue;
            };
            let find = Find::new(Ops::Hash, stack, id, value);
            if let Some(kept) = self.0.get(id, &find) {
                *hash = kept;
                continue;
            }
            let mut encoded = value.clone();
            (items.encoder_cache()).encode(Ops::Hash, stack, id, &mut encoded);
            if live.as_ref().and_then(|live| live.get(id)) != Some(&encoded) {
                let form = Tag::compound([
                    ("id", Tag::String((&*stack.item).into())),
                    ("components", Tag::compound([(id, encoded)])),
                ]);
                let rehashed = crate::item_nbt::item_from_nbt_as_written(&form)
                    .and_then(|form| rehash(&form, id));
                let Some(rehashed) = rehashed else {
                    return false;
                };
                *hash = rehashed;
            }
            self.0.insert(stack, id, find, *hash);
        }
        true
    }
}

/// What `reads` takes of the component `id` of `stack`, which holds other stacks.
fn holder_key(stack: &ItemStack, id: &str, reads: Reads) -> Option<Tag> {
    keyed_patch(stack, reads)?.get(id).cloned()
}

/// The persistent patch of `stack` with its own values as they are, and only what `reads` takes of
/// those of the stacks inside it: Java's key of a component that holds stacks.
pub(super) fn keyed_patch(stack: &ItemStack, reads: Reads) -> Option<Tag> {
    let mut patch = encode_persistent_components(stack, true, &|_| true, &|nested| {
        keyed_template(nested, reads)
    })?;
    if reads == Reads::HashCode
        && let Some(hashed) = stack.data().and_then(|data| data.container.hashed())
        && let Tag::Compound(entries) = &mut patch
    {
        entries.insert("minecraft:container".into(), hashed.clone());
    }
    Some(patch)
}

/// What `reads` takes of a stack inside a component.
fn keyed_template(nested: &ItemStack, reads: Reads) -> Tag {
    let mut patch = keyed_patch(nested, reads);
    if let Some(Tag::Compound(entries)) = &mut patch {
        entries.for_each_mut(|id, value| {
            let id = id.to_string_lossy();
            let hashed = match reads {
                Reads::HashCode => hash_key(nested, &id, value),
                Reads::Equals => None,
            };
            *value = hashed.unwrap_or_else(|| equals_key(&id, value));
        });
    }
    template_tag(nested, patch)
}

#[cfg(test)]
#[path = "encoder_cache_tests.rs"]
mod tests;
