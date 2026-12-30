//! Owned data for client play-packet submission; protocol decoding stays in the game.

use crate::{Identifier, SoundSource, Text};

/// A serverbound play packet encoded in the connected game's vanilla protocol.
///
/// The game resolves the type name and validates its body once at submission. The packet
/// reserves outgoing credit and can publish only after the current root transaction
/// commits and any covering packet holds release it. A phase change or disconnect
/// before publication cancels it. Registered and engine-reserved custom payload
/// channels require their payload/service API instead.
/// This is not a connection or protocol implementation; submission applies no local effects.
/// Typed play packets are built from a [`PlayPacketRequest`](crate::PlayPacketRequest) by
/// [`NetworkClientHost::build_play_packet`](crate::prelude::NetworkClientHost::build_play_packet).
/// A `container_click`, whose carried stacks the game hashes, is built by
/// [`NetworkClientHost::container_click`](crate::prelude::NetworkClientHost::container_click).
/// Signed chat, signed commands and chat sessions have no typed builders:
/// ```compile_fail
/// mod_vocab::ServerboundPlayPacket::chat("hello");
/// ```
/// ```compile_fail
/// mod_vocab::ServerboundPlayPacket::chat_command_signed("help");
/// ```
/// ```compile_fail
/// mod_vocab::ServerboundPlayPacket::chat_session_update();
/// ```
// no wire: the local submission envelope carries an already-encoded vanilla body.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ServerboundPlayPacket {
    /// Packet type, for example `minecraft:pong` or `minecraft:custom_payload`.
    pub id: Identifier,
    /// Vanilla packet body, without the packet id, length prefix or compression framing.
    pub body: Vec<u8>,
}

impl ServerboundPlayPacket {
    /// Construct a packet envelope; the game validates the body when it is submitted.
    pub fn new(id: Identifier, body: Vec<u8>) -> Self {
        Self { id, body }
    }
}

/// One presentation-only clientbound play packet sent to a player.
///
/// This is a bounded typed set; no variant carries a packet name plus raw body bytes,
/// a custom-payload escape hatch, or any other raw-bytes path. Payloads use the payload
/// API instead. Nothing is applied on the server.
// no wire: the local submission envelope carries typed values encoded by the game.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PresentationSend {
    /// Show a chat message to the player.
    SystemChat {
        /// Message text.
        text: Text,
        /// Whether to show above the hotbar instead of in chat.
        overlay: bool,
    },
    /// Set the action bar text.
    ActionBar(Text),
    /// Show a title.
    Title(Text),
    /// Show a subtitle.
    Subtitle(Text),
    /// Clear the current title and subtitle.
    ClearTitles {
        /// Whether to also reset title timings.
        reset_timings: bool,
    },
    /// Set title fade-in, stay and fade-out timings.
    TitlesAnimation {
        /// Fade-in ticks.
        fade_in: i32,
        /// Stay ticks.
        stay: i32,
        /// Fade-out ticks.
        fade_out: i32,
    },
    /// Set the tab list header and footer.
    TabList {
        /// Header text.
        header: Text,
        /// Footer text.
        footer: Text,
    },
    /// Play a sound at a fixed world position.
    Sound {
        /// Sound identifier.
        sound: Identifier,
        /// Sound source category.
        source: SoundSource,
        /// World position.
        position: [f64; 3],
        /// Sound volume.
        volume: f32,
        /// Sound pitch.
        pitch: f32,
        /// Random seed.
        seed: i64,
    },
    /// Stop a sound or a sound source.
    StopSound {
        /// Sound identifier to stop, or all sounds when absent.
        sound: Option<Identifier>,
        /// Sound source category to stop, or all sources when absent.
        source: Option<SoundSource>,
    },
}

