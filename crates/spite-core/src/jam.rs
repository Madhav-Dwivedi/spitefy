use std::collections::HashSet;

use parking_lot::Mutex;
use spite_api::ConnectDisallows;
use spite_soloist::SoloistStatus;

use crate::model::{JamRole, JamSessionState, PlaybackSnapshot, PlaybackTarget, TrackRef};

const EXTERNAL_URI_CAP: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectSessionMeta {
    pub device_id: Option<String>,
    pub device_name: String,
    pub device_kind: String,
    pub is_private_session: bool,
    pub is_restricted_device: bool,
    pub smart_shuffle: bool,
    pub disallows: ConnectDisallows,
    pub context_uri: Option<String>,
}

#[derive(Debug)]
struct JamInner {
    companion_enabled: bool,
    safe_queue_mode: bool,
    baseline_uris: HashSet<String>,
    external_uris: Vec<String>,
    local_queued_count: u32,
}

impl Default for JamInner {
    fn default() -> Self {
        Self {
            companion_enabled: false,
            safe_queue_mode: true,
            baseline_uris: HashSet::new(),
            external_uris: Vec::new(),
            local_queued_count: 0,
        }
    }
}

/// Pure Spotify Connect Jam Companion coordinator.
/// Tracks Jam companion state, Safe Queue Mode, Connect disallows heuristics,
/// and distinguishes tracks queued by external Jam guests vs local user & Autoplay.
pub struct JamCoordinator {
    inner: Mutex<JamInner>,
}

impl Default for JamCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl JamCoordinator {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(JamInner::default()),
        }
    }

    pub fn is_companion_enabled(&self) -> bool {
        self.inner.lock().companion_enabled
    }

    pub fn set_companion_enabled(&self, enabled: bool, current_upcoming: &[TrackRef]) {
        let mut inner = self.inner.lock();
        inner.companion_enabled = enabled;
        inner.external_uris.clear();
        inner.local_queued_count = 0;
        if enabled {
            inner.safe_queue_mode = true;
            inner.baseline_uris = current_upcoming
                .iter()
                .filter(|t| !t.uri.is_empty())
                .map(|t| t.uri.clone())
                .collect();
        } else {
            inner.baseline_uris.clear();
        }
    }

    pub fn set_safe_queue_mode(&self, enabled: bool) {
        self.inner.lock().safe_queue_mode = enabled;
    }

    pub fn record_local_queue(&self) {
        let mut inner = self.inner.lock();
        if inner.companion_enabled {
            inner.local_queued_count = inner.local_queued_count.saturating_add(1);
        }
    }

    pub fn reconcile_queue(
        &self,
        current_uri: Option<&str>,
        upcoming: &[TrackRef],
        local_queued_uris: &[String],
        autoplay_uris: &[String],
    ) {
        let mut inner = self.inner.lock();
        if !inner.companion_enabled {
            return;
        }
        let upcoming_set: HashSet<&str> = upcoming
            .iter()
            .filter(|t| !t.uri.is_empty())
            .map(|t| t.uri.as_str())
            .collect();

        inner
            .baseline_uris
            .retain(|u| Some(u.as_str()) != current_uri && upcoming_set.contains(u.as_str()));
        inner
            .external_uris
            .retain(|u| Some(u.as_str()) != current_uri && upcoming_set.contains(u.as_str()));

        for tr in upcoming {
            if tr.uri.is_empty() || Some(tr.uri.as_str()) == current_uri {
                continue;
            }
            if inner.baseline_uris.contains(&tr.uri)
                || local_queued_uris.iter().any(|u| u == &tr.uri)
                || autoplay_uris.iter().any(|u| u == &tr.uri)
                || inner.external_uris.iter().any(|u| u == &tr.uri)
            {
                continue;
            }
            if inner.external_uris.len() < EXTERNAL_URI_CAP {
                inner.external_uris.push(tr.uri.clone());
            }
        }
    }

    pub fn snapshot(
        &self,
        playback: &PlaybackSnapshot,
        soloist: &SoloistStatus,
        meta: &ConnectSessionMeta,
    ) -> JamSessionState {
        let inner = self.inner.lock();
        let output_is_soloist =
            matches!(playback.target, PlaybackTarget::Soloist) || soloist.is_active;

        let output_device_name = if output_is_soloist {
            if soloist.device_name.trim().is_empty() {
                "spitefy".to_owned()
            } else {
                soloist.device_name.clone()
            }
        } else if let PlaybackTarget::RemoteConnect {
            ref device_name, ..
        } = playback.target
        {
            if !device_name.trim().is_empty() {
                device_name.clone()
            } else {
                meta.device_name.clone()
            }
        } else {
            meta.device_name.clone()
        };

        let output_device_kind = if output_is_soloist {
            "Computer (Soloist)".to_owned()
        } else {
            meta.device_kind.clone()
        };

        let restricted_participant = !output_is_soloist
            && (meta.is_restricted_device || meta.disallows.is_restricted_participant());
        let role = if restricted_participant {
            JamRole::Participant
        } else if inner.companion_enabled && output_is_soloist {
            JamRole::HostOutput
        } else if inner.companion_enabled {
            JamRole::Participant
        } else {
            JamRole::Inactive
        };

        let status_note = if !output_is_soloist && meta.is_restricted_device {
            Some("Active Connect device is restricted by Spotify.".to_owned())
        } else if !output_is_soloist && meta.disallows.is_restricted_participant() {
            Some("Host-controlled Connect / Jam session detected.".to_owned())
        } else if inner.companion_enabled && output_is_soloist {
            Some("Playing Jam audio locally via spitefy (Soloist).".to_owned())
        } else if inner.companion_enabled {
            if output_device_name.trim().is_empty() {
                Some("Jam Companion active on Connect.".to_owned())
            } else {
                Some(format!("Jam Companion active on {output_device_name}."))
            }
        } else {
            None
        };

        let disallows = if !output_is_soloist && role == JamRole::Participant {
            meta.disallows.clone()
        } else {
            ConnectDisallows::default()
        };

        JamSessionState {
            companion_enabled: inner.companion_enabled,
            safe_queue_mode: inner.safe_queue_mode,
            role,
            output_device_name,
            output_device_kind,
            output_is_soloist,
            is_private_session: !output_is_soloist && meta.is_private_session,
            is_restricted_device: !output_is_soloist && meta.is_restricted_device,
            smart_shuffle: meta.smart_shuffle,
            disallows,
            external_queued_uris: inner.external_uris.clone(),
            local_queued_count: inner.local_queued_count,
            status_note,
        }
    }
}

