//! Parsing of HID IN packets (endpoint 0x84) into structured events.

/// Events received from the headset.
#[derive(Debug, Clone)]
pub enum HeadsetEvent {
    /// VERIFIED: Chat mixer fader changed.
    /// Both `game` and `chat` are in range 0–100.
    /// At the centre position both read 100.
    ChatMixChanged { game: u8, chat: u8 },

    /// VERIFIED: Wireless link status changed.
    /// Emitted by the base station when the headset powers on or off.
    /// byte[2] == 0x00 → unlinked; non-zero → linked.
    WirelessStatus { linked: bool },

    /// TODO: VERIFY packet format.
    /// Battery level 0–100, and whether the headset is on charge.
    BatteryStatus { level: u8, charging: bool },

    /// An unrecognised packet — logged for protocol debugging.
    Unknown([u8; 64]),
}

impl HeadsetEvent {
    /// Parse a raw 64-byte HID IN buffer into a HeadsetEvent.
    /// Returns `None` for empty (all-zero) packets received on timeout.
    pub fn parse(buf: &[u8; 64]) -> Option<HeadsetEvent> {
        match (buf[0], buf[1]) {
            // VERIFIED
            (0x07, 0x45) => Some(HeadsetEvent::ChatMixChanged {
                game: buf[2].min(100),
                chat: buf[3].min(100),
            }),
            // VERIFIED: wireless link state — emitted spontaneously on change (07)
            // or as a direct reply to QueryWirelessStatus (06).
            // byte[2]: 0x00 = unlinked, non-zero = linked.
            (0x06 | 0x07, 0xb7) => Some(HeadsetEvent::WirelessStatus {
                linked: buf[2] != 0x00,
            }),
            // TODO: VERIFY — byte sequence and field layout for battery response
            (0x07, 0xb1) => Some(HeadsetEvent::BatteryStatus {
                level: buf[2].min(100),
                charging: buf[3] == 0x01,
            }),
            // Ignore all-zero timeout packets
            (0x00, _) => None,
            _ => {
                let mut raw = [0u8; 64];
                raw.copy_from_slice(buf);
                Some(HeadsetEvent::Unknown(raw))
            }
        }
    }
}
