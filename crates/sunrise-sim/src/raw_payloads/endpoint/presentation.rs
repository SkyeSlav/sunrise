//! `PlayerRef::send_presentation`: budgets, encodes and prepares one typed list as one atomic enqueue.
use super::{Endpoint, PACKET_BUNDLE_LIMIT, Prepared, PreparedSend, preflight};
use crate::raw_payloads::{Side, connection::Epoch};
use mod_api::{
    PayloadId, PayloadSendError, PresentationSend, SendPresentationError, Text,
    text::{TextClick, TextContent, TextHover, TextNbtSource, TextObject},
};
use std::sync::Arc;
use sunrise_core::nbt::{self, Tag};
use sunrise_protocol::{connection::Framing, payload_negotiation::Phase};

impl Endpoint {
    /// Validate a bounded list of presentation sends and prepare it as one atomic enqueue.
    /// The count cap is checked first. Budgets run before encoding, then encoded lengths are
    /// re-checked against capacity. The reservation is atomic enqueue, not delivery.
    pub fn prepare_presentation(
        &self,
        epoch: &Arc<Epoch>,
        sends: &[PresentationSend],
        bundle: bool,
    ) -> Result<Prepared, SendPresentationError> {
        if sends.len() > PACKET_BUNDLE_LIMIT {
            return Err(SendPresentationError::ListTooLong { len: sends.len() });
        }
        if self.side() != Side::Server {
            return Err(SendPresentationError::Client);
        }
        if !epoch.active() || epoch.phase != Phase::Play {
            return Err(SendPresentationError::NoConnection);
        }
        if sends.is_empty() {
            return Ok(Prepared::Frame(Box::new(EmptyPrepared)));
        }
        let admission = self
            .output
            .admit(
                epoch.phase,
                &PayloadId(presentation_label(&sends[0]).into()),
            )
            .map_err(|error| map_send_error(error, 0))?;
        check_presentation_budgets(admission.framing(), admission.capacity(), sends, bundle)?;
        let encoded = encode_presentation(sends)?;
        check_encoded_presentation(admission.framing(), admission.capacity(), &encoded, bundle)?;
        let delimiter = presentation_delimiter(bundle, encoded.len());
        admission
            .prepare_packets(
                delimiter,
                encoded
                    .into_iter()
                    .enumerate()
                    .map(|(index, (id, body))| (index, id, body))
                    .collect(),
            )
            .map(Prepared::Frame)
            .map_err(|(index, error)| map_send_error(error, index))
    }
}

const PACKET_ID_BUDGET: usize = 5;
const TEXT_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 32;
const FIXED_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 16;
const SOUND_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 64;
const STOP_SOUND_PACKET_OVERHEAD: usize = PACKET_ID_BUDGET + 32;
const BUNDLE_DELIMITER_BUDGET: usize = 4;
const TEXT_NODE_OVERHEAD: usize = 64;
const STRING_OVERHEAD: usize = 8;
const TAG_NODE_OVERHEAD: usize = 16;

fn presentation_label(send: &PresentationSend) -> &'static str {
    match send {
        PresentationSend::SystemChat { .. } => "minecraft:system_chat",
        PresentationSend::ActionBar(_) => "minecraft:set_action_bar_text",
        PresentationSend::Title(_) => "minecraft:set_title_text",
        PresentationSend::Subtitle(_) => "minecraft:set_subtitle_text",
        PresentationSend::ClearTitles { .. } => "minecraft:clear_titles",
        PresentationSend::TitlesAnimation { .. } => "minecraft:set_titles_animation",
        PresentationSend::TabList { .. } => "minecraft:tab_list",
        PresentationSend::Sound { .. } => "minecraft:sound",
        PresentationSend::StopSound { .. } => "minecraft:stop_sound",
        _ => unreachable!("presentation variant"),
    }
}

fn check_presentation_budgets(
    framing: Framing,
    capacity: usize,
    sends: &[PresentationSend],
    bundle: bool,
) -> Result<(), SendPresentationError> {
    let mut aggregate: usize = if bundle && sends.len() >= 2 {
        BUNDLE_DELIMITER_BUDGET
    } else {
        0
    };
    for (index, send) in sends.iter().enumerate() {
        let estimated = estimate_presentation(send, index)?;
        preflight(
            framing,
            capacity,
            estimated,
            &PayloadId(presentation_label(send).into()),
        )
        .map_err(|error| map_send_error(error, index))?;
        aggregate = aggregate
            .checked_add(estimated)
            .ok_or(SendPresentationError::Backpressure)?;
    }
    if aggregate > capacity {
        return Err(SendPresentationError::Backpressure);
    }
    Ok(())
}

