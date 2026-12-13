//! Build downloadable copies from the current catalog without modifying audio.

use std::{
    fs::File,
    io::{BufReader, Seek},
};

use anyhow::{Context, Result};
use lofty::{
    config::{ParseOptions, WriteOptions},
    file::TaggedFileExt,
    picture::{Picture, PictureType},
    prelude::Accessor,
    probe::Probe,
    tag::{ItemKey, Tag, TagExt},
};
use sqlx::{SqlitePool, types::Json};

use crate::{
    audio::{self, OpenedAudio},
    db,
    library::enrichment::EntityKind,
};

/// Load the tag set for one recording and its selected release.
#[derive(sqlx::FromRow)]
pub(super) struct TrackTags {
    pub(super) title: String,
    pub(super) artist: Option<String>,
    pub(super) release: Option<String>,
    pub(super) album_artist: Option<String>,
    kind: Option<String>,
    pub(super) year: Option<u16>,
    original_year: Option<u16>,
    pub(super) track: Option<u32>,
    pub(super) disc: Option<u32>,
    genres: Json<Vec<String>>,
    recording_mbid: Option<String>,
    release_mbid: Option<String>,
    artist_mbid: Option<String>,
    album_artist_mbid: Option<String>,
    pub(super) release_id: Option<i64>,
    pub(super) folder_artist_id: Option<i64>,
}

impl TrackTags {
    /// Resolve a specific release occurrence, or use the first placement.
    pub(super) async fn load(
        pool: &SqlitePool,
        recording: i64,
        placement: Option<i64>,
    ) -> Result<Self, sqlx::Error> {
        sqlx::query_as(
            "SELECT r.title,
                (SELECT group_concat(name, ' & ') FROM (
                    SELECT a.name FROM recording_artists credit
                    JOIN artists a ON a.id=credit.artist_id
                    WHERE credit.recording_id=r.id ORDER BY credit.position
                )) artist,
                rel.title release,
                (SELECT group_concat(name, ' & ') FROM (
                    SELECT a.name FROM release_artists credit
                    JOIN artists a ON a.id=credit.artist_id
                    WHERE credit.release_id=rel.id ORDER BY credit.position
                )) album_artist,
                rel.kind, rel.release_year year, r.first_release_year original_year,
                t.position track, t.disc_number disc, rel.id release_id,
                COALESCE(
                    (SELECT artist_id FROM release_artists
                     WHERE release_id=rel.id
                     ORDER BY position LIMIT 1),
                    (SELECT artist_id FROM recording_artists
                     WHERE recording_id=r.id
                     ORDER BY position LIMIT 1)
                ) folder_artist_id,
                (SELECT json_group_array(json_extract(g.value, '$.name'))
                    FROM json_each(c.genres) g) genres,
                m.mbid recording_mbid, rm.mbid release_mbid,
                (SELECT a.mbid FROM recording_artists credit
                    JOIN catalog_metadata a ON a.entity_type='artist'
                        AND a.entity_id=credit.artist_id
                    WHERE credit.recording_id=r.id AND credit.position=0)
                    artist_mbid,
                (SELECT a.mbid FROM release_artists credit
                    JOIN catalog_metadata a ON a.entity_type='artist'
                        AND a.entity_id=credit.artist_id
                    WHERE credit.release_id=rel.id AND credit.position=0)
                    album_artist_mbid
             FROM recordings r JOIN client_recordings c ON c.id=r.id
             LEFT JOIN release_tracks t ON t.id=COALESCE(?2,(
                SELECT id FROM release_tracks WHERE recording_id=r.id
                ORDER BY release_id,disc_number,position LIMIT 1))
                 AND t.recording_id=r.id
             LEFT JOIN releases rel ON rel.id=t.release_id
             LEFT JOIN catalog_metadata m ON m.entity_type='recording'
                AND m.entity_id=r.id
             LEFT JOIN catalog_metadata rm ON rm.entity_type='release'
                AND rm.entity_id=rel.id
             WHERE r.id=?1",
        )
        .bind(recording)
        .bind(placement)
        .fetch_one(pool)
        .await
    }

