//! Source-local scan batch. Probe outside SQLite, reserve exact matches
//! before tag edits, then commit files one at a time. Only changed files
//! need staging. Large embedded covers spill to an unnamed temporary file.

use std::{
    collections::{HashMap, HashSet},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use anyhow::Result;
use tokio::runtime::Handle;

use super::JobDatabase;
use crate::{
    db::{
        self,
        indexing::{IndexError, Source},
    },
    library::{file_state::FileState, metadata::ScannedFile, reconcile, scan},
};

/// A forced scan may contain thousands of copies of the same cover.
#[derive(Default)]
struct Covers {
    offsets: HashMap<String, (u64, usize)>,
    bytes: Option<tempfile::SpooledTempFile>,
}

impl Covers {
    fn save(&mut self, file: &mut ScannedFile) -> Result<()> {
        let Some(image) = &mut file.artwork else {
            return Ok(());
        };
        let data = std::mem::take(&mut image.data);
        if !self.offsets.contains_key(&image.digest) {
            let buffer = self.bytes.get_or_insert_with(|| {
                tempfile::spooled_tempfile(8 * 1024 * 1024)
            });
            let offset = buffer.stream_position()?;
            buffer.write_all(&data)?;
            self.offsets
                .insert(image.digest.clone(), (offset, data.len()));
        }
        Ok(())
    }

    fn load(&mut self, file: &mut ScannedFile) -> Result<()> {
        if let (Some(image), Some(buffer)) =
            (&mut file.artwork, &mut self.bytes)
        {
            let (offset, len) = self.offsets[&image.digest];
            buffer.seek(SeekFrom::Start(offset))?;
            image.data.resize(len, 0);
            buffer.read_exact(&mut image.data)?;
        }
        Ok(())
    }
}

/// Scan each root independently on a blocking worker. Matches stay local to
/// the configured source.
pub(super) fn run(
    database: &JobDatabase,
    roots: &[PathBuf],
    scan: i64,
    force: bool,
    activity: &scan::Activity,
) -> Result<scan::Summary> {
    let pool = &database.pool;
    let runtime = Handle::current();
    let known = runtime.block_on(db::scans::known_paths(pool))?;
    let mut total = scan::Summary::default();
    for root in roots {
        let source = runtime.block_on(Source::load(pool, root))?;
        let counts =
            scan_source(database, &source, scan, force, activity, &known)?;
        total.skipped += counts.skipped;
        total.unchanged += counts.unchanged;
        total.audio_files += counts.audio_files;
        total.errors += counts.errors;
    }
    Ok(total)
}

/// Detect an unmount or a redirected root during a scan. A mount
/// changing between scans is allowed and handled by content matching.
fn mount(root: &Path) -> Result<(u64, u64)> {
    anyhow::ensure!(
        root.canonicalize()? == root,
        "Source directory changed; restart to revalidate it"
    );
    let metadata = root.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

fn scan_source(
    database: &JobDatabase,
    source: &Source,
    id: i64,
    force: bool,
    activity: &scan::Activity,
    known: &HashSet<PathBuf>,
) -> Result<scan::Summary> {
    let pool = &database.pool;
    let runtime = Handle::current();
    let root = source.root.to_string_lossy();
    let mounted = match mount(&source.root) {
        Ok(value) => value,
        Err(error) => {
            database.blocking_write(db::scans::record_error(
                pool,
                id,
                &root,
                &error.to_string(),
            ))?;
            return Ok(scan::Summary {
                errors: 1,
                ..Default::default()
            });
        }
    };
    let mut files = Vec::new();
    let mut directories = Vec::new();
    let mut covers = Covers::default();
    let roots = std::slice::from_ref(&source.root);
    let summary = scan::run_with_directories(
        roots,
        known,
        activity,
        |path| Ok(!force && super::unchanged(database, path, &runtime, id)?),
        |path| {
            if force {
                return Ok(false);
            }
            let (Some(name), Ok(state)) =
                (path.to_str(), FileState::read(path))
            else {
                return Ok(false);
            };
            Ok(database.blocking_write(db::scans::cached_copy(
                pool,
                id,
                source.id,
                name,
                &serde_json::to_string(&state)?,
            ))?)
        },
        |event| {
            match event {
                scan::Event::Audio { mut file } => {
                    covers.save(&mut file)?;
                    files.push(*file);
                }
                scan::Event::Error { path, message } => {
                    database.blocking_write(db::scans::record_error(
                        pool, id, &path, &message,
                    ))?;
                }
                scan::Event::Summary { .. } => {}
            }
            Ok(())
        },
        |directory| {
            directories.push(directory.to_owned());
            Ok(())
        },
    )?;
    let unchanged_mount = || -> Result<bool> {
        if mount(&source.root).ok() == Some(mounted) {
            return Ok(true);
        }
        database.blocking_write(db::scans::record_error(
            pool,
            id,
            &root,
            "External directory changed during scan; retry the scan",
        ))?;
        Ok(false)
    };
    if !unchanged_mount()? {
        return Ok(summary);
    }
    commit_source(database, source, id, activity, files, covers)?;
    for directory in directories {
        activity.touch();
        super::index_directory_artwork(
            database, source, &directory, id, &runtime,
        )?;
    }
    unchanged_mount()?;
    Ok(summary)
}

/// Only the worker handling this source can change its file identities.
fn commit_source(
    database: &JobDatabase,
    source: &Source,
    id: i64,
    activity: &scan::Activity,
    files: Vec<ScannedFile>,
    mut covers: Covers,
) -> Result<()> {
    let pool = &database.pool;
    let runtime = Handle::current();
    // A long scan may outlive an early observation. Reject stale files
    // before matching so they cannot take another track's identity.
    let mut ready = Vec::new();
    for file in files {
        activity.touch();
        if FileState::read(Path::new(&file.path))
            .is_ok_and(|s| Some(s) == file.state)
        {
            ready.push(file);
        } else {
            database.blocking_write(db::scans::record_error(
                pool,
                id,
                &file.path,
                "File changed after probing; retry the scan",
            ))?;
        }
    }
    let files = ready;
    if files.is_empty() {
        return Ok(());
    }
    let previous = runtime.block_on(source.previous(pool, id))?;
    let matches = reconcile::identify(&previous, &files);
    let moves =
        reconcile::album_moves(&source.root, &previous, &files, &matches);
    database.blocking_write(source.relocate(pool, moves))?;
    for (mut file, identity) in files.into_iter().zip(matches) {
        activity.touch();
        covers.load(&mut file)?;
        let path = file.path.clone();
        match database.blocking_write(db::indexing::apply(
            pool,
            id,
            file,
            Some(source),
            Some(identity),
        )) {
            Ok(()) => {}
            Err(IndexError::Invalid(message)) => {
                database.blocking_write(db::scans::record_error(
                    pool, id, &path, message,
                ))?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