fn check_encoded_presentation(
    framing: Framing,
    capacity: usize,
    encoded: &[(PayloadId, Vec<u8>)],
    bundle: bool,
) -> Result<(), SendPresentationError> {
    let mut aggregate: usize = if bundle && encoded.len() >= 2 {
        BUNDLE_DELIMITER_BUDGET
    } else {
        0
    };
    for (index, (id, body)) in encoded.iter().enumerate() {
        preflight(framing, capacity, body.len(), id)
            .map_err(|error| map_send_error(error, index))?;
        aggregate = aggregate
            .checked_add(body.len())
            .ok_or(SendPresentationError::Backpressure)?;
    }
    if aggregate > capacity {
        return Err(SendPresentationError::Backpressure);
    }
    Ok(())
}

fn add_estimate(total: usize, value: usize) -> Result<usize, SendPresentationError> {
    total
        .checked_add(value)
        .ok_or(SendPresentationError::Backpressure)
}

fn mul_estimate(value: usize, factor: usize) -> Result<usize, SendPresentationError> {
    value
        .checked_mul(factor)
        .ok_or(SendPresentationError::Backpressure)
}

fn estimate_string(value: &str) -> Result<usize, SendPresentationError> {
    let mut total = STRING_OVERHEAD;
    for character in value.chars() {
        let bytes = if character == '\0' {
            2
        } else if (character as u32) > 0xFFFF {
            6
        } else {
            character.len_utf8()
        };
        total = add_estimate(total, bytes)?;
    }
    Ok(total)
}

fn estimate_presentation(
    send: &PresentationSend,
    index: usize,
) -> Result<usize, SendPresentationError> {
    match send {
        PresentationSend::SystemChat { text, .. } => {
            let total = add_estimate(TEXT_PACKET_OVERHEAD, 1)?;
            add_estimate(total, text_estimate(text)?)
        }
        PresentationSend::ActionBar(text)
        | PresentationSend::Title(text)
        | PresentationSend::Subtitle(text) => {
            add_estimate(TEXT_PACKET_OVERHEAD, text_estimate(text)?)
        }
        PresentationSend::ClearTitles { .. } => add_estimate(FIXED_PACKET_OVERHEAD, 1),
        PresentationSend::TitlesAnimation { .. } => add_estimate(FIXED_PACKET_OVERHEAD, 12),
        PresentationSend::TabList { header, footer } => {
            let total = add_estimate(TEXT_PACKET_OVERHEAD, text_estimate(header)?)?;
            add_estimate(total, text_estimate(footer)?)
        }
        PresentationSend::Sound {
            sound,
            position,
            volume,
            pitch,
            ..
        } => {
            if !position.iter().all(|value| value.is_finite())
                || !volume.is_finite()
                || !pitch.is_finite()
            {
                return Err(SendPresentationError::InvalidSound { index });
            }
            add_estimate(SOUND_PACKET_OVERHEAD, estimate_string(sound.as_str())?)
        }
        PresentationSend::StopSound { sound, .. } => {
            let mut total = STOP_SOUND_PACKET_OVERHEAD;
            if let Some(sound) = sound {
                total = add_estimate(total, estimate_string(sound.as_str())?)?;
            }
            Ok(total)
        }
        _ => unreachable!("presentation variant"),
    }
}

