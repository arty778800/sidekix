//! A light sample of the PC, pushed to the orb every couple of seconds.
//!
//! GPU temperature on an AMD RX 6600 is not available through a normal
//! user-mode API. `sysinfo` reports it only when the OS already exposes a
//! sensor. Otherwise the ring shows disk use instead, and the tooltip says so.
//!
//! macOS (Apple Silicon): the AMD note never shows. Instead the second line carries the
//! Apple GPU's utilization (IORegistry `PerformanceStatistics`), the hottest SoC die
//! sensor, the chip name, and the battery on MacBooks, all readable without root.

use serde::Serialize;
use sysinfo::{Components, Disks, System};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcStatus {
    pub cpu: f32,
    pub ram: f32,
    pub disk: f32,
    pub gpu_temp: Option<f32>,
    /// Empty when a GPU temperature was found.
    pub gpu_note: String,
}

/// Disk use of the system drive, in percent. On macOS the sealed system snapshot (`/`) and the
/// data volume report the same container, so the data volume is preferred when it is listed.
fn disk_used_percent(disks: &Disks) -> f32 {
    let mut best: Option<(u64, u64)> = None;
    #[cfg(target_os = "macos")]
    for disk in disks.list() {
        if disk.mount_point() == std::path::Path::new("/System/Volumes/Data") {
            best = Some((disk.total_space(), disk.available_space()));
        }
    }
    if best.is_none() {
        let mut disk_total = 0u64;
        let mut disk_available = 0u64;
        for disk in disks.list() {
            // The biggest volume is the one the user cares about (the system drive).
            if disk.total_space() > disk_total {
                disk_total = disk.total_space();
                disk_available = disk.available_space();
            }
        }
        best = Some((disk_total, disk_available));
    }
    let (disk_total, disk_available) = best.unwrap_or((0, 0));
    if disk_total == 0 {
        0.0
    } else {
        ((disk_total.saturating_sub(disk_available)) as f32 / disk_total as f32) * 100.0
    }
}

pub fn sample(system: &mut System, disks: &mut Disks, components: &mut Components) -> PcStatus {
    system.refresh_cpu_usage();
    system.refresh_memory();
    disks.refresh(true);
    components.refresh(true);

    let cpu = system.global_cpu_usage();
    let total = system.total_memory().max(1);
    let ram = (system.used_memory() as f32 / total as f32) * 100.0;

    let disk = disk_used_percent(disks);

    let mut gpu_temp = None;
    for component in components.iter() {
        let label = component.label().to_lowercase();
        let looks_like_gpu = label.contains("gpu")
            || label.contains("radeon")
            || label.contains("rx 6600")
            || label.contains("amd");
        if looks_like_gpu {
            if let Some(temp) = component.temperature() {
                gpu_temp = Some(temp);
                break;
            }
        }
    }
    #[cfg(target_os = "macos")]
    let gpu_note = mac::note(components);
    #[cfg(not(target_os = "macos"))]
    let gpu_note = if gpu_temp.is_some() {
        String::new()
    } else {
        "GPU temperature isn't available without an AMD tool.".into()
    };

    PcStatus {
        cpu,
        ram,
        disk,
        gpu_temp,
        gpu_note,
    }
}

/// The version as people read it: `0.9.5+5` shows as `0.9.5.5`, `0.9.6` as `0.9.6`.
pub fn display_version(raw: &str) -> String {
    match raw.rsplit_once('+') {
        Some((base, build)) if !build.is_empty() && build.chars().all(|c| c.is_ascii_digit()) => {
            format!("{base}.{build}")
        }
        _ => raw.to_string(),
    }
}

/// The running app's version, from the bundle (Cargo.toml / tauri.conf.json), for the hover tip.
#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    display_version(&app.package_info().version.to_string())
}

#[cfg(target_os = "macos")]
pub mod mac {
    use std::process::Command;
    use std::sync::OnceLock;
    use sysinfo::Components;

