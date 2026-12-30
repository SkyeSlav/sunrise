//! `ItemContainerContents`: the stacks inside a container item.
use super::encoder_cache::container_hash_key;
use super::*;
use std::hash::{Hash, Hasher};

/// The non-empty slots of `minecraft:container`. Java hashes them once, in the constructor, so a
/// change is a new value with a hash of its own, while a copy keeps the first one's.
#[derive(Clone, Debug, Default)]
pub struct ContainerContents {
    slots: Vec<(u8, ItemStack)>,
    /// What `hashCode` read when the slots were set, where a shared value inside can change since.
    hashed: Option<Arc<Tag>>,
}

impl ContainerContents {
    /// Add a slot's stack.
    pub fn push(&mut self, slot: (u8, ItemStack)) {
        self.edit(|slots| slots.push(slot));
    }

    /// Empty every slot.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The slots alone.
    pub fn into_slots(self) -> Vec<(u8, ItemStack)> {
        self.slots
    }

    pub(super) fn edit(&mut self, edit: impl FnOnce(&mut Vec<(u8, ItemStack)>)) {
        edit(&mut self.slots);
        self.hashed = container_hash_key(&self.slots).map(Arc::new);
    }

    /// What `hashCode` reads, None where that is the slots as they are now.
    pub(super) fn hashed(&self) -> Option<&Tag> {
        self.hashed.as_deref()
    }
}

impl From<Vec<(u8, ItemStack)>> for ContainerContents {
    fn from(slots: Vec<(u8, ItemStack)>) -> Self {
        let hashed = container_hash_key(&slots).map(Arc::new);
        Self { slots, hashed }
    }
}

impl FromIterator<(u8, ItemStack)> for ContainerContents {
    fn from_iter<I: IntoIterator<Item = (u8, ItemStack)>>(slots: I) -> Self {
        Vec::from_iter(slots).into()
    }
}

impl std::ops::Deref for ContainerContents {
    type Target = [(u8, ItemStack)];
    fn deref(&self) -> &Self::Target {
        &self.slots
    }
}

impl<'a> IntoIterator for &'a ContainerContents {
    type Item = &'a (u8, ItemStack);
    type IntoIter = std::slice::Iter<'a, (u8, ItemStack)>;
    fn into_iter(self) -> Self::IntoIter {
        self.slots.iter()
    }
}

impl PartialEq for ContainerContents {
    fn eq(&self, other: &Self) -> bool {
        self.slots == other.slots
    }
}
impl Eq for ContainerContents {}

impl Hash for ContainerContents {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.slots.hash(state);
    }
}
