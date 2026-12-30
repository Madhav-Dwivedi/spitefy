# Windows release checks

Run the locked build, formatting, lint, test and packaging checks from [README](../README.md). Check the stable and minimum Rust jobs on Windows. Use the Release workflow on a branch with its tag input empty to exercise packaging without publishing. Only a tag matching the application and core version can publish a release.

## Local data and updates

- Start with a disposable Windows profile. Check offline setup, then exit and reopen. Confirm the selected output device, volume, window placement and setup state survive.
- Upgrade a copy of an older profile. Compare history and playlist folder counts before and after. Schema 9 adds measured playing time and a skip event ledger. Older live rows use the stored track length. Earlier versions retained just the last skip timestamp per track, so historical skip identities cannot all be recovered.
- Import the same history twice. Check that the second run adds no plays or skips, Stats keeps the selected range and All Time includes the oldest event. Play, pause, seek and skip a local file. Check that listening time excludes the pause and the seek distance.
- Check both an installed build and a portable copy on a separate drive from the download directory. Apply an update from an older build. Confirm the new application launches before its backup is cleaned up. On a failed relaunch, verify the prior executable and companion CLI return.
- The hosted release job exercises setup, a second install and uninstall with another Spotify link handler present. In a disposable profile, also check Windows Default Apps and open a link in an already running instance.

## Playback and playlists

Use an allowlisted test account with playback access and a disposable playlist. Keep personal credentials and media out of reports.

- Cancel sign-in, then sign in again. Pair Soloist, transfer to another device, return to Soloist and stop playback from the second device. Check the current item, queue, tray and media controls at each transition.
- Play a local file followed by two Spotify tracks and another local file. Try automatic advance and Next. Browse an album while playing locally, disconnect the output device and reconnect it. Check the queue and audio recovery.
- Start a list of 60 liked songs at positions 1 and 8. Check positions 51 through 60. Unlike a row on the first page and confirm the next page has no missing track.
- For A, B, A, C, play the second A and verify C follows it. Arm end-of-track sleep for adjacent copies and repeat-one. Verify playback pauses at the boundary.
- Check that removing only one copy of A leaves the playlist unchanged. Change the playlist from another client before dragging a row. Confirm the app reloads the revised order and accepts another edit only against the current snapshot.

Use the local tests for quota handling and failure injection. Do not exhaust a live account's quota.
