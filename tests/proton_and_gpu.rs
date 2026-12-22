use hoyo_core::{
    ProtonResolution, ProtonSource, detect_gpus_from, discrete_gpu_env, resolve_proton,
};
use std::path::Path;
use tempfile::tempdir;

fn make_fake_proton(
    root: &Path,
    dir_name: &str,
    display_name: &str,
    version: &str,
) -> std::path::PathBuf {
    let dir = root.join(dir_name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("proton"), "#!/bin/sh\n").unwrap();
    std::fs::write(
        dir.join("compatibilitytool.vdf"),
        format!("\"display_name\" \"{display_name}\"\n"),
    )
    .unwrap();
    std::fs::write(dir.join("version"), format!("{version}\n")).unwrap();
    dir
}

#[test]
fn proton_resolution_follows_priority_order() {
    let tmp = tempdir().unwrap();
    let sys_root = tmp.path().join("sys");
    let managed_root = tmp.path().join("managed");
    std::fs::create_dir_all(&sys_root).unwrap();
    std::fs::create_dir_all(&managed_root).unwrap();

    // 空目录应返回 NeedsDownload
    assert_eq!(
        resolve_proton(None, std::slice::from_ref(&sys_root), &managed_root).unwrap(),
        ProtonResolution::NeedsDownload
    );

    // 只有受管 dwproton
    let managed_dw = make_fake_proton(
        &managed_root,
        "dwproton-11.0-20",
        "dwproton",
        "100 dwproton",
    );
    match resolve_proton(None, std::slice::from_ref(&sys_root), &managed_root).unwrap() {
        ProtonResolution::Found(p) => assert_eq!(p.source, ProtonSource::ManagedDwProton),
        _ => panic!("应命中受管 dwproton"),
    }

    // 增加系统 GE-Proton：优先于受管 dwproton
    make_fake_proton(
        &sys_root,
        "proton-ge-custom",
        "GE-Proton9-20",
        "200 GE-Proton",
    );
    match resolve_proton(None, std::slice::from_ref(&sys_root), &managed_root).unwrap() {
        ProtonResolution::Found(p) => {
            assert_eq!(p.source, ProtonSource::SystemOther);
            assert!(p.display_name.contains("GE-Proton"));
        }
        _ => panic!("应优先系统 GE-Proton"),
    }

    // 增加系统 dwproton：最高自动优先级
    make_fake_proton(&sys_root, "dwproton", "dwproton", "300 dwproton-11.0-20");
    match resolve_proton(None, std::slice::from_ref(&sys_root), &managed_root).unwrap() {
        ProtonResolution::Found(p) => assert_eq!(p.source, ProtonSource::SystemDwProton),
        _ => panic!("应优先系统 dwproton"),
    }

    // 手动指定覆盖一切
    match resolve_proton(Some(&managed_dw), &[sys_root], &managed_root).unwrap() {
        ProtonResolution::Found(p) => {
            assert_eq!(p.source, ProtonSource::Custom);
            assert_eq!(p.path, managed_dw);
        }
        _ => panic!("应命中手动指定 Proton"),
    }
}

fn make_drm_card(root: &Path, name: &str, vendor: &str, device: &str, boot_vga: &str, slot: &str) {
    let dev = root.join(name).join("device");
    std::fs::create_dir_all(&dev).unwrap();
    std::fs::write(dev.join("vendor"), vendor).unwrap();
    std::fs::write(dev.join("device"), device).unwrap();
    std::fs::write(dev.join("boot_vga"), boot_vga).unwrap();
    std::fs::write(dev.join("uevent"), format!("PCI_SLOT_NAME={slot}\n")).unwrap();
}

#[test]
fn gpu_detection_emits_nvidia_or_amd_offload_env_only_for_dual_gpu() {
    // 单卡不注入变量
    let single = tempdir().unwrap();
    make_drm_card(
        single.path(),
        "card0",
        "0x10de",
        "0x2f58",
        "1",
        "0000:01:00.0",
    );
    let gpus = detect_gpus_from(single.path());
    assert_eq!(gpus.len(), 1);
    assert!(discrete_gpu_env(&gpus).is_empty());

    // AMD 核显 + NVIDIA 独显
    let dual_nv = tempdir().unwrap();
    make_drm_card(
        dual_nv.path(),
        "card0",
        "0x10de",
        "0x2f58",
        "0",
        "0000:01:00.0",
    );
    make_drm_card(
        dual_nv.path(),
        "card1",
        "0x1002",
        "0x164e",
        "1",
        "0000:6a:00.0",
    );
    let env_nv = discrete_gpu_env(&detect_gpus_from(dual_nv.path()));
    assert_eq!(
        env_nv.get("__NV_PRIME_RENDER_OFFLOAD").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env_nv.get("__VK_LAYER_NV_optimus").map(String::as_str),
        Some("NVIDIA_only")
    );

    // Intel 核显 + AMD 独显
    let dual_amd = tempdir().unwrap();
    make_drm_card(
        dual_amd.path(),
        "card0",
        "0x8086",
        "0xa7a0",
        "1",
        "0000:00:02.0",
    );
    make_drm_card(
        dual_amd.path(),
        "card1",
        "0x1002",
        "0x7480",
        "0",
        "0000:03:00.0",
    );
    let env_amd = discrete_gpu_env(&detect_gpus_from(dual_amd.path()));
    assert_eq!(
        env_amd.get("DRI_PRIME").map(String::as_str),
        Some("pci-0000_03_00_0")
    );
}
