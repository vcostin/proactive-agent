//! Platform modules: per-OS single source of truth for app-managed artifact definitions.
//!
//! Host OS (Linux) has a populated catalog. Guest OS modules compile and register
//! without executing Host-only install side effects.

pub mod artifact;
pub mod linux;
pub mod macos;
pub mod paths;
pub mod pins;
mod shared;
pub mod windows;

pub use artifact::{
    artifact_ready, find_artifact, verify_catalog, ArchiveLayout, ArtifactDef, ArtifactRoot,
    ArtifactSource, LayoutRoots, VerifyRule, VerifyStatus,
};

/// Identifier for the OS this build targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformId {
    Linux,
    Windows,
    Macos,
}

impl PlatformId {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Macos => "macos",
        }
    }
}

/// A Platform module: catalog of app-managed artifacts for one OS.
pub trait PlatformModule: Send + Sync {
    fn id(&self) -> PlatformId;
    fn artifacts(&self) -> &'static [ArtifactDef];
}

pub fn current_module() -> &'static dyn PlatformModule {
    match PlatformId::current() {
        PlatformId::Linux => &linux::LinuxPlatform,
        PlatformId::Windows => &windows::WindowsPlatform,
        PlatformId::Macos => &macos::MacosPlatform,
    }
}

/// All registered Platform modules (Host + Guests) — for compile/registration checks.
pub fn all_modules() -> &'static [&'static dyn PlatformModule] {
    &[
        &linux::LinuxPlatform,
        &windows::WindowsPlatform,
        &macos::MacosPlatform,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_modules_register_without_host_side_effects() {
        let modules = all_modules();
        assert_eq!(modules.len(), 3);
        for m in modules {
            // Merely reading the catalog must not download or install anything.
            let _ = m.artifacts();
            assert!(!m.id().as_str().is_empty());
        }
    }

    #[test]
    fn every_pinned_download_is_complete() {
        for module in all_modules() {
            for def in module.artifacts() {
                let Some(pin) = def.source.pin() else { continue };
                assert_eq!(pin.sha256.len(), 64, "{}", def.id);
                assert!(pin.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{}", def.id);
                assert!(pin.url.starts_with("https://"), "{}", def.id);
                assert!(pin.size > 0 && !pin.version.is_empty(), "{}", def.id);
                assert!(!pin.url.contains("/latest/") && !pin.url.contains("/resolve/main/"));
            }
        }
    }

    #[test]
    fn current_module_matches_compile_target() {
        let id = current_module().id();
        #[cfg(target_os = "linux")]
        assert_eq!(id, PlatformId::Linux);
        #[cfg(target_os = "windows")]
        assert_eq!(id, PlatformId::Windows);
        #[cfg(target_os = "macos")]
        assert_eq!(id, PlatformId::Macos);
    }
}
