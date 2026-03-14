//! Low-level USB device handle for Interface 4 of the Arctis Nova Pro Wireless.
//!
//! The headset exposes three HID interfaces sharing the same VID/PID. We target
//! Interface 4 directly via rusb to avoid grabbing the wrong hidraw node.

use std::time::Duration;
use rusb::{DeviceHandle, GlobalContext};
use crate::events::HeadsetEvent;
use crate::protocol::{
    Command, HID_IN_ENDPOINT, HID_INTERFACE, HID_OUT_ENDPOINT,
    PACKET_SIZE, PRODUCT_ID, READ_TIMEOUT_MS, VENDOR_ID, WRITE_TIMEOUT_MS,
};

#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    #[error("Headset not found (VID=0x{:04x}, PID=0x{:04x})", VENDOR_ID, PRODUCT_ID)]
    NotFound,
    #[error("USB error: {0}")]
    Usb(#[from] rusb::Error),
}

/// An open handle to the headset with Interface 4 claimed.
pub struct Headset {
    handle: DeviceHandle<GlobalContext>,
    kernel_driver_detached: bool,
}

impl Headset {
    /// Find the headset, detach any kernel HID driver from Interface 4, and claim it.
    pub fn open() -> Result<Self, DeviceError> {
        let handle = rusb::open_device_with_vid_pid(VENDOR_ID, PRODUCT_ID)
            .ok_or(DeviceError::NotFound)?;

        let kernel_driver_detached =
            match handle.kernel_driver_active(HID_INTERFACE) {
                Ok(true) => {
                    handle.detach_kernel_driver(HID_INTERFACE)?;
                    true
                }
                _ => false,
            };

        handle.claim_interface(HID_INTERFACE)?;

        Ok(Headset { handle, kernel_driver_detached })
    }

    /// Send a command to the headset via HID OUT (endpoint 0x04).
    pub fn send(&self, cmd: &Command) -> Result<(), DeviceError> {
        self.send_raw(&cmd.to_packet())
    }

    /// Send a raw 64-byte packet via HID OUT (endpoint 0x04).
    pub fn send_raw(&self, packet: &[u8; 64]) -> Result<(), DeviceError> {
        self.handle.write_interrupt(
            HID_OUT_ENDPOINT,
            packet,
            Duration::from_millis(WRITE_TIMEOUT_MS),
        )?;
        Ok(())
    }

    /// Query battery levels for the headset and charging bay.
    ///
    /// Returns `(headset_pct, bay_pct, charging)` where percentages are 0–100,
    /// or `None` if the headset is not linked or no response arrives.
    pub fn read_battery(&self) -> Option<(u8, u8, bool)> {
        if self.send(&Command::QueryBatteryStatus).is_err() {
            return None;
        }
        for _ in 0..20 {
            match self.read_event() {
                Ok(Some(HeadsetEvent::BatteryStatus { headset, bay, charging })) => {
                    // Scale 0–8 → 0–100
                    let h = (headset as u16 * 100 / 8) as u8;
                    let b = (bay as u16 * 100 / 8) as u8;
                    return Some((h, b, charging));
                }
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    /// Check whether the headset is wirelessly linked to the base station.
    ///
    /// Sends `QueryWirelessStatus` (`06 b7`) which the base station always
    /// answers with a packet where byte[1]=0xb7 and byte[2] indicates the
    /// link state (0x00 = unlinked, non-zero = linked).
    pub fn probe_wireless_link(&self) -> bool {
        if self.send(&Command::QueryWirelessStatus).is_err() {
            return false;
        }
        for _ in 0..20 {
            match self.read_event() {
                Ok(Some(HeadsetEvent::WirelessStatus { linked })) => return linked,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// Blocking read from HID IN (endpoint 0x84) with a short timeout.
    /// Returns `Ok(None)` on timeout so callers can poll commands between reads.
    pub fn read_event(&self) -> Result<Option<HeadsetEvent>, DeviceError> {
        match self.read_raw()? {
            Some(buf) => Ok(HeadsetEvent::parse(&buf)),
            None => Ok(None),
        }
    }

    /// Raw read — returns the full 64-byte buffer, or `Ok(None)` on timeout.
    pub fn read_raw(&self) -> Result<Option<[u8; PACKET_SIZE]>, DeviceError> {
        let mut buf = [0u8; PACKET_SIZE];
        match self.handle.read_interrupt(
            HID_IN_ENDPOINT,
            &mut buf,
            Duration::from_millis(READ_TIMEOUT_MS),
        ) {
            Ok(_) => Ok(Some(buf)),
            Err(rusb::Error::Timeout) => Ok(None),
            Err(e) => Err(DeviceError::Usb(e)),
        }
    }
}

impl Drop for Headset {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(HID_INTERFACE);
        if self.kernel_driver_detached {
            let _ = self.handle.attach_kernel_driver(HID_INTERFACE);
        }
    }
}