/// Validates and normalizes an official Spotify Jam / Connect invite URL.
pub fn validate_jam_invite_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(
            "Paste a Spotify Jam link (https://spotify.link/... or https://open.spotify.com/...)."
                .to_owned(),
        );
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        "Invalid URL. Expected https://spotify.link/... or https://open.spotify.com/...".to_owned()
    })?;
    if parsed.scheme() != "https" {
        return Err("Spotify Jam invite links must use https://.".to_owned());
    }
    let Some(host) = parsed.host_str() else {
        return Err("Spotify Jam link is missing a host name.".to_owned());
    };
    let host_lower = host.to_ascii_lowercase();
    if !matches!(
        host_lower.as_str(),
        "spotify.link" | "open.spotify.com" | "play.spotify.com"
    ) {
        return Err(
            "Only official Spotify links (spotify.link or open.spotify.com) are allowed."
                .to_owned(),
        );
    }
    if parsed.path().trim_matches('/').is_empty() {
        return Err("Spotify Jam invite link is missing a session path.".to_owned());
    }
    Ok(parsed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use spite_soloist::SoloistState;

    fn track(uri: &str) -> TrackRef {
        TrackRef {
            uri: uri.to_owned(),
            name: uri.to_owned(),
            ..TrackRef::default()
        }
    }

    fn soloist(is_active: bool) -> SoloistStatus {
        SoloistStatus {
            supported: true,
            enabled: true,
            installed: true,
            state: SoloistState::Ready,
            logged_in: true,
            is_active,
            device_name: "spitefy".into(),
            ..SoloistStatus::default()
        }
    }

    #[test]
    fn jam_coordinator_determines_host_participant_and_restricted_auto_detect() {
        let jam = JamCoordinator::new();
        let meta = ConnectSessionMeta {
            device_id: Some("dev-1".into()),
            device_name: "Kitchen Speaker".into(),
            device_kind: "Speaker".into(),
            ..ConnectSessionMeta::default()
        };

        // Inactive by default when unrestricted
        let snap_idle = jam.snapshot(&PlaybackSnapshot::default(), &soloist(false), &meta);
        assert_eq!(snap_idle.role, JamRole::Inactive);
        assert!(!snap_idle.is_active());

        // Host output when companion enabled + Soloist active
        jam.set_companion_enabled(true, &[track("spotify:track:base1")]);
        let pb_soloist = PlaybackSnapshot {
            target: PlaybackTarget::Soloist,
            ..PlaybackSnapshot::default()
        };
        let snap_host = jam.snapshot(&pb_soloist, &soloist(true), &meta);
        assert_eq!(snap_host.role, JamRole::HostOutput);
        assert!(snap_host.is_active());
        assert_eq!(snap_host.output_device_name, "spitefy");
        assert!(snap_host.safe_queue_mode);

        // Participant when companion enabled + Remote Connect active
        let pb_remote = PlaybackSnapshot {
            target: PlaybackTarget::RemoteConnect {
                device_id: "dev-1".into(),
                device_name: "Kitchen Speaker".into(),
            },
            ..PlaybackSnapshot::default()
        };
        let snap_part = jam.snapshot(&pb_remote, &soloist(false), &meta);
        assert_eq!(snap_part.role, JamRole::Participant);
        assert_eq!(snap_part.output_device_name, "Kitchen Speaker");

        // Auto-detects Participant when Connect disallows participant restrictions are reported
        jam.set_companion_enabled(false, &[]);
        let restricted_meta = ConnectSessionMeta {
            disallows: ConnectDisallows {
                interrupting_playback: true,
                ..ConnectDisallows::default()
            },
            ..meta
        };
        let snap_auto = jam.snapshot(&pb_remote, &soloist(false), &restricted_meta);
        assert_eq!(snap_auto.role, JamRole::Participant);
        assert!(snap_auto.is_active());
        assert!(snap_auto.disallows.interrupting_playback);

        // Stale remote disallows NEVER leak onto active Soloist output.
        let snap_soloist_clean = jam.snapshot(&pb_soloist, &soloist(true), &restricted_meta);
        assert_eq!(snap_soloist_clean.role, JamRole::Inactive);
        assert!(!snap_soloist_clean.disallows.any_disallowed());

        // Normal paused remote Connect with pausing=true does NOT trigger Jam lockout.
        let paused_remote_meta = ConnectSessionMeta {
            device_id: Some("dev-1".into()),
            device_name: "MADDY_PC".into(),
            disallows: ConnectDisallows {
                pausing: true,
                toggling_shuffle: true,
                toggling_repeat_context: true,
                ..ConnectDisallows::default()
            },
            ..ConnectSessionMeta::default()
        };
        let snap_paused = jam.snapshot(&pb_remote, &soloist(false), &paused_remote_meta);
        assert_eq!(snap_paused.role, JamRole::Inactive);
        assert!(!snap_paused.disallows.any_disallowed());
    }

    #[test]
    fn jam_queue_reconciliation_marks_only_external_additions() {
        let jam = JamCoordinator::new();
        let baseline = vec![track("spotify:track:base1")];
        jam.set_companion_enabled(true, &baseline);
        jam.record_local_queue();

        let upcoming = vec![
            track("spotify:track:base1"),
            track("spotify:track:local1"),
            track("spotify:track:auto1"),
            track("spotify:track:guest1"),
        ];
        jam.reconcile_queue(
            Some("spotify:track:cur"),
            &upcoming,
            &["spotify:track:local1".to_owned()],
            &["spotify:track:auto1".to_owned()],
        );

        let snap = jam.snapshot(
            &PlaybackSnapshot::default(),
            &soloist(true),
            &ConnectSessionMeta::default(),
        );
        assert_eq!(
            snap.external_queued_uris,
            vec!["spotify:track:guest1".to_owned()]
        );
        assert_eq!(snap.local_queued_count, 1);

        // When guest1 starts playing, it is pruned from external_queued_uris
        jam.reconcile_queue(
            Some("spotify:track:guest1"),
            &[track("spotify:track:local1")],
            &["spotify:track:local1".to_owned()],
            &[],
        );
        let snap2 = jam.snapshot(
            &PlaybackSnapshot::default(),
            &soloist(true),
            &ConnectSessionMeta::default(),
        );
        assert!(snap2.external_queued_uris.is_empty());
    }

    #[test]
    fn validates_jam_invite_urls_strictly() {
        assert_eq!(
            validate_jam_invite_url("  https://spotify.link/abc123XYZ  ").unwrap(),
            "https://spotify.link/abc123XYZ"
        );
        assert_eq!(
            validate_jam_invite_url("https://open.spotify.com/socialsession/xyz").unwrap(),
            "https://open.spotify.com/socialsession/xyz"
        );
        assert!(validate_jam_invite_url("").is_err());
        assert!(validate_jam_invite_url("http://spotify.link/abc").is_err());
        assert!(validate_jam_invite_url("javascript:alert(1)").is_err());
        assert!(validate_jam_invite_url("https://evil.example.com/jam").is_err());
        assert!(validate_jam_invite_url("https://open.spotify.com/").is_err());
    }
}
