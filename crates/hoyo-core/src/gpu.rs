use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other(u16),
}

impl GpuVendor {
    pub fn from_hex(s: &str) -> Option<Self> {
        let trimmed = s.trim().trim_start_matches("0x").trim_start_matches("0X");
        let id = u16::from_str_radix(trimmed, 16).ok()?;
        Some(match id {
            0x10de => Self::Nvidia,
            0x1002 => Self::Amd,
            0x8086 => Self::Intel,
            other => Self::Other(other),
        })
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Other(_) => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInfo {
    pub card_name: String,
    pub vendor: GpuVendor,
    pub device_id: String,
    pub pci_slot: Option<String>,
    pub boot_vga: bool,
}

impl GpuInfo {
    pub fn is_discrete_candidate(&self) -> bool {
        !self.boot_vga
    }
}

pub fn detect_gpus() -> Vec<GpuInfo> {
    detect_gpus_from(Path::new("/sys/class/drm"))
}

pub fn detect_gpus_from(drm_root: &Path) -> Vec<GpuInfo> {
    let Ok(entries) = std::fs::read_dir(drm_root) else {
        return Vec::new();
    };
    let mut gpus = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_card_dir(&name) {
            continue;
        }
        let dev = entry.path().join("device");
        let Ok(vendor_raw) = std::fs::read_to_string(dev.join("vendor")) else {
            continue;
        };
        let Some(vendor) = GpuVendor::from_hex(&vendor_raw) else {
            continue;
        };
        let device_id = std::fs::read_to_string(dev.join("device"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let boot_vga = std::fs::read_to_string(dev.join("boot_vga"))
            .map(|s| s.trim() == "1")
            .unwrap_or(false);
        let pci_slot = std::fs::read_to_string(dev.join("uevent"))
            .ok()
            .and_then(|u| parse_pci_slot(&u));

        gpus.push(GpuInfo {
            card_name: name,
            vendor,
            device_id,
            pci_slot,
            boot_vga,
        });
    }

    gpus.sort_by(|a, b| a.card_name.cmp(&b.card_name));
    gpus
}

fn is_card_dir(name: &str) -> bool {
    name.strip_prefix("card")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_pci_slot(uevent: &str) -> Option<String> {
    uevent.lines().find_map(|line| {
        line.strip_prefix("PCI_SLOT_NAME=")
            .map(|s| s.trim().to_string())
    })
}

/// 当检测到双卡且存在非 boot_vga 独显时，生成对应渲染卸载环境变量。
pub fn discrete_gpu_env(gpus: &[GpuInfo]) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    if gpus.len() < 2 {
        return env;
    }

    let discrete = gpus
        .iter()
        .find(|g| g.is_discrete_candidate() && g.vendor == GpuVendor::Nvidia)
        .or_else(|| gpus.iter().find(|g| g.is_discrete_candidate()));

    let Some(gpu) = discrete else {
        return env;
    };

    match gpu.vendor {
        GpuVendor::Nvidia => {
            env.insert("__NV_PRIME_RENDER_OFFLOAD".into(), "1".into());
            env.insert(
                "__NV_PRIME_RENDER_OFFLOAD_PROVIDER".into(),
                "NVIDIA-G0".into(),
            );
            env.insert("__GLX_VENDOR_LIBRARY_NAME".into(), "nvidia".into());
            env.insert("__VK_LAYER_NV_optimus".into(), "NVIDIA_only".into());
        }
        GpuVendor::Amd | GpuVendor::Intel | GpuVendor::Other(_) => {
            let value = match &gpu.pci_slot {
                Some(slot) => format!("pci-{}", slot.replace([':', '.'], "_")),
                None => "1".into(),
            };
            env.insert("DRI_PRIME".into(), value);
        }
    }

    env
}

pub fn format_gpu_summary(gpus: &[GpuInfo]) -> String {
    if gpus.is_empty() {
        return "未检测到 DRM 显卡设备".to_string();
    }
    gpus.iter()
        .map(|g| {
            let role = if g.boot_vga {
                "主显/核显"
            } else {
                "独显"
            };
            format!(
                "{} {} ({}, {})",
                g.card_name,
                g.vendor.display_name(),
                g.device_id,
                role
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}
