use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use super::ApiSource;
use super::client::{ApiClient, ApiError, NetActivity, TokenProvider};
use super::models::Playlist;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AccountId(String);

impl AccountId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PlaylistId(String);

impl PlaylistId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for PlaylistId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    Unavailable,
    Authorizing,
    Ready { account: AccountId },
}

impl SessionState {
    pub fn account(&self) -> Option<&AccountId> {
        match self {
            Self::Ready { account } => Some(account),
            Self::Unavailable | Self::Authorizing => None,
        }
    }
}

#[derive(Clone, Copy)]
struct ApiProfile {
    source: ApiSource,
    search_limit: u32,
    artist_albums_limit: u32,
}

impl ApiProfile {
    pub const SHARED: Self = Self {
        source: ApiSource::Shared,
        search_limit: 20,
        artist_albums_limit: 50,
    };
    pub const PERSONAL: Self = Self {
        source: ApiSource::Personal,
        search_limit: 10,
        artist_albums_limit: 10,
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaylistAccess {
    Owned,
    Collaborative,
    External,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    CanonicalAccount,
    Playback,
    UserData,
    PlaylistLibrary,
    PlaylistCreation,
    PlaylistSearch,
    CatalogSearch,
    Catalog,
    ArtistTopTracks,
    RelatedArtists,
    PlaylistMetadata(PlaylistAccess),
    PlaylistItems(PlaylistAccess),
    PlaylistMutation(PlaylistAccess),
    UnsupportedDevelopmentMode,
}

/// The streaming session reads popular tracks, related artists and every
/// playlist the shared app would have been asked for: other people's, which
/// no personal app may read, and the account's own when it has no personal
/// app. A personal app keeps its own playlists, which it reads quickly and
/// with every field; only a sorted table's bulk pages go to the session
/// first, in `backend::handle`.
fn session_serves(operation: Operation, personal_ready: bool) -> bool {
    if matches!(
        operation,
        Operation::ArtistTopTracks | Operation::RelatedArtists
    ) {
        return true;
    }
    matches!(
        operation,
        Operation::PlaylistMetadata(_) | Operation::PlaylistItems(_)
    ) && plan(operation, personal_ready) == ApiSource::Shared
}

/// A playlist with unknown access dispatches to the shared app, which can
/// serve anything; later requests move once a response reveals the owner.
fn plan(operation: Operation, personal_ready: bool) -> ApiSource {
    use Operation::*;
    match operation {
        CanonicalAccount
        | PlaylistLibrary
        | PlaylistSearch
        | ArtistTopTracks
        | RelatedArtists
        | UnsupportedDevelopmentMode => ApiSource::Shared,
        PlaylistMetadata(PlaylistAccess::External | PlaylistAccess::Unknown)
        | PlaylistItems(PlaylistAccess::External | PlaylistAccess::Unknown)
        | PlaylistMutation(PlaylistAccess::External | PlaylistAccess::Unknown) => ApiSource::Shared,
        PlaylistMetadata(_) | PlaylistItems(_) | PlaylistMutation(_) if personal_ready => {
            ApiSource::Personal
        }
        Playback | UserData | PlaylistCreation | Catalog | CatalogSearch if personal_ready => {
            ApiSource::Personal
        }
        Playback | UserData | PlaylistCreation | Catalog | CatalogSearch | PlaylistMetadata(_)
        | PlaylistItems(_) | PlaylistMutation(_) => ApiSource::Shared,
    }
}

fn classify_playlist(account: &AccountId, playlist: &Playlist) -> PlaylistAccess {
    if playlist.owner.id.as_deref() == Some(account.as_str()) {
        PlaylistAccess::Owned
    } else if playlist.collaborative {
        PlaylistAccess::Collaborative
    } else if playlist.owner.id.is_some() {
        PlaylistAccess::External
    } else {
        PlaylistAccess::Unknown
    }
}

struct Session {
    // The counter remembers a sign-out even if a new sign-in becomes ready
    // before a waiting request wakes up.
    state: tokio::sync::watch::Sender<(u64, SessionState)>,
    client: RwLock<Arc<ApiClient>>,
}

impl Session {
    fn new(http: crate::http::Http, activity: Arc<NetActivity>, profile: ApiProfile) -> Self {
        Self {
            state: tokio::sync::watch::channel((0, SessionState::Unavailable)).0,
            client: RwLock::new(Arc::new(ApiClient::new(
                http,
                activity,
                profile.search_limit,
                profile.artist_albums_limit,
                profile.source,
            ))),
        }
    }

    fn state(&self) -> SessionState {
        self.state.borrow().1.clone()
    }

    fn set_state(&self, state: SessionState) {
        self.state.send_modify(|current| current.1 = state);
    }

    fn client(&self) -> Arc<ApiClient> {
        Arc::clone(&self.client.read().unwrap_or_else(|lock| lock.into_inner()))
    }
}

pub struct ApiGateway {
    shared: Session,
    personal: Session,
    playlist_access: Mutex<HashMap<PlaylistId, PlaylistAccess>>,
    playlist_items_mutation: Arc<tokio::sync::Mutex<()>>,
}

impl ApiGateway {
    pub fn new(http: impl Into<crate::http::Http>, activity: Arc<NetActivity>) -> Self {
        let http = http.into();
        Self {
            shared: Session::new(http.clone(), activity.clone(), ApiProfile::SHARED),
            personal: Session::new(http, activity, ApiProfile::PERSONAL),
            playlist_access: Mutex::new(HashMap::new()),
            playlist_items_mutation: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub(crate) fn playlist_items_mutation_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.playlist_items_mutation)
    }

    fn session(&self, source: ApiSource) -> &Session {
        match source {
            ApiSource::Shared => &self.shared,
            ApiSource::Personal => &self.personal,
        }
    }

    pub fn state(&self, source: ApiSource) -> SessionState {
        self.session(source).state()
    }

    pub fn set_state(&self, source: ApiSource, state: SessionState) {
        self.session(source).set_state(state);
    }

    /// Marks a verified session ready, keeping the token provider that
    /// `begin_verification` installed.
    pub fn install(&self, source: ApiSource, account: AccountId) -> Result<(), ApiError> {
        let other = match source {
            ApiSource::Shared => ApiSource::Personal,
            ApiSource::Personal => ApiSource::Shared,
        };
        if self
            .state(other)
            .account()
            .is_some_and(|active| active != &account)
        {
            return Err(ApiError::Status {
                status: 403,
                message: "The Spotify grants belong to different accounts".into(),
            });
        }
        self.session(source)
            .set_state(SessionState::Ready { account });
        Ok(())
    }

    /// Withdraws the old account identity before installing a new grant.
    pub fn begin_verification(&self, source: ApiSource, provider: TokenProvider) {
        let session = self.session(source);
        // Withdraw the old verified identity before swapping providers. A
        // concurrent Home request must never see a new provider under the
        // previous account's Ready state.
        session.set_state(SessionState::Authorizing);
        let client = session.client().for_authorization(provider);
        *session
            .client
            .write()
            .unwrap_or_else(|lock| lock.into_inner()) = Arc::new(client);
    }

    pub fn verification_client(&self, source: ApiSource) -> Arc<ApiClient> {
        self.session(source).client()
    }

    /// Psst's Home section query also carries a Web API grant as `sp_t`.
    /// Prefer the personal grant without waiting for shared verification.
    pub(crate) async fn home_context_token(
        &self,
        playback_account: &str,
    ) -> Result<String, ApiError> {
        let source = [ApiSource::Personal, ApiSource::Shared]
            .into_iter()
            .find(|source| {
                self.state(*source)
                    .account()
                    .is_some_and(|account| account.as_str() == playback_account)
            })
            .ok_or(ApiError::NotSignedIn)?;
        let session = self.session(source);
        let client = session.client();
        let token = client.home_context_token().await?;
        // Token refresh may have waited while a different grant was installed.
        // Reject that answer before pairing it with the playback credential.
        if !self.home_context_client_matches(source, playback_account, &client) {
            return Err(ApiError::NotSignedIn);
        }
        Ok(token)
    }

    /// Rejects a grant replaced or reauthorized while its token was pending.
    fn home_context_client_matches(
        &self,
        source: ApiSource,
        playback_account: &str,
        client: &Arc<ApiClient>,
    ) -> bool {
        let session = self.session(source);
        Arc::ptr_eq(client, &session.client())
            && session
                .state()
                .account()
                .is_some_and(|account| account.as_str() == playback_account)
    }

    pub fn clear(&self, source: ApiSource) {
        let session = self.session(source);
        session.client().set_token_provider(None);
        session.state.send_modify(|current| {
            current.0 += 1;
            current.1 = SessionState::Unavailable;
        });
    }

    pub fn clear_all(&self) {
        self.clear(ApiSource::Shared);
        self.clear(ApiSource::Personal);
        self.playlist_access
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .clear();
    }

    pub fn account(&self) -> Option<AccountId> {
        self.state(ApiSource::Shared)
            .account()
            .cloned()
            .or_else(|| self.state(ApiSource::Personal).account().cloned())
    }

    pub fn personal_ready(&self) -> bool {
        matches!(self.state(ApiSource::Personal), SessionState::Ready { .. })
    }

    /// Whether the shared app can answer now, rather than after its sign-in
    /// verification or a rate limit.
    pub async fn shared_available(&self) -> bool {
        matches!(self.state(ApiSource::Shared), SessionState::Ready { .. })
            && !self.shared.client().cooling_down().await
    }

    /// Reuse configured HTTP transport only after verifying the account.
    /// Pathfinder itself receives the playback session's Login5 credentials.
    pub(crate) fn prerelease_http_client(&self) -> Option<Arc<ApiClient>> {
        [ApiSource::Personal, ApiSource::Shared]
            .into_iter()
            .find(|source| matches!(self.state(*source), SessionState::Ready { .. }))
            .map(|source| self.verification_client(source))
    }

    /// Whether a shared grant is signed in or being restored. Only listeners
    /// who signed in before Spotifast stopped offering shared access have one.
    pub fn has_shared(&self) -> bool {
        self.state(ApiSource::Shared) != SessionState::Unavailable
    }

    /// Where an operation goes: as planned, except that without a shared
    /// grant the personal app answers everything it is asked.
    fn route(&self, operation: Operation) -> ApiSource {
        let source = plan(operation, self.personal_ready());
        if source == ApiSource::Shared
            && !self.has_shared()
            && self.state(ApiSource::Personal) != SessionState::Unavailable
        {
            ApiSource::Personal
        } else {
            source
        }
    }

    pub async fn client_for(&self, operation: Operation) -> Result<Arc<ApiClient>, ApiError> {
        // The counters remember a sign-out even if a new sign-in becomes
        // ready before a waiting request wakes up.
        let shared_generation = self.shared.state.borrow().0;
        let personal_generation = self.personal.state.borrow().0;
        let mut source = self.route(operation);
        'route: loop {
            let session = self.session(source);
            let generation = match source {
                ApiSource::Shared => shared_generation,
                ApiSource::Personal => personal_generation,
            };
            let mut state = session.state.subscribe();
            loop {
                let (current, status) = state.borrow_and_update().clone();
                if current != generation || status == SessionState::Unavailable {
                    // Shared access went away, because there was no grant to
                    // restore or Spotify refused it, without a sign-out: the
                    // personal app takes over what was waiting for it.
                    if source == ApiSource::Shared
                        && self.personal.state.borrow().0 == personal_generation
                        && self.state(ApiSource::Personal) != SessionState::Unavailable
                    {
                        source = ApiSource::Personal;
                        continue 'route;
                    }
                    return Err(ApiError::NotSignedIn);
                }
                match status {
                    SessionState::Ready { .. } => break 'route,
                    // A personal grant can open the app before the shared grant
                    // finishes verification. Keep shared-only views loading.
                    SessionState::Authorizing | SessionState::Unavailable => {
                        state.changed().await.map_err(|_| ApiError::NotSignedIn)?;
                    }
                }
            }
        }
        log::debug!("Spotify route operation={operation:?} source={source}");
        Ok(self.session(source).client())
    }

    /// Whether the streaming session, when up, should answer an operation.
    pub fn session_serves(&self, operation: Operation) -> bool {
        session_serves(operation, self.personal_ready())
    }

    pub fn playlist_access(&self, id: &str) -> PlaylistAccess {
        self.playlist_access
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .get(id)
            .copied()
            .unwrap_or_default()
    }

    pub fn observe_playlist(&self, playlist: &Playlist) {
        let Some(account) = self.account() else {
            return;
        };
        let access = classify_playlist(&account, playlist);
        self.playlist_access
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .insert(PlaylistId::new(playlist.id.clone()), access);
    }

    pub fn observe_playlists<'a>(&self, playlists: impl IntoIterator<Item = &'a Playlist>) {
        for playlist in playlists {
            self.observe_playlist(playlist);
        }
    }

