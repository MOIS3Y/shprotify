//! Year in music. Only opening an edition can freeze it on the server.

use crate::i18n::{msg, tr};
use dioxus::prelude::*;
use dioxus_icons::lucide::{
    ArrowLeft, ArrowRight, CalendarDays, Compass, Disc3, Flame, Headphones,
    History, Library, ListPlus, MicVocal, Music, Play, Repeat, Volume2,
    VolumeX, X,
};
use dioxus_primitives::dialog::{DialogContent, DialogRoot, DialogTitle};
use shprotify_core::{
    Connection, Error, ListeningPeriod, TopTrack, YearCardKind,
};

mod audio;

use super::{Zone, device_zone, elapsed, recordings};
use crate::{
    Route,
    catalog::{query_view, use_catalog},
    controls::button::{Button, ButtonVariant},
    player::Player,
    session::AppState,
};

/// Offer the current preview alongside saved annual editions.
#[component]
pub(super) fn Archive() -> Element {
    // Keep the interruption across cards and the final soundtrack page.
    let player: Player = use_context();
    let mut pause = use_signal(|| None);
    let mut selected = use_signal(|| None::<i32>);
    let mut query = use_catalog(|connection, _| async move {
        connection
            .insights(ListeningPeriod::All, None, &device_zone())
            .await
    });
    query_view(query, |data| {
        let current = data.year;
        // Another device may already have crossed New Year's midnight.
        let preview = !data.archived_years.contains(&current)
            && data.today.as_str() >= format!("{current}-12-15").as_str();
        let mut years = data.archived_years.clone();
        years
            .extend(data.history_years.iter().filter(|&&year| year < current));
        years.sort_unstable();
        years.dedup();
        years.reverse();
        let latest = if preview {
            Some(current)
        } else {
            years.first().copied()
        };
        let saved = latest.is_some_and(|y| data.archived_years.contains(&y));
        let mut close = move |_| {
            if let Some(interruption) = pause.take() {
                player.resume_after_story(interruption);
            }
            selected.set(None);
            query.restart();
        };
        rsx! {
            div {class:"insights",
                section {class:"year-jacket",
                    div {class:"year-vinyl",aria_hidden:"true"}
                    div { class:"year-jacket-meta",
                        if preview {
                            small {{msg!("insights-through","date"=>data.today.as_str())}}
                        } else {small {{tr("insights-year-in-music")}}}
                        if !saved {
                            Zone { name:data.timezone.clone() }
                        }
                    }
                    if let Some(year)=latest {
                        h2 {{msg!("insights-your-year","year"=>year.to_string())}}
                        if preview {
                            p {{tr("insights-preview-hint")}}
                        } else if saved {
                            p {{tr("insights-archive-hint")}}
                        } else {
                            p {{tr("insights-open-this-edition-to-save-it")}}
                        }
                        Button {onclick:move |_|selected.set(Some(year)),
                            if preview {{tr("insights-preview-my-year")}}else{{tr("insights-open-my-year")}}
                            ArrowRight {size:"1rem"}
                        }
                    }else{
                        h2 {{msg!("insights-your-year","year"=>current.to_string())}}
                        p {{tr("insights-first-preview")}}
                    }
                }
                if years.iter().any(|&year|Some(year)!=latest) {
                    section {class:"year-archive",
                        h2 {{tr("insights-previous-years")}}
                        for year in years.into_iter().filter(|&y|Some(y)!=latest){
                            button { key:"{year}",onclick:move |_| selected.set(Some(year)),
                                strong {"{year}"}
                                if data.archived_years.contains(&year) {{tr("insights-saved")}} else {{tr("insights-open-and-save")}}
                                ArrowRight { size:"1rem" }
                            }
                        }
                    }
                }
            }
            if let Some(year)=selected(){
                DialogRoot {class:"year-overlay",open:true,
                    on_open_change:move |open:bool| if !open{close(())},
                    DialogContent { class:"year-dialog",tabindex:"-1",
                        Edition {year,close,pause}
                    }
                }
            }
        }
    })
}

