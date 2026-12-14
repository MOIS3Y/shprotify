//! Match an entire source before committing changes. Exact file matches
//! have priority over packet matches, including during path swaps.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use crate::library::{
    matching::{MatchingTags, album_location},
    metadata::ScannedFile,
};

/// Previous catalog identity. A failed read cannot establish a move.
#[derive(sqlx::FromRow)]
pub(crate) struct Previous {
    pub(crate) id: i64,
    pub(crate) path: String,
    pub(crate) sha256: Option<String>,
    pub(crate) audio_sha256: Option<String>,
    pub(crate) seen: bool,
    pub(crate) failed: bool,
    pub(crate) release_id: Option<i64>,
}

#[derive(Default, Debug, PartialEq)]
pub(crate) enum Match {
    #[default]
    New,
    Existing {
        id: i64,
        moved: bool,
    },
    Copy,
}

/// The album's directory is relative to the stable source.
#[derive(Debug, Hash, Eq, PartialEq)]
pub(crate) struct Album {
    pub(crate) folder: String,
    pub(crate) title: String,
    pub(crate) credit: String,
}

impl Album {
    fn from_file(file: &ScannedFile, root: &Path) -> Option<Self> {
        let tags = MatchingTags::parse(&file.tags).ok()?;
        let (folder, _) = album_location(Path::new(&file.path), Some(root))?;
        Some(Self {
            folder: Path::new(folder)
                .strip_prefix(root)
                .ok()?
                .to_str()?
                .into(),
            title: tags.album?,
            credit: tags.album_artist.unwrap_or_default(),
        })
    }
}

/// Each distinct digest has one representative. Prefer the original
/// location, then lexical order. Cached originals already own their hash.
pub(crate) fn identify(
    previous: &[Previous],
    files: &[ScannedFile],
) -> Vec<Match> {
    let mut matches: Vec<_> = files.iter().map(|_| Match::New).collect();
    let mut by_hash = HashMap::new();
    let mut by_audio = HashMap::new();
    for old in previous {
        if let Some(hash) = &old.sha256 {
            by_hash.insert(hash, old);
        }
        if let Some(hash) = &old.audio_sha256 {
            by_audio.entry(hash).or_insert_with(Vec::new).push(old);
        }
    }
    let mut representatives = HashMap::new();
    for (i, file) in files.iter().enumerate() {
        let Some(hash) = &file.sha256 else { continue };
        let original = by_hash.get(hash);
        if original.is_some_and(|o| o.seen || o.failed) {
            matches[i] = Match::Copy;
            continue;
        }
        let rank = |file: &ScannedFile| {
            !original.is_some_and(|old| old.path == file.path)
        };
        let best = representatives.entry(hash).or_insert(i);
        if *best != i {
            if (rank(file), &file.path)
                < (rank(&files[*best]), &files[*best].path)
            {
                matches[*best] = Match::Copy;
                *best = i;
            } else {
                matches[i] = Match::Copy;
            }
        }
    }
    let mut pending = HashMap::new();
    let mut claimed = HashSet::new();
    for (hash, i) in representatives {
        let file = &files[i];
        if let Some(old) = by_hash.get(hash) {
            matches[i] = Match::Existing {
                id: old.id,
                moved: old.path != file.path,
            };
            claimed.insert(old.id);
        } else if let Some(audio) = &file.audio_sha256 {
            pending.entry(audio).or_insert_with(Vec::new).push(i);
        }
    }
    for (audio, indices) in pending {
        let Some(old) = by_audio.get(audio) else {
            continue;
        };
        for &i in &indices {
            // A tag edit at a known path must not steal an exact match.
            // Across paths require a unique pair in the whole source.
            let mut candidates = old.iter().filter(|o| {
                !o.seen
                    && !o.failed
                    && !claimed.contains(&o.id)
                    && (o.path == files[i].path
                        || (old.len() == 1 && indices.len() == 1))
            });
            if let Some(o) = candidates.next()
                && candidates.next().is_none()
            {
                matches[i] = Match::Existing {
                    id: o.id,
                    moved: o.path != files[i].path,
                };
                claimed.insert(o.id);
            }
        }
    }
    matches
}

/// Reuse an edition only when the complete original membership moves
/// together. A cached track remaining behind rules out a full move.
pub(crate) fn album_moves(
    root: &Path,
    previous: &[Previous],
    files: &[ScannedFile],
    matches: &[Match],
) -> Vec<(i64, Album)> {
    if !matches
        .iter()
        .any(|m| matches!(m, Match::Existing { moved: true, .. }))
    {
        return Vec::new();
    }
    let mut counts = HashMap::<i64, usize>::new();
    let mut releases = HashMap::new();
    for old in previous {
        if let Some(id) = old.release_id {
            *counts.entry(id).or_default() += 1;
            releases.insert(old.id, id);
        }
    }
    let mut moved = HashSet::new();
    let mut groups = HashMap::<Album, Vec<Option<i64>>>::new();
    for (file, identity) in files.iter().zip(matches) {
        let release = match identity {
            Match::Existing { id, moved: changed } => {
                let release = releases.get(id).copied();
                if *changed && let Some(id) = release {
                    moved.insert(id);
                }
                release
            }
            Match::Copy => continue,
            Match::New => None,
        };
        if let Some(key) = Album::from_file(file, root) {
            groups.entry(key).or_default().push(release);
        }
    }
    groups
        .into_iter()
        .filter_map(|(album, ids)| {
            let id = ids.first().copied().flatten()?;
            (moved.contains(&id)
                && counts[&id] == ids.len()
                && ids.iter().all(|v| *v == Some(id)))
            .then_some((id, album))
        })
        .collect()
}
