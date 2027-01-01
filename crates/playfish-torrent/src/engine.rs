// crates/playfish-torrent/src/engine.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Torrent engine: librqbit session, metadata, magnet resolution and seeding limits.

//! The torrent engine: librqbit's session plus our metadata, magnet resolution and seeding limits.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, Mutex, MutexGuard, RwLock},
    time::Duration,
};

use anyhow::{Context, anyhow};
use base64::Engine as _;
use bytes::Bytes;
use librqbit::{
    AddTorrent as RqAdd, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListenerMode, ListenerOptions, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig, TorrentStatsState,
    api::TorrentIdOrHash,
    dht::{DhtPersistenceConfig, Id20},
    limits::LimitsConfig,
};
use librqbit_core::magnet::Magnet;
use tokio::task::AbortHandle;
use torrent_api::{AddTorrent, DaemonSettings, SessionStats, TorrentFile, TorrentInfo, TorrentSource, TorrentState};
use tracing::{debug, info, warn};

use crate::{
    error::AppError,
    fetch::{self, Fetched},
    logic::{self, EngineKind},
    store::{self, MetaStore, TorrentMeta},
};

type Handle = Arc<ManagedTorrent>;

/// How long POST /torrents waits for a magnet's metadata before answering with state `metadata`.
const MAGNET_ADD_WAIT: Duration = Duration::from_secs(10);

pub struct Paths {
    pub state_dir: PathBuf,
}

impl Paths {
    fn settings(&self) -> PathBuf {
        self.state_dir.join("settings.json")
    }
    fn meta(&self) -> PathBuf {
        self.state_dir.join("torrents.json")
    }
    fn session(&self) -> PathBuf {
        self.state_dir.join("session")
    }
    fn dht(&self) -> PathBuf {
        self.state_dir.join("dht.json")
    }
}

/// A magnet whose metadata we are still fetching (not yet in librqbit's session).
struct Pending {
    name: Option<String>,
    error: Option<String>,
    task: Option<AbortHandle>,
    generation: u64,
}

struct Inner {
    meta: MetaStore,
    pending: HashMap<String, Pending>,
    next_generation: u64,
}