    fn run(program: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(program).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The number after `"key"=` in an IORegistry dump.
    pub fn ioreg_number(text: &str, key: &str) -> Option<f64> {
        let needle = format!("\"{key}\"");
        let mut from = 0;
        let rest = loop {
            let at = text[from..].find(&needle)? + from + needle.len();
            from = at;
            let after = text[at..].trim_start();
            if let Some(value) = after.strip_prefix('=') {
                break value.trim_start();
            }
        };
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    }

    /// `"Key" = Yes` / `No` in an IORegistry dump.
    pub fn ioreg_bool(text: &str, key: &str) -> Option<bool> {
        let needle = format!("\"{key}\" = ");
        let start = text.find(&needle)? + needle.len();
        let rest = text[start..].trim_start();
        if rest.starts_with("Yes") {
            Some(true)
        } else if rest.starts_with("No") {
            Some(false)
        } else {
            None
        }
    }

    /// Apple GPU utilization, 0-100, from `ioreg -r -d 1 -c IOAccelerator`.
    pub fn gpu_utilization(text: &str) -> Option<f32> {
        let value = ioreg_number(text, "Device Utilization %")
            .or_else(|| ioreg_number(text, "Renderer Utilization %"))?;
        Some(value.clamp(0.0, 100.0) as f32)
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Battery {
        pub percent: f32,
        pub charging: bool,
        pub on_ac: bool,
    }

    /// The internal battery, if this Mac has one.
    pub fn battery(text: &str) -> Option<Battery> {
        let percent = ioreg_number(text, "CurrentCapacity")?;
        let max = ioreg_number(text, "MaxCapacity").unwrap_or(100.0);
        let percent = if max > 0.0 { percent / max * 100.0 } else { percent };
        Some(Battery {
            percent: percent.clamp(0.0, 100.0) as f32,
            charging: ioreg_bool(text, "IsCharging").unwrap_or(false),
            on_ac: ioreg_bool(text, "ExternalConnected").unwrap_or(false),
        })
    }

    /// Hottest SoC die sensor (`PMU tdieN`), in °C. Ignores the calibration and device sensors,
    /// some of which read nonsense values.
    pub fn die_temperature<'a>(sensors: impl IntoIterator<Item = (&'a str, Option<f32>)>) -> Option<f32> {
        sensors
            .into_iter()
            .filter(|(label, _)| {
                let label = label.to_lowercase();
                label.contains("tdie")
            })
            .filter_map(|(_, temp)| temp)
            .filter(|t| *t > 0.0 && *t < 125.0)
            .fold(None, |best: Option<f32>, t| Some(best.map_or(t, |b| b.max(t))))
    }

    fn chip_name() -> &'static str {
        static CHIP: OnceLock<String> = OnceLock::new();
        CHIP.get_or_init(|| {
            run("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"])
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        })
    }

    /// Second line of the hover tip on a Mac.
    pub fn format_note(gpu: Option<f32>, die: Option<f32>, chip: &str, battery: Option<Battery>) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(gpu) = gpu {
            parts.push(format!("GPU {gpu:.0}%"));
        }
        if let Some(die) = die {
            parts.push(format!("Chip {die:.0}°"));
        }
        if !chip.is_empty() {
            parts.push(chip.to_string());
        }
        if let Some(b) = battery {
            let state = if b.charging {
                " charging"
            } else if b.on_ac {
                " on power"
            } else {
                ""
            };
            parts.push(format!("Battery {:.0}%{state}", b.percent));
        }
        if parts.is_empty() {
            "System readings aren't available right now.".into()
        } else {
            parts.join(" · ")
        }
    }

    pub fn note(components: &Components) -> String {
        let gpu = run("/usr/sbin/ioreg", &["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"])
            .and_then(|text| gpu_utilization(&text));
        let battery = run("/usr/sbin/ioreg", &["-r", "-w", "0", "-c", "AppleSmartBattery"])
            .and_then(|text| battery(&text));
        let die = die_temperature(components.iter().map(|c| (c.label(), c.temperature())));
        format_note(gpu, die, chip_name(), battery)
    }
}

