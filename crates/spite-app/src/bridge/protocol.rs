use std::path::PathBuf;
use std::sync::Arc;

use spite_api::{
    Album, ConnectDevice, ConnectQueue, Paging, PlayOffset, Playlist, PlaylistTrackItem,
    SearchType, TimeRange,
};
use spite_core::{
    AlbumSummary, AppEvent, AppState, ArtistDetail, ArtistSummary, DiscoverFeed, HistoryEntry,
    HomeDashboard, HomeDiscoveryMix, LibraryOverview, ListeningStats, Lyrics, PagedList,
    PersonalMix, PlaylistSummary, ReleaseInfo, SearchBundle, SmartPlaylistSpec, StatsRange,
    StorageUsageSummary, TrackQuery, TrackRef, UpdateState,
};
use spite_discovery::{
    CreatedForPlaylist, DiscoveryPopularity, FlowMode, RadioMixResult, RadioSeed, RecencyWindow,
    ResolvedLbPlaylist,
};
use spite_soloist::RepeatMode;
use spite_store::{BlocklistEntry, LocalEqSettings, PlaylistFolder};

#[allow(dead_code)]
pub enum UiRequest {
    ConfigureClientId(String),
    StartAuth(Option<String>),
    CancelAuth,
    DisconnectAuth,
    CompleteSetup {
        offline: bool,
    },
    SaveSoloistKey {
        key: String,
        enable: bool,
    },
    ClearSoloistKey,
    SetSoloistEnabled(bool),
    RestartSoloist,
    ResetSoloistSession,
    ActivateSoloist,
    InstallOrUpdateSoloist,
    SaveCacheLimit(u64),
    SaveListenBrainzUser(String),
    SaveLastFmApiKey(String),
    SetAutoplayEnabled(bool),
    SetAutoplaySuppressed(bool),
    SetDiscoveryPopularity(DiscoveryPopularity),
    SetDiscoveryRecencyWindow(RecencyWindow),
    SetReccoBeatsEnabled(bool),
    ImportSpotifyHistory(String),
    SetTheme(String),
    SetFloatingPlayerBar(bool),
    SetDynamicAccent(bool),
    SetSidebarCollapsed(bool),
    SetAppearanceMode(String),
    SetReactToCover(bool),
    SetAccentSource(String),
    SetWindowBackdrop(String),
    SetRenderer(String),
    SetPlayerBarMode(String),
    SetSidebarWidth(f32),
    SetPinnedPlaylists(Vec<String>),
    SetCenteredSearch(bool),
    SetClassicTitlebar(bool),
    SetBgSpeed(f32),
    SetBgBrightness(f32),

    Play,
    PlayUri(String),
    PlayUriForce(String),
    PlayContext {
        context_uri: String,
        offset: Option<PlayOffset>,
        fallback_track_uri: Option<String>,
    },
    PlayContextWithFallback {
        context_uri: String,
        offset: Option<PlayOffset>,
        fallback_uris: Vec<String>,
        start_index: usize,
    },
    PlayTrackList {
        uris: Vec<String>,
        start_index: usize,
    },
    Pause,
    Next,
    Prev,
    Seek(u32),
    SetVolume(u8),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    AddToQueue(String),
    PlayNext(TrackRef),
    /// Jump to an entry of the shown queue; `uris` starts with it.
    PlayQueueItem {
        index: usize,
        uris: Vec<String>,
    },
    PlaySearchTrack(TrackRef),
    QueueReorder {
        from: usize,
        to: usize,
    },
    QueueRemove(usize),
    QueueClearUpNext,
    SaveQueueAsPlaylist(String),
    SetJamCompanion(bool),
    SetJamSafeQueue(bool),
    DeactivateSoloist,
    OpenJamInviteUrl(String),
    TransferDevice {
        device_id: String,
        play: bool,
    },
    RefreshDevices,
    RefreshConnectState,