fn text_estimate(root: &Text) -> Result<usize, SendPresentationError> {
    let mut total = 0usize;
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        total = add_estimate(total, TEXT_NODE_OVERHEAD)?;
        match &node.content {
            TextContent::Literal(value) | TextContent::Keybind(value) => {
                total = add_estimate(total, estimate_string(value)?)?;
            }
            TextContent::Translatable { key, fallback, .. } => {
                total = add_estimate(total, estimate_string(key)?)?;
                if let Some(fallback) = fallback {
                    total = add_estimate(total, estimate_string(fallback)?)?;
                }
            }
            TextContent::Selector { pattern, .. } => {
                total = add_estimate(total, estimate_string(pattern)?)?;
            }
            TextContent::Score { name, objective } => {
                total = add_estimate(total, estimate_string(name)?)?;
                total = add_estimate(total, estimate_string(objective)?)?;
            }
            TextContent::Nbt { path, source, .. } => {
                total = add_estimate(total, estimate_string(path)?)?;
                let source = match source {
                    TextNbtSource::Block(value)
                    | TextNbtSource::Entity(value)
                    | TextNbtSource::Storage(value) => value,
                };
                total = add_estimate(total, estimate_string(source)?)?;
            }
            TextContent::Object(object) => match object {
                TextObject::Player { profile, .. } => {
                    if let Some(name) = &profile.name {
                        total = add_estimate(total, estimate_string(name)?)?;
                    }
                    for property in &profile.properties {
                        total = add_estimate(total, estimate_string(&property.name)?)?;
                        total = add_estimate(total, estimate_string(&property.value)?)?;
                        if let Some(signature) = &property.signature {
                            total = add_estimate(total, estimate_string(signature)?)?;
                        }
                        total = add_estimate(total, tag_estimate(&property.metadata)?)?;
                    }
                    total = add_estimate(total, tag_estimate(&profile.metadata)?)?;
                }
                TextObject::Atlas { atlas, sprite, .. } => {
                    total = add_estimate(total, estimate_string(atlas)?)?;
                    total = add_estimate(total, estimate_string(sprite)?)?;
                }
            },
        }
        if let Some(color) = &node.style.color {
            total = add_estimate(total, estimate_string(color)?)?;
        }
        if let Some(click) = &node.style.click {
            match click {
                TextClick::OpenUrl(value)
                | TextClick::SuggestCommand(value)
                | TextClick::RunCommand(value)
                | TextClick::CopyToClipboard(value) => {
                    total = add_estimate(total, estimate_string(value)?)?;
                }
                TextClick::ShowDialog(tag) => {
                    total = add_estimate(total, tag_estimate(tag)?)?;
                }
                TextClick::ChangePage(_) => {}
                TextClick::Custom { id, payload } => {
                    total = add_estimate(total, estimate_string(id)?)?;
                    if let Some(payload) = payload {
                        total = add_estimate(total, tag_estimate(payload)?)?;
                    }
                }
            }
        }
        if let Some(hover) = &node.style.hover {
            match hover {
                TextHover::Text(_) => {}
                TextHover::Item { id, components, .. } => {
                    total = add_estimate(total, estimate_string(id)?)?;
                    if let Some(components) = components {
                        total = add_estimate(total, tag_estimate(components)?)?;
                    }
                }
                TextHover::Entity { kind, .. } => {
                    total = add_estimate(total, estimate_string(kind)?)?;
                }
            }
        }
        if let Some(insertion) = &node.style.insertion {
            total = add_estimate(total, estimate_string(insertion)?)?;
        }
        if let Some(font) = &node.style.font {
            total = add_estimate(total, estimate_string(font)?)?;
        }
        total = add_estimate(total, tag_estimate(&node.style.metadata)?)?;
        total = add_estimate(total, tag_estimate(&node.metadata)?)?;
        node.visit_children(|child| pending.push(child));
    }
    Ok(total)
}

fn tag_estimate(root: &Tag) -> Result<usize, SendPresentationError> {
    let mut total = 0usize;
    let mut pending = vec![root];
    while let Some(tag) = pending.pop() {
        total = add_estimate(total, TAG_NODE_OVERHEAD)?;
        match tag {
            Tag::String(text) => {
                total = add_estimate(total, text.modified_utf8_len())?;
            }
            Tag::ByteArray(bytes) => {
                total = add_estimate(total, bytes.len())?;
            }
            Tag::List(items) => {
                total = add_estimate(total, mul_estimate(items.len(), 5)?)?;
                pending.extend(items.iter());
            }
            Tag::Compound(compound) => {
                for (key, value) in compound {
                    total = add_estimate(total, key.modified_utf8_len())?;
                    pending.push(value);
                }
            }
            Tag::IntArray(values) => {
                total = add_estimate(total, mul_estimate(values.len(), 4)?)?;
            }
            Tag::LongArray(values) => {
                total = add_estimate(total, mul_estimate(values.len(), 8)?)?;
            }
            Tag::End
            | Tag::Byte(_)
            | Tag::Short(_)
            | Tag::Int(_)
            | Tag::Long(_)
            | Tag::Float(_)
            | Tag::Double(_) => {}
        }
    }
    Ok(total)
}