/// Keep navigation and audio scoped to the currently open story.
#[component]
fn Edition(
    year: i32,
    close: EventHandler<()>,
    mut pause: Signal<Option<crate::player::StoryPause>>,
) -> Element {
    let query = use_catalog(move |c, _| async move {
        c.year_in_music(year, &device_zone()).await
    });
    let mut page = use_signal(|| 0usize);
    let saved = use_signal(|| None::<i64>);
    let (volume, audible) = use_hook(crate::player::audio_settings);
    let mut enabled = use_signal(|| audible);
    let mut has_music = false;
    let pages = query_view(query, |edition| {
        let count = edition.cards.len();
        if count == 0 {
            return rsx! {
                div {class:"year-copy",
                    h3 {{tr("insights-still-taking-shape")}}
                    p {"{elapsed(edition.listened_ms)} · " {msg!("insights-plays-count","count"=>edition.plays)}}
                    p {{tr("insights-insufficient-history")}}
                }
            };
        }
        let last = count - 1 + usize::from(!edition.tracks.is_empty());
        let index = page();
        has_music = index < count
            && edition.cards.iter().any(|c| c.recording_id.is_some());
        rsx! {
            div {class:"year-pages",tabindex:"-1",
                onmounted:move |event:MountedEvent| async move {
                    let _ = event.set_focus(true).await;
                },
                onkeydown:move |e| match e.key(){
                    Key::ArrowRight if index<last=>page.set(index+1),
                    Key::ArrowLeft if index>0=>page.set(index-1),
                    _=>{}
                },
                div {class:"year-progress",aria_label:format!("{} / {}",msg!("feedback-page","number"=>index+1),last+1),
                    for n in 0..=last {
                        span { "data-seen": n <= index, "data-current": n == index }
                    }
                }
                if let Some(card)=edition.cards.get(index) {
                    article {class:"year-stage",aria_live:"polite",
                        div {class:"year-vinyl",aria_hidden:"true",
                            div { class: "year-label", {record_label(card.kind)} }
                            crate::controls::turntable::Tonearm {}
                        }
                        // Remount only the copy so the record keeps turning.
                        {
                            let (heading,highlight,caption) = crate::i18n::year::copy(
                                crate::i18n::language(),card,year
                            );
                            rsx! { div { key:"{index}", class:"year-copy",
                                small {"{heading}"}
                                h3 {"{highlight}"}
                                p {"{caption}"}
                            }
                        }}
                        if has_music {
                            audio::StoryAudio { recording_id:card.recording_id, enabled, volume, pause }
                        }
                    }
                } else {
                    Soundtrack {
                        year,tracks:edition.tracks.clone(),saved,
                        close: move |_| {
                            pause.set(None);
                            close.call(());
                        }
                    }
                }
                footer {
                    Button {variant:ButtonVariant::Outline,
                        disabled:index==0,aria_label:tr("insights-previous-card"),
                        onclick:move |_|page.set(index.saturating_sub(1)),
                        ArrowLeft {size:"1rem"}
                    }
                    small {
                        if edition.preview {{tr("insights-preview")} " "}
                        "{edition.through} · {edition.timezone}"
                    }
                    if index==last {
                        Button {onclick:move |_|close.call(()),{tr("common-done")}}
                    }else{
                        Button {onclick:move |_|page.set(index+1),aria_label:tr("insights-next-card"),
                            ArrowRight {size:"1rem"}
                        }
                    }
                }
            }
        }
    });
    let label = if enabled() {
        tr("insights-mute-story")
    } else {
        tr("insights-enable-story-music")
    };
    rsx! {
        header {
            DialogTitle { {tr("insights-year-in-music")} " · {year}" }
            if has_music {
                Button {variant:ButtonVariant::Ghost,"data-size":"icon-sm",
                    title:label,aria_label:label,
                    onclick:move |_|enabled.toggle(),
                    if enabled() {Volume2 {size:"1.2rem"}} else {VolumeX {size:"1.2rem"}}
                }
            }
            Button {variant:ButtonVariant::Ghost,"data-size":"icon-sm",
                aria_label:tr("insights-close-story"),onclick:move |_|close.call(()),
                X {size:"1.2rem"}
            }
        }
        {pages}
    }
}

/// Choose a motif by card kind and tolerate unfamiliar kinds.
fn record_label(kind: YearCardKind) -> Element {
    match kind {
        YearCardKind::ListeningTime => rsx! { Headphones {} },
        YearCardKind::MostPlayedTrack => rsx! { Repeat {} },
        YearCardKind::TopArtist => rsx! { MicVocal {} },
        YearCardKind::Discoveries => rsx! { Compass { class: "sky" } },
        YearCardKind::ActiveDays => rsx! { CalendarDays {} },
        YearCardKind::PeakDay => rsx! { Flame { class: "gold" } },
        YearCardKind::UniqueTracks => rsx! { Music {} },
        YearCardKind::FirstTrack => rsx! { Play { class: "sky" } },
        YearCardKind::TopRelease => rsx! { Disc3 {} },
        YearCardKind::RediscoveredTrack => rsx! { History { class: "gold" } },
        YearCardKind::LibraryAdditions => rsx! { Library {} },
        YearCardKind::Unknown => rsx! {},
    }
}

