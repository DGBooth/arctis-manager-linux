//! USB HID protocol definitions for the Arctis Nova Pro Wireless.
//!
//! All communication uses Interface 4 with 64-byte zero-padded packets.
//! HID OUT: endpoint 0x04  (host → headset)
//! HID IN:  endpoint 0x84  (headset → host)
//!
//! Byte sequences marked "VERIFIED" are confirmed from captured USB traffic.
//! Byte sequences marked "TODO: VERIFY" are inferred from HeadsetControl source
//! or common SteelSeries patterns and must be tested against the actual device.

pub const VENDOR_ID: u16 = 0x1038;
pub const PRODUCT_ID: u16 = 0x12e0;
pub const HID_INTERFACE: u8 = 4;
pub const HID_OUT_ENDPOINT: u8 = 0x04;
pub const HID_IN_ENDPOINT: u8 = 0x84;
pub const PACKET_SIZE: usize = 64;
pub const READ_TIMEOUT_MS: u64 = 100;
pub const WRITE_TIMEOUT_MS: u64 = 1000;

/// Commands sent to the headset via HID OUT (endpoint 0x04).
#[derive(Debug, Clone)]
pub enum Command {
    /// VERIFIED: Enable the chat/game fader on the headset.
    EnableChatMix,
    /// VERIFIED: Disable the chat/game fader.
    DisableChatMix,
    /// TODO: VERIFY. Sidetone level 0–128 (0 = off, 128 = max).
    SetSidetone(u8),
    /// TODO: VERIFY. Enable/disable the LED on the receiver.
    SetLed(bool),
    /// TODO: VERIFY. Auto power-off delay in minutes (0 = disabled, max 90).
    SetAutoShutoff(u8),
    /// TODO: VERIFY. Switch to a named EQ preset.
    SetEqPreset(EqPreset),
    /// TODO: VERIFY. Apply a custom 10-band EQ curve.
    SetEqCustom(EqBands),
    /// TODO: VERIFY. Enable/disable notification sounds from the headset.
    SetNotificationSound(bool),
    /// VERIFIED. Query battery status for headset and charging bay.
    /// Response: byte[6] = headset level (0–8), byte[7] = bay level (0–8),
    /// byte[2] = charging flag (0x01 = charging).
    QueryBatteryStatus,
    /// VERIFIED. Query the current wireless link state.
    /// The base station replies with byte[1]=0xb7, byte[2]=0x00 (unlinked)
    /// or non-zero (linked). Works whether the headset is on or off.
    QueryWirelessStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqPreset {
    Flat   = 0,
    Bass   = 1,
    Treble = 2,
    Vocal  = 3,
}

/// Gains for a 10-band EQ. Units TBD — needs capture to determine range.
#[derive(Debug, Clone)]
pub struct EqBands(pub [i8; 10]);

impl Command {
    /// Serialize this command into a 64-byte zero-padded HID OUT packet.
    pub fn to_packet(&self) -> [u8; PACKET_SIZE] {
        let mut buf = [0u8; PACKET_SIZE];
        match self {
            // VERIFIED
            Command::EnableChatMix => {
                buf[0] = 0x06; buf[1] = 0x49; buf[2] = 0x01;
            }
            // VERIFIED
            Command::DisableChatMix => {
                buf[0] = 0x06; buf[1] = 0x49; buf[2] = 0x00;
            }
            // TODO: VERIFY byte sequence
            Command::SetSidetone(level) => {
                buf[0] = 0x06; buf[1] = 0x39; buf[2] = *level;
            }
            // TODO: VERIFY byte sequence
            Command::SetLed(on) => {
                buf[0] = 0x06; buf[1] = 0x43; buf[2] = *on as u8;
            }
            // TODO: VERIFY byte sequence
            Command::SetAutoShutoff(minutes) => {
                buf[0] = 0x06; buf[1] = 0x25; buf[2] = *minutes;
            }
            // TODO: VERIFY byte sequence
            Command::SetEqPreset(preset) => {
                buf[0] = 0x06; buf[1] = 0x35; buf[2] = *preset as u8;
            }
            // TODO: VERIFY byte layout for custom EQ bands
            Command::SetEqCustom(bands) => {
                buf[0] = 0x06; buf[1] = 0x33;
                for (i, &gain) in bands.0.iter().enumerate() {
                    buf[2 + i] = gain as u8;
                }
            }
            // TODO: VERIFY byte sequence
            Command::SetNotificationSound(on) => {
                buf[0] = 0x06; buf[1] = 0x47; buf[2] = *on as u8;
            }
            // VERIFIED
            Command::QueryBatteryStatus => {
                buf[0] = 0x06; buf[1] = 0xb0;
            }
            // VERIFIED
            Command::QueryWirelessStatus => {
                buf[0] = 0x06; buf[1] = 0xb7;
            }
        }
        buf
    }
}