    LoadHome(TimeRange),
    LoadTopTracks(TimeRange),
    RefreshHomeMix,
    LoadMadeForYou {
        force_refresh: bool,
    },
    LoadGenreMix {
        slug: String,
        force_refresh: bool,
    },
    LoadDiscover {
        fresh_days: u16,
    },
    BuildRadio {
        generation: u64,
        seed: RadioSeed,
        popularity: DiscoveryPopularity,
        limit: usize,
        flow_mode: FlowMode,
        target_energy: Option<f32>,
        target_valence: Option<f32>,
        target_bpm: Option<f32>,
    },
    SaveRadioAsPlaylist {
        name: String,
        description: Option<String>,
        uris: Vec<String>,
    },
    LoadListenBrainzPlaylist(CreatedForPlaylist),
    LoadBlocklist,
    BlockTrack {
        uri_or_id: String,
        name: String,
    },
    BlockArtist(String),
    UnblockEntry {
        kind: String,
        target_key: String,
    },
    ClearBlocklist,
    Search(String),
    SearchMore {
        query: String,
        kind: SearchType,
        offset: u32,
    },
    LoadLibrary,
    RefreshPlaylists,
    LoadPlaylist(String),
    LoadPlaylistMore {
        id: String,
        offset: u32,
    },
    LoadSavedTracksMore {
        offset: u32,
    },
    LoadSavedAlbumsMore {
        offset: u32,
    },
    LoadPlaylistsMore {
        offset: u32,
    },
    LoadFollowedArtistsMore {
        after: String,
    },
    LoadAlbum(String),
    LoadArtist(String),
    LoadQueue,
    LoadHistory,

    LoadPlaylistFolders,
    CreatePlaylistFolder(String),
    RenamePlaylistFolder {
        id: String,
        name: String,
    },
    SetPlaylistFolderCollapsed {
        id: String,
        collapsed: bool,
    },
    DeletePlaylistFolder(String),
    MovePlaylistToFolder {
        playlist_id: String,
        folder_id: Option<String>,
    },
    ExportPlaylistFolders,
    ImportPlaylistFolders(String),

    CreatePlaylist {
        name: String,
        description: Option<String>,
        public: bool,
    },
    UpdatePlaylistDetails {
        id: String,
        name: Option<String>,
        description: Option<String>,
        public: Option<bool>,
    },
    AddToPlaylist {
        playlist_id: String,
        track_uris: Vec<String>,
    },
    RemoveFromPlaylist {
        playlist_id: String,
        /// URI and which occurrence of it (0 = first).
        entries: Vec<(String, usize)>,
        /// Check the complete list for unselected copies before deleting.
        keep_other_copies: bool,
        snapshot_id: Option<String>,
    },
    ReorderPlaylistItems {
        playlist_id: String,
        range_start: u32,
        insert_before: u32,
        range_length: u32,
        snapshot_id: Option<String>,
    },
    ToggleSaveTrack(String),
    ToggleSaveAlbum(String),
    ToggleFollowArtist(String),
    ToggleFollowPlaylist(String),
    OpenExternalUrl(String),

    FetchLyrics(TrackQuery),
    SaveLyricsOffset {
        track_key: String,
        offset_ms: i32,
    },

    // Phase 6: Local Files, Tray/SMTC, Discord RPC & Scrobbling
    ScanLocalFiles,
    AddLocalMusicDir(String),
    RemoveLocalMusicDir(String),
    PlayLocalTracks {
        tracks: Vec<TrackRef>,
        start_index: usize,
    },
    SetLocalEq(LocalEqSettings),
    SetCloseToTray(bool),
    SetSmtcEnabled(bool),
    SetDiscordRpc {
        enabled: bool,
        client_id: String,
    },
    SetListenBrainzScrobble(bool),
    SaveListenBrainzToken(String),
    ClearListenBrainzToken,
    SetLastFmScrobble(bool),
    SaveLastFmCredentials {
        api_key: String,
        api_secret: String,
    },
    StartLastFmAuth,
    CancelLastFmAuth,
    CompleteLastFmAuth,
    DisconnectLastFm,
    CheckForUpdates {
        force: bool,
    },
    DownloadAndApplyUpdate(ReleaseInfo),
    DismissUpdateTag(String),
    SetAutoCheckUpdates(bool),
    SetKeybindings(std::collections::BTreeMap<String, String>),
    SetGlobalHotkeys(std::collections::BTreeMap<String, String>),
    SetReleaseRadarNotifications(bool),
    SetAudioOutputDevice(Option<String>),
    LoadLocalAudioDevices,
    SetGaplessPlayback(bool),
    SetCrossfadeSecs(u8),
    SetMonoAudio(bool),
    SetNormalizationLevel(String),
    SetAllowExplicit(bool),
    SetShowUnavailableTracks(bool),
    SetCompactTrackRows(bool),
    SetUiScale(f32),
    SetTrackChangeNotifications(bool),
    SetStartupMode(String),
    SetProxyConfig {
        mode: String,
        url: String,
    },
    LoadStorageUsage,
    ClearCoverCache,
    ClearSoloistCache,