/// The reservation for an accepted empty packet list: publishes nothing.
struct EmptyPrepared;
impl PreparedSend for EmptyPrepared {
    fn publish(self: Box<Self>) -> Result<(), PayloadSendError> {
        Ok(())
    }
}

fn map_send_error(error: PayloadSendError, index: usize) -> SendPresentationError {
    match error {
        PayloadSendError::Backpressure => SendPresentationError::Backpressure,
        PayloadSendError::FrameTooLarge { size, limit, .. } => {
            SendPresentationError::FrameTooLarge { index, size, limit }
        }
        PayloadSendError::Disconnected => SendPresentationError::NoConnection,
        other => {
            log::warn!("Sunrise: presentation send {index} was refused: {other:?}");
            SendPresentationError::NoConnection
        }
    }
}

fn presentation_delimiter(bundle: bool, len: usize) -> Option<Vec<u8>> {
    (bundle && len >= 2).then(|| {
        sunrise_protocol::packets::play::Clientbound::BundleDelimiter(
            sunrise_protocol::packets::Empty,
        )
        .encode()
    })
}

fn text_tag(text: &Text, index: usize) -> Result<Tag, SendPresentationError> {
    let component = crate::api_text::to_serialized_engine(text)
        .map_err(|_| SendPresentationError::InvalidText { index })?;
    let tag = crate::lan::data::component_nbt(&component.component());
    // The packet writer sends `Tag::End` for a tag past this depth, which the client refuses.
    if !nbt::within_write_depth(&tag, nbt::Limits::unlimited_heap().max_depth) {
        return Err(SendPresentationError::InvalidText { index });
    }
    Ok(tag)
}

fn encode_presentation(
    sends: &[PresentationSend],
) -> Result<Vec<(PayloadId, Vec<u8>)>, SendPresentationError> {
    let mut encoded = Vec::with_capacity(sends.len());
    for (index, send) in sends.iter().enumerate() {
        let body = encode_presentation_send(send, index)?;
        encoded.push((PayloadId(presentation_label(send).into()), body));
    }
    Ok(encoded)
}