pub struct Engine {
    session: Arc<Session>,
    inner: Mutex<Inner>,
    settings: RwLock<DaemonSettings>,
    paths: Paths,
    http: reqwest::Client,
    /// Serialises adds so two requests for the same hash cannot race.
    add_lock: tokio::sync::Mutex<()>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn nz(v: Option<u64>) -> Option<NonZeroU32> {
    v.and_then(|v| NonZeroU32::new(v.min(u32::MAX as u64) as u32))
}

fn limits(s: &DaemonSettings) -> LimitsConfig {
    LimitsConfig { download_bps: nz(s.download_rate_limit), upload_bps: nz(s.upload_rate_limit) }
}

/// Settings from the state dir, or the env-provided defaults on first start.
pub fn initial_settings(paths: &Paths, defaults: DaemonSettings) -> anyhow::Result<DaemonSettings> {
    match store::load_settings(&paths.settings())? {
        Some(s) => Ok(s),
        None => {
            store::save_settings(&paths.settings(), &defaults)?;
            Ok(defaults)
        }
    }
}

async fn build_session(paths: &Paths, s: &DaemonSettings, ipv4_only: bool) -> anyhow::Result<Arc<Session>> {
    let ip: IpAddr = if ipv4_only { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
    let opts = SessionOptions {
        dht: Some(DhtSessionConfig {
            bootstrap_addrs: None,
            port: Some(s.listen_port),
            persistence: Some(DhtPersistenceConfig { config_filename: Some(paths.dht()), ..Default::default() }),
        }),
        fastresume: true,
        persistence: Some(SessionPersistenceConfig::Json { folder: Some(paths.session()) }),
        listen: Some(ListenerOptions { mode: ListenerMode::TcpOnly, listen_addr: (ip, s.listen_port).into(), ipv4_only, ..Default::default() }),
        ratelimits: limits(s),
        ipv4_only,
        ..Default::default()
    };
    Session::new_with_opts(PathBuf::from(&s.download_dir), opts).await
}

impl Engine {
    pub async fn start(paths: Paths, settings: DaemonSettings) -> anyhow::Result<Arc<Self>> {
        std::fs::create_dir_all(&settings.download_dir).with_context(|| format!("creating download dir {}", settings.download_dir))?;
        std::fs::create_dir_all(paths.session())?;

        // Dual-stack first; fall back to IPv4 only (Docker networks often have IPv6 disabled).
        let session = match build_session(&paths, &settings, false).await {
            Ok(s) => s,
            Err(e) => {
                warn!(error = %format!("{e:#}"), "dual-stack session failed, retrying IPv4 only");
                build_session(&paths, &settings, true).await.context("starting librqbit session")?
            }
        };
        info!(listen = ?session.listen_addr(), "librqbit session started");

        let meta = MetaStore::load(paths.meta())?;
        let engine = Arc::new(Self {
            session,
            inner: Mutex::new(Inner { meta, pending: HashMap::new(), next_generation: 1 }),
            settings: RwLock::new(settings),
            paths,
            http: fetch::client(),
            add_lock: tokio::sync::Mutex::new(()),
        });
        engine.reconcile_on_startup();
        Ok(engine)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn handles(&self) -> Vec<Handle> {
        self.session.with_torrents(|it| it.map(|(_, h)| h.clone()).collect())
    }

    fn handle(&self, hash: &str) -> Option<Handle> {
        let id = Id20::from_str(hash).ok()?;
        self.session.get(TorrentIdOrHash::Hash(id))
    }

    /// Session has restored its persisted torrents by now; line our metadata up with it.
    fn reconcile_on_startup(self: &Arc<Self>) {
        let handles = self.handles();
        let in_session: HashMap<String, Handle> = handles.iter().map(|h| (h.info_hash().as_string(), h.clone())).collect();
        let mut to_resolve = Vec::new();
        {
            let mut g = self.lock();
            for hash in g.meta.hashes() {
                // Uploads from the previous run are final now.
                g.meta.update(&hash, |m| m.uploaded.fold());
                if in_session.contains_key(&hash) {
                    continue;
                }
                let m = g.meta.get(&hash).cloned().expect("listed");
                match m.pending_magnet {
                    Some(uri) => {
                        let generation = g.next_generation;
                        g.next_generation += 1;
                        g.pending.insert(hash.clone(), Pending { name: m.name.clone(), error: None, task: None, generation });
                        if !m.user_paused {
                            to_resolve.push((hash, uri, generation));
                        }
                    }
                    None => {
                        debug!(%hash, "dropping metadata for torrent no longer in the session");
                        g.meta.remove(&hash);
                    }
                }
            }
            for (hash, h) in &in_session {
                if !g.meta.contains(hash) {
                    let (save_path, _) = save_path_from_output(h);
                    g.meta.insert(hash.clone(), TorrentMeta::new(None, save_path, now()));
                }
            }
            if let Err(e) = g.meta.flush() {
                warn!("saving torrent metadata: {e:#}");
            }
        }
        for (hash, uri, generation) in to_resolve {
            info!(%hash, "resuming metadata fetch for magnet");
            self.spawn_resolver(hash, uri, generation);
        }
    }

    // ------------------------------------------------------------ read side

    pub fn list(&self, category: Option<&str>) -> Vec<TorrentInfo> {
        let handles = self.handles();
        let t = now();
        let mut g = self.lock();
        let mut out: Vec<TorrentInfo> = handles.iter().map(|h| self.info_for_handle(h, &mut g, t)).collect();
        let pending: Vec<String> = g.pending.keys().cloned().collect();
        for hash in pending {
            if out.iter().any(|i| i.info_hash == hash) {
                continue;
            }
            if let Some(i) = pending_info(&g, &hash) {
                out.push(i);
            }
        }
        if let Err(e) = g.meta.flush() {
            warn!("saving torrent metadata: {e:#}");
        }
        drop(g);
        if let Some(c) = category {
            out.retain(|i| i.category.as_deref() == Some(c));
        }
        out.sort_by(|a, b| a.added_at.cmp(&b.added_at).then_with(|| a.info_hash.cmp(&b.info_hash)));
        out
    }

    pub fn get(&self, hash: &str) -> Option<TorrentInfo> {
        let handle = self.handle(hash);
        let mut g = self.lock();
        let info = match handle {
            Some(h) => Some(self.info_for_handle(&h, &mut g, now())),
            None => pending_info(&g, hash),
        };
        if let Err(e) = g.meta.flush() {
            warn!("saving torrent metadata: {e:#}");
        }
        info
    }

    fn info_for_handle(&self, h: &Handle, g: &mut Inner, t: i64) -> TorrentInfo {
        let hash = h.info_hash().as_string();
        let stats = h.stats();
        let files_meta = h
            .with_metadata(|m| {
                let multi = m.info.info().files.is_some();
                let files: Vec<(Vec<String>, u64, bool)> = m
                    .file_infos
                    .iter()
                    .map(|f| {
                        let parts = f.relative_filename.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                        (parts, f.len, f.attrs.padding)
                    })
                    .collect();
                (multi, files)
            })
            .ok();
        let multi = files_meta.as_ref().is_some_and(|(m, _)| *m);
        let name = h.name().unwrap_or_else(|| hash.clone());

        if !g.meta.contains(&hash) {
            let (save_path, _) = save_path_from_output(h);
            g.meta.insert(hash.clone(), TorrentMeta::new(None, save_path, t));
        }
        let live_uploaded = stats.live.as_ref().map(|_| stats.uploaded_bytes);
        let finished = stats.finished;
        let meta = g
            .meta
            .update(&hash, |m| {
                m.uploaded.observe(live_uploaded);
                if finished && m.completed_at.is_none() {
                    m.completed_at = Some(t);
                }
                if m.name.as_deref() != Some(name.as_str()) {
                    m.name = Some(name.clone());
                }
                m.clone()
            })
            .expect("inserted above");

        let kind = match stats.state {
            TorrentStatsState::Initializing { .. } => EngineKind::Initializing,
            TorrentStatsState::Live => EngineKind::Live,
            TorrentStatsState::Paused => EngineKind::Paused,
            TorrentStatsState::Error => EngineKind::Error,
        };
        let state = logic::map_state(kind, finished, meta.seeding_goal_reached);

        let total = stats.total_bytes;
        let have = stats.progress_bytes;
        let uploaded = meta.uploaded.total();
        let (down_rate, up_rate, peers, seeds) = match &stats.live {
            Some(l) => (l.download_speed.as_bytes(), l.upload_speed.as_bytes(), l.snapshot.peer_stats.live, l.snapshot.peer_stats.live_seeders),
            None => (0, 0, 0, 0),
        };

        let files = files_meta
            .map(|(_, files)| {
                files
                    .into_iter()
                    .enumerate()
                    .filter(|(_, (_, _, padding))| !padding)
                    .map(|(i, (parts, size, _))| {
                        let rel = logic::slash_path(parts.iter().map(String::as_str));
                        let path = if multi { format!("{name}/{rel}") } else { rel };
                        let downloaded = stats.file_progress.get(i).copied().unwrap_or(0).min(size);
                        TorrentFile { path, size, downloaded }
                    })
                    .collect()
            })
            .unwrap_or_default();

        TorrentInfo {
            info_hash: hash,
            content_path: join(&meta.save_path, &name),
            name,
            state,
            category: meta.category.clone(),
            save_path: meta.save_path.clone(),
            total_size: total,
            downloaded: have,
            uploaded,
            progress: logic::progress(have, total, finished),
            download_rate: if finished { 0 } else { down_rate },
            upload_rate: up_rate,
            peers,
            seeds,
            ratio: logic::ratio(uploaded, total),
            eta: if state == TorrentState::Downloading { logic::eta(have, total, down_rate, finished) } else { None },
            added_at: meta.added_at,
            completed_at: meta.completed_at,
            error: stats.error.clone(),
            files,
        }
    }

    pub fn stats(&self) -> SessionStats {
        let all = self.list(None);
        let mut s = SessionStats { torrents: all.len() as u32, ..Default::default() };
        for t in &all {
            match t.state {
                TorrentState::Downloading | TorrentState::Metadata | TorrentState::Checking => s.downloading += 1,
                TorrentState::Seeding => s.seeding += 1,
                _ => {}
            }
            s.download_rate += t.download_rate;
            s.upload_rate += t.upload_rate;
            s.downloaded_total += t.downloaded;
            s.uploaded_total += t.uploaded;
        }
        s
    }

    // ------------------------------------------------------------ add

    pub async fn add(self: &Arc<Self>, req: AddTorrent) -> Result<TorrentInfo, AppError> {
        let category = req.category.as_deref().map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
        if let Some(c) = &category
            && !logic::valid_category(c)
        {
            return Err(AppError::bad_request(format!("invalid category {c:?}")));
        }
        let save_path = match req.save_path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) if Path::new(p).is_absolute() => p.trim_end_matches('/').to_string(),
            Some(p) if p == "/" => p.to_string(),
            Some(p) => return Err(AppError::bad_request(format!("save_path must be absolute: {p:?}"))),
            None => {
                let base = self.settings().download_dir;
                match &category {
                    Some(c) => join(&base, c),
                    None => base,
                }
            }
        };
        let save_path = if save_path.is_empty() { "/".to_string() } else { save_path };

        let source = match req.source {
            TorrentSource::Magnet { uri } => Source::Magnet(uri),
            TorrentSource::File { base64 } => {
                let bytes =
                    base64::engine::general_purpose::STANDARD.decode(base64.trim()).map_err(|e| AppError::bad_request(format!("invalid base64: {e}")))?;
                if bytes.len() > fetch::MAX_TORRENT_BYTES {
                    return Err(AppError::bad_request("torrent file too large"));
                }
                Source::Bytes(bytes)
            }
            TorrentSource::Url { url } => match fetch::fetch(&self.http, &url).await {
                Ok(Fetched::Magnet(m)) => Source::Magnet(m),
                Ok(Fetched::Torrent(b)) => Source::Bytes(b),
                Err(e) => return Err(AppError::bad_request(format!("fetching torrent URL failed: {e:#}"))),
            },
        };

        match source {
            Source::Magnet(uri) => self.add_magnet(uri, category, save_path, req.paused).await,
            Source::Bytes(b) => self.add_bytes(b, category, save_path, req.paused).await,
        }
    }

    fn exists(&self, hash: &str) -> bool {
        self.handle(hash).is_some() || self.lock().pending.contains_key(hash)
    }

    async fn add_bytes(self: &Arc<Self>, bytes: Vec<u8>, category: Option<String>, save_path: String, paused: bool) -> Result<TorrentInfo, AppError> {
        let _guard = self.add_lock.lock().await;
        // list_only parses and validates without starting anything (no network for .torrent bytes).
        let lo = match self.session.add_torrent(RqAdd::from_bytes(bytes), Some(AddTorrentOptions { list_only: true, ..Default::default() })).await {
            Ok(AddTorrentResponse::ListOnly(lo)) => lo,
            Ok(_) => return Err(AppError::internal("unexpected librqbit response to list_only")),
            Err(e) => return Err(AppError::bad_request(format!("invalid torrent: {e:#}"))),
        };
        let hash = lo.info_hash.as_string();
        if self.exists(&hash) {
            info!(%hash, "torrent already present");
            return self.get(&hash).ok_or_else(|| AppError::not_found(&hash));
        }
        let multi = lo.info.info().files.is_some();
        let name = lo.info.name().map(|n| n.into_owned());

        let mut meta = TorrentMeta::new(category, save_path.clone(), now());
        meta.user_paused = paused;
        meta.name = name.clone();
        {
            let mut g = self.lock();
            g.meta.insert(hash.clone(), meta);
            let _ = g.meta.flush();
        }
        match self.add_with_metadata(lo.torrent_bytes, &hash, multi, name, &save_path, paused, Vec::new()).await {
            Ok(_) => {
                info!(%hash, %save_path, "torrent added");
                self.get(&hash).ok_or_else(|| AppError::not_found(&hash))
            }
            Err(e) => {
                let mut g = self.lock();
                g.meta.remove(&hash);
                let _ = g.meta.flush();
                Err(AppError::internal(format!("adding torrent: {e:#}")))
            }
        }
    }

    /// Add a torrent whose metadata we have, choosing the output folder so that
    /// content ends up at `save_path/<name>` for single- and multi-file torrents alike.
    #[allow(clippy::too_many_arguments)]
    async fn add_with_metadata(
        &self,
        torrent_bytes: Bytes,
        hash: &str,
        multi: bool,
        name: Option<String>,
        save_path: &str,
        paused: bool,
        initial_peers: Vec<std::net::SocketAddr>,
    ) -> anyhow::Result<Handle> {
        let output = if multi {
            let folder = name.filter(|n| logic::is_single_component(n)).unwrap_or_else(|| hash.to_string());
            join(save_path, &folder)
        } else {
            save_path.to_string()
        };
        tokio::fs::create_dir_all(save_path).await.with_context(|| format!("creating {save_path}"))?;
        let opts = AddTorrentOptions {
            paused,
            overwrite: true,
            output_folder: Some(output),
            initial_peers: (!initial_peers.is_empty()).then_some(initial_peers),
            ..Default::default()
        };
        match self.session.add_torrent(RqAdd::from_bytes(torrent_bytes), Some(opts)).await? {
            AddTorrentResponse::Added(_, h) | AddTorrentResponse::AlreadyManaged(_, h) => Ok(h),
            AddTorrentResponse::ListOnly(_) => Err(anyhow!("unexpected list_only response")),
        }
    }

    async fn add_magnet(self: &Arc<Self>, uri: String, category: Option<String>, save_path: String, paused: bool) -> Result<TorrentInfo, AppError> {
        let magnet = Magnet::parse(&uri).map_err(|e| AppError::bad_request(format!("invalid magnet: {e:#}")))?;
        let id = magnet.as_id20().ok_or_else(|| AppError::bad_request("magnet has no BitTorrent v1 (btih) info hash"))?;
        let hash = id.as_string();
        {
            let _guard = self.add_lock.lock().await;
            if self.exists(&hash) {
                info!(%hash, "torrent already present");
                return self.get(&hash).ok_or_else(|| AppError::not_found(&hash));
            }
            let mut meta = TorrentMeta::new(category, save_path, now());
            meta.user_paused = paused;
            meta.name = magnet.name.clone();
            meta.pending_magnet = Some(uri.clone());
            let generation = {
                let mut g = self.lock();
                g.meta.insert(hash.clone(), meta);
                let _ = g.meta.flush();
                let generation = g.next_generation;
                g.next_generation += 1;
                g.pending.insert(hash.clone(), Pending { name: magnet.name.clone(), error: None, task: None, generation });
                generation
            };
            info!(%hash, name = ?magnet.name, "magnet added, fetching metadata");
            if !paused {
                self.spawn_resolver(hash.clone(), uri, generation);
            }
        }
        if !paused {
            // Give fast swarms a chance so the caller gets a full answer; otherwise return `metadata`.
            let deadline = tokio::time::Instant::now() + MAGNET_ADD_WAIT;
            while tokio::time::Instant::now() < deadline {
                let done = {
                    let g = self.lock();
                    g.pending.get(&hash).is_none_or(|p| p.error.is_some())
                };
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        self.get(&hash).ok_or_else(|| AppError::not_found(&hash))
    }

    fn spawn_resolver(self: &Arc<Self>, hash: String, uri: String, generation: u64) {
        let this = self.clone();
        let h = hash.clone();
        // Hold the lock while spawning so the task cannot report back before its handle is stored.
        let mut g = self.lock();
        let task = tokio::spawn(async move { this.resolve(h, uri, generation).await });
        if let Some(p) = g.pending.get_mut(&hash) {
            p.task = Some(task.abort_handle());
            p.error = None;
        }
    }

    fn still_pending(&self, hash: &str, generation: u64) -> bool {
        self.lock().pending.get(hash).is_some_and(|p| p.generation == generation)
    }

    async fn resolve(self: Arc<Self>, hash: String, uri: String, generation: u64) {
        let res = self.session.add_torrent(RqAdd::from_url(uri), Some(AddTorrentOptions { list_only: true, ..Default::default() })).await;
        let outcome: anyhow::Result<()> = async {
            match res? {
                AddTorrentResponse::ListOnly(lo) => {
                    let _guard = self.add_lock.lock().await;
                    if !self.still_pending(&hash, generation) {
                        debug!(%hash, "magnet was removed or paused while resolving; discarding metadata");
                        return Ok(());
                    }
                    let (save_path, paused) = {
                        let g = self.lock();
                        let m = g.meta.get(&hash).context("metadata entry vanished")?;
                        (m.save_path.clone(), m.user_paused)
                    };
                    let multi = lo.info.info().files.is_some();
                    let name = lo.info.name().map(|n| n.into_owned());
                    self.add_with_metadata(lo.torrent_bytes, &hash, multi, name.clone(), &save_path, paused, lo.seen_peers).await?;
                    let mut g = self.lock();
                    g.pending.remove(&hash);
                    g.meta.update(&hash, |m| {
                        m.pending_magnet = None;
                        if name.is_some() {
                            m.name = name.clone();
                        }
                    });
                    let _ = g.meta.flush();
                    info!(%hash, name = ?name, "magnet metadata received, torrent started");
                    Ok(())
                }
                AddTorrentResponse::Added(..) | AddTorrentResponse::AlreadyManaged(..) => {
                    let mut g = self.lock();
                    g.pending.remove(&hash);
                    g.meta.update(&hash, |m| m.pending_magnet = None);
                    let _ = g.meta.flush();
                    Ok(())
                }
            }
        }
        .await;
        if let Err(e) = outcome {
            warn!(%hash, "magnet resolution failed: {e:#}");
            let mut g = self.lock();
            if let Some(p) = g.pending.get_mut(&hash)
                && p.generation == generation
            {
                p.error = Some(format!("{e:#}"));
                p.task = None;
            }
        }
    }

    // ------------------------------------------------------------ actions

    pub async fn pause(&self, hash: &str) -> Result<(), AppError> {
        if let Some(h) = self.handle(hash) {
            {
                let mut g = self.lock();
                let live = h.live().map(|l| l.get_uploaded_bytes());
                g.meta.update(hash, |m| {
                    m.user_paused = true;
                    m.uploaded.observe(live);
                });
                let _ = g.meta.flush();
            }
            if h.is_paused() || matches!(h.stats().state, TorrentStatsState::Paused) {
                return Ok(());
            }
            self.session.pause(&h).await.map_err(|e| AppError::conflict(format!("{e:#}")))?;
            let mut g = self.lock();
            g.meta.update(hash, |m| m.uploaded.fold());
            let _ = g.meta.flush();
            info!(%hash, "paused");
            return Ok(());
        }
        let mut g = self.lock();
        let Some(p) = g.pending.get_mut(hash) else { return Err(AppError::not_found(hash)) };
        if let Some(t) = p.task.take() {
            t.abort();
        }
        // Bump the generation so a resolver that already finished its fetch discards the result.
        let generation = g.next_generation;
        g.next_generation += 1;
        if let Some(p) = g.pending.get_mut(hash) {
            p.generation = generation;
        }
        g.meta.update(hash, |m| m.user_paused = true);
        let _ = g.meta.flush();
        info!(%hash, "paused (metadata fetch stopped)");
        Ok(())
    }

    pub async fn resume(self: &Arc<Self>, hash: &str) -> Result<(), AppError> {
        if let Some(h) = self.handle(hash) {
            {
                let mut g = self.lock();
                g.meta.update(hash, |m| {
                    m.user_paused = false;
                    m.seeding_goal_reached = false;
                });
                let _ = g.meta.flush();
            }
            if h.live().is_some() {
                return Ok(());
            }
            if matches!(h.stats().state, TorrentStatsState::Initializing { paused: false }) {
                return Ok(());
            }
            self.session.unpause(&h).await.map_err(|e| AppError::conflict(format!("{e:#}")))?;
            info!(%hash, "resumed");
            return Ok(());
        }
        let (uri, generation) = {
            let mut g = self.lock();
            let Some(p) = g.pending.get(hash) else { return Err(AppError::not_found(hash)) };
            if p.task.is_some() {
                return Ok(());
            }
            let generation = g.next_generation;
            g.next_generation += 1;
            g.pending.get_mut(hash).expect("checked").generation = generation;
            g.meta.update(hash, |m| m.user_paused = false);
            let _ = g.meta.flush();
            let uri = g.meta.get(hash).and_then(|m| m.pending_magnet.clone());
            (uri, generation)
        };
        let uri = uri.ok_or_else(|| AppError::internal("pending magnet has no URI"))?;
        self.spawn_resolver(hash.to_string(), uri, generation);
        info!(%hash, "resumed metadata fetch");
        Ok(())
    }

    pub async fn delete(&self, hash: &str, delete_files: bool) -> Result<(), AppError> {
        let _guard = self.add_lock.lock().await;
        if let Some(h) = self.handle(hash) {
            self.session.delete(TorrentIdOrHash::Hash(h.info_hash()), delete_files).await.map_err(|e| AppError::internal(format!("{e:#}")))?;
        } else {
            let mut g = self.lock();
            let Some(p) = g.pending.remove(hash) else { return Err(AppError::not_found(hash)) };
            if let Some(t) = p.task {
                t.abort();
            }
        }
        let mut g = self.lock();
        g.meta.remove(hash);
        let _ = g.meta.flush();
        info!(%hash, delete_files, "deleted");
        Ok(())
    }

    // ------------------------------------------------------------ settings

    pub fn settings(&self) -> DaemonSettings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn update_settings(&self, new: DaemonSettings) -> Result<DaemonSettings, AppError> {
        if !Path::new(&new.download_dir).is_absolute() {
            return Err(AppError::bad_request("download_dir must be an absolute path"));
        }
        if let Some(r) = new.ratio_limit
            && !(r.is_finite() && r >= 0.0)
        {
            return Err(AppError::bad_request("ratio_limit must be a non-negative number"));
        }
        if new.listen_port == 0 {
            return Err(AppError::bad_request("listen_port must be 1-65535"));
        }
        std::fs::create_dir_all(&new.download_dir).map_err(|e| AppError::bad_request(format!("cannot create download_dir: {e}")))?;
        let old = self.settings();
        let l = limits(&new);
        self.session.ratelimits.set_download_bps(l.download_bps);
        self.session.ratelimits.set_upload_bps(l.upload_bps);
        if old.listen_port != new.listen_port {
            warn!(old = old.listen_port, new = new.listen_port, "listen_port changed; takes effect after a restart");
        }
        store::save_settings(&self.paths.settings(), &new).map_err(|e| AppError::internal(format!("{e:#}")))?;
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = new.clone();
        info!(?new, "settings updated");
        Ok(new)
    }

    // ------------------------------------------------------------ background

    /// Record completions and stop torrents that reached their seeding goal.
    pub async fn enforce_seeding_limits(&self) {
        let s = self.settings();
        let t = now();
        let mut to_stop = Vec::new();
        {
            let handles = self.handles();
            let mut g = self.lock();
            for h in &handles {
                let info = self.info_for_handle(h, &mut g, t);
                if info.state == TorrentState::Seeding
                    && logic::seeding_goal_reached(info.ratio, info.completed_at, t, s.ratio_limit, s.seed_time_limit_minutes)
                {
                    to_stop.push((h.clone(), info.info_hash, info.ratio));
                }
            }
            if let Err(e) = g.meta.flush() {
                warn!("saving torrent metadata: {e:#}");
            }
        }
        for (h, hash, ratio) in to_stop {
            let live = h.live().map(|l| l.get_uploaded_bytes());
            match self.session.pause(&h).await {
                Ok(()) => {
                    let mut g = self.lock();
                    g.meta.update(&hash, |m| {
                        m.uploaded.observe(live);
                        m.uploaded.fold();
                        m.seeding_goal_reached = true;
                        m.user_paused = false;
                    });
                    let _ = g.meta.flush();
                    info!(%hash, ratio, "seeding goal reached, torrent stopped");
                }
                Err(e) => warn!(%hash, "stopping seeded torrent failed: {e:#}"),
            }
        }
    }

    pub async fn shutdown(&self) {
        info!("shutting down torrent session");
        {
            let handles = self.handles();
            let mut g = self.lock();
            for h in &handles {
                let hash = h.info_hash().as_string();
                let live = h.live().map(|l| l.get_uploaded_bytes());
                g.meta.update(&hash, |m| {
                    m.uploaded.observe(live);
                });
            }
            for p in g.pending.values_mut() {
                if let Some(t) = p.task.take() {
                    t.abort();
                }
            }
            if let Err(e) = g.meta.flush() {
                warn!("saving torrent metadata: {e:#}");
            }
        }
        self.session.stop().await;
    }
}

enum Source {
    Magnet(String),
    Bytes(Vec<u8>),
}

fn join(base: &str, name: &str) -> String {
    Path::new(base).join(name).to_string_lossy().into_owned()
}

/// For torrents we have no metadata for: recover save_path from librqbit's output folder.
fn save_path_from_output(h: &Handle) -> (String, bool) {
    let out = h.output_folder();
    let multi = h.with_metadata(|m| m.info.info().files.is_some()).unwrap_or(false);
    let save = if multi { out.parent().unwrap_or(out) } else { out };
    (save.to_string_lossy().into_owned(), multi)
}

fn pending_info(g: &Inner, hash: &str) -> Option<TorrentInfo> {
    let p = g.pending.get(hash)?;
    let m = g.meta.get(hash)?;
    let name = m.name.clone().or_else(|| p.name.clone()).unwrap_or_else(|| hash.to_string());
    let kind = if p.error.is_some() {
        EngineKind::MetadataError
    } else if m.user_paused || p.task.is_none() {
        EngineKind::MetadataPaused
    } else {
        EngineKind::ResolvingMetadata
    };
    Some(TorrentInfo {
        info_hash: hash.to_string(),
        content_path: join(&m.save_path, &name),
        name,
        state: logic::map_state(kind, false, false),
        category: m.category.clone(),
        save_path: m.save_path.clone(),
        total_size: 0,
        downloaded: 0,
        uploaded: 0,
        progress: 0.0,
        download_rate: 0,
        upload_rate: 0,
        peers: 0,
        seeds: 0,
        ratio: 0.0,
        eta: None,
        added_at: m.added_at,
        completed_at: None,
        error: p.error.clone(),
        files: Vec::new(),
    })
}