pub fn start(app: AppHandle) {
    thread::spawn(move || {
        // The first CPU reading is always 0. Take one, wait, then loop.
        let mut system = System::new();
        let mut disks = Disks::new_with_refreshed_list();
        let mut components = Components::new_with_refreshed_list();
        system.refresh_cpu_usage();
        thread::sleep(Duration::from_millis(400));
        let mut announced_hot = false;
        loop {
            let status = sample(&mut system, &mut disks, &mut components);
            let hot = status.cpu >= 90.0 || status.ram >= 92.0 || status.gpu_temp.unwrap_or(0.0) >= 90.0;
            if hot && !announced_hot {
                announced_hot = true;
                crate::notify(
                    &app,
                    "Sidekix",
                    &format!(
                        "PC is working hard. CPU {:.0}%, RAM {:.0}%.",
                        status.cpu, status.ram
                    ),
                );
                let _ = app.emit("orb-alert", true);
            } else if !hot {
                announced_hot = false;
            }
            let _ = app.emit("pc-status", &status);
            thread::sleep(Duration::from_millis(2500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_version_turns_build_metadata_into_a_fourth_part() {
        assert_eq!(display_version("0.9.5+5"), "0.9.5.5");
        assert_eq!(display_version("0.9.6"), "0.9.6");
        assert_eq!(display_version("1.0.0+12"), "1.0.0.12");
        assert_eq!(display_version("1.0.0+beta"), "1.0.0+beta");
    }

    #[test]
    fn crate_version_matches_package_json() {
        let pkg = include_str!("../../package.json");
        let want = pkg
            .lines()
            .find_map(|l| l.trim().strip_prefix("\"version\": \""))
            .and_then(|v| v.split('"').next())
            .expect("package.json version");
        assert_eq!(env!("CARGO_PKG_VERSION"), want);
        let conf = include_str!("../tauri.conf.json");
        let conf_version = conf
            .lines()
            .find_map(|l| l.trim().strip_prefix("\"version\": \""))
            .and_then(|v| v.split('"').next())
            .expect("tauri.conf.json version");
        assert_eq!(conf_version, want);
    }

    #[cfg(target_os = "macos")]
    mod mac_tests {
        use super::super::mac::*;

        const ACCEL: &str = r#"  "PerformanceStatistics" = {"In use system memory (driver)"=0,"Alloc system memory"=7753564160,"Tiler Utilization %"=12,"Renderer Utilization %"=43,"Device Utilization %"=41,"In use system memory"=462749696}"#;
        const BATT: &str = r#"
  |   "ExternalConnected" = No
  |   "MaxCapacity" = 100
  |   "CurrentCapacity" = 61
  |   "IsCharging" = No
"#;

        #[test]
        fn reads_gpu_utilization() {
            assert_eq!(gpu_utilization(ACCEL), Some(41.0));
            assert_eq!(gpu_utilization("nothing here"), None);
        }

        #[test]
        fn reads_battery() {
            assert_eq!(battery(BATT), Some(Battery { percent: 61.0, charging: false, on_ac: false }));
            assert_eq!(battery("no battery"), None);
            let charging = BATT.replace("\"IsCharging\" = No", "\"IsCharging\" = Yes").replace("\"ExternalConnected\" = No", "\"ExternalConnected\" = Yes");
            assert_eq!(battery(&charging), Some(Battery { percent: 61.0, charging: true, on_ac: true }));
        }

        #[test]
        fn die_temperature_is_the_hottest_tdie_sensor() {
            let sensors = [
                ("PMU tdie1", Some(58.7)),
                ("PMU tdie8", Some(59.2)),
                ("PMU2 tdev1", Some(-21.9)),
                ("PMU tcal", Some(80.0)),
                ("gas gauge battery", Some(30.0)),
                ("PMU tdie3", None),
            ];
            assert_eq!(die_temperature(sensors), Some(59.2));
            assert_eq!(die_temperature([("gas gauge battery", Some(30.0))]), None);
        }

        #[test]
        fn mac_note_never_mentions_the_amd_tool() {
            let b = Some(Battery { percent: 61.0, charging: false, on_ac: false });
            let note = format_note(Some(43.0), Some(59.2), "Apple M5", b);
            assert_eq!(note, "GPU 43% · Chip 59° · Apple M5 · Battery 61%");
            assert!(!note.contains("AMD"));
            let desktop = format_note(Some(5.0), None, "Apple M2", None);
            assert_eq!(desktop, "GPU 5% · Apple M2");
            let charging = format_note(None, None, "", Some(Battery { percent: 80.0, charging: true, on_ac: true }));
            assert_eq!(charging, "Battery 80% charging");
            assert!(!format_note(None, None, "", None).contains("AMD"));
        }

        #[test]
        fn live_mac_readings_work_without_root() {
            let mut components = sysinfo::Components::new_with_refreshed_list();
            components.refresh(true);
            let note = note(&components);
            println!("mac note: {note}");
            assert!(!note.contains("AMD"));
        }
    }
}
