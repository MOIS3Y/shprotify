//! Local preflight checks. No database, storage initialization or network.

use super::Config;
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};

impl Config {
    /// Validate before any command can create SQLite files in the private
    /// music directory, including when its path is derived from the DB.
    pub(super) fn validate_storage_paths(&self) -> Result<()> {
        let database = comparison_path(Path::new(&self.database.path))?;
        let managed = comparison_path(&self.managed_directory())?;
        ensure!(
            !database.starts_with(&managed) && !managed.starts_with(&database),
            "database.path and library.managed.directory must not overlap"
        );
        Ok(())
    }

    /// Check the local resources of enabled features without running tools.
    pub(crate) fn check(&self) -> Result<()> {
        let roots = crate::library::directories::prepare(
            &self.library.external.paths(),
        )?;
        let managed = self.managed_directory();
        crate::imports::storage::Storage::locate(&managed, &roots, None)?;
        check_destination(Path::new(&self.database.path), false)
            .context("Invalid database.path")?;
        check_destination(&managed, true)
            .context("Invalid library.managed.directory")?;
        let imports = &self.library.imports;
        if imports.enabled {
            if imports.files.enabled
                || imports.links.enabled
                || imports.youtube.enabled
            {
                executable(&imports.ffmpeg_path)
                    .context("Invalid library.imports.ffmpeg_path")?;
            }
            if imports.youtube.enabled {
                let yt = &imports.youtube;
                executable(&yt.yt_dlp_path)
                    .context("Invalid library.imports.youtube.yt_dlp_path")?;
                executable(&yt.deno_path)
                    .context("Invalid library.imports.youtube.deno_path")?;
                readable(yt.cookies_file.as_deref())
                    .context("Invalid library.imports.youtube.cookies_file")?;
            }
        }
        if self.metadata.acoustid_enabled() {
            executable(&self.metadata.acoustid.fpcalc_path)
                .context("Invalid metadata.acoustid.fpcalc_path")?;
        }
        if self.library.audio_analysis.enabled {
            let neural = &self.library.audio_analysis.neural;
            readable(neural.embedding_model_path.as_deref()).context(
                "Invalid library.audio_analysis.neural.embedding_model_path",
            )?;
            readable(neural.mood_model_path.as_deref()).context(
                "Invalid library.audio_analysis.neural.mood_model_path",
            )?;
        }
        Ok(())
    }
}

/// Resolve existing aliases without requiring a first-run directory or a
/// mounted music disk. Never use the comparison path to open a file.
fn comparison_path(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    for ancestor in path.ancestors() {
        if let Ok(mut resolved) = ancestor.canonicalize() {
            for part in path.strip_prefix(ancestor)?.components() {
                match part {
                    Component::ParentDir => {
                        resolved.pop();
                    }
                    other => resolved.push(other),
                }
            }
            return Ok(resolved);
        }
    }
    Ok(path)
}

/// A first start may create missing directories, but cannot reuse a file.
fn check_destination(path: &Path, directory: bool) -> Result<()> {
    let path = std::path::absolute(path)?;
    for ancestor in path.ancestors() {
        if ancestor.try_exists()? {
            let expected_directory = directory || ancestor != path;
            ensure!(
                if expected_directory {
                    ancestor.is_dir()
                } else {
                    ancestor.is_file()
                },
                "Wrong file type at {}",
                ancestor.display()
            );
            break;
        }
    }
    Ok(())
}

fn readable(path: Option<&Path>) -> Result<()> {
    if let Some(path) = path {
        ensure!(path.is_file(), "Expected a regular file");
        fs::File::open(path)?;
    }
    Ok(())
}

fn executable(value: &str) -> Result<()> {
    let usable = |path: &Path| {
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let found = if value.contains('/') {
        usable(Path::new(value))
    } else {
        env::var_os("PATH").is_some_and(|paths| {
            env::split_paths(&paths).any(|p| usable(&p.join(value)))
        })
    };
    ensure!(found, "Executable not found or lacks execute permission");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preflight_checks_only_active_tools_and_never_creates_storage() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("new/catalog.db");
        let mut config = Config::default();
        config.database.path = db.display().to_string();
        config.library.imports.ffmpeg_path =
            temp.path().join("missing").display().to_string();
        let err = config.check().unwrap_err();
        assert!(err.to_string().contains("ffmpeg_path"));
        config.library.imports.enabled = false;
        config.check().unwrap();
        assert!(!db.parent().unwrap().exists());
        config.library.audio_analysis.neural.embedding_model_path =
            Some(temp.path().join("missing.onnx"));
        assert!(
            config
                .check()
                .unwrap_err()
                .to_string()
                .contains("embedding_model_path")
        );
        config.library.audio_analysis.enabled = false;
        config.check().unwrap();
        assert!(!db.parent().unwrap().exists());
    }
}
