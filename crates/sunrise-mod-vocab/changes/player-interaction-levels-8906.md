# Player interaction checks across levels

`PlayerRef::may_interact` uses the level in place for its border and spawn protection, including when the named player is in another level. `PlayerRef::may_use_item_at` grants the `mayBuild` ability immediately and reads the named player's level for adventure placement predicates. A cross-level predicate returns `None` when it needs an unavailable block or live block-entity read.