    pub fn invalidate_playlist_access(&self, id: &PlaylistId) {
        self.playlist_access
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .insert(id.clone(), PlaylistAccess::Unknown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;

    /// Rejects a token whose provider changed while resolution was pending.
    #[tokio::test]
    async fn home_context_grant_stays_bound_to_the_playback_account() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        gateway.begin_verification(ApiSource::Shared, provider("home-alice", ApiSource::Shared));
        gateway
            .install(ApiSource::Shared, AccountId::new("alice"))
            .unwrap();
        let old = gateway.verification_client(ApiSource::Shared);
        assert!(gateway.home_context_client_matches(ApiSource::Shared, "alice", &old));
        assert!(!gateway.home_context_client_matches(ApiSource::Shared, "bob", &old));
        assert!(matches!(
            gateway.home_context_token("bob").await,
            Err(ApiError::NotSignedIn)
        ));

        gateway.begin_verification(ApiSource::Shared, provider("home-bob", ApiSource::Shared));
        assert!(!gateway.home_context_client_matches(ApiSource::Shared, "alice", &old));
        gateway
            .install(ApiSource::Shared, AccountId::new("bob"))
            .unwrap();
        assert!(!gateway.home_context_client_matches(ApiSource::Shared, "alice", &old));
        let current = gateway.verification_client(ApiSource::Shared);
        assert!(!Arc::ptr_eq(&old, &current));
        assert!(gateway.home_context_client_matches(ApiSource::Shared, "bob", &current));
    }

    #[tokio::test]
    async fn shared_requests_wait_while_a_personal_session_is_already_ready() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        gateway.set_state(ApiSource::Shared, SessionState::Authorizing);
        gateway.begin_verification(
            ApiSource::Personal,
            provider("ready-personal", ApiSource::Personal),
        );
        gateway
            .install(ApiSource::Personal, AccountId::new("same"))
            .unwrap();
        let mut waiting = Box::pin(gateway.client_for(Operation::PlaylistLibrary));
        std::future::poll_fn(|cx| {
            assert!(waiting.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        gateway.begin_verification(
            ApiSource::Shared,
            provider("slow-shared", ApiSource::Shared),
        );
        gateway
            .install(ApiSource::Shared, AccountId::new("same"))
            .unwrap();
        let client = waiting.await.unwrap();
        assert!(Arc::ptr_eq(
            &client,
            &gateway.verification_client(ApiSource::Shared)
        ));
    }

    #[tokio::test]
    async fn sign_out_cancels_waiting_requests_even_if_sign_in_finishes_before_they_wake() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        gateway.begin_verification(ApiSource::Shared, provider("old-shared", ApiSource::Shared));
        let old_client = gateway.verification_client(ApiSource::Shared);
        let mut waiting = Box::pin(gateway.client_for(Operation::PlaylistLibrary));
        std::future::poll_fn(|cx| {
            assert!(waiting.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        gateway.clear_all();
        gateway.begin_verification(ApiSource::Shared, provider("new-shared", ApiSource::Shared));
        gateway
            .install(ApiSource::Shared, AccountId::new("new-account"))
            .unwrap();
        assert!(matches!(waiting.await, Err(ApiError::NotSignedIn)));
        assert!(matches!(old_client.me().await, Err(ApiError::NotSignedIn)));
        let new_client = gateway
            .client_for(Operation::PlaylistLibrary)
            .await
            .unwrap();
        assert!(!Arc::ptr_eq(&old_client, &new_client));
    }

    fn provider(name: &str, source: ApiSource) -> TokenProvider {
        let path = std::env::temp_dir().join(format!("spotifast-{name}-unused-token"));
        let store = crate::credentials::Store::in_memory(crate::paths::AppDirs {
            config: path.join("config"),
            state: path.join("state"),
            cache: path.join("cache"),
        });
        TokenProvider::Web(super::super::client::WebTokens::new(
            crate::http::plain_client(),
            crate::auth::StoredToken::default(),
            store.lease(if source == ApiSource::Shared {
                crate::credentials::Slot::Shared
            } else {
                crate::credentials::Slot::Personal
            }),
            source,
            std::sync::Arc::new(|_| {}),
        ))
    }

    #[test]
    fn the_session_reads_what_the_shared_app_would_have() {
        for (operation, personal) in [
            (Operation::PlaylistItems(PlaylistAccess::External), true),
            (Operation::PlaylistMetadata(PlaylistAccess::Unknown), false),
            (Operation::PlaylistMetadata(PlaylistAccess::Owned), false),
            (
                Operation::PlaylistItems(PlaylistAccess::Collaborative),
                false,
            ),
        ] {
            assert!(session_serves(operation, personal), "{operation:?}");
        }
        for (operation, personal) in [
            (Operation::PlaylistItems(PlaylistAccess::Owned), true),
            (
                Operation::PlaylistItems(PlaylistAccess::Collaborative),
                true,
            ),
            (Operation::PlaylistMutation(PlaylistAccess::External), true),
            (Operation::Catalog, false),
            (Operation::PlaylistLibrary, false),
        ] {
            assert!(!session_serves(operation, personal), "{operation:?}");
        }
    }

    /// The shared app can answer only once its sign-in is verified and
    /// while no rate limit holds it; until then the playlist library is
    /// read over the playback session instead (#698, #816).
    #[tokio::test]
    async fn the_shared_app_is_available_only_verified_and_not_cooling_down() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        assert!(!gateway.shared_available().await, "not signed in");
        gateway.begin_verification(
            ApiSource::Shared,
            provider("available-shared", ApiSource::Shared),
        );
        assert!(!gateway.shared_available().await, "still verifying");
        gateway
            .install(ApiSource::Shared, AccountId::new("same"))
            .unwrap();
        assert!(gateway.shared_available().await);
        gateway
            .shared
            .client()
            .extend_cooldown(std::time::Duration::from_secs(60))
            .await;
        assert!(!gateway.shared_available().await, "rate limited");
    }

    /// Popular tracks use local playback even when a personal Web API app is ready.
    #[test]
    fn artist_popular_tracks_can_use_the_playback_session_with_or_without_personal_access() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        assert!(gateway.session_serves(Operation::ArtistTopTracks));
        assert!(session_serves(Operation::ArtistTopTracks, true));
        assert_eq!(
            plan(Operation::ArtistTopTracks, true),
            ApiSource::Shared,
            "the unavailable-session fallback retains its coverage"
        );
    }

    #[test]
    fn related_artists_prefer_the_session_and_keep_the_shared_fallback() {
        for personal in [false, true] {
            assert!(session_serves(Operation::RelatedArtists, personal));
            assert_eq!(plan(Operation::RelatedArtists, personal), ApiSource::Shared);
        }
    }

    #[test]
    fn routing_matrix_selects_source() {
        let personal = true;
        for operation in [
            Operation::Playback,
            Operation::UserData,
            Operation::PlaylistCreation,
            Operation::Catalog,
            Operation::CatalogSearch,
            Operation::PlaylistMetadata(PlaylistAccess::Owned),
            Operation::PlaylistMetadata(PlaylistAccess::Collaborative),
            Operation::PlaylistItems(PlaylistAccess::Owned),
            Operation::PlaylistItems(PlaylistAccess::Collaborative),
        ] {
            assert_eq!(plan(operation, personal), ApiSource::Personal);
        }
        for operation in [
            Operation::CanonicalAccount,
            Operation::PlaylistLibrary,
            Operation::PlaylistSearch,
            Operation::UnsupportedDevelopmentMode,
            Operation::PlaylistMetadata(PlaylistAccess::External),
            Operation::PlaylistMetadata(PlaylistAccess::Unknown),
            Operation::PlaylistItems(PlaylistAccess::External),
            Operation::PlaylistItems(PlaylistAccess::Unknown),
            Operation::PlaylistMutation(PlaylistAccess::External),
            Operation::PlaylistMutation(PlaylistAccess::Unknown),
        ] {
            assert_eq!(plan(operation, personal), ApiSource::Shared);
        }
        for operation in [
            Operation::Playback,
            Operation::UserData,
            Operation::PlaylistLibrary,
            Operation::PlaylistCreation,
            Operation::PlaylistSearch,
            Operation::Catalog,
            Operation::CatalogSearch,
            Operation::PlaylistMetadata(PlaylistAccess::Unknown),
            Operation::PlaylistItems(PlaylistAccess::Unknown),
        ] {
            assert_eq!(plan(operation, false), ApiSource::Shared);
        }
    }

    /// A listener with only their own app, the only way to sign in now,
    /// gets every request answered by it, including those the plan gives
    /// to shared access. A shared grant still signed in keeps its share.
    #[tokio::test]
    async fn without_a_shared_grant_the_personal_app_answers_everything() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        gateway.begin_verification(
            ApiSource::Personal,
            provider("only-personal", ApiSource::Personal),
        );
        gateway
            .install(ApiSource::Personal, AccountId::new("same"))
            .unwrap();
        assert!(!gateway.has_shared());
        let personal = gateway.verification_client(ApiSource::Personal);
        for operation in [
            Operation::CanonicalAccount,
            Operation::PlaylistLibrary,
            Operation::PlaylistSearch,
            Operation::PlaylistItems(PlaylistAccess::External),
            Operation::UnsupportedDevelopmentMode,
            Operation::Catalog,
        ] {
            let client = gateway.client_for(operation).await.unwrap();
            assert!(Arc::ptr_eq(&client, &personal), "{operation:?}");
        }

        gateway.begin_verification(ApiSource::Shared, provider("legacy", ApiSource::Shared));
        gateway
            .install(ApiSource::Shared, AccountId::new("same"))
            .unwrap();
        assert!(gateway.has_shared());
        let shared = gateway.verification_client(ApiSource::Shared);
        let client = gateway
            .client_for(Operation::PlaylistLibrary)
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&client, &shared));
    }

