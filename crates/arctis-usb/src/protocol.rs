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

/// Sidetone level — how much of the microphone is fed back into the headphones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidetoneLevel {
    /// Sidetone off. VERIFIED: byte value 0x00.
    #[default]
    Off,
    /// Low sidetone. VERIFIED: byte value 0x01.
    Low,
    /// Medium sidetone. VERIFIED: byte value 0x02.
    Medium,
    /// High sidetone. VERIFIED: byte value 0x03.
    High,
}

impl SidetoneLevel {
    pub fn from_byte(b: u8) -> Self {
        match b {
            0x01 => Self::Low,
            0x02 => Self::Medium,
            0x03 => Self::High,
            _    => Self::Off,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Off    => 0x00,
            Self::Low    => 0x01,
            Self::Medium => 0x02,
            Self::High   => 0x03,
        }
    }
}

/// Active Noise Cancellation / Transparency mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AncMode {
    /// Neither ANC nor transparency active. VERIFIED: byte value 0x00.
    #[default]
    Off,
    /// Transparency mode (hear-through). VERIFIED: byte value 0x01.
    Transparency,
    /// Active Noise Cancellation. VERIFIED: byte value 0x02.
    Anc,
}

impl AncMode {
    pub fn from_byte(b: u8) -> Self {
        match b {
            0x01 => Self::Transparency,
            0x02 => Self::Anc,
            _    => Self::Off,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Off          => 0x00,
            Self::Transparency => 0x01,
            Self::Anc          => 0x02,
        }
    }
}

/// Commands sent to the headset via HID OUT (endpoint 0x04).
#[derive(Debug, Clone)]
pub enum Command {
    /// VERIFIED: Enable the chat/game fader on the headset.
    EnableChatMix,
    /// VERIFIED: Disable the chat/game fader.
    DisableChatMix,
    /// VERIFIED: Set sidetone level.
    SetSidetone(SidetoneLevel),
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
    /// VERIFIED: Set ANC / transparency mode.
    /// Confirmed from captured headset button presses:
    ///   0x00 = off, 0x01 = transparency, 0x02 = ANC.
    SetAncMode(AncMode),
    /// VERIFIED: Query current ANC mode. Response: 07 bd XX.
    QueryAncMode,
    /// VERIFIED: Set transparency level 1–10 (0x01–0x0a).
    SetTransparencyLevel(u8),
    /// VERIFIED: Query current transparency level. Response: 07 b9 XX.
    QueryTransparencyLevel,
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
                // VERIFIED
            Command::SetSidetone(level) => {
                buf[0] = 0x06; buf[1] = 0x39; buf[2] = level.as_byte();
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
            // VERIFIED
            Command::SetAncMode(mode) => {
                buf[0] = 0x06; buf[1] = 0xbd; buf[2] = mode.as_byte();
            }
            // VERIFIED
            Command::QueryAncMode => {
                buf[0] = 0x06; buf[1] = 0xbd;
            }
            // VERIFIED
            Command::SetTransparencyLevel(level) => {
                buf[0] = 0x06; buf[1] = 0xb9; buf[2] = (*level).clamp(1, 10);
            }
            // VERIFIED
            Command::QueryTransparencyLevel => {
                buf[0] = 0x06; buf[1] = 0xb9;
            }
        }
        buf
    }
}
