use arctis_usb::{DeviceError, Headset};
use std::env;

fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("");

    let headset = match Headset::open() {
        Ok(h) => h,
        Err(DeviceError::NotFound) => {
            eprintln!("Base station not found (not plugged in?).");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("USB error: {e}");
            std::process::exit(2);
        }
    };

    match cmd {
        "monitor" => {
            println!("Monitoring HID IN packets. Press Ctrl-C to stop.");
            println!("{:<6}  {}", "seq", "bytes (hex, first 16 of 64)");
            let mut seq = 0u64;
            loop {
                match headset.read_raw() {
                    Ok(Some(buf)) => {
                        seq += 1;
                        // Trim trailing zero bytes so we see the full meaningful content
                        let last = buf.iter().rposition(|&b| b != 0).unwrap_or(0);
                        let hex: Vec<String> =
                            buf[..=last].iter().map(|b| format!("{b:02x}")).collect();
                        println!("{seq:<6}  {}", hex.join(" "));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("Read error: {e}");
                        std::process::exit(2);
                    }
                }
            }
        }

        "battery" => {
            match headset.read_battery() {
                Some((headset_pct, bay_pct, charging)) => {
                    let charge_str = if charging { " (charging)" } else { "" };
                    println!("Headset: {}%{}", headset_pct, charge_str);
                    println!("Bay:     {}%", bay_pct);
                }
                None => {
                    eprintln!("No battery response (headset not linked?).");
                    std::process::exit(1);
                }
            }
        }

        "send" => {
            // Send a raw HID OUT packet from hex args and print any responses.
            // Usage: arctis send 06 b7 00 00 ...
            let bytes: Vec<u8> = args[2..]
                .iter()
                .filter_map(|s| u8::from_str_radix(s, 16).ok())
                .collect();

            let mut packet = [0u8; 64];
            for (i, &b) in bytes.iter().take(64).enumerate() {
                packet[i] = b;
            }

            let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
            println!("Sending: {}", hex.join(" "));

            if let Err(e) = headset.send_raw(&packet) {
                eprintln!("Send error: {e}");
                std::process::exit(2);
            }

            println!("Responses (3 s window):");
            let mut got_any = false;
            for _ in 0..30 {
                match headset.read_raw() {
                    Ok(Some(buf)) => {
                        got_any = true;
                        let last = buf.iter().rposition(|&b| b != 0).unwrap_or(0);
                        let hex: Vec<String> =
                            buf[..=last].iter().map(|b| format!("{b:02x}")).collect();
                        println!("  {}", hex.join(" "));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("Read error: {e}");
                        std::process::exit(2);
                    }
                }
            }
            if !got_any {
                println!("  (no response)");
            }
        }

        _ => {
            if headset.probe_wireless_link() {
                println!("Headset connected.");
            } else {
                println!("Headset not found.");
                std::process::exit(1);
            }
        }
    }
}