    /// Restoring a sign-in marks shared access as authorizing before it is
    /// known whether there is a grant. A request waiting on it goes to the
    /// personal app when it turns out there is none, but a sign-out still
    /// ends it.
    #[tokio::test]
    async fn a_request_waiting_on_shared_access_that_never_comes_goes_to_the_personal_app() {
        let gateway = Arc::new(ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        ));
        gateway.set_state(ApiSource::Shared, SessionState::Authorizing);
        gateway.begin_verification(
            ApiSource::Personal,
            provider("restored-personal", ApiSource::Personal),
        );
        gateway
            .install(ApiSource::Personal, AccountId::new("same"))
            .unwrap();
        let waiting = tokio::spawn({
            let gateway = Arc::clone(&gateway);
            async move { gateway.client_for(Operation::PlaylistLibrary).await }
        });
        tokio::task::yield_now().await;
        gateway.clear(ApiSource::Shared);
        let client = waiting.await.unwrap().unwrap();
        assert!(Arc::ptr_eq(
            &client,
            &gateway.verification_client(ApiSource::Personal)
        ));

        gateway.set_state(ApiSource::Shared, SessionState::Authorizing);
        let waiting = tokio::spawn({
            let gateway = Arc::clone(&gateway);
            async move { gateway.client_for(Operation::PlaylistLibrary).await }
        });
        tokio::task::yield_now().await;
        gateway.clear_all();
        gateway.begin_verification(
            ApiSource::Personal,
            provider("next-account", ApiSource::Personal),
        );
        assert!(matches!(waiting.await.unwrap(), Err(ApiError::NotSignedIn)));
    }

    #[test]
    fn playlist_access_keeps_unknown_explicit() {
        let account = AccountId::new("me");
        let mut playlist = Playlist {
            id: "p".into(),
            ..Playlist::default()
        };
        assert_eq!(
            classify_playlist(&account, &playlist),
            PlaylistAccess::Unknown
        );
        playlist.owner.id = Some("other".into());
        assert_eq!(
            classify_playlist(&account, &playlist),
            PlaylistAccess::External
        );
        playlist.collaborative = true;
        assert_eq!(
            classify_playlist(&account, &playlist),
            PlaylistAccess::Collaborative
        );
        playlist.owner.id = Some("me".into());
        assert_eq!(
            classify_playlist(&account, &playlist),
            PlaylistAccess::Owned
        );
    }

    #[test]
    fn dual_sessions_require_the_same_account() {
        let gateway = ApiGateway::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
        );
        gateway.begin_verification(ApiSource::Shared, provider("shared", ApiSource::Shared));
        gateway
            .install(ApiSource::Shared, AccountId::new("same"))
            .unwrap();
        gateway.begin_verification(
            ApiSource::Personal,
            provider("personal", ApiSource::Personal),
        );
        gateway
            .install(ApiSource::Personal, AccountId::new("same"))
            .unwrap();
        assert!(gateway.personal_ready());
        gateway.clear(ApiSource::Personal);
        gateway.begin_verification(ApiSource::Personal, provider("other", ApiSource::Personal));
        assert!(
            gateway
                .install(ApiSource::Personal, AccountId::new("other"))
                .is_err()
        );
        assert!(matches!(
            gateway.state(ApiSource::Shared),
            SessionState::Ready { .. }
        ));

        gateway.begin_verification(
            ApiSource::Personal,
            provider("personal-again", ApiSource::Personal),
        );
        gateway
            .install(ApiSource::Personal, AccountId::new("same"))
            .unwrap();
        gateway.clear(ApiSource::Shared);
        gateway.begin_verification(
            ApiSource::Shared,
            provider("other-shared", ApiSource::Shared),
        );
        assert!(
            gateway
                .install(ApiSource::Shared, AccountId::new("other"))
                .is_err()
        );
        assert!(matches!(
            gateway.state(ApiSource::Personal),
            SessionState::Ready { .. }
        ));
    }
}