    LoadListeningStats(StatsRange),
    LoadSmartPlaylists,
    SaveSmartPlaylist(SmartPlaylistSpec),
    DeleteSmartPlaylist(String),
    EvaluateSmartPlaylist {
        spec: SmartPlaylistSpec,
        saved_tracks: Arc<Vec<TrackRef>>,
        local_tracks: Arc<Vec<TrackRef>>,
    },
    ExportStatsPng {
        stats: Box<ListeningStats>,
        range: StatsRange,
        accent: [u8; 3],
    },
    SaveCustomTheme {
        dir: PathBuf,
        filename: String,
        contents: String,
        apply_live: bool,
    },
    ResetCustomTheme {
        dir: PathBuf,
    },
    ExportPlaylistFile {
        /// Playlist to load completely first; `tracks` is only what is on screen.
        load_from: Option<String>,
        name: String,
        format: String,
        tracks: Vec<TrackRef>,
    },
}

pub enum UiResponse {
    StateChanged(Box<AppState>),
    Event(Box<AppEvent>),
    AuthUrlOpened,
    SetupFinished {
        offline: bool,
        result: Result<(), String>,
    },
    HomeLoaded {
        top_range: TimeRange,
        dash: HomeDashboard,
    },
    TopTracksLoaded {
        range: TimeRange,
        tracks: Vec<TrackRef>,
    },
    HomeMixLoaded(Option<HomeDiscoveryMix>),
    MadeForYouLoaded(Vec<PersonalMix>),
    GenreMixLoaded {
        slug: String,
        mix: PersonalMix,
    },
    PlaylistFoldersLoaded(Vec<PlaylistFolder>),
    PlaylistFoldersExported(String),
    DiscoverLoaded(DiscoverFeed),
    RadioMixLoaded {
        generation: u64,
        mix: RadioMixResult,
    },
    ListenBrainzPlaylistLoaded {
        identifier: String,
        resolved: ResolvedLbPlaylist,
    },
    BlocklistLoaded(Vec<BlocklistEntry>),
    SearchLoaded {
        query: String,
        bundle: SearchBundle,
    },
    SearchMoreLoaded {
        query: String,
        kind: SearchType,
        bundle: SearchBundle,
    },
    LibraryLoaded(LibraryOverview),
    PlaylistLoaded {
        detail_gen: u64,
        playlist: Box<Playlist>,
        following: bool,
    },
    PlaylistMoreLoaded {
        id: String,
        page: Paging<PlaylistTrackItem>,
    },
    SavedTracksMoreLoaded {
        offset: u32,
        page: PagedList<TrackRef>,
    },
    SavedAlbumsMoreLoaded(PagedList<AlbumSummary>),
    PlaylistsMoreLoaded(PagedList<PlaylistSummary>),
    FollowedArtistsMoreLoaded {
        items: Vec<ArtistSummary>,
        next_after: Option<String>,
    },
    AlbumLoaded {
        detail_gen: u64,
        album: Box<Album>,
        saved: bool,
    },
    ArtistLoaded {
        detail_gen: u64,
        detail: Box<ArtistDetail>,
    },
    QueueLoaded(Box<ConnectQueue>),
    HistoryLoaded(Vec<HistoryEntry>),
    DevicesLoaded(Vec<ConnectDevice>),
    SavedTrackIdsChecked {
        ids: Vec<String>,
        saved: Vec<bool>,
    },
    PlaylistEditFinished {
        playlist_id: String,
        result: Result<String, String>,
    },
    PlaylistMutated {
        playlist_id: String,
        msg: String,
    },
    PlaylistsRefreshed(Vec<PlaylistSummary>),
    PlaylistFollowToggled {
        id: String,
        following: bool,
    },
    TrackSaveToggled {
        id: String,
        saved: bool,
    },
    AlbumSaveToggled {
        id: String,
        saved: bool,
    },
    ArtistFollowToggled {
        id: String,
        following: bool,
    },
    LyricsLoaded {
        track_key: String,
        result: Result<Option<Lyrics>, String>,
    },
    LocalFilesLoaded(Vec<TrackRef>),
    LastFmAuthStarted,
    LastFmAuthCancelled,
    LastFmAuthCompleted,
    UpdateStateChanged(UpdateState),
    HistoryImported,
    ListeningStatsLoaded {
        range: StatsRange,
        stats: Box<ListeningStats>,
    },
    SmartPlaylistsLoaded(Vec<SmartPlaylistSpec>),
    SmartPlaylistEvaluated {
        id: String,
        tracks: Vec<TrackRef>,
    },
    LocalAudioDevicesLoaded(Vec<String>),
    StorageUsageLoaded(StorageUsageSummary),
    CoverCacheCleared,
    Toast(String),
    Error(String),
}
