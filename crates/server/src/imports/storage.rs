//! Private managed storage; external collection roots are never written.
//!
//! Require an exclusively owned root. Descriptor-relative creation rejects
//! symlinks, and only server-generated names appear below that root. A file
//! is published with a no-replace hard link on the same filesystem, after
//! the import intent is durable in SQLite. The original staging link is
//! removed only after the database commit; recovery can repeat publication.

use anyhow::{Context, Result, ensure};
use rustix::{
    fd::OwnedFd,
    fs::{Mode, OFlags, mkdirat, open, openat},
    io::Errno,
};
use std::{
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    sync::{Arc, RwLock},
};

/// Server-exclusive managed filesystem boundary.
#[derive(Debug, Clone)]
pub(crate) struct Storage {
    /// Absolute root, separate from all external collection roots.
    pub(crate) root: PathBuf,
    /// Read-only roots permitted for exact content reuse.
    pub(crate) external: Vec<PathBuf>,
    /// All worker clones must see the same binding after disk replacement.
    identity: Arc<RwLock<Option<String>>>,
}

/// Create/open normal components without following a symlink at any level.
fn create_directory(path: &Path) -> Result<OwnedFd> {
    let flags = OFlags::RDONLY
        | OFlags::DIRECTORY
        | OFlags::NOFOLLOW
        | OFlags::CLOEXEC;
    let mut fd = open("/", flags, Mode::empty())?;
    for part in path.strip_prefix("/")?.components() {
        let Component::Normal(name) = part else {
            anyhow::bail!("Managed paths must contain normal components");
        };
        match mkdirat(&fd, name, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
        fd = openat(&fd, name, flags, Mode::empty())?;
    }
    Ok(fd)
}

impl Storage {
    /// Validate the configured path without creating anything on the disk.
    pub(crate) fn locate(
        path: &Path,
        external: &[PathBuf],
        id: Option<String>,
    ) -> Result<Self> {
        let root = std::path::absolute(path)?;
        let root: PathBuf = root
            .components()
            .filter(|p| *p != Component::CurDir)
            .collect();
        ensure!(
            root.to_str().is_some_and(
                |s| s.len() < 3800 && !s.chars().any(char::is_control)
            ) && !root.components().any(|p| p == Component::ParentDir),
            "Invalid managed storage path"
        );
        for other in external {
            ensure!(
                !root.starts_with(other) && !other.starts_with(&root),
                "Managed storage must not overlap external library roots"
            );
        }
        Ok(Self {
            root,
            external: external.to_vec(),
            identity: Arc::new(RwLock::new(id)),
        })
    }

    #[cfg(test)]
    pub(crate) fn prepare(path: &Path, external: &[PathBuf]) -> Result<Self> {
        let storage = Self::locate(path, external, None)?;
        let id = storage.initialize(false)?;
        storage.bind(id);
        storage.prepare_directories()?;
        Ok(storage)
    }

    /// Install a new binding only after the database commit succeeds.
    pub(crate) fn bind(&self, id: String) {
        *self.identity.write().unwrap_or_else(|e| e.into_inner()) = Some(id);
    }

    /// Use a fresh UUID v4 and never overwrite a marker on another disk.
    /// Only a verified pre-marker installation may contain existing objects.
    pub(crate) fn initialize(&self, legacy: bool) -> Result<String> {
        use std::io::Write;
        let dir = create_directory(&self.root)?;
        self.private_root(&dir)?;
        if !legacy {
            for entry in fs::read_dir(&self.root)? {
                let entry = entry?;
                // Older empty stores already have both private directories.
                ensure!(
                    (entry.file_name() == "objects"
                        || entry.file_name() == ".staging")
                        && entry.file_type()?.is_dir()
                        && fs::read_dir(entry.path())?.next().is_none(),
                    "Storage directory must be empty"
                );
            }
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
        bytes[6] = (bytes[6] & 15) | 0x40;
        bytes[8] = (bytes[8] & 63) | 0x80;
        let hex = format!("{:032x}", u128::from_be_bytes(bytes));
        let id = format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        let mut marker = File::from(openat(
            &dir,
            ".shprotify",
            OFlags::CREATE
                | OFlags::EXCL
                | OFlags::WRONLY
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        writeln!(marker, "{id}")?;
        marker.sync_all()?;
        File::from(dir).sync_all()?;
        Ok(id)
    }

    fn private_root(&self, dir: &OwnedFd) -> Result<()> {
        ensure!(
            rustix::fs::fstat(dir)?.st_mode & 0o077 == 0,
            "Managed storage must be private (mode 0700)"
        );
        Ok(())
    }

    /// Opening a configured root must never recreate a missing mount.
    fn open_root(&self) -> Result<OwnedFd> {
        let flags = OFlags::RDONLY
            | OFlags::DIRECTORY
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC;
        let mut dir = open("/", flags, Mode::empty())?;
        for part in self.root.strip_prefix("/")?.components() {
            dir = openat(&dir, part.as_os_str(), flags, Mode::empty())?;
        }
        self.private_root(&dir)?;
        Ok(dir)
    }

    /// Check the marker through the directory being used for the operation.
    fn verified_root(&self) -> Result<OwnedFd> {
        use std::io::Read;
        let dir = self.open_root()?;
        let mut marker = File::from(openat(
            &dir,
            ".shprotify",
            OFlags::RDONLY
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC
                | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let metadata = marker.metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= 37,
            "Invalid storage marker"
        );
        let mut text = String::new();
        (&mut marker).take(40).read_to_string(&mut text)?;
        let expected = self.identity.read().unwrap_or_else(|e| e.into_inner());
        ensure!(
            expected.as_deref() == Some(text.trim_end_matches('\n')),
            "Storage ID does not match"
        );
        Ok(dir)
    }

    pub(crate) fn verify(&self) -> Result<()> {
        self.verified_root().map(drop)
    }

    /// A marker probe may take a store offline. Only the storage service
    /// restores availability after validating the mount and recovering jobs.
    pub(crate) async fn refresh(
        &self,
        pool: &sqlx::SqlitePool,
    ) -> sqlx::Result<bool> {
        let disk = self.clone();
        let ok = tokio::task::spawn_blocking(move || disk.verify().is_ok())
            .await
            .unwrap_or(false);
        if !ok {
            crate::db::storage::online(pool, false).await?;
        }
        Ok(ok)
    }

    /// A valid marker authorizes recreating missing private subdirectories.
    pub(crate) fn prepare_directories(&self) -> Result<()> {
        let dir = self.verified_root()?;
        for name in [".staging", "objects"] {
            match mkdirat(&dir, name, Mode::RWXU) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
            let sub = openat(
                &dir,
                name,
                OFlags::RDONLY
                    | OFlags::DIRECTORY
                    | OFlags::NOFOLLOW
                    | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            self.private_root(&sub)?;
        }
        Ok(())
    }

    /// One private staging directory per durable, server-assigned job ID.
    pub(crate) fn stage(&self, job: i64) -> Result<PathBuf> {
        let path = self.root.join(".staging").join(job.to_string());
        let dir = self.verified_root()?;
        let flags = OFlags::RDONLY
            | OFlags::DIRECTORY
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC;
        let staging = openat(&dir, ".staging", flags, Mode::empty())?;
        let name = job.to_string();
        match mkdirat(&staging, name.as_str(), Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        let sub = openat(&staging, name.as_str(), flags, Mode::empty())?;
        self.private_root(&sub)?;
        Ok(path)
    }

    /// Deterministic content name; no source titles become filesystem paths.
    pub(crate) fn object(&self, digest: &str, format: &str) -> PathBuf {
        self.root.join("objects").join(format!("{digest}.{format}"))
    }

    /// Verify the journal target is exactly a generated direct object child.
    pub(crate) fn checked_object(
        &self,
        path: &str,
        digest: &str,
    ) -> Result<PathBuf> {
        let path = self.root.join(path);
        ensure!(
            digest.len() == 64
                && digest.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid import digest"
        );
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .context("Missing import format")?;
        ensure!(
            extension.bytes().all(|b| b.is_ascii_alphanumeric())
                && path == self.object(digest, extension),
            "Invalid import path"
        );
        Ok(path)
    }

    /// Remove only unchanged, regular objects inside the private object root.
    /// Missing bytes are an idempotent success for crash recovery. Every
    /// component is opened without following symlinks; unlink uses the same
    /// directory descriptor. The managed root must remain server-exclusive.
    pub(crate) fn remove(&self, path: &str, digest: &str) -> Result<()> {
        use rustix::fs::{AtFlags, unlinkat};
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let path = self.checked_object(path, digest)?;
        let flags = OFlags::RDONLY
            | OFlags::DIRECTORY
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC;
        let directory =
            openat(self.verified_root()?, "objects", flags, Mode::empty())?;
        let name = path.file_name().context("Missing object name")?;
        let fd = match openat(
            &directory,
            name,
            OFlags::RDONLY
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC
                | OFlags::NONBLOCK,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut file = File::from(fd);
        ensure!(file.metadata()?.is_file(), "Object must be a regular file");
        let mut hash = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        ensure!(
            hash.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
                == digest,
            "Managed object content changed"
        );
        unlinkat(&directory, name, AtFlags::empty())?;
        File::from(directory).sync_all()?;
        Ok(())
    }

    /// Publish a verified file without replacing an existing object.
    pub(crate) fn publish(&self, stage: &Path, object: &Path) -> Result<()> {
        use rustix::fs::{AtFlags, linkat};
        let root = self.verified_root()?;
        let dir = openat(
            &root,
            "objects",
            OFlags::RDONLY
                | OFlags::DIRECTORY
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let file =
            crate::audio::open(std::slice::from_ref(&self.root), stage)?;
        file.file
            .set_permissions(fs::Permissions::from_mode(0o600))?;
        file.file.sync_all()?;
        let name = object.file_name().context("Missing object name")?;
        match linkat(
            &root,
            stage.strip_prefix(&self.root)?,
            &dir,
            name,
            AtFlags::empty(),
        ) {
            Ok(()) => {}
            Err(Errno::EXIST) => {
                // The caller re-probes and checks the complete object digest.
                crate::audio::open(std::slice::from_ref(&self.root), object)?;
            }
            Err(e) => return Err(e.into()),
        }
        File::from(dir).sync_all()?;
        Ok(())
    }

    /// Remove only this job's private scratch tree, never imported objects.
    pub(crate) fn cleanup(&self, job: i64) -> Result<()> {
        self.verify()?;
        let path = self.root.join(".staging").join(job.to_string());
        match fs::remove_dir_all(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Measure only staging files and retain a little free filesystem space.
    pub(crate) fn has_temporary_space(
        &self,
        budget: u64,
        additional: u64,
    ) -> Result<bool> {
        self.verify()?;
        let staging = self.root.join(".staging");
        let fs = rustix::fs::statvfs(&staging)?;
        let available = fs.f_bavail.saturating_mul(fs.f_frsize);
        let capacity = fs.f_blocks.saturating_mul(fs.f_frsize);
        let reserve = (capacity / 20).min(256 * 1024 * 1024);
        if available < reserve.saturating_add(additional) {
            return Ok(false);
        }
        let mut used = 0u64;
        for entry in fs::read_dir(staging)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            match Self::stage_size(&entry.path()) {
                Ok(size) => used = used.saturating_add(size),
                Err(error) if missing(&error) => continue,
                Err(error) => return Err(error),
            }
            if used.saturating_add(additional) > budget {
                return Ok(false);
            }
        }
        Ok(used.saturating_add(additional) <= budget)
    }

    /// Disk progress and hard encoded-size bound, including partial files.
    pub(crate) fn stage_size(path: &Path) -> Result<u64> {
        let mut size = 0_u64;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let m = match fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    // Providers rename partial files during transfer.
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            ensure!(m.is_file(), "Unexpected staging entry");
            size =
                size.checked_add(m.len()).context("Staging size overflow")?;
        }
        Ok(size)
    }

    /// Select exactly one nonempty regular output; reject partial artifacts.
    pub(crate) fn artifact(path: &Path) -> Result<PathBuf> {
        let files: Vec<_> =
            fs::read_dir(path)?.collect::<std::io::Result<_>>()?;
        ensure!(files.len() == 1, "Expected one complete audio artifact");
        let path = files[0].path();
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(
            metadata.is_file()
                && metadata.len() > 0
                && path.file_name().is_some_and(|n| n
                    .to_string_lossy()
                    .starts_with("audio."))
                && path
                    .extension()
                    .is_some_and(|e| e != "part" && e != "ytdl"),
            "Invalid downloaded artifact"
        );
        Ok(path)
    }
}

fn missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    //! Filesystem ownership boundaries and non-replacing publication.
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn temporary_budget_counts_all_stages_and_excludes_objects() {
        let dir = tempfile::tempdir().unwrap();
        let storage =
            Storage::prepare(&dir.path().join("managed"), &[]).unwrap();
        fs::write(storage.stage(1).unwrap().join("audio.wav"), [0; 8])
            .unwrap();
        fs::write(storage.stage(2).unwrap().join("audio.part"), [0; 4])
            .unwrap();
        fs::write(storage.root.join("objects/published.wav"), [0; 64])
            .unwrap();
        assert!(storage.has_temporary_space(12, 0).unwrap());
        assert!(!storage.has_temporary_space(12, 1).unwrap());
        storage.cleanup(1).unwrap();
        assert!(storage.has_temporary_space(12, 1).unwrap());
    }

    /// No external-root overlap, traversal or symlink can become managed
    /// storage.
    #[test]
    fn rejects_overlap_links_and_shared_permissions_before_import() {
        let dir = tempfile::tempdir().unwrap();
        let external = dir.path().join("external");
        fs::create_dir(&external).unwrap();
        for root in [&external, &external.join("managed"), dir.path()] {
            assert!(
                Storage::prepare(root, std::slice::from_ref(&external))
                    .is_err()
            );
        }
        assert!(!external.join("managed").exists());
        let alias = dir.path().join("alias");
        symlink(&external, &alias).unwrap();
        assert!(Storage::prepare(&alias, &[]).is_err());
        assert!(Storage::prepare(&alias.join("managed"), &[]).is_err());
        assert!(
            Storage::prepare(&dir.path().join("x/../managed"), &[]).is_err()
        );
        fs::set_permissions(&external, fs::Permissions::from_mode(0o755))
            .unwrap();
        assert!(Storage::prepare(&external, &[]).is_err());
    }

    /// Publication retains existing bytes; callers must verify their digest.
    #[test]
    fn publishes_without_replacing_and_rejects_partial_or_linked_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let storage =
            Storage::prepare(&dir.path().join("managed"), &[]).unwrap();
        let stage = storage.stage(1).unwrap();
        let audio = stage.join("audio.wav");
        fs::write(&audio, b"first").unwrap();
        let object = storage.object(&"a".repeat(64), "wav");
        storage.publish(&audio, &object).unwrap();
        assert_eq!(fs::read(&object).unwrap(), b"first");
        fs::remove_file(&audio).unwrap();
        fs::write(&audio, b"second").unwrap();
        storage.publish(&audio, &object).unwrap();
        assert_eq!(fs::read(&object).unwrap(), b"first");
        fs::remove_file(&audio).unwrap();
        symlink(&object, &audio).unwrap();
        assert!(Storage::artifact(&stage).is_err());
        assert!(storage.publish(&audio, &object).is_err());
        storage.cleanup(1).unwrap();
        assert_eq!(fs::read(&object).unwrap(), b"first");
        let stage = storage.stage(2).unwrap();
        fs::write(stage.join("audio.wav.part"), b"incomplete").unwrap();
        assert!(Storage::artifact(&stage).is_err());
        assert!(
            storage
                .checked_object("/outside/file.wav", &"a".repeat(64))
                .is_err()
        );
    }
}
