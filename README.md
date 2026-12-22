# VoltTray

Ultra-lightweight Windows system tray monitor for **Bluetooth** and **2.4 GHz wireless** peripheral batteries, written in pure Rust using only `windows-sys`.

- **~176 KB** standalone release binary (no runtime, no GUI framework, no embedded images)
- **0% idle CPU** (blocking Win32 `GetMessageW` loop + timer polling)
- **Zero-dependency GDI tray icon** dynamically colored by your lowest connected battery
- **Low-battery Windows toast notifications** with 5% hysteresis to prevent repeat spam
- **Optional autostart** via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`

## Supported Devices & Protocols

| Provider | File | Coverage |
| :--- | :--- | :--- |
| **Bluetooth** | `src/providers/bluetooth.rs` | Any device reporting `DEVPKEY_Bluetooth_Battery` (Classic HFP, Hands-Free, Windows-managed BLE GATT Battery Service) |
| **XInput** | `src/providers/xinput.rs` | Wireless Xbox & XInput controllers whose firmware exposes `XInputGetBatteryInformation` |
| **Compx 2.4 GHz** | `src/providers/compx.rs` | Wireless mice on `VID 0x25A7` (Ironcat, Attack Shark, Zaopin, Kysona, VGN, etc.) via 17-byte `0xFF02`/`0xFF01` reports |
| **Semico 2.4 GHz** | `src/providers/semico.rs` | Wireless keyboards on `VID 0x1A2C` (AJAZZ AK820 Max/Plus, Attack Shark X98, etc.) via 65-byte `0xFF02` reports (`AA 55 CC 33 0E`) |

> **Note:** 2.4 GHz USB receivers have no universal Windows battery standard. Devices whose stock firmware does not expose battery telemetry over USB (e.g., stock 8BitDo Ultimate 2C Wireless in 2.4 GHz mode) will only appear if connected via Bluetooth or running battery-reporting firmware.

## Build & Run

```powershell
cargo build --release
.\target\release\volttray.exe
```

Configuration is saved to `%APPDATA%\VoltTray\config.ini`:
- `poll_interval_secs` (default: `60`)
- `low_battery_threshold` (default: `20`)
- `notifications_enabled` (default: `1`)

## Adding a New Device Provider

1. Run the built-in HID interface probe to inspect your dongle's `VID:PID`, vendor `UsagePage`, and report sizes:
   ```powershell
   cargo test list_hid_vendor_interfaces -- --nocapture
   ```
2. Create a new file under `src/providers/<vendor>.rs` implementing `BatteryProvider`:
   ```rust
   use super::{BatteryProvider, DeviceBattery};

   pub struct MyVendorProvider;

   impl BatteryProvider for MyVendorProvider {
       fn scan(&self, out: &mut Vec<DeviceBattery>) {
           // Query HID device and push DeviceBattery entries
       }
   }
   ```
3. Register it in `src/providers/mod.rs` inside `scan_all()`.

## License

[MIT](LICENSE)
