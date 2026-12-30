//! Windows System Media Transport Controls (WinRT SMTC) integration.
//! Publishes now-playing metadata, playback state, album art thumbnail, and timeline
//! to the Windows taskbar/lock-screen media overlay, and forwards hardware/overlay button presses.

use spite_core::PlaybackSnapshot;

#[cfg(windows)]
mod imp {
    use std::time::Instant;

    use spite_core::{PlaybackSnapshot, PlaybackStatus};
    use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Storage::Streams::RandomAccessStreamReference;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::{
        ISystemMediaTransportControlsInterop, RO_INIT_SINGLETHREADED, RoInitialize,
    };
    use windows::core::{HSTRING, factory};

    use crate::views::titlebar::{MediaAction, push_media_action};

    pub struct WinSmtc {
        smtc: SystemMediaTransportControls,
        button_token: i64,
        last_track_key: String,
        last_status: Option<PlaybackStatus>,
        last_enabled: Option<bool>,
        last_timeline_at: Option<Instant>,
        last_pos_ms: u32,
    }

    impl WinSmtc {
        pub fn new(raw_hwnd: *mut std::ffi::c_void) -> Result<Self, String> {
            if raw_hwnd.is_null() {
                return Err("SMTC requires a valid HWND".to_owned());
            }
            unsafe {
                // S_FALSE / RPC_E_CHANGED_MODE mean COM/WinRT is already initialized on this thread.
                let _ = RoInitialize(RO_INIT_SINGLETHREADED);
            }

            let hwnd = HWND(raw_hwnd);
            let interop: ISystemMediaTransportControlsInterop =
                factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()
                    .map_err(|e| format!("SMTC interop factory failed: {e}"))?;
            let smtc: SystemMediaTransportControls = unsafe {
                interop
                    .GetForWindow(hwnd)
                    .map_err(|e| format!("SMTC GetForWindow failed: {e}"))?
            };

            let _ = smtc.SetIsEnabled(true);
            let _ = smtc.SetIsPlayEnabled(true);
            let _ = smtc.SetIsPauseEnabled(true);
            let _ = smtc.SetIsStopEnabled(true);
            let _ = smtc.SetIsNextEnabled(true);
            let _ = smtc.SetIsPreviousEnabled(true);

            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(|_, args| {
                if let Some(args) = args.as_ref()
                    && let Ok(btn) = args.Button()
                {
                    let action = match btn {
                        SystemMediaTransportControlsButton::Play => Some(MediaAction::Play),
                        SystemMediaTransportControlsButton::Pause => Some(MediaAction::Pause),
                        SystemMediaTransportControlsButton::Stop => Some(MediaAction::Stop),
                        SystemMediaTransportControlsButton::Next => Some(MediaAction::Next),
                        SystemMediaTransportControlsButton::Previous => Some(MediaAction::Prev),
                        _ => None,
                    };
                    if let Some(act) = action {
                        push_media_action(act);
                    }
                }
                Ok(())
            });

            let button_token = smtc
                .ButtonPressed(&handler)
                .map_err(|e| format!("SMTC ButtonPressed hook failed: {e}"))?;

            Ok(Self {
                smtc,
                button_token,
                last_track_key: String::new(),
                last_status: None,
                last_enabled: Some(true),
                last_timeline_at: None,
                last_pos_ms: 0,
            })
        }

        pub fn sync(&mut self, snap: &PlaybackSnapshot, enabled: bool) {
            if self.last_enabled != Some(enabled) {
                let _ = self.smtc.SetIsEnabled(enabled);
                self.last_enabled = Some(enabled);
                if !enabled {
                    let _ = self.smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);
                    self.last_status = None;
                    return;
                }
            }
            if !enabled {
                return;
            }

