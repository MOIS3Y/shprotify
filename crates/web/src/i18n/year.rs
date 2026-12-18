//! Translate only complete facts. Old editions are immutable and may have
//! only a rendered caption. Never reconstruct their data from English text.

use super::{Language, catalog};
use shprotify_core::{YearCard, YearCardKind::*};
use shprotify_i18n::FluentArgs;

pub(crate) fn copy(
    lang: Language,
    card: &YearCard,
    year: i32,
) -> (String, String, String) {
    localized(lang, card, year).unwrap_or_else(|| {
        (
            card.heading.clone(),
            card.highlight.clone(),
            card.caption.clone(),
        )
    })
}

fn localized(
    lang: Language,
    card: &YearCard,
    year: i32,
) -> Option<(String, String, String)> {
    let facts = card.facts.as_ref()?;
    let bundle = catalog(lang);
    let mut args = FluentArgs::new();
    args.set("year", year.to_string());
    let mut highlight = card.highlight.clone();
    let count = |key: &str, n: i64| {
        let mut args = FluentArgs::new();
        args.set("count", n);
        bundle.format(key, &args)
    };
    if let Some(artist) = &facts.artist {
        args.set("artist", artist.as_str());
    }
    let time = || {
        let ms = facts.listened_ms?;
        let min = bundle.text("unit-minute")?;
        Some(match ms {
            ..60000 => format!(
                "{} {}",
                (ms / 1000).max(1),
                bundle.text("unit-second")?
            ),
            60000..3600000 => format!("{} {min}", ms / 60000),
            _ => format!(
                "{} {} {} {min}",
                ms / 3600000,
                bundle.text("unit-hour")?,
                ms / 60000 % 60
            ),
        })
    };
    let (heading, caption) = match card.kind {
        ListeningTime => {
            args.set("plays", facts.plays?);
            highlight = time()?;
            ("year-time", "year-time-caption")
        }
        MostPlayedTrack => {
            args.set("plays", facts.plays?);
            (
                "year-repeat",
                if facts.artist.is_some() {
                    "year-repeat-artist"
                } else {
                    "year-repeat-caption"
                },
            )
        }
        TopArtist => {
            args.set("time", time()?);
            ("year-artist", "year-artist-caption")
        }
        Discoveries => {
            args.set("time", time()?);
            highlight = count("library-track-count", facts.tracks?)?;
            ("year-discoveries", "year-discoveries-caption")
        }
        ActiveDays => {
            highlight = count("player-days", facts.days?)?;
            let caption = if facts.streak? >= 3 {
                args.set("days", count("player-days", facts.streak?)?);
                "year-streak"
            } else {
                "year-active-caption"
            };
            ("year-active", caption)
        }
        PeakDay => {
            args.set("time", time()?);
            ("year-peak", "year-peak-caption")
        }
        UniqueTracks => {
            highlight = count("library-track-count", facts.tracks?)?;
            ("year-unique", "year-unique-caption")
        }
        FirstTrack => (
            "year-first",
            if facts.artist.is_some() {
                "year-first-artist"
            } else {
                "year-first-caption"
            },
        ),
        TopRelease => {
            args.set("plays", facts.plays?);
            args.set("tracks", facts.tracks?);
            ("year-release", "year-release-caption")
        }
        RediscoveredTrack => {
            args.set("days", count("player-days", facts.days?)?);
            ("year-return", "year-return-caption")
        }
        LibraryAdditions => {
            highlight = count("library-track-count", facts.tracks?)?;
            ("year-additions", "year-additions-caption")
        }
        _ => return None,
    };
    Some((
        bundle.text(heading)?.to_owned(),
        highlight,
        bundle.format(caption, &args)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_story_kinds_render_in_both_languages() {
        let facts = shprotify_core::YearCardFacts {
            plays: Some(21),
            tracks: Some(22),
            listened_ms: Some(4200000),
            days: Some(12),
            streak: Some(8),
            artist: Some("Artist".into()),
        };
        for kind in [
            ListeningTime,
            MostPlayedTrack,
            TopArtist,
            Discoveries,
            ActiveDays,
            PeakDay,
            UniqueTracks,
            FirstTrack,
            TopRelease,
            RediscoveredTrack,
            LibraryAdditions,
        ] {
            let card = YearCard {
                kind,
                recording_id: None,
                facts: Some(facts.clone()),
                heading: String::new(),
                highlight: "Title".into(),
                caption: String::new(),
            };
            for lang in [Language::Russian, Language::English] {
                assert!(localized(lang, &card, 2025).is_some());
            }
        }
    }

    #[test]
    fn archived_copy_survives_unknown_or_missing_facts() {
        let mut card = YearCard {
            kind: MostPlayedTrack,
            recording_id: None,
            facts: None,
            heading: "heading".into(),
            highlight: "Музыка".into(),
            caption: "original".into(),
        };
        let ru = Language::Russian;
        assert_eq!(copy(ru, &card, 2025).2, "original");
        card.facts = Some(Default::default());
        assert_eq!(copy(ru, &card, 2025).2, "original");
        card.facts.as_mut().unwrap().plays = Some(27);
        let (heading, title, caption) = copy(ru, &card, 2025);
        assert_eq!(heading, "На повторе");
        assert_eq!(title, "Музыка");
        assert!(caption.contains("27"));
        card.kind = Unknown;
        assert_eq!(copy(ru, &card, 2025).2, "original");
    }
}
