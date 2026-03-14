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

    /// VERIFIED: Battery status response to QueryBatteryStatus (06 b0).
    /// Levels are on a 0–8 scale (8 = full).
    /// charging: byte[2] == 0x01 means the headset is on charge.
    BatteryStatus { headset: u8, bay: u8, charging: bool },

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
            // VERIFIED: response to QueryBatteryStatus (06 b0).
            // byte[2]: charging state (0x01 = charging).
            // byte[6]: headset battery level (0–8 scale).
            // byte[7]: bay battery level (0–8 scale).
            (0x06, 0xb0) => Some(HeadsetEvent::BatteryStatus {
                headset: buf[6].min(8),
                bay: buf[7].min(8),
                charging: buf[2] == 0x01,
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
