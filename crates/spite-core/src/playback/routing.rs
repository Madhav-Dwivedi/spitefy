use std::time::Duration;

use spite_soloist::{SoloistState, SoloistStatus};

use super::{PlaybackController, PlaybackError};
use crate::model::PlaybackTarget;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteTarget {
    Soloist { needs_activate: bool },
    RemoteConnect { device_id: Option<String> },
    Local,
    Unavailable(&'static str),
}

fn remote_device_fallback(
    current_target: &PlaybackTarget,
    preferred_remote_device_id: Option<&str>,
) -> Option<String> {
    match current_target {
        PlaybackTarget::RemoteConnect { device_id, .. } if !device_id.is_empty() => {
            Some(device_id.clone())
        }
        _ => preferred_remote_device_id
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
    }
}

/// Pure routing decision function for playback commands.
pub fn choose_route(
    current_target: &PlaybackTarget,
    soloist: &SoloistStatus,
    explicit_spotify_uri: bool,
    is_local_uri: bool,
    preferred_remote_device_id: Option<&str>,
    explicit_remote_selected: bool,
    prefer_soloist_takeover: bool,
) -> RouteTarget {
    if is_local_uri || (matches!(current_target, PlaybackTarget::Local) && !explicit_spotify_uri) {
        return RouteTarget::Local;
    }

    if soloist.logged_in && soloist.is_active {
        if explicit_remote_selected
            && let Some(id) = remote_device_fallback(current_target, preferred_remote_device_id)
        {
            return RouteTarget::RemoteConnect {
                device_id: Some(id),
            };
        }
        return RouteTarget::Soloist {
            needs_activate: false,
        };
    }

    if soloist.logged_in && soloist.state == SoloistState::Ready {
        if explicit_remote_selected
            && let Some(id) = remote_device_fallback(current_target, preferred_remote_device_id)
        {
            return RouteTarget::RemoteConnect {
                device_id: Some(id),
            };
        }
        if !prefer_soloist_takeover
            && (matches!(current_target, PlaybackTarget::RemoteConnect { .. })
                || preferred_remote_device_id.is_some())
        {
            let dev = remote_device_fallback(current_target, preferred_remote_device_id);
            return RouteTarget::RemoteConnect { device_id: dev };
        }
        return RouteTarget::Soloist {
            needs_activate: !soloist.is_active,
        };
    }

    if let PlaybackTarget::RemoteConnect { device_id, .. } = current_target {
        return RouteTarget::RemoteConnect {
            device_id: Some(device_id.clone()),
        };
    }

    if let Some(id) = preferred_remote_device_id {
        return RouteTarget::RemoteConnect {
            device_id: Some(id.to_owned()),
        };
    }

    RouteTarget::Unavailable(
        "No active playback target. Enable and pair Soloist or select a Spotify Connect device.",
    )
}

/// Never substitute a similarly named device for a known id.
pub(crate) fn soloist_id<'a>(
    devices: &'a [spite_api::ConnectDevice],
    known: Option<&str>,
    name: &str,
) -> Option<&'a str> {
    if let Some(id) = known {
        return devices
            .iter()
            .find_map(|d| d.id.as_deref().filter(|s| *s == id));
    }
    if name.is_empty() {
        return None;
    }
    let mut matches = devices.iter().filter(|d| d.name.eq_ignore_ascii_case(name));
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    first.id.as_deref().filter(|id| !id.is_empty())
}

impl PlaybackController {
    pub(super) fn resolve_route(
        &self,
        explicit_uri: Option<&str>,
        prefer_soloist_takeover: bool,
    ) -> RouteTarget {
        let cur = self.snapshot();
        let soloist = self.soloist.status();
        let preferred = self.preferred_remote_device_id.lock().clone();
        let explicit_remote = *self.explicit_remote_device.lock();
        let is_local = explicit_uri.is_some_and(super::is_local_uri);
        choose_route(
            &cur.target,
            &soloist,
            explicit_uri.is_some(),
            is_local,
            preferred.as_deref(),
            explicit_remote,
            prefer_soloist_takeover,
        )
    }

    /// Verifies Soloist's Connect device ID against live `/me/player/devices` so
    /// we never pass a stale `.device_id` or `None` (which targets the wrong Connect device).
    pub(super) async fn verified_soloist_device_id(&self) -> Option<String> {
        let local_id = self.soloist.device_id();
        let target_name = self.soloist.status().device_name;
        for attempt in 0..2_u8 {
            if let Ok(devices) = self.api.devices().await
                && let Some(id) = soloist_id(&devices, local_id.as_deref(), &target_name)
            {
                return Some(id.to_owned());
            }
            if attempt == 0 {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        None
    }

    pub(super) async fn wait_if_soloist_starting(&self) {
        let state = self.soloist.status().state;
        if !matches!(
            state,
            SoloistState::Starting | SoloistState::Downloading | SoloistState::Updating
        ) {
            return;
        }
        let mut rx = self.soloist.subscribe_status();
        let _ = tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                let s = rx.borrow_and_update().state;
                if !matches!(
                    s,
                    SoloistState::Starting | SoloistState::Downloading | SoloistState::Updating
                ) {
                    break;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }

    pub(super) async fn ensure_soloist_active(&self) -> Result<(), PlaybackError> {
        if self.soloist.status().is_active {
            return Ok(());
        }
        if self
            .soloist
            .activate_and_wait(Duration::from_secs(4))
            .await?
        {
            *self.explicit_remote_device.lock() = false;
            return Ok(());
        }

        let target_name = self.soloist.status().device_name;
        let mut dev_id = self.soloist.device_id();
        if dev_id.is_none()
            && let Ok(devices) = self.api.devices().await
        {
            dev_id = soloist_id(&devices, None, &target_name).map(str::to_owned);
        }
        if let Some(id) = dev_id {
            let mut status_rx = self.soloist.subscribe_status();
            self.api.transfer_playback(&id, false).await?;
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if status_rx.borrow_and_update().is_active {
                        return;
                    }
                    if status_rx.changed().await.is_err() {
                        return;
                    }
                }
            })
            .await;
            if self.soloist.status().is_active {
                *self.explicit_remote_device.lock() = false;
                return Ok(());
            }
        }

        Err(PlaybackError::Unavailable(format!(
            "Could not activate local \"{}\" Connect device. Open Spotify and check Connect devices.",
            self.soloist.status().device_name
        )))
    }
}
