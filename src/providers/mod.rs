pub mod bluetooth;
pub mod compx;
pub mod semico;
pub mod xinput;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceBattery {
    /// Stable deduplication key (e.g., container GUID, `xinput:0`, `compx:25a7:fa7c`).
    pub key: String,
    pub name: String,
    /// Battery percentage in `0..=100`.
    pub percent: u8,
}

/// Implement this trait to add support for a new Bluetooth, HID, or vendor wireless protocol.
pub trait BatteryProvider {
    fn scan(&self, out: &mut Vec<DeviceBattery>);
}

/// Scans all registered providers and returns devices sorted from lowest to highest battery.
pub fn scan_all() -> Vec<DeviceBattery> {
    let providers: &[&dyn BatteryProvider] = &[
        &bluetooth::BluetoothProvider,
        &xinput::XInputProvider,
        &compx::CompxProvider,
        &semico::SemicoProvider,
    ];

    let mut devices = Vec::new();
    for provider in providers {
        provider.scan(&mut devices);
    }

    devices.sort_by(|a, b| a.percent.cmp(&b.percent).then_with(|| a.name.cmp(&b.name)));
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_scan_runs_cleanly() {
        let devices = scan_all();
        println!("Found {} battery-reporting device(s):", devices.len());
        for d in &devices {
            println!("  - {} ({}%)", d.name, d.percent);
        }
    }
}
