//! Installs one catalog artifact and records which version is installed.
//!
//! The record is the pinned SHA-256, written next to what was installed. Setup
//! repair compares it with the current pin to tell "outdated" from "ready".

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use reqwest::Client;

use super::download::{self, disk_error, DownloadError, Job};
use crate::platform::pins::Pin;
use crate::platform::{artifact_ready, ArchiveLayout, ArtifactDef, ArtifactSource, LayoutRoots};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    Missing,
    /// Present and usable, but not the version this build expects.
    Outdated,
    Ready,
}

fn record_path(def: &ArtifactDef, roots: &LayoutRoots) -> PathBuf {
    roots.install_dir(def).join(format!(".{}.installed", def.id))
}

fn read_record(def: &ArtifactDef, roots: &LayoutRoots) -> Option<String> {
    let text = fs::read_to_string(record_path(def, roots)).ok()?;
    text.split_whitespace().last().map(str::to_string)
}

fn write_record(path: &Path, pin: &Pin) -> io::Result<()> {
    let tmp = path.with_extension("installed.tmp");
    fs::write(&tmp, format!("{} {}\n", pin.version, pin.sha256))?;
    fs::rename(tmp, path)
}

/// What is on disk, compared with the pinned version. Cheap: never hashes.
pub fn install_state(def: &ArtifactDef, roots: &LayoutRoots) -> InstallState {
    if !artifact_ready(def, roots) {
        return InstallState::Missing;
    }
    let Some(pin) = def.source.pin() else {
        return InstallState::Ready;
    };
    let current = match (read_record(def, roots), def.source) {
        (Some(sha), ArtifactSource::File(_)) => {
            sha == pin.sha256 && size_of(&roots.resolve(def)) == Some(pin.size)
        }
        (Some(sha), _) => sha == pin.sha256,
        // A file placed by hand or by an older build: its size identifies it.
        (None, ArtifactSource::File(_)) => size_of(&roots.resolve(def)) == Some(pin.size),
        (None, _) => false,
    };
    if current {
        InstallState::Ready
    } else {
        InstallState::Outdated
    }
}

/// Where the download for `def` lands: the file itself, or the archive next to
/// the directory it will be unpacked into.
pub fn download_dest(def: &ArtifactDef, roots: &LayoutRoots) -> PathBuf {
    match def.source {
        ArtifactSource::Archive(..) => {
            let target = roots.install_dir(def);
            let parent = target.parent().unwrap_or(&roots.binaries);
            parent.join(format!(".{}.download", def.id))
        }
        _ => roots.resolve(def),
    }
}

/// Bytes still to be fetched for `def`, allowing for a partial download.
pub fn remaining_bytes(def: &ArtifactDef, roots: &LayoutRoots) -> u64 {
    def.source.pin().map_or(0, |pin| {
        pin.size
            .saturating_sub(download::partial_bytes(&download_dest(def, roots), pin))
    })
}

fn size_of(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|m| m.len())
}

/// Download and install `def` unless it is already at the pinned version.
pub async fn install(
    client: &Client,
    def: &ArtifactDef,
    roots: &LayoutRoots,
    job: &Job,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<(), DownloadError> {
    if install_state(def, roots) == InstallState::Ready {
        return Ok(());
    }
    match def.source {
        ArtifactSource::Manual => Err(DownloadError::Unsupported),
        ArtifactSource::File(pin) => {
            let dest = roots.resolve(def);
            // Adopt a file that is already there and correct.
            let have_it = size_of(&dest) == Some(pin.size)
                && download::hash_of(&dest).await? == pin.sha256;
            if !have_it {
                download::fetch(client, &pin, &dest, job, progress).await?;
            }
            write_record(&record_path(def, roots), &pin).map_err(disk_error)
        }
        ArtifactSource::Archive(pin, layout) => {
            let target = roots.install_dir(def);
            let archive = download_dest(def, roots);
            download::fetch(client, &pin, &archive, job, progress).await?;

            let def = *def;
            let unpacked =
                tokio::task::spawn_blocking(move || unpack_into(&def, &archive, layout, &target))
                    .await
                    .map_err(|e| DownloadError::Archive(e.to_string()))?;
            unpacked
        }
    }
}

/// Unpack into a staging directory, then swap it in for `target`, so a failure
/// leaves the previous install untouched and old and new libraries never mix.
fn unpack_into(
    def: &ArtifactDef,
    archive: &Path,
    layout: ArchiveLayout,
    target: &Path,
) -> Result<(), DownloadError> {
    let pin = def.source.pin().ok_or(DownloadError::Unsupported)?;
    let parent = target.parent().unwrap_or(Path::new("."));
    let staging = parent.join(format!(".{}.staging", def.id));
    let previous = parent.join(format!(".{}.previous", def.id));
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&previous);
    fs::create_dir_all(&staging).map_err(disk_error)?;

    let result = (|| {
        if pin.url.ends_with(".zip") {
            unpack_zip(archive, layout, &staging)?;
        } else {
            unpack_tar_gz(archive, layout, &staging)?;
        }
        finish_layout(def, layout, &staging)?;
        write_record(&staging.join(format!(".{}.installed", def.id)), pin).map_err(disk_error)?;

        let had_previous = target.exists();
        if had_previous {
            fs::rename(target, &previous).map_err(disk_error)?;
        }
        if let Err(e) = fs::rename(&staging, target) {
            if had_previous {
                let _ = fs::rename(&previous, target);
            }
            return Err(disk_error(e));
        }
        Ok(())
    })();

    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&previous);
    let _ = fs::remove_file(archive);
    result
}