    /// Prefer the recording's artwork, then the selected album's cover.
    pub(super) async fn cover(
        &self,
        pool: &SqlitePool,
        recording: i64,
    ) -> Result<Option<db::metadata::StoredArtwork>, sqlx::Error> {
        let own =
            db::metadata::artwork(pool, EntityKind::Recording, recording)
                .await?;
        if own.is_some() {
            return Ok(own);
        }
        match self.release_id {
            Some(id) => {
                db::metadata::artwork(pool, EntityKind::Release, id).await
            }
            None => Ok(None),
        }
    }

    /// Update the primary tag in a private, seekable copy.
    pub(super) fn write(
        self,
        file: &mut File,
        cover: Option<&[u8]>,
        lyrics: Option<String>,
    ) -> Result<()> {
        file.rewind()?;
        let audio = Probe::new(BufReader::new(&mut *file))
            .options(ParseOptions::new().read_properties(false))
            .guess_file_type()?
            .read()?;
        let mut tag = audio
            .primary_tag()
            .cloned()
            .unwrap_or_else(|| Tag::new(audio.primary_tag_type()));
        tag.set_title(self.title);
        tag.remove_key(ItemKey::ReleaseDate);
        tag.remove_key(ItemKey::Year);
        for (key, value) in [
            (ItemKey::TrackArtist, self.artist),
            (ItemKey::AlbumTitle, self.release),
            (ItemKey::AlbumArtist, self.album_artist),
            (ItemKey::MusicBrainzReleaseType, self.kind),
            (
                ItemKey::RecordingDate,
                self.year
                    .or(self.original_year)
                    .map(|year| year.to_string()),
            ),
            (
                ItemKey::OriginalReleaseDate,
                self.original_year.map(|year| year.to_string()),
            ),
            (ItemKey::MusicBrainzRecordingId, self.recording_mbid),
            (ItemKey::MusicBrainzReleaseId, self.release_mbid),
            (ItemKey::MusicBrainzArtistId, self.artist_mbid),
            (ItemKey::MusicBrainzReleaseArtistId, self.album_artist_mbid),
        ] {
            tag.remove_key(key);
            if let Some(value) = value {
                tag.insert_text(key, value);
            }
        }
        for key in [ItemKey::TrackNumber, ItemKey::DiscNumber, ItemKey::Genre]
        {
            tag.remove_key(key);
        }
        if let Some(track) = self.track {
            tag.set_track(track);
        }
        if let Some(disc) = self.disc {
            tag.set_disk(disc);
        }
        if !self.genres.is_empty() {
            tag.set_genre(self.genres.join("; "));
        }
        if let Some(lyrics) = lyrics {
            tag.insert_text(ItemKey::Lyrics, lyrics);
        }
        if let Some(cover) = cover {
            let mut picture = Picture::from_reader(&mut &*cover)?;
            picture.set_pic_type(PictureType::CoverFront);
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(picture);
        }
        file.rewind()?;
        tag.save_to(file, WriteOptions::default())?;
        file.rewind()?;
        Ok(())
    }
}

/// Copy the source without buffering audio in memory.
pub(super) fn copy(mut source: File) -> Result<File> {
    let mut target = tempfile::tempfile()?;
    std::io::copy(&mut source, &mut target)?;
    Ok(target)
}

/// Keep only a temporary file handle alive through delivery.
pub(super) fn prepared(
    mut file: File,
    tags: TrackTags,
    cover: Option<&[u8]>,
    lyrics: Option<String>,
) -> Result<OpenedAudio> {
    tags.write(&mut file, cover, lyrics)
        .context("Cannot write catalog tags")?;
    let size = file.metadata()?.len();
    Ok(OpenedAudio { file, size })
}

/// Prefer a matching sidecar, then the source file's embedded lyrics.
pub(super) fn lyrics(
    roots: &[std::path::PathBuf],
    path: &std::path::Path,
) -> Option<String> {
    crate::lyrics::read_sidecar(roots, &path.with_extension("lrc"))
        .or_else(|| crate::lyrics::embedded(roots, path))
}

/// Convert into a seekable temporary file before updating its tags.
pub(super) async fn encode(
    output: &super::EncodedOutput,
    input: File,
    stereo: bool,
) -> Result<File> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("encoded");
    let child = output.encoding.start_opened_to(
        "ffmpeg",
        input,
        Some(&path),
        stereo,
    )?;
    audio::transcode::finish(child).await?;
    let file = tokio::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .await?;
    Ok(file.into_std().await)
}