/// Why a list of presentation sends was not sent. The whole list is checked before the first send, so any refusal sends nothing and names the refused index.
// no wire: returned locally by the player presentation service.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendPresentationError {
    /// Called on a client; presentation sends are sent from the server.
    Client,
    /// The host has no game; distinct from wrong side.
    NoBackend,
    /// The handle no longer names a listed player.
    Stale,
    /// The player has no connection to send on, as a fake player does not.
    NoConnection,
    /// A text value could not be converted for encoding.
    InvalidText {
        /// Index of the refused send in the list.
        index: usize,
    },
    /// A sound field is non-finite or otherwise invalid.
    InvalidSound {
        /// Index of the refused send in the list.
        index: usize,
    },
    /// The list exceeds 4096 sends bundled or not. Checked before any validation.
    ListTooLong {
        /// How many sends the list carried.
        len: usize,
    },
    /// No outgoing resource credit remains; nothing was queued.
    Backpressure,
    /// A send exceeds this connection's framing bound.
    FrameTooLarge {
        /// Index of the refused send in the list.
        index: usize,
        /// Encoded bytes at the refused framing stage.
        size: u64,
        /// Maximum bytes accepted at that stage.
        limit: u64,
    },
}

impl crate::NoBackend for SendPresentationError {
    fn no_backend() -> Self {
        Self::NoBackend
    }
    fn wrong_side() -> Self {
        Self::Client
    }
}

/// Why the client could not submit a play packet.
// no wire: returned locally by the client packet service.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendPacketError {
    /// There is no server connection.
    NotConnected,
    /// The player has not joined, or the connection is reconfiguring.
    NotInPlay,
    /// The channel belongs to a registered payload or an engine service. Use its
    /// payload/service API rather than bypassing negotiation through raw packets.
    ProtectedPayload {
        /// The protected custom-payload channel.
        id: crate::PayloadId,
    },
    /// No outgoing resource credit remains; nothing was queued.
    Backpressure,
    /// The encoded or uncompressed packet exceeds this physical connection's framing bound.
    FrameTooLarge {
        /// Packet bytes at the refused framing stage.
        size: u64,
        /// Maximum bytes accepted at that stage.
        limit: u64,
    },
    /// The physical encoder could not prepare the packet.
    EncodeFailed {
        /// The encoder's diagnostic.
        message: String,
    },
    /// This protocol has no serverbound packet with the given type name.
    UnknownPacket {
        /// The submitted type name.
        id: Identifier,
    },
    /// The body does not decode completely as the named play packet.
    InvalidBody,
    /// A custom payload exceeds vanilla's size limit.
    PayloadTooLarge {
        /// Number of payload bytes, excluding the channel name.
        size: u64,
        /// Maximum number of payload bytes vanilla accepts.
        limit: u64,
    },
}

/// Opaque identity of a mod's packet hold for one physical play incarnation.
// no wire: only the issuing connection's local hold table resolves this ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// exhaustive: the private field prevents mods constructing or destructuring the id
pub struct HoldId(pub(crate) u64);
impl HoldId {
    /// Construct an identity for the game implementation.
    // hidden: game-side identity construction
    #[doc(hidden)]
    pub fn new(value: u64) -> Self {
        Self(value)
    }
}

/// Why a hold operation was refused.
// no wire: returned locally by packet-hold operations.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HoldError {
    /// The Host call is unavailable, or no joined physical play connection is available to start a hold.
    NoWorld,
    /// The call has no owning native mod.
    NoOwner,
    /// The hold ended or does not belong to the current play incarnation.
    Unknown,
    /// The hold belongs to another mod. Nothing changed.
    WrongOwner,
    /// Publication failed. The rest of the newly unblocked prefix was discarded.
    /// A closed connection or protocol change also invalidates the other holds on it.
    Send {
        /// Packets successfully published before the failure.
        sent: usize,
        /// The existing packet service's refusal.
        error: SendPacketError,
    },
}
impl crate::NoBackend for HoldError {
    fn no_backend() -> Self {
        Self::NoWorld
    }
}

/// Why a client mod's `disconnect` was refused.
// no wire: returned locally by the client disconnect operation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DisconnectError {
    /// No server or world is joined: there is nothing to leave.
    Unavailable,
    /// The reason exceeds the text boundary's size or nesting limits.
    Text(crate::TextFormError),
}

impl From<crate::TextFormError> for DisconnectError {
    fn from(error: crate::TextFormError) -> Self {
        Self::Text(error)
    }
}

impl crate::NoBackend for DisconnectError {
    /// No game: nothing is joined.
    fn no_backend() -> Self {
        Self::Unavailable
    }
}