/// Give the program the file name the app looks for, and check the essentials.
fn finish_layout(
    def: &ArtifactDef,
    layout: ArchiveLayout,
    dir: &Path,
) -> Result<(), DownloadError> {
    let missing = |what: &str| DownloadError::Archive(format!("{what} is not in the package"));
    match layout {
        ArchiveLayout::Llama | ArchiveLayout::Piper => {
            let plain = dir.join(if cfg!(windows) {
                format!("{}.exe", def.filename)
            } else {
                def.filename.to_string()
            });
            // A package for another OS names the program differently.
            let plain = if plain.is_file() {
                plain
            } else {
                [def.filename.to_string(), format!("{}.exe", def.filename)]
                    .iter()
                    .map(|n| dir.join(n))
                    .find(|p| p.is_file())
                    .ok_or_else(|| missing(def.filename))?
            };
            let named = dir.join(crate::sidecar_filename(def.filename));
            fs::rename(&plain, &named).map_err(disk_error)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&named, fs::Permissions::from_mode(0o755))
                    .map_err(disk_error)?;
            }
        }
        ArchiveLayout::OnnxRuntime => {
            let found = fs::read_dir(dir)
                .map_err(disk_error)?
                .flatten()
                .any(|e| e.file_name().to_string_lossy().contains("onnxruntime"));
            if !found {
                return Err(missing("the ONNX Runtime library"));
            }
        }
    }
    Ok(())
}

/// Where an archive entry goes, relative to the install directory. `None` skips it.
fn destination(entry: &Path, layout: ArchiveLayout) -> Result<Option<PathBuf>, DownloadError> {
    let mut parts = Vec::new();
    for component in entry.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_os_string()),
            Component::CurDir => {}
            _ => {
                return Err(DownloadError::Archive(format!(
                    "unsafe path {}",
                    entry.display()
                )))
            }
        }
    }
    let Some(name) = parts.last().map(|n| n.to_string_lossy().into_owned()) else {
        return Ok(None);
    };
    let library = name.contains(".so") || name.ends_with(".dylib") || name.ends_with(".dll");
    Ok(match layout {
        // Tar releases nest everything in one folder; the Windows zip is flat.
        ArchiveLayout::Llama => {
            let program = name == "llama-server" || name == "llama-server.exe";
            (library || program || name == "LICENSE").then(|| PathBuf::from(name))
        }
        ArchiveLayout::Piper => {
            if parts.first().is_some_and(|p| p == "piper") {
                parts.remove(0);
            }
            (!parts.is_empty()).then(|| parts.iter().collect())
        }
        ArchiveLayout::OnnxRuntime => {
            let in_lib = parts.len() >= 2 && parts[parts.len() - 2] == "lib";
            (in_lib && library).then(|| PathBuf::from(name))
        }
    })
}

fn unpack_tar_gz(archive: &Path, layout: ArchiveLayout, into: &Path) -> Result<(), DownloadError> {
    let bad = |e: io::Error| DownloadError::Archive(e.to_string());
    let file = fs::File::open(archive).map_err(disk_error)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in tar.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let Some(relative) = destination(&entry.path().map_err(bad)?, layout)? else {
            continue;
        };
        let dest = into.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(disk_error)?;
        }
        if kind.is_symlink() {
            // Library version links point at a sibling; anything else is refused.
            let link = entry.link_name().map_err(bad)?.unwrap_or_default();
            if link.components().count() != 1
                || !matches!(link.components().next(), Some(Component::Normal(_)))
            {
                return Err(DownloadError::Archive(format!(
                    "unsafe link {}",
                    link.display()
                )));
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link, &dest).map_err(disk_error)?;
        } else if kind.is_file() {
            entry.unpack(&dest).map_err(disk_error)?;
        }
    }
    Ok(())
}

fn unpack_zip(archive: &Path, layout: ArchiveLayout, into: &Path) -> Result<(), DownloadError> {
    let bad = |e: zip::result::ZipError| DownloadError::Archive(e.to_string());
    let file = fs::File::open(archive).map_err(disk_error)?;
    let mut zip = zip::ZipArchive::new(file).map_err(bad)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(bad)?;
        if entry.is_dir() {
            continue;
        }
        let Some(relative) = destination(Path::new(entry.name()), layout)? else {
            continue;
        };
        let dest = into.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(disk_error)?;
        }
        let mut out = fs::File::create(dest).map_err(disk_error)?;
        io::copy(&mut entry, &mut out).map_err(disk_error)?;
    }
    Ok(())
}
