use std::collections::{HashMap, HashSet};

use spite_api::{Artist, Track};
use spite_store::{HistoryRecord, TrackFeedbackRow};

use super::resolver::{hydrate_cached_track_json, now_epoch_secs};
use super::{
    BlocklistFilter, DiscoveryEngine, DiscoveryError, DiscoveryPopularity,
    MADE_FOR_YOU_CACHE_TTL_SECS, MadeForYouKind, MadeForYouMix, RadioOptions, RadioSeed,
    TasteProfile,
};
use crate::taste::{RecencyWindow, is_dormant_favorite, score_track_recency};

impl DiscoveryEngine {
    /// Builds local personalized "Made For You" mixes (Daylist, Daily Mix 1–3,
    /// On Repeat, Repeat Rewind, Weekly Discovery) using Spotify top/saved/recent
    /// items, SQLite `play_history` time-of-day buckets, and ListenBrainz / Last.fm
    /// without hitting removed Spotify endpoints.
    pub async fn build_made_for_you_mixes(
        &self,
        profile: &TasteProfile,
        lb_username: Option<&str>,
        lastfm_key: Option<&str>,
        allow_network: bool,
        force_refresh: bool,
    ) -> Result<Vec<MadeForYouMix>, DiscoveryError> {
        let bucket = time_bucket_for_hour(profile.local_hour);
        let cache_key = format!(
            "spite:made_for_you:v2:{}:{}",
            bucket.0,
            profile.recency_window.key()
        );
        if !force_refresh
            && let Some(cached) = self.store.get_api_cache(&cache_key)?
            && cached.is_fresh
            && let Ok(parsed) = serde_json::from_str::<Vec<MadeForYouMix>>(&cached.payload_json)
            && !parsed.is_empty()
        {
            return Ok(parsed);
        }

        let blocklist = BlocklistFilter::load(&self.store)?;
        let feedback = self.store.list_track_feedback().unwrap_or_default();
        let now_secs = now_epoch_secs();
        let history_rows = self.store.recent_spotify_history(400)?;
        let playlist_sample_raw = self.store.cached_playlist_tracks_sample(220)?;
        let playlist_sample: Vec<Track> = playlist_sample_raw
            .iter()
            .filter_map(|raw| hydrate_cached_track_json(raw))
            .collect();

        let mut mixes: Vec<MadeForYouMix> = Vec::new();
        if let Some(daylist) = self
            .build_daylist_mix(
                profile,
                &history_rows,
                &feedback,
                &blocklist,
                bucket,
                lastfm_key,
                allow_network,
                now_secs,
            )
            .await
        {
            mixes.push(daylist);
        }
        mixes.extend(
            self.build_daily_mixes(
                profile,
                &history_rows,
                &feedback,
                &playlist_sample,
                &blocklist,
                lastfm_key,
                allow_network,
                now_secs,
            )
            .await,
        );
        if let Some(on_repeat) = build_on_repeat_mix(profile, &history_rows, &blocklist, now_secs) {
            mixes.push(on_repeat);
        }
        if let Some(rewind) =
            build_repeat_rewind_mix(profile, &history_rows, &feedback, &blocklist, now_secs)
        {
            mixes.push(rewind);
        }
        if let Some(weekly) = self
            .build_weekly_discovery_mix(
                profile,
                lb_username,
                lastfm_key,
                allow_network,
                &blocklist,
                now_secs,
            )
            .await
        {
            mixes.push(weekly);
        }

        if !mixes.is_empty()
            && let Ok(json) = serde_json::to_string(&mixes)
        {
            let _ = self
                .store
                .set_api_cache(&cache_key, None, &json, MADE_FOR_YOU_CACHE_TTL_SECS);
        }

        Ok(mixes)
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_daylist_mix(
        &self,
        profile: &TasteProfile,
        history_rows: &[HistoryRecord],
        feedback: &HashMap<String, TrackFeedbackRow>,
        blocklist: &BlocklistFilter,
        bucket: (&'static str, &'static str, &'static str, &'static str),
        lastfm_key: Option<&str>,
        allow_network: bool,
        now_secs: i64,
    ) -> Option<MadeForYouMix> {
        let (bucket_key, bucket_label, bucket_desc, accent) = bucket;
        let mut bucket_plays: HashMap<String, (Vec<i64>, Track)> = HashMap::new();
        for row in history_rows {
            let row_hour =
                ((row.played_at + profile.utc_offset_secs).rem_euclid(86_400) / 3600) as u8;
            let (row_bucket, _, _, _) = time_bucket_for_hour(row_hour);
            if row_bucket != bucket_key {
                continue;
            }
            let Some(track) = hydrate_cached_track_json(&row.track_json) else {
                continue;
            };
            if !track.uri.starts_with("spotify:track:") || blocklist.blocks_track(&track) {
                continue;
            }
            bucket_plays
                .entry(track.uri.clone())
                .and_modify(|(ts, _)| ts.push(row.played_at))
                .or_insert_with(|| (vec![row.played_at], track));
        }
        let mut ranked_bucket: Vec<(f64, Track)> = bucket_plays
            .into_iter()
            .filter_map(|(uri, (timestamps, track))| {
                let fb = feedback.get(&uri);
                let completed = fb.map_or(timestamps.len() as u32, |f| f.completed_plays);
                let skips = fb.map_or(0, |f| f.skip_count);
                let last_played = fb.map(|f| f.last_played_at);
                let score = score_track_recency(
                    &timestamps,
                    last_played,
                    completed,
                    skips,
                    profile.recency_window,
                    now_secs,
                );
                // Keep dormant multi-year tracks out of active Daylist under Current/Balanced.
                if profile.recency_window != RecencyWindow::AllTime && score < 0.05 {
                    None
                } else {
                    Some((score, track))
                }
            })
            .collect();
        ranked_bucket.sort_by(|a, b| b.0.total_cmp(&a.0));

        let mut daylist_pool: Vec<Track> = ranked_bucket.into_iter().map(|(_, t)| t).collect();
        daylist_pool.extend(profile.recently_played.iter().cloned());
        daylist_pool.extend(profile.short_term_tracks.iter().cloned());

        let daylist_seed_artist = daylist_pool
            .first()
            .and_then(|t| t.artists.first())
            .map(|a| a.name.clone())
            .or_else(|| profile.top_artists.first().map(|a| a.name.clone()));
        if let Some(ref seed) = daylist_seed_artist {
            let extra_radio = if allow_network && daylist_pool.len() < 12 {
                self.build_radio(RadioOptions {
                    seed: RadioSeed::Artist { name: seed.clone() },
                    popularity: DiscoveryPopularity::Balanced,
                    limit: 8,
                    exclude_uris: Vec::new(),
                    lastfm_api_key: lastfm_key.map(str::to_owned),
                    max_spotify_searches: 4,
                    allow_network_resolve: true,
                    include_seed_track: false,
                })
                .await
                .ok()
            } else {
                self.cached_home_mix(
                    seed,
                    DiscoveryPopularity::Balanced,
                    8,
                    lastfm_key.map(str::to_owned),
                )
                .await
                .ok()
            };
            if let Some(mix) = extra_radio {
                daylist_pool.extend(mix.tracks);
            }
        }

        let (tracks, cover_urls) = finalize_mix_tracks(daylist_pool, blocklist, 24);
        if tracks.is_empty() {
            return None;
        }
        let flavor = daylist_flavor(&tracks, &profile.top_artists);
        let title = match flavor {
            Some(f) => format!("{bucket_label} {f} Daylist"),
            None => format!("{bucket_label} Daylist"),
        };
        let subtitle = summarize_artists(&tracks, 3);
        Some(MadeForYouMix {
            id: "daylist".to_owned(),
            kind: MadeForYouKind::Daylist,
            title,
            subtitle,
            description: bucket_desc.to_owned(),
            accent_hint: accent.to_owned(),
            cover_urls,
            tracks,
            updated_at: now_secs,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_daily_mixes(
        &self,
        profile: &TasteProfile,
        history_rows: &[HistoryRecord],
        feedback: &HashMap<String, TrackFeedbackRow>,
        playlist_sample: &[Track],
        blocklist: &BlocklistFilter,
        lastfm_key: Option<&str>,
        allow_network: bool,
        now_secs: i64,
    ) -> Vec<MadeForYouMix> {
        let mut out = Vec::new();
        let unblocked_top_artists: Vec<Artist> = profile
            .top_artists
            .iter()
            .filter(|a| !blocklist.blocks_candidate(&a.name))
            .cloned()
            .collect();
        let mut clusters = cluster_top_artists(&unblocked_top_artists, 3);
        // Cold-start fallback: derive artist clusters from recent/saved/history pools
        // when Spotify `top_artists` is empty.
        if clusters.is_empty() {
            let mut seen_names = HashSet::new();
            let mut fallback_artists: Vec<Artist> = Vec::new();
            for tr in profile
                .short_term_tracks
                .iter()
                .chain(profile.recently_played.iter())
                .chain(profile.saved_tracks.iter())
                .chain(playlist_sample.iter())
            {
                for a in &tr.artists {
                    let name = a.name.trim();
                    if !name.is_empty()
                        && !blocklist.blocks_candidate(name)
                        && seen_names.insert(name.to_lowercase())
                    {
                        fallback_artists.push(Artist {
                            id: a.id.clone(),
                            uri: a.uri.clone(),
                            name: name.to_owned(),
                            images: Vec::new(),
                            genres: Vec::new(),
                            popularity: None,
                            followers: None,
                        });
                    }
                    if fallback_artists.len() >= 12 {
                        break;
                    }
                }
                if fallback_artists.len() >= 12 {
                    break;
                }
            }
            if fallback_artists.is_empty() {
                for row in history_rows.iter().take(60) {
                    if let Some(tr) = hydrate_cached_track_json(&row.track_json) {
                        for a in tr.artists {
                            let name = a.name.trim();
                            if !name.is_empty()
                                && !blocklist.blocks_candidate(name)
                                && seen_names.insert(name.to_lowercase())
                            {
                                fallback_artists.push(Artist {
                                    id: a.id,
                                    uri: a.uri,
                                    name: name.to_owned(),
                                    images: Vec::new(),
                                    genres: Vec::new(),
                                    popularity: None,
                                    followers: None,
                                });
                            }
                        }
                    }
                    if fallback_artists.len() >= 12 {
                        break;
                    }
                }
            }
            clusters = cluster_top_artists(&fallback_artists, 3);
        }
        let accents = ["#38BDF8", "#F97316", "#A855F7"];

        let mut history_timestamps: HashMap<&str, Vec<i64>> = HashMap::new();
        for row in history_rows {
            history_timestamps
                .entry(row.uri.as_str())
                .or_default()
                .push(row.played_at);
        }

        let mut combined_user_pool: Vec<Track> = Vec::new();
        combined_user_pool.extend(profile.short_term_tracks.iter().cloned());
        combined_user_pool.extend(profile.recently_played.iter().cloned());
        // Only mix long-term tracks into active Daily Mixes when All-Time window is selected.
        if profile.recency_window == RecencyWindow::AllTime {
            combined_user_pool.extend(profile.long_term_tracks.iter().cloned());
        }
        combined_user_pool.extend(profile.saved_tracks.iter().cloned());
        combined_user_pool.extend(playlist_sample.iter().cloned());

        let score_active = |track: &Track| -> f64 {
            let ts = history_timestamps
                .get(track.uri.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let fb = feedback.get(&track.uri);
            let completed = fb.map_or(ts.len() as u32, |f| f.completed_plays);
            let skips = fb.map_or(0, |f| f.skip_count);
            let last_played = fb.map(|f| f.last_played_at);
            let base = score_track_recency(
                ts,
                last_played,
                completed,
                skips,
                profile.recency_window,
                now_secs,
            );
            let short_boost = if profile.short_term_tracks.iter().any(|t| t.uri == track.uri)
                || profile.recently_played.iter().any(|t| t.uri == track.uri)
            {
                2.0
            } else {
                0.0
            };
            base + short_boost
        };

        for (idx, (genre_label, cluster_artists)) in clusters.into_iter().enumerate() {
            let cluster_lower: HashSet<String> =
                cluster_artists.iter().map(|a| a.to_lowercase()).collect();
            let mut scored_pool: Vec<(f64, Track)> = combined_user_pool
                .iter()
                .filter(|t| {
                    t.artists
                        .iter()
                        .any(|a| cluster_lower.contains(&a.name.trim().to_lowercase()))
                })
                .map(|t| (score_active(t), t.clone()))
                .collect();
            scored_pool.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut pool: Vec<Track> = scored_pool.into_iter().map(|(_, t)| t).collect();

            if let Some(anchor) = cluster_artists.first() {
                let net_budget = if allow_network && pool.len() < 10 {
                    3
                } else {
                    0
                };
                let mix_res = if net_budget > 0 {
                    self.build_radio(RadioOptions {
                        seed: RadioSeed::Artist {
                            name: anchor.clone(),
                        },
                        popularity: DiscoveryPopularity::Balanced,
                        limit: 12,
                        exclude_uris: Vec::new(),
                        lastfm_api_key: lastfm_key.map(str::to_owned),
                        max_spotify_searches: net_budget,
                        allow_network_resolve: true,
                        include_seed_track: false,
                    })
                    .await
                    .ok()
                } else {
                    self.cached_home_mix(
                        anchor,
                        DiscoveryPopularity::Balanced,
                        12,
                        lastfm_key.map(str::to_owned),
                    )
                    .await
                    .ok()
                };
                if let Some(r) = mix_res {
                    pool.extend(r.tracks);
                }
            }

            let (tracks, cover_urls) = finalize_mix_tracks(pool, blocklist, 25);
            if !tracks.is_empty() {
                let subtitle = if !cluster_artists.is_empty() {
                    format!("{} & more", cluster_artists.join(", "))
                } else {
                    summarize_artists(&tracks, 3)
                };
                let description = if let Some(g) = genre_label {
                    format!(
                        "Tailored {g} mix anchored by {}.",
                        cluster_artists.join(", ")
                    )
                } else {
                    "Personalized daily blend from your top rotation and similar cuts.".to_owned()
                };
                out.push(MadeForYouMix {
                    id: format!("daily_mix_{}", idx + 1),
                    kind: MadeForYouKind::DailyMix,
                    title: format!("Daily Mix {}", idx + 1),
                    subtitle,
                    description,
                    accent_hint: accents[idx % accents.len()].to_owned(),
                    cover_urls,
                    tracks,
                    updated_at: now_secs,
                });
            }
        }
        out
    }

    async fn build_weekly_discovery_mix(
        &self,
        profile: &TasteProfile,
        lb_username: Option<&str>,
        lastfm_key: Option<&str>,
        allow_network: bool,
        blocklist: &BlocklistFilter,
        now_secs: i64,
    ) -> Option<MadeForYouMix> {
        let mut known_uris: Vec<String> = Vec::new();
        let mut known_set = HashSet::new();
        for t in profile
            .short_term_tracks
            .iter()
            .chain(profile.long_term_tracks.iter())
            .chain(profile.recently_played.iter())
            .chain(profile.saved_tracks.iter())
        {
            if !t.uri.is_empty() && known_set.insert(t.uri.clone()) {
                known_uris.push(t.uri.clone());
            }
        }

        let mut weekly_pool: Vec<Track> = Vec::new();
        if let Some(user) = lb_username.map(str::trim).filter(|s| !s.is_empty())
            && allow_network
            && let Ok(playlists) = self.listenbrainz_personal_playlists(user).await
            && let Some(weekly_pl) = playlists.into_iter().find(|p| {
                let lower = p.title.to_lowercase();
                lower.contains("weekly") || lower.contains("exploration")
            })
            && let Ok(resolved) = self
                .resolve_listenbrainz_playlist(&weekly_pl.identifier, 20, 8)
                .await
        {
            weekly_pool.extend(
                resolved
                    .tracks
                    .into_iter()
                    .filter(|t| !known_set.contains(&t.uri)),
            );
        }

        if weekly_pool.len() < 12
            && let Some(seed_art) =
                profile
                    .top_artists
                    .first()
                    .map(|a| a.name.clone())
                    .or_else(|| {
                        profile
                            .short_term_tracks
                            .first()
                            .and_then(|t| t.artists.first())
                            .map(|a| a.name.clone())
                    })
            && let Ok(deep_mix) = self
                .build_radio(RadioOptions {
                    seed: RadioSeed::Artist { name: seed_art },
                    popularity: DiscoveryPopularity::DeepCuts,
                    limit: 20,
                    exclude_uris: known_uris,
                    lastfm_api_key: lastfm_key.map(str::to_owned),
                    max_spotify_searches: if allow_network { 6 } else { 0 },
                    allow_network_resolve: allow_network,
                    include_seed_track: false,
                })
                .await
        {
            weekly_pool.extend(deep_mix.tracks);
        }

        let (tracks, cover_urls) = finalize_mix_tracks(weekly_pool, blocklist, 20);
        if tracks.is_empty() {
            return None;
        }
        Some(MadeForYouMix {
            id: "weekly_discovery".to_owned(),
            kind: MadeForYouKind::WeeklyDiscovery,
            title: "Weekly Discovery".to_owned(),
            subtitle: "Fresh deep cuts outside your usual rotation".to_owned(),
            description: "Curated deep cuts and ListenBrainz picks tuned to your taste.".to_owned(),
            accent_hint: "#14B8A6".to_owned(),
            cover_urls,
            tracks,
            updated_at: now_secs,
        })
    }
}

fn build_on_repeat_mix(
    profile: &TasteProfile,
    history_rows: &[HistoryRecord],
    blocklist: &BlocklistFilter,
    now_secs: i64,
) -> Option<MadeForYouMix> {
    let cutoff_30d = now_secs.saturating_sub(30 * 86_400);
    let mut freq: HashMap<String, (u32, Track)> = HashMap::new();
    for row in history_rows {
        if row.played_at < cutoff_30d {
            continue;
        }
        let Some(track) = hydrate_cached_track_json(&row.track_json) else {
            continue;
        };
        if !track.uri.starts_with("spotify:track:") || blocklist.blocks_track(&track) {
            continue;
        }
        freq.entry(track.uri.clone())
            .and_modify(|(c, _)| *c = c.saturating_add(2))
            .or_insert((2, track));
    }
    for (rank, track) in profile.short_term_tracks.iter().enumerate() {
        if !track.uri.starts_with("spotify:track:") || blocklist.blocks_track(track) {
            continue;
        }
        let weight = (30_usize.saturating_sub(rank)).max(1) as u32;
        freq.entry(track.uri.clone())
            .and_modify(|(c, _)| *c = c.saturating_add(weight))
            .or_insert_with(|| (weight, track.clone()));
    }
    let mut ranked: Vec<(u32, Track)> = freq.into_values().collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    let pool: Vec<Track> = ranked.into_iter().map(|(_, t)| t).collect();
    let (tracks, cover_urls) = finalize_mix_tracks(pool, blocklist, 25);
    if tracks.is_empty() {
        return None;
    }
    Some(MadeForYouMix {
        id: "on_repeat".to_owned(),
        kind: MadeForYouKind::OnRepeat,
        title: "On Repeat".to_owned(),
        subtitle: "Songs you've had on heavy rotation".to_owned(),
        description: "Ranked from your recent plays and current top tracks.".to_owned(),
        accent_hint: "#22C55E".to_owned(),
        cover_urls,
        tracks,
        updated_at: now_secs,
    })
}

fn build_repeat_rewind_mix(
    profile: &TasteProfile,
    history_rows: &[HistoryRecord],
    feedback: &HashMap<String, TrackFeedbackRow>,
    blocklist: &BlocklistFilter,
    now_secs: i64,
) -> Option<MadeForYouMix> {
    let cutoff_14d = now_secs.saturating_sub(14 * 86_400);
    let mut recent_uris: HashSet<String> = profile
        .recently_played
        .iter()
        .map(|t| t.uri.clone())
        .collect();
    let mut history_tracks: HashMap<String, (u32, i64, Track)> = HashMap::new();
    for row in history_rows {
        if row.played_at >= cutoff_14d {
            recent_uris.insert(row.uri.clone());
        }
        if let Some(track) = hydrate_cached_track_json(&row.track_json)
            && track.uri.starts_with("spotify:track:")
        {
            history_tracks
                .entry(track.uri.clone())
                .and_modify(|(cnt, latest, _)| {
                    *cnt = cnt.saturating_add(1);
                    *latest = (*latest).max(row.played_at);
                })
                .or_insert((1, row.played_at, track));
        }
    }

    // 1. Prioritize dormant favorites (90+ days since last play, >= 3 plays).
    let mut dormant: Vec<(u32, Track)> = history_tracks
        .into_iter()
        .filter_map(|(uri, (hist_plays, latest_ts, track))| {
            let fb = feedback.get(&uri);
            let plays = fb.map_or(hist_plays, |f| f.completed_plays.max(hist_plays));
            let last_ts = fb.map_or(latest_ts, |f| f.last_played_at.max(latest_ts));
            if !recent_uris.contains(&uri) && is_dormant_favorite(plays, last_ts, now_secs) {
                Some((plays, track))
            } else {
                None
            }
        })
        .collect();
    dormant.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut rewind_pool: Vec<Track> = dormant.into_iter().map(|(_, t)| t).collect();
    for t in profile
        .long_term_tracks
        .iter()
        .chain(profile.saved_tracks.iter())
    {
        if !recent_uris.contains(&t.uri) {
            rewind_pool.push(t.clone());
        }
    }
    if rewind_pool.is_empty() {
        rewind_pool.extend(profile.long_term_tracks.iter().cloned());
    }
    let (tracks, cover_urls) = finalize_mix_tracks(rewind_pool, blocklist, 25);
    if tracks.is_empty() {
        return None;
    }
    Some(MadeForYouMix {
        id: "repeat_rewind".to_owned(),
        kind: MadeForYouKind::RepeatRewind,
        title: "Repeat Rewind".to_owned(),
        subtitle: "Past favorites worth revisiting".to_owned(),
        description: "All-time favorites that haven't spun in the last couple weeks.".to_owned(),
        accent_hint: "#EC4899".to_owned(),
        cover_urls,
        tracks,
        updated_at: now_secs,
    })
}

pub(super) fn time_bucket_for_hour(
    hour: u8,
) -> (&'static str, &'static str, &'static str, &'static str) {
    match hour {
        5..12 => (
            "morning",
            "Morning",
            "Fresh morning picks tuned to your AM listening.",
            "#F59E0B",
        ),
        12..17 => (
            "afternoon",
            "Afternoon",
            "Afternoon momentum blended from your favorite rotations.",
            "#38BDF8",
        ),
        17..22 => (
            "evening",
            "Evening",
            "Golden-hour and evening grooves from your history and mixes.",
            "#A855F7",
        ),
        _ => (
            "late_night",
            "Late Night",
            "After-hours favorites and mellow nocturnal cuts.",
            "#6366F1",
        ),
    }
}

pub(super) fn finalize_mix_tracks(
    pool: Vec<Track>,
    blocklist: &BlocklistFilter,
    max_tracks: usize,
) -> (Vec<Track>, Vec<String>) {
    let mut seen_uris = HashSet::new();
    let mut tracks = Vec::new();
    let mut cover_urls = Vec::new();
    let mut seen_covers = HashSet::new();
    for track in pool {
        if tracks.len() >= max_tracks {
            break;
        }
        if !track.uri.starts_with("spotify:track:")
            || track.name.trim().is_empty()
            || blocklist.blocks_track(&track)
            || !seen_uris.insert(track.uri.clone())
        {
            continue;
        }
        if cover_urls.len() < 4
            && let Some(img) = track.album.images.first()
            && !img.url.trim().is_empty()
            && seen_covers.insert(img.url.clone())
        {
            cover_urls.push(img.url.clone());
        }
        tracks.push(track);
    }
    (tracks, cover_urls)
}

pub(super) fn summarize_artists(tracks: &[Track], max_names: usize) -> String {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for t in tracks {
        for a in &t.artists {
            let clean = a.name.trim();
            if !clean.is_empty() && seen.insert(clean.to_lowercase()) {
                names.push(clean.to_owned());
                if names.len() >= max_names {
                    return format!("{} & more", names.join(", "));
                }
            }
        }
    }
    if names.is_empty() {
        "Personalized mix".to_owned()
    } else {
        names.join(", ")
    }
}

pub(super) fn title_case_phrase(raw: &str) -> String {
    raw.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn daylist_flavor(tracks: &[Track], top_artists: &[Artist]) -> Option<String> {
    let track_artists: HashSet<String> = tracks
        .iter()
        .flat_map(|t| t.artists.iter().map(|a| a.name.trim().to_lowercase()))
        .collect();
    let mut genre_counts: HashMap<String, usize> = HashMap::new();
    for art in top_artists {
        if track_artists.contains(&art.name.trim().to_lowercase()) {
            for g in &art.genres {
                let clean = g.trim().to_lowercase();
                if !clean.is_empty() {
                    *genre_counts.entry(clean).or_insert(0) += 1;
                }
            }
        }
    }
    if let Some((best_genre, _)) = genre_counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
    {
        return Some(title_case_phrase(&best_genre));
    }
    tracks
        .first()
        .and_then(|t| t.artists.first())
        .map(|a| a.name.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn primary_genre_bucket(genres: &[String]) -> Option<String> {
    for raw in genres {
        let lower = raw.trim().to_lowercase();
        for family in [
            "rock",
            "indie",
            "electronic",
            "hip hop",
            "rap",
            "pop",
            "jazz",
            "metal",
            "folk",
            "ambient",
            "soul",
            "r&b",
            "punk",
        ] {
            if lower.contains(family) {
                return Some(title_case_phrase(family));
            }
        }
        if !lower.is_empty() {
            return Some(title_case_phrase(&lower));
        }
    }
    None
}

pub(super) fn cluster_top_artists(
    top_artists: &[Artist],
    max_clusters: usize,
) -> Vec<(Option<String>, Vec<String>)> {
    let mut clusters: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for art in top_artists {
        let name = art.name.trim();
        if name.is_empty() {
            continue;
        }
        let bucket = primary_genre_bucket(&art.genres);
        if let Some(ref b) = bucket
            && let Some((_, members)) = clusters.iter_mut().find(|(g, _)| g.as_ref() == Some(b))
        {
            if members.len() < 4 && !members.iter().any(|m| m.eq_ignore_ascii_case(name)) {
                members.push(name.to_owned());
            }
            continue;
        }
        if clusters.len() < max_clusters {
            clusters.push((bucket, vec![name.to_owned()]));
        } else if bucket.is_none()
            && let Some((_, members)) = clusters.iter_mut().min_by_key(|(_, m)| m.len())
            && members.len() < 4
        {
            members.push(name.to_owned());
        }
    }
    clusters
}