/// Filter unavailable recordings without changing the archived order.
async fn playable(
    c: &Connection,
    tracks: &[TopTrack],
) -> Result<Vec<i64>, Error> {
    let valid = Player::mix_ids(&recordings(c, tracks).await?);
    Ok(tracks
        .iter()
        .map(|t| t.recording_id)
        .filter(|id| valid.contains(id))
        .collect())
}

/// Select how the resolved soundtrack will be used.
#[derive(Clone, Copy)]
enum Action {
    Play,
    Save,
}

/// Resolve availability separately from the immutable document. A missing
/// track keeps its title and position even after catalog removal.
#[component]
fn Soundtrack(
    year: i32,
    tracks: Vec<TopTrack>,
    mut saved: Signal<Option<i64>>,
    close: EventHandler<()>,
) -> Element {
    let app: AppState = use_context();
    let player: Player = use_context();
    let mut busy = use_signal(|| false);

    let mut failed = use_signal(|| false);
    let initial = tracks.clone();
    let mut query = use_catalog(move |c, _| {
        let tracks = initial.clone();
        async move { playable(&c, &tracks).await }
    });
    let original = tracks.clone();
    let run = use_callback(move |action: Action| {
        let tracks = original.clone();
        async move {
            let Some((revision, c)) = app.snapshot() else {
                return;
            };
            busy.set(true);
            failed.set(false);
            let fresh = app.check(revision, playable(&c, &tracks).await);
            match fresh {
                Ok(ids) if ids.is_empty() => query.restart(),
                Ok(ids) => {
                    if query
                        .read()
                        .as_ref()
                        .and_then(Option::as_ref)
                        .and_then(|result| result.as_ref().ok())
                        != Some(&ids)
                    {
                        query.restart();
                    }
                    match action {
                        Action::Play => {
                            // The main player owns playback and retry controls.
                            if !player.busy() {
                                player.play_soundtrack(app, &ids).await;
                                close.call(());
                                return;
                            }
                        }
                        Action::Save => {
                            let name =
                                format!("{} {year}", tr("insights-playlist"));
                            let result = c
                                .create_playlist_with_tracks(&name, "", &ids)
                                .await;
                            match app.check(revision, result) {
                                Ok(playlist) => saved.set(Some(playlist.id)),
                                Err(_) => failed.set(true),
                            }
                        }
                    }
                }
                Err(_) => failed.set(true),
            }
            busy.set(false);
        }
    });
    let total = tracks
        .iter()
        .try_fold(0i64, |sum, t| sum.checked_add(t.duration_ms?));
    rsx! {
        section {class:"year-songs",
            h3 {{tr("insights-your-soundtrack")}}
            p {{msg!("common-track-count","count"=>tracks.len())}
                if let Some(ms)=total { " · {elapsed(ms)}" }
            }
            {query_view(query,|ids|{
                let skipped=tracks.len()-ids.len();
                rsx!{
                    div {class:"year-actions",
                        Button {disabled:ids.is_empty() || busy() || player.busy(),
                            onclick:move |_|run.call(Action::Play),
                            Play {size:"1rem"} {tr("insights-play-now")}
                        }
                        if let Some(id)=saved() {
                            Link {to:Route::PlaylistDetail{id},{msg!("insights-open","year"=>year.to_string())}}
                        }else{
                            Button {variant:ButtonVariant::Outline,disabled:ids.is_empty() || busy(),
                                onclick:move |_|run.call(Action::Save),
                                ListPlus {size:"1rem"} {tr("insights-save-as-playlist")}
                            }
                        }
                    }
                    if failed() {p {role:"alert",{tr("insights-soundtrack-error")}}}
                    if skipped>0 {p {"{skip_text(skipped)}"}}
                    ol {
                        for t in &tracks {
                            li {key:"{t.recording_id}",
                                strong {"{t.title}"}
                                if let Some(credit)=&t.artist { " · {credit}" }
                                if !ids.contains(&t.recording_id) {" · " {tr("insights-unavailable")}}
                            }
                        }
                    }
                }
            })}
        }
    }
}

/// Explain missing tracks when starting or saving the soundtrack.
fn skip_text(skipped: usize) -> String {
    match skipped {
        0 => String::new(),
        1 => tr("insights-skipping-1-unavailable-track").into(),
        n => msg!("insights-skip","count"=>n),
    }
}
