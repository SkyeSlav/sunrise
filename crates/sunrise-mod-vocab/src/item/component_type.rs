//! Custom NBT data component type registrations (`Hooks::component_types`).

/// A custom NBT data component type registered by a mod in [`crate::Hooks::component_types`].
///
/// Use [`ComponentType::new`] (or `id.into()`) for an ordinary component type, and
/// [`ComponentType::per_stack_instance_identity`] when the component carries a per-stack
/// instance identifier that must not prevent stacking or duplicate across split/clone copies.
/// [`ComponentType::shared_value`] is for a value that copies of a stack share and a mod changes
/// in place. [`ComponentType::encoding_key`] names what its Java value compares, and
/// [`ComponentType::cached_encoding`] is for one that Java saves through its encoder cache.
#[derive(Clone, Debug, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct ComponentType {
    /// Explicit `namespace:path` component ID (such as `"mymod:charge"`).
    pub id: String,
    /// Opt-in per-stack instance identity semantics:
    /// - **Stacking:** ignored by stack-merging equality (`ItemStack.isSameItemSameComponents`),
    ///   so a stack carrying this component merges with an otherwise identical stack with or
    ///   without one; damage and ordinary component differences still prevent merging.
    /// - **Copying:** preserved on whole-stack moves, ordinary copies, saves and network round
    ///   trips, and stripped only from the newly created stack on a partial split
    ///   (`ItemStack.split`) or creative middle-click clone (`Slot.safeClone`).
    /// - **Sync:** still compared by container slot listeners, remote slots, equipment change
    ///   sync and hashed-stack verification so an ID assigned without a count change reaches
    ///   the client.
    pub per_stack_instance_identity: bool,
    /// Opt-in shared mutable values, as a Java component value is one object that copies of a
    /// stack refer to:
    /// - **Identity:** setting the component, or reading it from a save or a packet, makes a new
    ///   value; every copy of that stack shares it, including the server's record of what each
    ///   client was last sent. Read it with [`ItemStack::shared`](crate::ItemStack::shared).
    /// - **In-place change:** [`SharedComponent::mutate`](crate::SharedComponent::mutate) changes
    ///   it for all of them at once, and by itself sends no slot update.
    /// - **Equality:** stacks still compare by value, so a newly set value is sent where it
    ///   differs from the last one sent.
    pub shared_value: bool,
    /// What the Java value's `equals` and `hashCode` read, the whole value unless named. The
    /// encoder cache finds a value by it, on its own with [`Self::cached_encoding`] and always
    /// inside a stack that a built-in component holds, as Java caches `minecraft:container`,
    /// `minecraft:bundle_contents` and the like. Stacking and slot updates compare the whole
    /// value whatever it names.
    pub encoding_key: EncodingKey,
    /// Opt-in `DataComponentType.Builder.cacheEncoding()`:
    /// - **Saving:** saved stacks (inventories, containers, item entities, `/data get`) write the
    ///   form first saved for an equal [`Self::encoding_key`], even after the value has changed.
    ///   Only a changed key, or the entry's loss, saves the value as it is.
    /// - **Clicks:** a client's guess at a clicked slot is compared with the hash of the form first
    ///   hashed for an equal key, so a value changed in place under the same key is no wrong guess
    ///   and is not sent.
    /// - **Lifetime:** the cache holds the 512 entries used last, shared with the built-in
    ///   components that Java caches. It survives `/reload`, starts empty with each world and is
    ///   never saved.
    /// - **Scope:** reads, packets, stacking and other slot updates use the value, and so does
    ///   [`ItemStack::to_nbt`](crate::ItemStack::to_nbt).
    pub cached_encoding: bool,
}

/// What a component's Java value compares ([`ComponentType::encoding_key`]): the fields that its
/// `equals` and `hashCode` read. They read the same ones, both of the value as it is now, unless
/// [`EncodingKey::hashed_by`] or [`EncodingKey::hashed_at_creation`] says otherwise.
#[derive(Clone, Debug, Default, PartialEq, Eq, sunrise_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct EncodingKey {
    equals: Option<Vec<String>>,
    hash: Option<Vec<String>>,
    at_creation: bool,
}

impl EncodingKey {
    /// The whole value, as a Java record compares. Also the `Default`.
    pub fn whole_value() -> Self {
        Self::default()
    }

    /// These fields of a compound value, by their saved names; one that is absent equals only
    /// another absent one. Values that differ only in other fields share one saved form. A value
    /// that is no compound is compared whole.
    pub fn fields<S: Into<String>>(fields: impl IntoIterator<Item = S>) -> Self {
        Self {
            equals: Some(fields.into_iter().map(Into::into).collect()),
            ..Self::default()
        }
    }

    /// This key for a value whose `hashCode` reads only `fields`, as `ItemStack`'s leaves out the
    /// count that its `matches` compares. The cache finds an entry by the hash its value had when
    /// it was saved, then compares the value as it is now, so a field changed in place that only
    /// `equals` reads still finds the form saved before the change. Such an entry also answers
    /// another value that equals the changed one.
    pub fn hashed_by<S: Into<String>>(mut self, fields: impl IntoIterator<Item = S>) -> Self {
        self.hash = Some(fields.into_iter().map(Into::into).collect());
        self
    }

    /// This key for a class that computes its hash once, in its constructor, while `equals` reads
    /// the value as it is now. A [`shared_value`](ComponentType::shared_value) then keeps its first
    /// hash through every [`SharedComponent::mutate`](crate::SharedComponent::mutate), so once
    /// saved it finds that form whatever changes in it. A value set anew, or read from a save or a
    /// packet, is a new object with a hash of its own. Without `shared_value` nothing changes in
    /// place, and this has no effect.
    pub fn hashed_at_creation(mut self) -> Self {
        self.at_creation = true;
        self
    }

    /// The fields that `equals` compares, None for the whole value.
    pub fn equals_fields(&self) -> Option<&[String]> {
        self.equals.as_deref()
    }

    /// The fields that `hashCode` reads, None for the whole value.
    pub fn hash_fields(&self) -> Option<&[String]> {
        self.hash.as_deref().or(self.equals_fields())
    }

    /// Whether `hashCode` is the one the value had when it was made.
    pub fn is_hashed_at_creation(&self) -> bool {
        self.at_creation
    }
}

impl ComponentType {
    /// Create an ordinary custom component type registration for `id`.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            per_stack_instance_identity: false,
            shared_value: false,
            encoding_key: EncodingKey::default(),
            cached_encoding: false,
        }
    }

    /// Mark this component type as a per-stack instance identity.
    pub fn per_stack_instance_identity(mut self) -> Self {
        self.per_stack_instance_identity = true;
        self
    }

    /// Share this component type's values between copies of a stack.
    pub fn shared_value(mut self) -> Self {
        self.shared_value = true;
        self
    }

    /// Name what this component type's Java value compares.
    pub fn encoding_key(mut self, key: EncodingKey) -> Self {
        self.encoding_key = key;
        self
    }

    /// Save this component type's values through the encoder cache.
    pub fn cached_encoding(mut self) -> Self {
        self.cached_encoding = true;
        self
    }
}

impl From<String> for ComponentType {
    fn from(id: String) -> Self {
        Self::new(id)
    }
}

impl From<&str> for ComponentType {
    fn from(id: &str) -> Self {
        Self::new(id)
    }
}