            if self.last_status != Some(snap.status) {
                let st = match snap.status {
                    PlaybackStatus::Playing => MediaPlaybackStatus::Playing,
                    PlaybackStatus::Paused => MediaPlaybackStatus::Paused,
                    PlaybackStatus::Buffering => MediaPlaybackStatus::Changing,
                    PlaybackStatus::Idle => MediaPlaybackStatus::Stopped,
                };
                let _ = self.smtc.SetPlaybackStatus(st);
                self.last_status = Some(snap.status);
            }

            let Some(track) = snap.current_track.as_ref() else {
                if !self.last_track_key.is_empty() {
                    if let Ok(updater) = self.smtc.DisplayUpdater() {
                        let _ = updater.ClearAll();
                        let _ = updater.Update();
                    }
                    self.last_track_key.clear();
                }
                return;
            };

            let track_key = format!("{}|{}|{}", track.uri, track.name, track.cover_url);
            if track_key != self.last_track_key {
                self.last_track_key = track_key;
                if let Ok(updater) = self.smtc.DisplayUpdater() {
                    let _ = updater.SetType(MediaPlaybackType::Music);
                    if let Ok(music) = updater.MusicProperties() {
                        let _ = music.SetTitle(&HSTRING::from(track.name.as_str()));
                        let _ = music.SetArtist(&HSTRING::from(track.artist_line()));
                        let _ = music.SetAlbumTitle(&HSTRING::from(track.album_name.as_str()));
                    }
                    if track.cover_url.starts_with("http://")
                        || track.cover_url.starts_with("https://")
                    {
                        if let Ok(uri) = Uri::CreateUri(&HSTRING::from(track.cover_url.as_str()))
                            && let Ok(stream_ref) = RandomAccessStreamReference::CreateFromUri(&uri)
                        {
                            let _ = updater.SetThumbnail(&stream_ref);
                        }
                    } else {
                        let _ = updater.SetThumbnail(None);
                    }
                    let _ = updater.Update();
                }
            }

            let is_playing = snap.status == PlaybackStatus::Playing;
            let pos_ms = snap
                .position
                .projected_clamped(is_playing, track.duration_ms);
            let now = Instant::now();
            let jumped = pos_ms.abs_diff(self.last_pos_ms) > 1_500;
            let due = self
                .last_timeline_at
                .is_none_or(|t| now.duration_since(t).as_millis() >= 1_000);
            if due || jumped {
                self.last_timeline_at = Some(now);
                self.last_pos_ms = pos_ms;
                if let Ok(tl) = SystemMediaTransportControlsTimelineProperties::new() {
                    let _ = tl.SetStartTime(TimeSpan { Duration: 0 });
                    let _ = tl.SetMinSeekTime(TimeSpan { Duration: 0 });
                    let end_ticks = i64::from(track.duration_ms) * 10_000;
                    let pos_ticks = i64::from(pos_ms) * 10_000;
                    let _ = tl.SetEndTime(TimeSpan {
                        Duration: end_ticks,
                    });
                    let _ = tl.SetMaxSeekTime(TimeSpan {
                        Duration: end_ticks,
                    });
                    let _ = tl.SetPosition(TimeSpan {
                        Duration: pos_ticks,
                    });
                    let _ = self.smtc.UpdateTimelineProperties(&tl);
                }
            }
        }
    }

    impl Drop for WinSmtc {
        fn drop(&mut self) {
            let _ = self.smtc.RemoveButtonPressed(self.button_token);
            let _ = self.smtc.SetIsEnabled(false);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use spite_core::PlaybackSnapshot;

    pub struct WinSmtc;

    impl WinSmtc {
        pub fn new(_raw_hwnd: *mut std::ffi::c_void) -> Result<Self, String> {
            Err("SMTC is only supported on Windows".to_owned())
        }

        pub fn sync(&mut self, _snap: &PlaybackSnapshot, _enabled: bool) {}
    }
}

pub use imp::WinSmtc;

#[allow(dead_code)]
fn _assert_snapshot_type(_: &PlaybackSnapshot) {}