fn encode_presentation_send(
    send: &PresentationSend,
    index: usize,
) -> Result<Vec<u8>, SendPresentationError> {
    use sunrise_protocol::packets::play::{self, Clientbound};
    let body = match send {
        PresentationSend::SystemChat { text, overlay } => {
            let content = text_tag(text, index)?;
            Clientbound::SystemChat(play::SystemChat {
                content,
                overlay: *overlay,
            })
        }
        PresentationSend::ActionBar(text) => Clientbound::SetActionBarText(play::Text {
            text: text_tag(text, index)?,
        }),
        PresentationSend::Title(text) => Clientbound::SetTitleText(play::Text {
            text: text_tag(text, index)?,
        }),
        PresentationSend::Subtitle(text) => Clientbound::SetSubtitleText(play::Text {
            text: text_tag(text, index)?,
        }),
        PresentationSend::ClearTitles { reset_timings } => Clientbound::ClearTitles(play::Bool1 {
            value: *reset_timings,
        }),
        PresentationSend::TitlesAnimation {
            fade_in,
            stay,
            fade_out,
        } => Clientbound::SetTitlesAnimation(play::TitlesAnimation {
            fade_in: *fade_in,
            stay: *stay,
            fade_out: *fade_out,
        }),
        PresentationSend::TabList { header, footer } => Clientbound::TabList(play::TabList {
            header: text_tag(header, index)?,
            footer: text_tag(footer, index)?,
        }),
        PresentationSend::Sound {
            sound,
            source,
            position,
            volume,
            pitch,
            seed,
        } => {
            if !position.iter().all(|value| value.is_finite())
                || !volume.is_finite()
                || !pitch.is_finite()
            {
                return Err(SendPresentationError::InvalidSound { index });
            }
            Clientbound::Sound(play::Sound {
                sound: (-1, Some((sound.to_string(), None))),
                source: source.index() as i32,
                x: (position[0] * 8.0) as i32,
                y: (position[1] * 8.0) as i32,
                z: (position[2] * 8.0) as i32,
                volume: *volume,
                pitch: *pitch,
                seed: *seed,
            })
        }
        PresentationSend::StopSound { sound, source } => Clientbound::StopSound(play::StopSound {
            source: source.as_ref().map(|source| source.index() as i32),
            sound: sound.as_ref().map(|sound| sound.to_string()),
        }),
        _ => unreachable!("presentation variant"),
    };
    Ok(body.encode())
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use mod_api::{Identifier, SoundSource};

    fn clear_titles(reset_timings: bool) -> PresentationSend {
        PresentationSend::ClearTitles { reset_timings }
    }

    #[test]
    fn valid_typed_list_encodes_in_order_and_bundle_choice() {
        let sends = [
            clear_titles(true),
            PresentationSend::SystemChat {
                text: Text::literal("hello"),
                overlay: false,
            },
            PresentationSend::StopSound {
                sound: Some(Identifier::parse("minecraft:block.stone.place").unwrap()),
                source: Some(SoundSource::Blocks),
            },
        ];
        let encoded = encode_presentation(&sends).unwrap();
        assert_eq!(encoded.len(), 3);
        assert_eq!(encoded[0].0.0, "minecraft:clear_titles");
        assert_eq!(encoded[1].0.0, "minecraft:system_chat");
        assert_eq!(encoded[2].0.0, "minecraft:stop_sound");
        let other = encode_presentation(&[clear_titles(false)]).unwrap();
        assert_ne!(encoded[0].1, other[0].1);
        assert!(presentation_delimiter(true, 2).is_some());
        assert!(presentation_delimiter(true, 1).is_none());
        assert!(presentation_delimiter(false, 2).is_none());
        let delimiter = presentation_delimiter(true, 2).unwrap();
        assert_eq!(
            delimiter,
            sunrise_protocol::packets::play::Clientbound::BundleDelimiter(
                sunrise_protocol::packets::Empty,
            )
            .encode()
        );
    }

    #[test]
    fn oversized_estimate_refuses_before_encode_with_index() {
        let huge = PresentationSend::SystemChat {
            text: Text::literal("x".repeat(3_000_000)),
            overlay: false,
        };
        let sends = [clear_titles(true), huge];
        assert!(matches!(
            check_presentation_budgets(Framing::Network(None), usize::MAX, &sends, false),
            Err(SendPresentationError::FrameTooLarge { index: 1, .. })
        ));
    }

    #[test]
    fn aggregate_budget_refuses_backpressure() {
        let one = estimate_presentation(&clear_titles(true), 0).unwrap();
        let capacity = one + one / 2;
        let sends = [clear_titles(true), clear_titles(true)];
        assert_eq!(
            check_presentation_budgets(Framing::Memory, capacity, &sends, false),
            Err(SendPresentationError::Backpressure)
        );
    }

    #[test]
    fn invalid_sound_refuses_before_encode_at_index() {
        let sends = [
            clear_titles(true),
            PresentationSend::Sound {
                sound: Identifier::parse("minecraft:block.stone.place").unwrap(),
                source: SoundSource::Blocks,
                position: [0.0, 64.0, 0.0],
                volume: 1.0,
                pitch: f32::NAN,
                seed: 0,
            },
        ];
        assert_eq!(
            check_presentation_budgets(Framing::Memory, usize::MAX, &sends, false),
            Err(SendPresentationError::InvalidSound { index: 1 })
        );
        assert_eq!(
            encode_presentation(&sends).unwrap_err(),
            SendPresentationError::InvalidSound { index: 1 }
        );
    }

    #[test]
    fn invalid_text_refuses_at_index() {
        let mut bad = Text::literal("x");
        bad.metadata = sunrise_core::nbt::Tag::Int(7);
        let sends = [clear_titles(true), PresentationSend::ActionBar(bad)];
        assert_eq!(
            encode_presentation(&sends).unwrap_err(),
            SendPresentationError::InvalidText { index: 1 }
        );
    }

    #[test]
    fn text_too_deep_for_the_packet_writer_refuses_at_index() {
        let mut deep = Text::literal("x");
        for _ in 0..400 {
            deep = Text::literal("x").append(deep);
        }
        let sends = [clear_titles(true), PresentationSend::Title(deep)];
        assert_eq!(
            encode_presentation(&sends).unwrap_err(),
            SendPresentationError::InvalidText { index: 1 }
        );
    }

    #[test]
    fn empty_list_is_accepted_and_stages_nothing() {
        assert_eq!(
            check_presentation_budgets(Framing::Network(None), 0, &[], false),
            Ok(())
        );
        assert!(encode_presentation(&[]).unwrap().is_empty());
        assert!(presentation_delimiter(true, 0).is_none());
    }
}
