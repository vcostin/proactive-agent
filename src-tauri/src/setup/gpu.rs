//! How much graphics memory this computer has, where that is easy to find out.

use std::path::Path;
use std::time::Duration;

/// Memory of the largest GPU in bytes, or `None` when unknown.
///
/// The largest rather than the sum: a processor's built-in graphics often sits
/// next to a graphics card, and adding the two would overstate what fits.
pub fn gpu_memory_bytes() -> Option<u64> {
    let amd = amdgpu_vram_in(Path::new("/sys/class/drm"));
    amd.max(nvidia_vram())
}

/// `amdgpu` publishes VRAM size in sysfs, one file per card.
pub fn amdgpu_vram_in(drm: &Path) -> Option<u64> {
    std::fs::read_dir(drm)
        .ok()?
        .flatten()
        .filter_map(|card| {
            let path = card.path().join("device/mem_info_vram_total");
            std::fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
        })
        .max()
}

fn nvidia_vram() -> Option<u64> {
    let mut child = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    // A wedged driver can make nvidia-smi hang; do not wait for it.
    for _ in 0..50 {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let out = child.wait_with_output().ok()?;
                return parse_nvidia_smi(&String::from_utf8_lossy(&out.stdout));
            }
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// One line per GPU, in MiB.
pub fn parse_nvidia_smi(output: &str) -> Option<u64> {
    output
        .lines()
        .filter_map(|line| line.trim().parse::<u64>().ok())
        .max()
        .map(|mib| mib * 1024 * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_largest_amd_card() {
        let root = std::env::temp_dir().join(format!("pa-gpu-{}", uuid::Uuid::new_v4()));
        for (card, bytes) in [("card0", "536870912\n"), ("card1", "17163091968\n")] {
            std::fs::create_dir_all(root.join(card).join("device")).unwrap();
            std::fs::write(root.join(card).join("device/mem_info_vram_total"), bytes).unwrap();
        }
        assert_eq!(amdgpu_vram_in(&root), Some(17_163_091_968));
        assert_eq!(amdgpu_vram_in(&root.join("absent")), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_nvidia_smi() {
        assert_eq!(parse_nvidia_smi("8192\n24576\n"), Some(24576 * 1024 * 1024));
        assert_eq!(parse_nvidia_smi("No devices were found\n"), None);
    }
}
