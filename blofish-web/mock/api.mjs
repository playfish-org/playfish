// web/mock/api.mjs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// In-memory mock of the Blofish server API, for developing the UI without the server.

// In-memory mock of the blofish-server API (docs/API.md) for UI development.
// Used by `npm run dev:mock` (vite --mode mock), which mounts `handle` as middleware.
// Login: blofish / eyes (admin) or hera / peacock (user). Start with MOCK_SETUP=1 for the first-run flow.

const now = () => new Date().toISOString();
const ago = (mins) => new Date(Date.now() - mins * 60_000).toISOString();
const ahead = (mins) => new Date(Date.now() + mins * 60_000).toISOString();

// ---------- indexer catalog ----------
// Seven real entries from Prowlarr's definition server, trimmed to the CatalogEntry shape (docs/API.md).
// Only public sites are supported for now; the rest come later (they need a login).
const CATALOG_RAW = [
  {"id": "1337x", "name": "1337x", "description": "1337x is a Public torrent site that offers verified torrent downloads", "language": "en-US", "type": "public", "links": ["https://1337x.to/", "https://1337x.st/", "https://x1337x.ws/", "https://x1337x.eu/", "https://x1337x.cc/"], settings: [
    {"name": "uploader", "type": "text", "label": "Filter by Uploader", "default": null, "options": null},
    {"name": "info_uploader", "type": "info", "label": "About filtering by Uploader", "default": "You can filter by Uploader by entering a Case Sensitive username, or leave empty to get all results.<br>Note: this is the username of the Uploader and not the Groupname that often show up at the end of 1337x titles, eg -GalaxyRG.", "options": null},
    {"name": "info_flaresolverr", "type": "info_flaresolverr", "label": null, "default": null, "options": null},
    {"name": "primarydownloadlink", "type": "select", "label": "Primary Download link", "default": "magnet:", "options": [{"value": "//itorrents.", "label": "iTorrents"}, {"value": "magnet:", "label": "magnet"}]},
    {"name": "fallbackdownloadlink", "type": "select", "label": "Fallback Download link", "default": "//itorrents.", "options": [{"value": "//itorrents.", "label": "iTorrents"}, {"value": "magnet:", "label": "magnet"}]},
    {"name": "info_download", "type": "info", "label": "About the Download links", "default": "As the iTorrents .torrent download link on this site is known to fail from time to time, we suggest using the magnet link as a fallback. The BTCache and Torrage services are not supported because they require additional user interaction (a captcha for BTCache and a download button on Torrage.)", "options": null},
    {"name": "disablesort", "type": "checkbox", "label": "Disable sorting - 1337x prevents sorting searches during high server load, which breaks the indexer when performing a keyword search - disable if you get zero results", "default": "false", "options": null},
    {"name": "sort", "type": "select", "label": "Sort requested from site", "default": "time", "options": [{"value": "time", "label": "created"}, {"value": "seeders", "label": "seeders"}, {"value": "size", "label": "size"}]},
    {"name": "type", "type": "select", "label": "Order requested from site", "default": "desc", "options": [{"value": "desc", "label": "desc"}, {"value": "asc", "label": "asc"}]},
  ] },
  {"id": "eztv", "name": "EZTV", "description": "EZTV is a Public torrent site for TV shows", "language": "en-US", "type": "public", "links": ["https://eztvx.to/", "https://eztv.wf/", "https://eztv.tf/", "https://eztv.yt/", "https://eztv1.xyz/"], settings: [
    {"name": "info_flaresolverr", "type": "info_flaresolverr", "label": null, "default": null, "options": null},
  ] },
  {"id": "limetorrents", "name": "LimeTorrents", "description": "LimeTorrents is a Public general torrent index with mostly verified torrents", "language": "en-US", "type": "public", "links": ["https://www.limetorrents.fun/", "https://limetorrents.ninjaproxy1.com/", "https://limetorrents.proxyninja.org/", "https://limetorrents.torrentbay.st/", "https://limetorrents.torrentsbay.org/"], settings: [
    {"name": "primarydownloadlink", "type": "select", "label": "Primary Download link", "default": "magnet:", "options": [{"value": "//itorrents.", "label": "iTorrents"}, {"value": "magnet:", "label": "magnet"}]},
    {"name": "fallbackdownloadlink", "type": "select", "label": "Fallback Download link", "default": "//itorrents.", "options": [{"value": "//itorrents.", "label": "iTorrents"}, {"value": "magnet:", "label": "magnet"}]},
    {"name": "info_download", "type": "info", "label": "About the Download links", "default": "As the .torrent download links on this site are known to fail from time to time, you can optionally set as a fallback an automatic alternate link.", "options": null},
    {"name": "sort", "type": "select", "label": "Sort requested from site", "default": "date", "options": [{"value": "date", "label": "created"}, {"value": "seeds", "label": "seeders"}, {"value": "size", "label": "size"}]},
    {"name": "info_category_8000", "type": "info", "label": "About LimeTorrents Categories", "default": "LimeTorrents only returns category <b>Other</b> in its <i>Keywordless</i> search results page.</br>To pass your apps' indexer TEST you will need to include the 8000(Other) category.", "options": null},
  ] },
  {"id": "nyaasi", "name": "Nyaa.si", "description": "Nyaa is a Public torrent site focused on Eastern ASIAN media including anime, manga, literature and music", "language": "en-US", "type": "public", "links": ["https://nyaa.si/", "https://nyaa.iss.ink/", "https://nyaa.land/", "https://nyaa.wiki/", "https://nyaa.media/"], settings: [
    {"name": "prefer_magnet_links", "type": "checkbox", "label": "Prefer Magnet Links", "default": "true", "options": null},
    {"name": "sonarr_compatibility", "type": "checkbox", "label": "Improve Sonarr compatibility by trying to add Season information into Release Titles", "default": "false", "options": null},
    {"name": "strip_s01", "type": "checkbox", "label": "Remove first season keywords (S1/S01/Season 1), as some results do not include this for first/single season releases", "default": "false", "options": null},
    {"name": "radarr_compatibility", "type": "checkbox", "label": "Improve Radarr compatibility by removing year information from keywords and adding it to Release Titles", "default": "false", "options": null},
    {"name": "filter-id", "type": "select", "label": "Filter", "default": "0", "options": [{"value": "0", "label": "No filter"}, {"value": "1", "label": "No remakes"}, {"value": "2", "label": "Trusted only"}]},
    {"name": "cat-id", "type": "select", "label": "Category", "default": "0_0", "options": [{"value": "0_0", "label": "All categories"}, {"value": "1_0", "label": "Anime"}, {"value": "1_1", "label": "Anime - Anime Music Video"}, {"value": "1_2", "label": "Anime - English-translated"}, {"value": "1_3", "label": "Anime - Non-English-translated"}, {"value": "1_4", "label": "Anime - Raw"}, {"value": "2_0", "label": "Audio"}, {"value": "2_1", "label": "Audio - Lossless"}, {"value": "2_2", "label": "Audio - Lossy"}, {"value": "3_0", "label": "Literature"}, {"value": "3_1", "label": "Literature - English-translated"}, {"value": "3_2", "label": "Literature - Non-English-translated"}, {"value": "3_3", "label": "Literature - Lossy"}, {"value": "4_0", "label": "Live Action"}, {"value": "4_1", "label": "Live Action - English"}, {"value": "4_2", "label": "Live Action - Idol/PV"}, {"value": "4_3", "label": "Live Action - Non-English"}, {"value": "4_4", "label": "Live Action - Raw"}, {"value": "5_0", "label": "Pictures"}, {"value": "5_1", "label": "Pictures  - Graphics"}, {"value": "5_2", "label": "Pictures  - Photos"}, {"value": "6_0", "label": "Software"}, {"value": "6_1", "label": "Software - Applications"}, {"value": "6_2", "label": "Software - Games"}]},
    {"name": "sort", "type": "select", "label": "Sort requested from site", "default": "id", "options": [{"value": "id", "label": "created"}, {"value": "seeders", "label": "seeders"}, {"value": "size", "label": "size"}]},
    {"name": "type", "type": "select", "label": "Order requested from site", "default": "desc", "options": [{"value": "desc", "label": "desc"}, {"value": "asc", "label": "asc"}]},
  ] },
  {"id": "thepiratebay", "name": "The Pirate Bay", "description": "The Pirate Bay (TPB) is the galaxy’s most resilient Public BitTorrent site", "language": "en-US", "type": "public", "links": ["https://thepiratebay.org/", "https://thepiratebay.ninjaproxy1.com/", "https://tpb.proxyninja.org/", "https://thepiratebay.torrentbay.st/", "https://mirrorbay.top/", "https://thepiratebay0.org/", "https://thepiratebay10.xyz/", "https://pirateproxylive.org/", "https://thehiddenbay.com/", "https://thepiratebay.zone/", "https://tpb.party/", "https://piratebayproxy.live/", "https://piratebay.live/", "https://piratebay.party/", "https://thepiratebay.party/", "https://thepiratebay.cloud/", "https://tpb.re/"], settings: [
    {"name": "apiurl", "type": "text", "label": "API URL", "default": "apibay.org", "options": null},
    {"name": "top100", "type": "select", "label": "Top100", "default": "recent", "options": [{"value": "recent", "label": "All"}, {"value": "100", "label": "Audio"}, {"value": "200", "label": "Movies/TV"}, {"value": "300", "label": "Apps"}, {"value": "400", "label": "Games"}, {"value": "500", "label": "XXX"}, {"value": "600", "label": "Books"}]},
    {"name": "info_top100", "type": "info", "label": "About the top100 selection", "default": "TPB indexer uses <b>top100_recent</b> for its <i>TEST</i> and <i>keyword-less</i> searches. However TPB will often only include Movies and TV in its top100_recent list which makes setting up Lidarr for Audio or other similar *Arr apps problematic. By changing the top100 selector you will make the indexer use a more focused top100 for the category group your *Arr app uses.", "options": null},
    {"name": "uploader", "type": "text", "label": "Filter by Uploader", "default": null, "options": null},
    {"name": "info_uploader", "type": "info", "label": "About filtering by Uploader", "default": "You can filter by Uploader by entering a Case Sensitive username, or leave empty to get all results.<br>Note: this is the username of the Uploader and not the Groupname that often show up at the end of TPB titles, eg -MeGusta.", "options": null},
  ] },
  {"id": "torrentleech", "name": "TorrentLeech", "description": "TorrentLeech (TL) is a Private Torrent Tracker for 0DAY / GENERAL. not here _ not scene", "language": "en-US", "type": "private", "links": ["https://www.torrentleech.org/", "https://www.torrentleech.cc/", "https://www.torrentleech.me/", "https://www.tleechreload.org/", "https://www.tlgetin.cc/", "https://rss.torrentleech.cc/"], settings: [
    {"name": "username", "type": "text", "label": "Username", "default": null, "options": null},
    {"name": "password", "type": "password", "label": "Password", "default": null, "options": null},
    {"name": "alt2fatoken", "type": "text", "label": "Alt 2FA Token", "default": null, "options": null},
    {"name": "info_alt2fatoken", "type": "info", "label": "About Alt 2FA Token", "default": "(Site Profile => Alt 2FA Token) Only fill in the <b>Alt 2FA Token</b> if you have enabled <b>2FA</b> on the TorrentLeech Web Site. Otherwise just leave it empty.", "options": null},
    {"name": "freeleech", "type": "checkbox", "label": "Search freeleech only", "default": "false", "options": null},
    {"name": "exclude_scene", "type": "checkbox", "label": "Exclude SCENE torrents from results", "default": "false", "options": null},
    {"name": "exclude_archives", "type": "checkbox", "label": "Exclude torrents with the tag RAR from results (does not support IMDBID search)", "default": "false", "options": null},
    {"name": "sort", "type": "select", "label": "Sort requested from site", "default": "added", "options": [{"value": "added", "label": "created"}, {"value": "seeders", "label": "seeders"}, {"value": "size", "label": "size"}, {"value": "nameSort", "label": "title"}]},
    {"name": "type", "type": "select", "label": "Order requested from site", "default": "desc", "options": [{"value": "desc", "label": "desc"}, {"value": "asc", "label": "asc"}]},
    {"name": "info_tpp", "type": "info", "label": "Results Per Page", "default": "For best results, change the <b>Torrents per page:</b> setting to <b>100</b> on your account profile.", "options": null},
    {"name": "info_flaresolverr", "type": "info_flaresolverr", "label": null, "default": null, "options": null},
  ] },
  {"id": "yts", "name": "YTS", "description": "YTS is a Public torrent site specialising in HD movies of small size", "language": "en-US", "type": "public", "links": ["https://yts.pw/", "https://yts.ninjaproxy1.com/", "https://yts.proxyninja.org/", "https://yts.torrentbay.st/", "https://yts.torrentsbay.org/"], settings: [
    {"name": "apiurl", "type": "text", "label": "API URL", "default": "movies-api.accel.li", "options": null},
  ] },
];
const CATALOG = CATALOG_RAW.map((e) => ({ ...e, supported: e.type === "public" }));

// ---------- images ----------
const PALETTES = [
  ["#2d4a3e", "#a3c76d"], ["#3b2f4a", "#e08f62"], ["#1f3a5a", "#7fc4e8"], ["#4a2a2a", "#f2b54b"],
  ["#263238", "#8bc34a"], ["#402e32", "#d97b93"], ["#1d3b3a", "#5fd3b5"], ["#3a3420", "#e6c35c"],
];
function esc(s) {
  return String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
}
function posterSvg(title, seed, wide) {
  const [a, b] = PALETTES[seed % PALETTES.length];
  const w = wide ? 1280 : 500, h = wide ? 720 : 750;
  const words = title.split(" ");
  const lines = [];
  let cur = "";
  for (const wd of words) {
    if ((cur + " " + wd).trim().length > 12) { if (cur) lines.push(cur); cur = wd; } else cur = (cur + " " + wd).trim();
  }
  if (cur) lines.push(cur);
  const text = wide ? "" : lines.slice(0, 4).map((l, i) =>
    `<text x="40" y="${520 + i * 58}" font-family="Georgia, serif" font-size="52" font-weight="700" fill="#fff" opacity="0.92">${esc(l)}</text>`).join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="#0c0f0d"/></linearGradient></defs>
<rect width="${w}" height="${h}" fill="url(#g)"/>
<circle cx="${w * 0.72}" cy="${h * 0.28}" r="${Math.min(w, h) * 0.26}" fill="${b}" opacity="0.85"/>
<path d="M0 ${h * 0.7} Q ${w * 0.3} ${h * 0.55} ${w * 0.6} ${h * 0.68} T ${w} ${h * 0.62} V ${h} H 0 Z" fill="#000" opacity="0.35"/>
${text}</svg>`;
}
// Cast photos ("h"): a tinted portrait with a head-and-shoulders shape. Provider logos ("l"): a square with initials.
function headSvg(name, seed) {
  const [a, b] = PALETTES[seed % PALETTES.length];
  return `<svg xmlns="http://www.w3.org/2000/svg" width="185" height="278" viewBox="0 0 185 278">
<rect width="185" height="278" fill="${a}"/><circle cx="92" cy="105" r="46" fill="${b}" opacity="0.9"/>
<path d="M10 278c0-60 37-95 82-95s83 35 83 95z" fill="${b}" opacity="0.75"/><title>${esc(name)}</title></svg>`;
}
function logoSvg(name, seed) {
  const [a, b] = PALETTES[(seed + 3) % PALETTES.length];
  const initials = name.split(/\s+/).map((w) => w[0]).join("").slice(0, 2).toUpperCase();
  return `<svg xmlns="http://www.w3.org/2000/svg" width="92" height="92" viewBox="0 0 92 92">
<rect width="92" height="92" fill="${a}"/><text x="46" y="58" text-anchor="middle" font-family="Helvetica, Arial, sans-serif" font-size="34" font-weight="800" fill="${b}">${esc(initials)}</text></svg>`;
}
const img = (kind, title, seed) => `/mock-img/${kind}/${seed}/${encodeURIComponent(title)}.svg`;

// ---------- static-ish data ----------
const QUALITIES = [
  ["unknown", "Unknown", 0, "unknown"], ["workprint", "WORKPRINT", 0, "workprint"], ["cam", "CAM", 0, "cam"],
  ["telesync", "TELESYNC", 0, "telesync"], ["telecine", "TELECINE", 0, "telecine"], ["dvdscr", "DVDSCR", 480, "screener"], ["sdtv", "SDTV", 480, "tv"], ["dvd", "DVD", 480, "dvd"],
  ["hdtv-720p", "HDTV-720p", 720, "tv"], ["webdl-720p", "WEBDL-720p", 720, "web"], ["bluray-720p", "Bluray-720p", 720, "bluray"],
  ["hdtv-1080p", "HDTV-1080p", 1080, "tv"], ["webdl-1080p", "WEBDL-1080p", 1080, "web"], ["bluray-1080p", "Bluray-1080p", 1080, "bluray"],
  ["remux-1080p", "Remux-1080p", 1080, "remux"], ["webdl-2160p", "WEBDL-2160p", 2160, "web"], ["bluray-2160p", "Bluray-2160p", 2160, "bluray"],
  ["remux-2160p", "Remux-2160p", 2160, "remux"],
].map(([id, name, resolution, source], rank) => ({ id, name, resolution, source, rank }));
const Q = (id) => QUALITIES.find((q) => q.id === id);

const state = {
  users: process.env.MOCK_SETUP ? [] : [
    { id: 1, username: "blofish", role: "admin", created_at: ago(60 * 24 * 90), password: "eyes" },
    { id: 2, username: "hera", role: "user", created_at: ago(60 * 24 * 12), password: "peacock" },
    { id: 3, username: "io", role: "user", created_at: ago(60 * 24 * 3), playfish_id: 3 },
  ],
  keys: [{ id: 1, name: "Playfish", prefix: "bfk_3f9a0c1d", username: "blofish", kind: "service", created_at: ago(60 * 24 * 30), last_used_at: ago(2) }],
  sessions: new Map(),
  settings: {
    tmdb_api_key: "", tmdb_built_in_key: true, torrent_url: "http://playfish-torrent:9091", torrent_api_key: "secret",
    plex_url: "http://192.168.1.10:32400", plex_token: "", playfish_url: "http://localhost:5174", flaresolverr_url: "http://flaresolverr:8191", import_mode: "copy", seed_ratio_limit: 2, seed_time_limit_hours: 168, seed_upload_limit_gb: null, rss_interval_minutes: 15,
    hunter_enabled: true, hunter_interval_minutes: 30, hunter_missing_per_run: 3, hunter_upgrades_per_run: 1,
    hunter_max_searches_per_hour: 20, auto_approve_admin_requests: true, min_seeders: 1, download_folder: "/shares/media/torrents", region: "US",
    library_scan_interval_minutes: 30, library_scan_add_new: true,
    rename_movies: true, rename_episodes: true, replace_illegal_characters: true, colon_replacement: "smart",
    movie_folder_format: "{Movie Title} ({Release Year})", movie_file_format: "{Movie Title} ({Release Year}) {Quality Full}",
    series_folder_format: "{Series Title} ({Series Year})", season_folder_format: "Season {season:00}",
    episode_file_format: "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}", multi_episode_style: "extend",
    anime_episode_file_format: "{Series Title} - S{season:00}E{episode:00} - {absolute:000} - {Episode Title} {Quality Full}",
  },
  rootfolders: [
    { id: 1, path: "/data/media/movies", media_type: "movie", library_id: 1, free_space: 3.2e12 },
    { id: 2, path: "/data/media/tv", media_type: "tv", library_id: 2, free_space: 3.2e12 },
    { id: 3, path: "/data/media/anime-movies", media_type: "movie", library_id: 3, free_space: 3.2e12 },
  ],
  shares: [
    { name: "media", kind: "nfs", server: "10.0.0.5", path: "/mnt/user/media", options: "", username: "", password: "", domain: "" },
    { name: "backup", kind: "smb", server: "10.0.0.99", path: "archive/video", options: "vers=3.0", username: "blofish", password: "x", domain: "" },
  ],
  profiles: [
    { id: 1, name: "HD-1080p", qualities: ["hdtv-1080p", "webdl-1080p", "bluray-1080p"], cutoff: "bluray-1080p", upgrade_allowed: true },
    { id: 2, name: "Ultra-HD", qualities: ["webdl-2160p", "bluray-2160p", "remux-2160p"], cutoff: "remux-2160p", upgrade_allowed: true },
  ],
  indexers: [
    { id: 1, name: "Bridge Tracker", kind: "torznab", definition: null, settings: {}, url: "http://jackett:9117/api/v2.0/indexers/bridge/results/torznab/", api_key: "abc", categories: [2000, 5000], enabled: true, priority: 10, last_error: null, disabled_until: null, added_at: ago(60 * 24 * 120), last_ok_at: ago(25) },
    { id: 2, name: "Moss Index", kind: "torznab", definition: null, settings: {}, url: "http://jackett:9117/api/v2.0/indexers/moss/results/torznab/", api_key: "def", categories: [2000, 2040, 5000, 5040], enabled: true, priority: 25, last_error: "HTTP 503 from indexer", disabled_until: ahead(14), added_at: ago(60 * 24 * 90), last_ok_at: ago(60 * 24 * 2) },
    { id: 3, name: "1337x", kind: "definition", definition: "1337x", url: "https://1337x.st/", api_key: "", settings: { uploader: "", primarydownloadlink: "magnet:", fallbackdownloadlink: "//itorrents.", disablesort: true, sort: "seeders", type: "desc" }, categories: [2000, 5000], enabled: true, priority: 30, last_error: null, disabled_until: null, added_at: ago(60 * 24 * 5), last_ok_at: ago(60 * 3) },
    { id: 4, name: "Old Cave", kind: "torznab", definition: null, settings: {}, url: "http://prowl:9696/3/api", api_key: "ghi", categories: [5000], enabled: false, priority: 40, last_error: null, disabled_until: null, added_at: ago(60 * 24 * 300), last_ok_at: null },
  ],
  nextId: 1000,
};
const id = () => state.nextId++;

const MOVIE_TITLES = [
  ["The Gruff Crossing", 2024], ["Under the Stone Bridge", 2023], ["Moss & Lantern", 2021], ["Fjord Runner", 2025],
  ["A Very Large Rock", 2019], ["Midnight at the Ferry", 2022], ["Billy Goat Blues", 2020], ["Northern Trolls", 2024],
  ["The Last Toll", 2018], ["Granite Hearts", 2023], ["Echo Valley", 2017], ["Bridgekeeper", 2025],
];
const TV_TITLES = [["Severed Lanterns", 2022], ["Trollhunters of Oslo", 2019], ["The Ferryman", 2024], ["Cave Diaries", 2021], ["Moss Kingdom", 2023]];
const OVERVIEW = "A grumpy troll who guards an old stone bridge discovers that the goats crossing it are not what they seem. What follows is a slow-burn tale of tolls, trust and an unreasonably large amount of moss.";
const GENRES = ["Drama", "Fantasy", "Adventure", "Comedy", "Mystery", "Thriller"];

const mkFile = (path, quality, gb) => ({ path, size: Math.round(gb * 1024 ** 3), quality: Q(quality), imported_at: ago(60 * 24 * 7) });

state.movies = MOVIE_TITLES.slice(0, 9).map(([title, year], i) => {
  const status = i % 3 === 0 ? "missing" : i % 4 === 1 ? "downloading" : "downloaded";
  const path = `/data/media/movies/${title} (${year})`;
  return {
    id: i + 1, tmdb_id: 1000 + i, imdb_id: `tt0${100000 + i}`, title, year, overview: OVERVIEW,
    poster_url: img("p", title, i), backdrop_url: img("b", title, i), monitored: i !== 6,
    quality_profile_id: i % 4 === 0 ? 2 : 1, root_folder_id: 1, path, status,
    file: status === "downloaded" ? mkFile(`${path}/${title} (${year}) Bluray-1080p.mkv`, i % 2 ? "bluray-1080p" : "webdl-1080p", 8 + i * 1.7) : null,
    added_at: ago(60 * 24 * (30 - i)),
  };
});

let epId = 1;
state.series = TV_TITLES.slice(0, 4).map(([title, year], i) => {
  const nSeasons = 2 + (i % 3);
  const seasons = [];
  for (let s = 1; s <= nSeasons; s++) {
    const episodes = [];
    const count = 8 + ((s + i) % 3);
    for (let e = 1; e <= count; e++) {
      const unaired = i === 0 && s === nSeasons && e > 5;
      const have = !unaired && (s < nSeasons || e <= 3 || i === 2);
      const downloading = !unaired && !have && e === 4 && i === 0;
      const air = new Date(Date.UTC(year + s - 1, 2, 1 + e * 7));
      if (unaired) air.setTime(Date.now() + (e - 5) * 7 * 86400_000);
      episodes.push({
        id: epId++, series_id: i + 1, season: s, episode: e, title: `Chapter ${e}: ${["The Toll", "Goats", "Rain", "The Ferry", "Lanterns", "Moss", "Echoes", "Stone", "Fog", "Dawn"][e - 1]}`,
        air_date: air.toISOString().slice(0, 10), overview: "", monitored: !(i === 1 && s === 1),
        status: unaired ? "unaired" : have ? "downloaded" : downloading ? "downloading" : "missing",
        file: have ? mkFile(`/data/media/tv/${title}/Season ${s}/${title} S0${s}E${String(e).padStart(2, "0")}.mkv`, "webdl-1080p", 1.1 + e * 0.05) : null,
      });
    }
    seasons.push({ season: s, monitored: !(i === 1 && s === 1), episodes });
  }
  return {
    id: i + 1, tmdb_id: 2000 + i, title, year, overview: OVERVIEW, poster_url: img("p", title, i + 3), backdrop_url: img("b", title, i + 3),
    status: i % 2 ? "ended" : "continuing", monitored: true, quality_profile_id: 1, root_folder_id: 2, path: `/data/media/tv/${title}`,
    added_at: ago(60 * 24 * (50 - i)), seasons,
  };
});
const seriesSummary = (s) => {
  const eps = s.seasons.filter((x) => x.season > 0).flatMap((x) => x.episodes).filter((e) => e.status !== "unaired");
  const { seasons: _s, ...rest } = s;
  void _s;
  return { ...rest, episode_count: eps.length, episode_file_count: eps.filter((e) => e.file).length };
};
const seriesDetail = (s) => ({ ...seriesSummary(s), seasons: s.seasons });

state.requests = [
  { id: 1, user: { id: 2, username: "hera" }, media_type: "movie", tmdb_id: 1009, title: MOVIE_TITLES[9][0], year: MOVIE_TITLES[9][1], poster_url: img("p", MOVIE_TITLES[9][0], 9), seasons: null, status: "pending", created_at: ago(45), updated_at: ago(45) },
  { id: 2, user: { id: 2, username: "hera" }, media_type: "tv", tmdb_id: 2004, title: TV_TITLES[4][0], year: TV_TITLES[4][1], poster_url: img("p", TV_TITLES[4][0], 7), seasons: [1, 2], status: "pending", created_at: ago(60 * 5), updated_at: ago(60 * 5) },
  { id: 3, user: { id: 1, username: "blofish" }, media_type: "movie", tmdb_id: 1001, title: MOVIE_TITLES[1][0], year: MOVIE_TITLES[1][1], poster_url: img("p", MOVIE_TITLES[1][0], 1), seasons: null, status: "approved", created_at: ago(60 * 30), updated_at: ago(60 * 29) },
  { id: 4, user: { id: 2, username: "hera" }, media_type: "movie", tmdb_id: 1002, title: MOVIE_TITLES[2][0], year: MOVIE_TITLES[2][1], poster_url: img("p", MOVIE_TITLES[2][0], 2), seasons: null, status: "available", created_at: ago(60 * 24 * 3), updated_at: ago(60 * 24 * 2) },
  { id: 5, user: { id: 2, username: "hera" }, media_type: "movie", tmdb_id: 1010, title: MOVIE_TITLES[10][0], year: MOVIE_TITLES[10][1], poster_url: img("p", MOVIE_TITLES[10][0], 10), seasons: null, status: "declined", created_at: ago(60 * 24 * 6), updated_at: ago(60 * 24 * 5) },
];

// Discover catalogue: all movie + tv titles
function discoverItem(type, idx) {
  const [title, year] = type === "movie" ? MOVIE_TITLES[idx] : TV_TITLES[idx];
  const tmdb_id = (type === "movie" ? 1000 : 2000) + idx;
  const lib = type === "movie" ? state.movies.find((m) => m.tmdb_id === tmdb_id) : state.series.find((s) => s.tmdb_id === tmdb_id);
  const reqs = state.requests.filter((r) => r.media_type === type && r.tmdb_id === tmdb_id);
  const available = lib ? (type === "movie" ? !!lib.file : seriesSummary(lib).episode_file_count > 0 && seriesSummary(lib).episode_file_count >= seriesSummary(lib).episode_count) : false;
  return {
    media_type: type, tmdb_id, title, year, overview: OVERVIEW,
    poster_url: idx === 11 && type === "movie" ? null : img("p", title, type === "movie" ? idx : idx + 3),
    backdrop_url: img("b", title, type === "movie" ? idx : idx + 3),
    vote_average: 5.5 + ((idx * 7) % 40) / 10, library_id: lib ? lib.id : null, available, monitored: lib ? lib.monitored !== false : false,
    request: reqs.length ? reqs[reqs.length - 1] : null,
  };
}
function allDiscover() {
  const out = [];
  for (let i = 0; i < Math.max(MOVIE_TITLES.length, TV_TITLES.length); i++) {
    if (i < MOVIE_TITLES.length) out.push(discoverItem("movie", i));
    if (i < TV_TITLES.length) out.push(discoverItem("tv", i));
  }
  return out;
}
function discoverDetail(type, tmdbId) {
  const idx = tmdbId - (type === "movie" ? 1000 : 2000);
  const list = type === "movie" ? MOVIE_TITLES : TV_TITLES;
  if (idx < 0 || idx >= list.length) return null;
  const item = discoverItem(type, idx);
  const n = type === "tv" ? 2 + (idx % 3) : 0;
  const movie = type === "movie";
  const year = list[idx][1];
  const seasons = movie ? [] : [{ season: 0, name: "Specials", episode_count: 2, air_date: null, available: false, requested: false },
    ...Array.from({ length: n }, (_, k) => ({ season: k + 1, name: `Season ${k + 1}`, episode_count: 8 + ((k + 1 + idx) % 3), air_date: `${year + k}-03-01`,
      // Vary per title: first season on disk when in the library, second requested when a request exists.
      available: item.library_id !== null && k === 0, requested: !!item.request && item.request.status !== "declined" && k === 1 }))];
  // Other titles from the catalogue, so their badges (requested, in library, available) vary.
  const others = allDiscover().filter((o) => !(o.media_type === type && o.tmdb_id === tmdbId));
  const rot = (k) => others.slice(k % others.length).concat(others.slice(0, k % others.length));
  const providers = [
    { name: "Fjordflix", kind: "stream" }, { name: "Moss+", kind: "stream" }, { name: "Troll TV", kind: "ads" },
    { name: "Bridge Video", kind: "rent" }, { name: "Bridge Video", kind: "buy" }, { name: "Stonestore", kind: "buy" },
    { name: "Ferry Free", kind: "free" },
  ].filter((_, k) => (k + idx) % 3 !== 0).map((p) => ({ ...p, logo_url: p.name === "Ferry Free" ? null : img("l", p.name, p.name.length) }));
  return {
    ...item, genres: [GENRES[idx % 6], GENRES[(idx + 2) % 6]], runtime: movie ? 95 + idx * 4 : 48, seasons,
    tagline: idx % 5 === 4 ? null : TAGLINES[idx % TAGLINES.length],
    status: movie ? (year >= 2025 ? "Post Production" : "Released") : idx % 2 ? "Ended" : "Returning Series",
    certification: movie ? ["PG-13", "R", "PG", "G", null][idx % 5] : ["TV-MA", "TV-14", "TV-PG"][idx % 3],
    vote_count: Math.round(800 + ((idx * 7919) % 24000)),
    imdb_id: idx % 4 === 2 ? null : `tt${String(1000000 + idx * 4517).padStart(7, "0")}`,
    original_language: idx % 4 === 3 ? "Norwegian" : "English",
    production_countries: idx % 4 === 3 ? [{ code: "NO", name: "Norway" }, { code: "SE", name: "Sweden" }]
      : idx % 3 === 1 ? [{ code: "GB", name: "United Kingdom" }, { code: "US", name: "United States of America" }] : [{ code: "US", name: "United States of America" }],
    studios: ["Granite Pictures", "Lantern House Films", "Old Bridge Productions", "Fjordlight Studios"].slice(0, 1 + (idx % 3)),
    networks: movie ? [] : [["Fjordflix"], ["NRK1", "Moss+"], ["Troll TV"]][idx % 3],
    // One movie without money figures to exercise the empty case.
    budget: movie && idx !== 1 && idx % 4 !== 3 ? (20 + idx * 9) * 1_000_000 : null,
    revenue: movie && idx !== 1 ? (35 + idx * 31) * 1_000_000 + 412_337 : null,
    release_dates: movie ? [
      ...(idx % 2 ? [{ kind: "premiere", date: `${year}-02-11` }] : []),
      { kind: "theatrical", date: `${year}-03-01` },
      ...(year < 2025 ? [{ kind: "digital", date: `${year}-05-14` }, { kind: "physical", date: `${year}-07-02` }] : []),
    ] : [],
    first_air_date: movie ? null : `${year}-03-01`,
    last_air_date: movie ? null : `${year + n - 1}-05-10`,
    number_of_seasons: movie ? null : n,
    number_of_episodes: movie ? null : seasons.filter((x) => x.season > 0).reduce((a, x) => a + x.episode_count, 0),
    crew: movie ? [
      { job: "Director", names: [CREW[idx % CREW.length]] },
      { job: "Screenplay", names: [CREW[(idx + 1) % CREW.length], CREW[(idx + 2) % CREW.length]] },
      ...(idx % 2 ? [{ job: "Novel", names: ["Peter Christen Asbjørnsen"] }] : []),
      { job: "Editor", names: [CREW[(idx + 3) % CREW.length]] },
      { job: "Producer", names: [CREW[(idx + 4) % CREW.length], CREW[(idx + 5) % CREW.length]] },
      { job: "Original Music Composer", names: [CREW[(idx + 6) % CREW.length]] },
    ] : [
      { job: "Creator", names: [CREW[idx % CREW.length]] },
      { job: "Executive Producer", names: [CREW[(idx + 4) % CREW.length], CREW[(idx + 5) % CREW.length], CREW[(idx + 7) % CREW.length]] },
    ],
    cast: Array.from({ length: movie ? 14 : 10 }, (_, k) => {
      const [name, character] = CAST[(k + idx) % CAST.length];
      return { name, character: character || null, profile_url: (k + idx) % 4 === 3 ? null : img("h", name, k + idx) };
    }),
    keywords: KEYWORDS.filter((_, k) => (k + idx) % 3 !== 1),
    recommendations: rot(idx * 3).slice(0, 12),
    similar: idx % 6 === 5 ? [] : rot(idx * 5 + 7).slice(0, 9),
    watch_providers: providers,
    watch_link: providers.length ? `https://www.themoviedb.org/${type}/${tmdbId}/watch?locale=${state.settings.region}` : null,
    tmdb_url: `https://www.themoviedb.org/${type}/${tmdbId}`,
    library: type === "movie" ? { id: tmdbId % 3 === 0 ? 3 : 1, name: tmdbId % 3 === 0 ? "Anime Movies" : "Movies", current: false } : { id: 2, name: "Series", current: false },
  };
}
const CAST = [
  ["Ingrid Bergstrand", "Old Grete"], ["Tobias Lund", "The Troll"], ["Maren Solheim", "Billy (voice)"], ["Anders Kvist", "Ferryman"],
  ["Sofia Halvorsen", "Lantern Keeper"], ["Jonas Eide", ""], ["Freya Dahl", "Middle Goat"], ["Henrik Berg", "Toll Collector"],
  ["Astrid Nyberg", "The Moss Witch"], ["Lars Aune", "Villager #2"], ["Elin Fosse", "Young Grete"], ["Magnus Rød", "Biggest Goat"],
  ["Kari Moen", "Narrator"], ["Ola Strand", "Bridge Inspector"], ["Sigrid Holm", "Herself"], ["Erik Vang", "Night Watchman"],
];
const CREW = ["Hanne Skog", "Petter Lie", "Vilde Aas", "Rune Haugen", "Nora Bakke", "Even Lunde", "Tuva Sæther", "Mats Engen"];
const TAGLINES = ["Every bridge has a price.", "Some tolls are paid in moss.", "Don't look under the bridge.", "Three goats. One troll. No exceptions."];
const KEYWORDS = ["troll", "bridge", "folklore", "norway", "goat", "based on fairy tale", "small town", "friendship", "moss"];

// Queue + torrents with live-ish progress
const T0 = Date.now();
const QUEUE_BASE = [
  { id: 1, title: "Billy.Goat.Blues.2020.1080p.BluRay.x264-MOSS", media_type: "movie", movie_id: 7, series_id: null, episode_ids: [], media_title: "Billy Goat Blues (2020)", quality: Q("bluray-1080p"), size: 9.4e9, indexer: "Bridge Tracker", rate: 6.2e6, start: 0.31 },
  { id: 2, title: "Severed.Lanterns.S03E04.2160p.WEB-DL.DDP5.1-TROLL", media_type: "tv", movie_id: null, series_id: 1, episode_ids: [30], media_title: "Severed Lanterns S03E04", quality: Q("webdl-2160p"), size: 4.1e9, indexer: "Moss Index", rate: 2.4e6, start: 0.72 },
  { id: 3, title: "Under.the.Stone.Bridge.2023.1080p.WEBRip.x265", media_type: "movie", movie_id: 2, series_id: null, episode_ids: [], media_title: "Under the Stone Bridge (2023)", quality: Q("webdl-1080p"), size: 2.2e9, indexer: "Bridge Tracker", rate: 0, start: 0.05, failed: "No seeders for 6 hours" },
];
function progressOf(b) {
  if (b.failed) return b.start;
  const elapsed = (Date.now() - T0) / 1000;
  return Math.min(1, b.start + (b.rate * elapsed) / b.size);
}
state.queueRemoved = new Set();
function queue() {
  return QUEUE_BASE.filter((b) => !state.queueRemoved.has(b.id)).map((b) => {
    const p = progressOf(b);
    const status = b.failed ? "failed" : p >= 1 ? "importing" : "downloading";
    return {
      id: b.id, info_hash: `hash${b.id}`.padEnd(40, "0"), title: b.title, media_type: b.media_type, movie_id: b.movie_id, series_id: b.series_id,
      episode_ids: b.episode_ids, media_title: b.media_title, quality: b.quality, size: b.size, indexer: b.indexer, status, progress: p,
      download_rate: status === "downloading" ? b.rate * (0.85 + Math.random() * 0.3) : 0,
      eta: status === "downloading" ? Math.round(((1 - p) * b.size) / b.rate) : null,
      torrent_state: b.failed ? "stalled" : p >= 1 ? "seeding" : "downloading", error: b.failed ?? null, added_at: ago(40 + b.id * 7),
    };
  });
}
state.extraTorrents = [
  { info_hash: "a".repeat(40), name: "Moss.Kingdom.S01.1080p.WEB-DL", state: "seeding", category: "tv", progress: 1, total_size: 21.3e9, uploaded: 48.2e9, up: 1.1e6, seeds: 0, peers: 7, ratio: 2.26 },
  { info_hash: "b".repeat(40), name: "debian-13.2.0-amd64-netinst.iso", state: "paused", category: "manual", progress: 0.44, total_size: 0.75e9, uploaded: 0.1e9, up: 0, seeds: 12, peers: 3, ratio: 0.3 },
  { info_hash: "c".repeat(40), name: "Granite.Hearts.2023.2160p.UHD.BluRay.REMUX", state: "seeding", category: "movies", progress: 1, total_size: 61.7e9, uploaded: 12.1e9, up: 320e3, seeds: 0, peers: 2, ratio: 0.2 },
  { info_hash: "d".repeat(40), name: "Echo.Valley.2017.720p.HDTV", state: "error", category: "movies", progress: 0.12, total_size: 3.1e9, uploaded: 0, up: 0, seeds: 0, peers: 0, ratio: 0, error: "Storage error: No space left on device" },
];
function torrents() {
  const fromQueue = queue().map((q) => ({
    info_hash: q.info_hash, name: q.title, state: q.status === "failed" ? "downloading" : q.progress >= 1 ? "seeding" : "downloading",
    category: q.media_type === "movie" ? "movies" : "tv", save_path: "/data/torrents", content_path: `/data/torrents/${q.title}`,
    total_size: q.size, downloaded: q.size * q.progress, uploaded: q.size * q.progress * 0.1, progress: q.progress,
    download_rate: q.download_rate, upload_rate: q.progress > 0.5 ? 150e3 : 40e3, peers: 14, seeds: q.status === "failed" ? 0 : 31, ratio: 0.1,
    eta: q.eta, added_at: Math.floor(Date.parse(q.added_at) / 1000), completed_at: null, error: null, files: [],
  }));
  const extra = state.extraTorrents.map((t, i) => ({
    info_hash: t.info_hash, name: t.name, state: t.state, category: t.category, save_path: "/data/torrents", content_path: `/data/torrents/${t.name}`,
    total_size: t.total_size, downloaded: t.total_size * t.progress, uploaded: t.uploaded, progress: t.progress, download_rate: 0,
    upload_rate: t.state === "seeding" ? t.up * (0.7 + Math.random() * 0.6) : 0, peers: t.peers, seeds: t.seeds, ratio: t.ratio, eta: null,
    added_at: Math.floor(Date.now() / 1000) - 86400 * (i + 2), completed_at: t.progress >= 1 ? Math.floor(Date.now() / 1000) - 86400 : null,
    error: t.error ?? null, files: [],
  }));
  return [...fromQueue, ...extra];
}

const EVENTS = ["grabbed", "imported", "download_failed", "deleted", "requested", "approved", "declined"];
state.history = Array.from({ length: 73 }, (_, i) => {
  const ev = EVENTS[i % 7 === 2 ? 2 : i % 3 === 0 ? 1 : i % 5 === 0 ? 4 : 0];
  const m = state.movies[i % state.movies.length];
  return {
    id: 73 - i, event: ev, media_type: "movie", movie_id: m.id, series_id: null, episode_id: null, title: `${m.title} (${m.year})`,
    message: ev === "grabbed" ? `${m.title.replace(/ /g, ".")}.${m.year}.1080p.WEB-DL from Bridge Tracker` : ev === "imported" ? `Copied to ${m.path}` : ev === "download_failed" ? "Torrent stalled with no seeders" : ev === "requested" ? "Requested by goat" : "",
    created_at: ago(i * 47 + 3),
  };
});
state.blocklist = [
  { id: 1, title: "Echo.Valley.2017.CAM.x264-FAKE", indexer: "Moss Index", created_at: ago(60 * 26) },
  { id: 2, title: "The.Last.Toll.2018.1080p.WEB-DL.exe", indexer: "Bridge Tracker", created_at: ago(60 * 24 * 4) },
];

state.tasks = [
  ["rss", "RSS sync", 15], ["downloads", "Check downloads", 1], ["library_scan", "Scan media folders", 30], ["hunter", "Hunter", 30], ["refresh_series", "Refresh series", 720], ["plex_sync", "Plex sync", 0],
].map(([name, label, interval_minutes], i) => ({
  name, label, interval_minutes, last_run: ago(3 + i * 11), next_run: interval_minutes ? ahead(interval_minutes - 3) : null, running: false,
  last_result: ["12 new releases, 1 grabbed", "3 active, 0 completed", "2 added, 5 files found, 0 files gone", "Searched 3 missing, 1 upgrade", "Updated 4 series", null][i],
}));

function releasesFor(title, opts = {}) {
  const qs = ["webdl-1080p", "bluray-1080p", "webdl-2160p", "hdtv-720p", "remux-2160p", "bluray-1080p", "sdtv"];
  return qs.map((qid, i) => {
    const q = Q(qid);
    const seeders = [212, 88, 41, 9, 17, 0, 3][i];
    const rejections = [];
    if (opts.profile && !opts.profile.qualities.includes(qid)) rejections.push(`${q.name} is not wanted in profile`);
    if (seeders < state.settings.min_seeders) rejections.push("Not enough seeders (0 < 1)");
    const name = title.replace(/[^\w ]/g, "").replace(/ /g, ".");
    const rel = {
      guid: `${name}-${i}`, title: `${name}${opts.suffix ?? ""}.${q.resolution ? q.resolution + "p" : "SD"}.${q.source === "web" ? "WEB-DL" : q.source === "bluray" ? "BluRay" : q.source.toUpperCase()}.x265-${["MOSS", "TROLL", "GOAT", "FJORD", "ROCK", "STONE", "FOG"][i]}`,
      indexer_id: (i % 2) + 1, indexer: i % 2 ? "Moss Index" : "Bridge Tracker", download_url: `magnet:?xt=urn:btih:${i}`, info_url: i % 3 ? null : "https://example.org/t/1",
      size: Math.round((q.resolution >= 2160 ? 22 : q.resolution >= 1080 ? 7 : 1.8) * 1024 ** 3 * (opts.pack ? 8 : 1) * (0.8 + i * 0.07)),
      seeders, leechers: Math.round(seeders / 4) + 1, published: ago(60 * (i * 19 + 5)), quality: q,
      parsed_title: title, year: opts.year ?? null, season: opts.season ?? null, episodes: opts.episodes ?? [], full_season: !!opts.pack,
    };
    if (opts.decide) {
      rel.approved = rejections.length === 0;
      rel.rejections = rejections;
    }
    return rel;
  });
}

// ---------- http plumbing ----------
function send(res, status, body) {
  res.statusCode = status;
  if (body === undefined) return res.end();
  res.setHeader("Content-Type", "application/json");
  res.end(JSON.stringify(body));
}
const fail = (res, status, error) => send(res, status, { error });
function readBody(req) {
  return new Promise((resolve) => {
    let data = "";
    req.on("data", (c) => (data += c));
    req.on("end", () => {
      try { resolve(data ? JSON.parse(data) : {}); } catch { resolve({}); }
    });
  });
}
function sessionUser(req) {
  const m = /blofish_session=([^;]+)/.exec(req.headers.cookie ?? "");
  const uid = m ? state.sessions.get(m[1]) : undefined;
  return state.users.find((u) => u.id === uid) ?? null;
}
const pub = (u) => ({ id: u.id, username: u.username, role: u.role, created_at: u.created_at });
const userItem = (u) => {
  const mine = state.requests.filter((r) => r.user.id === u.id);
  return { ...pub(u), auto_approve: !!u.auto_approve, requests: mine.length, pending_requests: mine.filter((r) => r.status === "pending").length };
};
function activity() {
  const t0 = Date.now();
  const at = (s) => new Date(t0 - s * 1000).toISOString();
  const s = (o) => ({ id: id(), scope: null, movie_id: null, series_id: null, finished_at: null, outcome: null, result: null, ...o });
  const seeding = torrents().filter((t) => t.state === "seeding").map((t, i) => {
    const q = queue().find((x) => x.info_hash === t.info_hash);
    const since = t.completed_at ?? t.added_at;
    const days = (t0 / 1000 - since) / 86400;
    return {
      info_hash: t.info_hash, name: t.name, media_title: q?.media_title ?? (i % 2 ? null : t.name.split(".").slice(0, 2).join(" ")),
      movie_id: q?.movie_id ?? null, series_id: q?.series_id ?? null, size: t.total_size, uploaded: t.uploaded, ratio: t.ratio,
      upload_rate: t.upload_rate, peers: t.peers, seeding_since: since,
      goal_progress: q || i % 2 === 0 ? Math.min(1, Math.max(t.ratio / 2, days / 7)) : null,
      goal: q || i % 2 === 0 ? (t.ratio / 2 > days / 7 ? `ratio ${t.ratio.toFixed(2)} of 2` : `${Math.round(days * 24)} h of 7 days`) : null,
    };
  });
  return {
    searches: [
      s({ title: "Dune: Part Two (2024)", media_type: "movie", movie_id: 1, source: "auto", started_at: at(4) }),
      s({ title: "Severance", scope: "Season 2", media_type: "tv", series_id: 1, source: "manual", started_at: at(11) }),
    ],
    recent_searches: [
      s({ title: "Arrival (2016)", media_type: "movie", movie_id: 2, source: "hunter", started_at: at(70), finished_at: at(64), outcome: "grabbed Arrival.2016.1080p.BluRay.x264-SPARKS", result: "good" }),
      s({ title: "The Bear", scope: "S03E04", media_type: "tv", series_id: 2, source: "hunter", started_at: at(130), finished_at: at(121), outcome: "no acceptable releases found", result: "none" }),
      s({ title: "Heat (1995)", media_type: "movie", movie_id: 3, source: "hunter", started_at: at(400), finished_at: at(390), outcome: "no acceptable release among 23 results", result: "none" }),
      s({ title: "Blade Runner 2049 (2017)", media_type: "movie", movie_id: 4, source: "manual", started_at: at(900), finished_at: at(899), outcome: "no enabled indexers (Indexers → Add)", result: "error" }),
    ],
    downloads: queue(),
    seeding,
    tasks: [{ name: "missing_search", label: "Search for missing and upgrades", interval_minutes: 360, last_run: at(3600 * 6), next_run: null, running: true, last_result: null }],
    torrent_error: null,
  };
}
function login(res, u) {
  const token = Math.random().toString(36).slice(2);
  state.sessions.set(token, u.id);
  res.setHeader("Set-Cookie", `blofish_session=${token}; Path=/; HttpOnly; SameSite=Lax`);
}
function page(list, url) {
  const p = Math.max(1, Number(url.searchParams.get("page") ?? 1));
  const ps = Math.max(1, Number(url.searchParams.get("page_size") ?? 25));
  return { items: list.slice((p - 1) * ps, p * ps), total: list.length, page: p, page_size: ps };
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function wanted(kind) {
  const out = [];
  for (const m of state.movies) {
    if (!m.monitored) continue;
    const prof = state.profiles.find((p) => p.id === m.quality_profile_id);
    if (kind === "missing" && !m.file) out.push({ media_type: "movie", movie_id: m.id, episode_id: null, series_id: null, title: `${m.title} (${m.year})`, air_date: `${m.year}-01-01`, current_quality: null, cutoff: prof?.cutoff ?? "" });
    if (kind === "cutoff" && m.file && prof && m.file.quality.id !== prof.cutoff) out.push({ media_type: "movie", movie_id: m.id, episode_id: null, series_id: null, title: `${m.title} (${m.year})`, air_date: `${m.year}-01-01`, current_quality: m.file.quality, cutoff: prof.cutoff });
  }
  for (const s of state.series) for (const se of s.seasons) for (const e of se.episodes) {
    if (!e.monitored || e.status === "unaired") continue;
    const t = `${s.title} S${String(e.season).padStart(2, "0")}E${String(e.episode).padStart(2, "0")}`;
    if (kind === "missing" && !e.file) out.push({ media_type: "tv", movie_id: null, episode_id: e.id, series_id: s.id, title: t, air_date: e.air_date, current_quality: null, cutoff: "bluray-1080p" });
    if (kind === "cutoff" && e.file && e.episode % 4 === 0) out.push({ media_type: "tv", movie_id: null, episode_id: e.id, series_id: s.id, title: t, air_date: e.air_date, current_quality: e.file.quality, cutoff: "bluray-1080p" });
  }
  return out;
}

const findEpisode = (eid) => {
  for (const s of state.series) for (const se of s.seasons) for (const e of se.episodes) if (e.id === eid) return { s, se, e };
  return null;
};

// ---------- routes ----------
async function route(req, res, url) {
  const path = url.pathname.slice(4); // strip /api
  const method = req.method ?? "GET";
  const parts = path.split("/").filter(Boolean);
  const body = method === "POST" || method === "PUT" ? await readBody(req) : {};
  await sleep(120 + Math.random() * 180);

  // public
  if (path === "/about") return send(res, 200, { name: "Blofish", version: "0.1.0", build: process.env.FISH_BUILD || "dev" });
  if (path === "/auth/status") {
    const u = sessionUser(req);
    return send(res, 200, { setup_required: state.users.length === 0, user: u && pub(u), playfish_url: u && state.settings.playfish_url ? state.settings.playfish_url : null });
  }
  if (path === "/auth/setup" && method === "POST") {
    if (state.users.length) return fail(res, 409, "Setup already done");
    if (!body.username || !body.password) return fail(res, 400, "Username and password are required");
    const u = { id: id(), username: body.username, password: body.password, role: "admin", created_at: now() };
    state.users.push(u);
    login(res, u);
    return send(res, 200, pub(u));
  }
  if (path === "/auth/login" && method === "POST") {
    const u = state.users.find((x) => x.username === body.username && x.password === body.password);
    if (!u) return fail(res, 401, "Wrong username or password");
    login(res, u);
    return send(res, 200, pub(u));
  }

  const me = sessionUser(req);
  if (!me) return fail(res, 401, "Not logged in");
  if (path === "/auth/logout") {
    res.setHeader("Set-Cookie", "blofish_session=; Path=/; Max-Age=0");
    return send(res, 204);
  }
  const isAdmin = me.role === "admin";
  const userAllowed = parts[0] === "discover" || parts[0] === "requests";
  // API keys (Playfish's service key).
  if (path === "/keys" && isAdmin) {
    if (method === "POST") {
      const key = `bfk_${Math.random().toString(16).slice(2).padEnd(64, "0").slice(0, 64)}`;
      const k = { id: id(), name: body.name, prefix: key.slice(0, 12), username: me.username, kind: body.kind ?? "read", created_at: now(), last_used_at: null };
      state.keys.push(k);
      return send(res, 200, { ...k, key });
    }
    return send(res, 200, state.keys);
  }
  if (parts[0] === "keys" && parts[1] && method === "DELETE" && isAdmin) {
    state.keys = state.keys.filter((k) => k.id !== Number(parts[1]));
    return send(res, 204);
  }
  if (!isAdmin && !userAllowed) return fail(res, 403, "Admins only");

  // discover
  if (parts[0] === "discover") {
    // Paged like TMDB. The same titles repeat on every page, and Discover drops repeats, so the grid stays put.
    const pageOf = (list, pages) => {
      const page = Math.max(1, Number(url.searchParams.get("page") ?? 1));
      return { results: page <= pages ? list : [], page, total_pages: pages };
    };
    if (parts[1] === "trending") {
      const t = url.searchParams.get("media_type") ?? "all";
      return send(res, 200, pageOf(allDiscover().filter((i) => t === "all" || i.media_type === t), 3));
    }
    if (parts[1] === "search") {
      const q = (url.searchParams.get("q") ?? "").toLowerCase();
      return send(res, 200, pageOf(allDiscover().filter((i) => i.title.toLowerCase().includes(q) || q.split(" ").some((w) => w.length > 2 && i.title.toLowerCase().includes(w))), 1));
    }
    const d = discoverDetail(parts[1], Number(parts[2]));
    return d ? send(res, 200, d) : fail(res, 404, "Not found on TMDB");
  }

  // requests
  if (parts[0] === "requests") {
    if (parts.length === 1 && method === "GET") {
      const st = url.searchParams.get("status");
      const uid = isAdmin ? Number(url.searchParams.get("user_id")) || null : me.id;
      return send(res, 200, state.requests.filter((r) => (!uid || r.user.id === uid) && (!st || r.status === st)).slice().reverse());
    }
    if (parts.length === 1 && method === "POST") {
      const d = discoverDetail(body.media_type, body.tmdb_id);
      if (!d) return fail(res, 404, "Unknown title");
      const r = { id: id(), user: { id: me.id, username: me.username }, media_type: body.media_type, tmdb_id: body.tmdb_id, title: d.title, year: d.year, poster_url: d.poster_url, seasons: body.seasons ?? null, status: state.users.find((u) => u.id === me.id)?.auto_approve || (isAdmin && state.settings.auto_approve_admin_requests) ? "approved" : "pending", created_at: now(), updated_at: now() };
      state.requests.push(r);
      return send(res, 200, r);
    }
    const r = state.requests.find((x) => x.id === Number(parts[1]));
    if (!r) return fail(res, 404, "Request not found");
    if (method === "DELETE") {
      if (!isAdmin && (r.user.id !== me.id || r.status !== "pending")) return fail(res, 403, "You can only cancel your own pending requests");
      state.requests = state.requests.filter((x) => x !== r);
      return send(res, 204);
    }
    if (!isAdmin) return fail(res, 403, "Admins only");
    if (parts[2] === "approve") Object.assign(r, { status: "approved", updated_at: now() });
    if (parts[2] === "decline") Object.assign(r, { status: "declined", updated_at: now() });
    return send(res, 200, r);
  }

  switch (parts[0]) {
    case "users": {
      if (method === "GET") return send(res, 200, state.users.map(userItem));
      if (method === "POST") {
        if (state.users.some((u) => u.username === body.username)) return fail(res, 409, "Username taken");
        const u = { id: id(), username: body.username, password: body.password, role: body.role ?? "user", created_at: now(), auto_approve: !!body.auto_approve };
        state.users.push(u);
        return send(res, 200, userItem(u));
      }
      const u = state.users.find((x) => x.id === Number(parts[1]));
      if (!u) return fail(res, 404, "No such user");
      if (method === "PUT") {
        if (body.role) u.role = body.role;
        if (body.password) u.password = body.password;
        if (body.auto_approve !== undefined) u.auto_approve = body.auto_approve;
        return send(res, 200, userItem(u));
      }
      if (u.id === me.id) return fail(res, 400, "You can't delete yourself");
      state.users = state.users.filter((x) => x !== u);
      return send(res, 204);
    }
    case "storage": {
      const TB = 1024 ** 4;
      const view = () => ({
        available: true,
        error: null,
        shares_dir: "/shares",
        shares: state.shares.map(({ password, ...sh }) => {
          const mount_path = `/shares/${sh.name}`;
          const used_by = state.rootfolders.filter((r) => r.path === mount_path || r.path.startsWith(mount_path + "/")).map((r) => r.path);
          if (state.settings.download_folder?.startsWith(mount_path + "/")) used_by.push(`${state.settings.download_folder} (download folder)`);
          const down = sh.server === "10.0.0.99";
          return {
            ...sh, has_password: !!password, mount_path, used_by,
            status: { name: sh.name, mounted: !down, source: sh.kind === "nfs" ? `${sh.server}:${sh.path}` : `//${sh.server}/${sh.path}`, error: down ? "mount.nfs: Connection timed out" : null, total_bytes: down ? null : 28 * TB, free_bytes: down ? null : 6.3 * TB },
          };
        }),
      });
      const input = () => ({ name: body.name, kind: body.kind, server: body.server, path: body.path, options: body.options ?? "", username: body.username ?? "", password: body.password ?? "", domain: body.domain ?? "" });
      if (parts[1] === "test") {
        if (body.server === "10.0.0.99") return send(res, 200, { ok: false, message: "mount.nfs: Connection timed out", entries: [], total_bytes: null, free_bytes: null });
        if (body.kind === "smb" && body.username && !body.password && !state.shares.find((x) => x.name === body.name)?.password) return send(res, 200, { ok: false, message: "mount error(13): Permission denied", entries: [], total_bytes: null, free_bytes: null });
        return send(res, 200, { ok: true, message: "Connected. 5 items at the top level.", entries: ["Books", "Music", "Video", "audiobooks", "podcasts"], total_bytes: 28 * TB, free_bytes: 6.3 * TB });
      }
      if (parts[1] === "check") return send(res, 200, view());
      if (parts[1] === "shares" && method === "POST") {
        if (state.shares.some((x) => x.name === body.name)) return fail(res, 400, `there's already a share called ${body.name}`);
        state.shares.push(input());
        return send(res, 200, view());
      }
      if (parts[1] === "shares" && parts[2]) {
        const sh = state.shares.find((x) => x.name === parts[2]);
        if (!sh) return fail(res, 404, "not found");
        if (method === "DELETE") {
          const v = view().shares.find((x) => x.name === sh.name);
          if (v.used_by.length) return fail(res, 400, `${sh.name} is still used by ${v.used_by.join(", ")}`);
          state.shares = state.shares.filter((x) => x !== sh);
          return send(res, 200, view());
        }
        const pw = body.password || sh.password;
        Object.assign(sh, input(), { name: sh.name, password: body.username ? pw : "" });
        return send(res, 200, view());
      }
      return send(res, 200, view());
    }
    case "settings": {
      if (parts[1] === "test") {
        const t = parts[2];
        if (t === "plex" && !state.settings.plex_token) return send(res, 200, { ok: false, message: "Plex returned 401 Unauthorized: check the token" });
        if (t === "torrent") return send(res, 200, { ok: true, message: "Connected to playfish-torrent 0.1.0 (6 torrents)" });
        if (t === "flaresolverr")
          return send(res, 200, state.settings.flaresolverr_url ? { ok: true, message: "FlareSolverr is ready (version 3.5.2)" } : { ok: false, message: "FlareSolverr URL is not set" });
        return send(res, 200, { ok: true, message: t === "tmdb" ? "TMDB key works" : "Connected to Plex (2 library sections)" });
      }
      if (parts[1] === "naming") return send(res, 200, namingExamples({ ...state.settings, ...body }));
      if (method === "PUT") {
        const errors = namingExamples({ ...state.settings, ...body }).errors;
        if (errors.length) return send(res, 400, { error: errors[0] });
        state.settings = { ...state.settings, ...body };
      }
      return send(res, 200, state.settings);
    }
    case "libraries": {
      if (parts[1] === "meta")
        return send(res, 200, {
          kinds: ["movie", "tv"], icons: ["movies", "tv", "star", "kids", "cloud", "disc", "ticket", "tag", "pulse", "grid"],
          genres: { movie: ["Action", "Animation", "Comedy", "Documentary", "Family", "Music"], tv: ["Animation", "Documentary", "Kids", "Reality"] },
        });
      if (parts[1] === "sort") {
        if (method === "GET") {
          const kind = url.searchParams.get("media_type");
          const anime = mockLibraries.find((l) => l.slug === "anime-movies");
          const moves = kind === "movie" ? state.movies.filter((m) => m.root_folder_id === 1).slice(1, 3).map((m) => ({ media_type: "movie", id: m.id, title: `${m.title} (${m.year})`, from_library: "Movies", library_id: anime.id, to_library: anime.name, path: m.path, new_path: m.path.replace("/movies/", "/anime-movies/"), file: null })) : [];
          return send(res, 200, { moves, pending: kind === "movie" ? 12 : 0 });
        }
        for (const mv of body.moves) {
          const m = state.movies.find((x) => x.id === mv.id);
          const lib = mockLibraries.find((l) => l.id === mv.library_id);
          const root = state.rootfolders.find((r) => r.library_id === lib.id);
          if (m && root) { m.root_folder_id = root.id; m.path = `${root.path}/${m.path.split("/").pop()}`; }
        }
        return send(res, 200, { moved: body.moves.length, failed: [] });
      }
      if (parts.length === 1 && method === "GET") return send(res, 200, librariesView());
      if (parts.length === 1 && method === "POST") {
        if (!body.name?.trim()) return fail(res, 400, "a library needs a name (up to 60 characters)");
        const l = { id: id(), name: body.name.trim(), slug: body.name.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-"), kind: body.kind, icon: body.icon ?? "movies", position: body.position ?? 50, is_default: false, anime: !!body.anime, quality_profile_id: body.quality_profile_id ?? null, rules: body.rules ?? [], built_in: false };
        mockLibraries.push(l);
        return send(res, 200, librariesView().find((x) => x.id === l.id));
      }
      const l = mockLibraries.find((x) => x.id === Number(parts[1]));
      if (!l) return fail(res, 404, "Not found");
      if (method === "PUT") {
        if (body.is_default) mockLibraries.filter((x) => x.kind === l.kind).forEach((x) => (x.is_default = false));
        Object.assign(l, body);
        return send(res, 200, librariesView().find((x) => x.id === l.id));
      }
      if (state.rootfolders.some((r) => r.library_id === l.id)) return fail(res, 400, `remove ${l.name}'s root folders first`);
      mockLibraries = mockLibraries.filter((x) => x !== l);
      return send(res, 204);
    }
    case "rootfolders": {
      if (method === "GET") return send(res, 200, state.rootfolders);
      if (method === "POST") {
        if (!String(body.path).startsWith("/")) return fail(res, 400, "Path must be absolute");
        const lib = mockLibraries.find((l) => l.id === body.library_id);
        if (!lib) return fail(res, 400, "say which library the folder is for");
        const f = { id: id(), path: body.path, media_type: lib.kind, library_id: lib.id, free_space: 1.1e12 };
        state.rootfolders.push(f);
        return send(res, 200, f);
      }
      state.rootfolders = state.rootfolders.filter((f) => f.id !== Number(parts[1]));
      return send(res, 204);
    }
    case "qualities":
      return send(res, 200, QUALITIES);
    case "profiles": {
      if (method === "GET") return send(res, 200, state.profiles);
      if (method === "POST") {
        const p = { ...body, id: id() };
        state.profiles.push(p);
        return send(res, 200, p);
      }
      const pid = Number(parts[1]);
      if (method === "PUT") {
        state.profiles = state.profiles.map((p) => (p.id === pid ? { ...body, id: pid } : p));
        return send(res, 200, state.profiles.find((p) => p.id === pid));
      }
      if (state.movies.some((m) => m.quality_profile_id === pid) || state.series.some((s) => s.quality_profile_id === pid)) return fail(res, 409, "Profile is in use");
      state.profiles = state.profiles.filter((p) => p.id !== pid);
      return send(res, 204);
    }
    case "indexers": {
      if (parts[1] === "catalog") {
        await sleep(300);
        return send(res, 200, CATALOG);
      }
      if (parts[2] === "test" && method === "POST") {
        // test a saved indexer and record the outcome
        await sleep(400 + Math.random() * 900);
        const cur = state.indexers.find((i) => i.id === Number(parts[1]));
        if (!cur) return fail(res, 404, "Not found");
        const ok = cur.kind === "definition" ? cur.settings?.uploader !== "nobody" : cur.url.includes("jackett");
        const message = ok ? (cur.kind === "definition" ? `OK — 75 recent releases on ${new URL(cur.url).host}` : "Torznab caps OK: 2 categories, search + tv-search") : "Connection refused";
        Object.assign(cur, ok ? { last_error: null, disabled_until: null, last_ok_at: ago(0) } : { last_error: message });
        return send(res, 200, { ok, message });
      }
      if (parts[1] === "test") {
        await sleep(500);
        if (body.kind === "definition") {
          const def = CATALOG.find((e) => e.id === body.definition);
          if (!def) return send(res, 200, { ok: false, message: `Unknown site definition "${body.definition}"` });
          if (!def.supported) return send(res, 200, { ok: false, message: `${def.name} needs a login, which Blofish doesn't support yet` });
          if (body.settings?.uploader === "nobody") return send(res, 200, { ok: false, message: "Search returned no results" });
          return send(res, 200, { ok: true, message: `Found 75 results on ${new URL(body.url).host}` });
        }
        return send(res, 200, body.url?.includes("jackett") ? { ok: true, message: "Torznab caps OK: 2 categories, search + tv-search" } : { ok: false, message: "Connection refused" });
      }
      if (method === "GET") return send(res, 200, state.indexers);
      const indexerError = () => {
        if (body.kind !== "definition") return null;
        const def = CATALOG.find((e) => e.id === body.definition);
        if (!def) return `Unknown site definition "${body.definition}"`;
        if (!def.supported) return `${def.name} needs a login, which Blofish doesn't support yet`;
        return null;
      };
      const normalise = (b) => ({
        ...b,
        kind: b.kind ?? "torznab",
        definition: b.kind === "definition" ? b.definition : null,
        api_key: b.kind === "definition" ? "" : (b.api_key ?? ""),
        settings: b.kind === "definition" ? (b.settings ?? {}) : {},
      });
      if (method === "POST") {
        const err = indexerError();
        if (err) return fail(res, 400, err);
        const i = { ...normalise(body), id: id(), last_error: null, disabled_until: null, added_at: ago(0), last_ok_at: null };
        state.indexers.push(i);
        return send(res, 200, i);
      }
      const iid = Number(parts[1]);
      if (method === "PUT") {
        // a stored indexer whose definition has left the catalog can still be renamed/enabled/disabled
        const cur = state.indexers.find((i) => i.id === iid);
        const err = cur?.definition === body.definition && !CATALOG.some((e) => e.id === body.definition) ? null : indexerError();
        if (err) return fail(res, 400, err);
        state.indexers = state.indexers.map((i) => (i.id === iid ? { ...i, ...normalise(body), id: iid } : i));
        return send(res, 200, state.indexers.find((i) => i.id === iid));
      }
      state.indexers = state.indexers.filter((i) => i.id !== iid);
      return send(res, 204);
    }
    case "search": {
      await sleep(600);
      const q = url.searchParams.get("q") ?? "";
      return send(res, 200, releasesFor(q));
    }
    case "releases": {
      const q = queue()[0];
      return send(res, 200, { ...q, id: id(), title: body.release.title, status: "queued", progress: 0, movie_id: body.movie_id ?? null, series_id: body.series_id ?? null, episode_ids: body.episode_ids ?? [] });
    }
    case "movies": {
      if (parts.length === 1 && method === "GET") return send(res, 200, state.movies);
      if (parts.length === 1 && method === "POST") {
        const d = discoverDetail("movie", body.tmdb_id);
        const m = { id: id(), tmdb_id: body.tmdb_id, imdb_id: null, title: d.title, year: d.year, overview: d.overview, poster_url: d.poster_url, backdrop_url: d.backdrop_url, monitored: body.monitored, quality_profile_id: body.quality_profile_id, root_folder_id: body.root_folder_id, path: `/data/media/movies/${d.title} (${d.year})`, status: "missing", file: null, added_at: now() };
        state.movies.push(m);
        return send(res, 200, m);
      }
      const m = state.movies.find((x) => x.id === Number(parts[1]));
      if (!m) return fail(res, 404, "Movie not found");
      if (parts[2] === "rename") return method === "GET" ? send(res, 200, renamePlan("movie", m)) : send(res, 200, applyRename("movie", [m.id]));
      if (parts[2] === "library") return mockMove("movie", m, method === "GET" ? Number(url.searchParams.get("library_id")) : body.library_id, method === "GET", res);
      if (parts[2] === "search") {
        await sleep(700);
        return send(res, 200, m.id % 2 ? { grabbed: releasesFor(m.title)[1], message: "Grabbed 1 release" } : { grabbed: null, message: "No release met the quality profile" });
      }
      if (parts[2] === "releases") {
        await sleep(900);
        return send(res, 200, releasesFor(m.title, { decide: true, year: m.year, profile: state.profiles.find((p) => p.id === m.quality_profile_id) }));
      }
      if (method === "PUT") {
        Object.assign(m, body);
        return send(res, 200, m);
      }
      if (method === "DELETE") {
        state.movies = state.movies.filter((x) => x !== m);
        return send(res, 204);
      }
      return send(res, 200, m);
    }
    case "series": {
      if (parts.length === 1 && method === "GET") return send(res, 200, state.series.map(seriesSummary));
      if (parts.length === 1 && method === "POST") {
        const d = discoverDetail("tv", body.tmdb_id);
        const sid = id();
        const s = { id: sid, tmdb_id: body.tmdb_id, title: d.title, year: d.year, overview: d.overview, poster_url: d.poster_url, backdrop_url: d.backdrop_url, status: "continuing", monitored: body.monitored, quality_profile_id: body.quality_profile_id, root_folder_id: body.root_folder_id, path: `/data/media/tv/${d.title}`, added_at: now(),
          seasons: d.seasons.filter((x) => x.season > 0).map((x) => ({ season: x.season, monitored: body.monitor === "all" || (body.monitor === "seasons" && (body.seasons ?? []).includes(x.season)), episodes: Array.from({ length: x.episode_count }, (_, k) => ({ id: id(), series_id: sid, season: x.season, episode: k + 1, title: `Episode ${k + 1}`, air_date: x.air_date, overview: "", monitored: body.monitor === "all", status: "missing", file: null })) })) };
        state.series.push(s);
        return send(res, 200, seriesSummary(s));
      }
      const s = state.series.find((x) => x.id === Number(parts[1]));
      if (!s) return fail(res, 404, "Series not found");
      if (parts[2] === "rename") return method === "GET" ? send(res, 200, renamePlan("tv", s)) : send(res, 200, applyRename("tv", [s.id]));
      if (parts[2] === "library") return mockMove("tv", s, method === "GET" ? Number(url.searchParams.get("library_id")) : body.library_id, method === "GET", res);
      if (parts[2] === "seasons") {
        const se = s.seasons.find((x) => x.season === Number(parts[3]));
        if (!se) return fail(res, 404, "No such season");
        if (parts[4] === "search") {
          await sleep(700);
          return send(res, 200, { grabbed: [releasesFor(`${s.title} S0${se.season}`, { pack: true, season: se.season })[0]], message: "Grabbed season pack" });
        }
        se.monitored = !!body.monitored;
        se.episodes.forEach((e) => (e.monitored = se.monitored));
        return send(res, 200, seriesDetail(s));
      }
      if (parts[2] === "search") {
        await sleep(700);
        return send(res, 200, { grabbed: [], message: "Searched 6 episodes, nothing new above the cutoff" });
      }
      if (parts[2] === "refresh") {
        await sleep(600);
        return send(res, 200, seriesDetail(s));
      }
      if (parts[2] === "releases") {
        await sleep(900);
        const season = Number(url.searchParams.get("season"));
        const ep = url.searchParams.get("episode");
        const suffix = ep ? `.S${String(season).padStart(2, "0")}E${String(ep).padStart(2, "0")}` : `.S${String(season).padStart(2, "0")}`;
        return send(res, 200, releasesFor(s.title, { decide: true, suffix, season, episodes: ep ? [Number(ep)] : [], pack: !ep, profile: state.profiles.find((p) => p.id === s.quality_profile_id) }));
      }
      if (method === "PUT") {
        Object.assign(s, body);
        return send(res, 200, seriesSummary(s));
      }
      if (method === "DELETE") {
        state.series = state.series.filter((x) => x !== s);
        return send(res, 204);
      }
      return send(res, 200, seriesDetail(s));
    }
    case "episodes": {
      const f = findEpisode(Number(parts[1]));
      if (!f) return fail(res, 404, "Episode not found");
      if (parts[2] === "search") {
        await sleep(600);
        return f.e.id % 2 ? send(res, 200, { grabbed: [], message: "No release met the quality profile" }) : send(res, 200, { grabbed: [releasesFor(f.s.title)[0]], message: "Grabbed 1 release" });
      }
      f.e.monitored = !!body.monitored;
      f.se.monitored = f.se.episodes.every((e) => e.monitored);
      return send(res, 200, f.e);
    }
    case "library": {
      if (parts[1] === "duplicates") {
        if (parts[2] === "keep") {
          const d = mockDuplicates.find((x) => x.path === body.path);
          if (!d) return fail(res, 400, "not a known duplicate (run a library scan first)");
          mockDuplicates = mockDuplicates.filter((x) => x !== d);
          return send(res, 200, { title: d.kept.title, file: `${d.kept.path}/${d.kept.title} ${d.quality}.mkv`, quality: d.quality });
        }
        if (parts[2] === "delete") {
          const gone = mockDuplicates.filter((d) => body.paths.includes(d.path));
          mockDuplicates = mockDuplicates.filter((d) => !body.paths.includes(d.path));
          return send(res, 200, { deleted: gone.length, freed: gone.reduce((n, d) => n + d.size, 0), failed: [] });
        }
        return send(res, 200, mockDuplicates);
      }
      if (parts[1] === "rename") {
        if (method === "GET") {
          const mt = url.searchParams.get("media_type");
          const list = mt === "movie" ? state.movies : state.series;
          return send(res, 200, list.map((x) => renamePlan(mt, x)).filter((p) => p.path !== p.new_path || p.files.length || p.problems.length));
        }
        return send(res, 200, applyRename(body.media_type, body.ids));
      }
      if (parts[1] === "unmatched") {
        return send(res, 200, [
          { path: "/data/media/movies/Zombieland 2009 (1080p x265 Joy).mkv", name: "Zombieland 2009 (1080p x265 Joy).mkv", media_type: "movie", reason: "another copy of the movie in /data/media/movies/Zombieland (2009)" },
          { path: "/data/media/tv/The Little Rascals (1922)", name: "The Little Rascals (1922)", media_type: "tv", reason: "no match on TMDB" },
        ]);
      }
      return fail(res, 404, "Not found");
    }
    case "wanted":
      return send(res, 200, page(wanted(parts[1]), url));
    case "activity":
      return send(res, 200, activity());
    case "queue": {
      if (method === "DELETE") {
        state.queueRemoved.add(Number(parts[1]));
        if (url.searchParams.get("blocklist") === "true") state.blocklist.unshift({ id: id(), title: QUEUE_BASE.find((q) => q.id === Number(parts[1]))?.title ?? "?", indexer: "Bridge Tracker", created_at: now() });
        return send(res, 204);
      }
      return send(res, 200, queue());
    }
    case "history": {
      const ev = url.searchParams.get("event");
      return send(res, 200, page(state.history.filter((h) => !ev || h.event === ev), url));
    }
    case "blocklist": {
      if (method === "DELETE") {
        state.blocklist = state.blocklist.filter((b) => b.id !== Number(parts[1]));
        return send(res, 204);
      }
      return send(res, 200, state.blocklist);
    }
    case "torrents": {
      if (parts.length === 1 && method === "GET") return send(res, 200, torrents());
      if (parts.length === 1 && method === "POST") {
        if (!body.magnet && !body.url) return fail(res, 400, "magnet or url required");
        const t = { info_hash: Math.random().toString(16).slice(2).padEnd(40, "e"), name: body.magnet ? decodeURIComponent(/dn=([^&]+)/.exec(body.magnet)?.[1] ?? "New torrent") : body.url.split("/").pop(), state: "downloading", category: body.category ?? null, progress: 0, total_size: 1.4e9, uploaded: 0, up: 0, seeds: 4, peers: 9, ratio: 0 };
        state.extraTorrents.unshift(t);
        return send(res, 200, torrents().find((x) => x.info_hash === t.info_hash));
      }
      const t = state.extraTorrents.find((x) => x.info_hash === parts[1]);
      if (parts[2] === "pause" && t) t.state = "paused";
      if (parts[2] === "resume" && t) t.state = t.progress >= 1 ? "seeding" : "downloading";
      if (method === "DELETE") state.extraTorrents = state.extraTorrents.filter((x) => x.info_hash !== parts[1]);
      return send(res, 204);
    }
    case "system": {
      if (parts[1] === "tasks") {
        const task = state.tasks.find((t) => t.name === parts[2]);
        if (!task) return fail(res, 404, "Unknown task");
        task.running = true;
        setTimeout(() => Object.assign(task, { running: false, last_run: now(), last_result: "Done (mock)" }), task.name === "library_scan" ? 8000 : 4000);
        return send(res, 202);
      }
      return send(res, 200, {
        version: "0.1.0-mock",
        torrent: { ok: true, message: "playfish-torrent 0.1.0, 7 torrents" },
        plex: state.settings.plex_url ? (state.settings.plex_token ? { ok: true, message: "Plex 1.41 reachable" } : { ok: false, message: "401 Unauthorized: missing token" }) : null,
        tmdb: { ok: true, message: "TMDB reachable" },
        tasks: state.tasks,
        hunter: { searches_last_hour: 7, last_run: ago(12) },
      });
    }
  }
  return fail(res, 404, `No mock for ${method} ${path}`);
}

export function handle(req, res, next) {
  const url = new URL(req.url ?? "/", "http://localhost");
  if (url.pathname.startsWith("/mock-img/")) {
    const [, , kind, seed, name] = url.pathname.split("/");
    res.setHeader("Content-Type", "image/svg+xml");
    res.setHeader("Cache-Control", "max-age=3600");
    const title = decodeURIComponent(name.replace(/\.svg$/, ""));
    return res.end(kind === "h" ? headSvg(title, Number(seed)) : kind === "l" ? logoSvg(title, Number(seed)) : posterSvg(title, Number(seed), kind === "b"));
  }
  if (!url.pathname.startsWith("/api/")) return next();
  route(req, res, url).catch((e) => fail(res, 500, String(e?.message ?? e)));
}

// A rough copy of naming.rs, enough to try the settings page.
function namingExamples(s) {
  const colon = { delete: "", dash: "-", space_dash: " -", space_dash_space: " - " };
  const clean = (v) => {
    v = s.colon_replacement === "smart" ? v.replaceAll(": ", " - ").replaceAll(":", "-") : v.replaceAll(":", colon[s.colon_replacement]);
    return s.replace_illegal_characters ? v.replaceAll("/", "+").replaceAll("?", "!") : v.replace(/[/?]/g, "");
  };
  const values = {
    "movie title": "The Movie: Title", "release year": "2010", "quality full": "Bluray-1080p", "quality title": "Bluray-1080p", imdbid: "tt0066921", tmdbid: "345691",
    "series title": "The Series Title's!", "series year": "2010", "episode title": "Episode Title (1)", "air-date": "2013-10-30", tvdbid: "12345",
  };
  const render = (f, extra = {}) =>
    f.replace(/\{([^{}:]+)(?::(0*))?\}/g, (all, name, pad) => {
      const k = name.trim().toLowerCase().replace(/[._]/g, " ");
      if (k === "season" || k === "episode") return String(extra[k] ?? 1).padStart(pad?.length || 1, "0");
      const v = extra[k] ?? values[k];
      return v === undefined ? all : clean(v);
    }).replace(/\s+/g, " ").trim();
  const errors = [];
  if (!/\{movie[ ._]?(title|cleantitle|titlethe)\}/i.test(s.movie_file_format)) errors.push("Movie file format needs {Movie Title}");
  if (!/\{season/i.test(s.episode_file_format) || !/\{episode(:0*)?\}/i.test(s.episode_file_format)) errors.push("Episode file format needs {season} and {episode}");
  const multi = { extend: "S01E01-02-03", duplicate: "S01E01.S01E02.S01E03", repeat: "S01E01E02E03", scene: "S01E01-E02-E03", range: "S01E01-03", prefixed_range: "S01E01-E03" }[s.multi_episode_style];
  return {
    movie_folder: render(s.movie_folder_format), movie_file: render(s.movie_file_format) + ".mkv",
    series_folder: render(s.series_folder_format), season_folder: render(s.season_folder_format),
    single_episode: render(s.episode_file_format, { "quality full": "WEBDL-1080p" }) + ".mkv",
    anime_episode: render(s.anime_episode_file_format.replace(/\{absolute(:0*)?\}/i, "001"), { "quality full": "WEBDL-1080p" }) + ".mkv",
    multi_episode: render(s.episode_file_format.replace(/S\{season(:0*)?\}E\{episode(:0*)?\}/i, multi), { "episode title": "Episode Title", "quality full": "WEBDL-1080p" }) + ".mkv",
    errors,
  };
}

// Rename previews: odd movies have release-style file names, every third a messy folder; the
// first series lacks its year. Renaming clears them.
const renamed = new Set();
function renamePlan(media_type, x) {
  const key = `${media_type}:${x.id}`;
  const plan = { media_type, id: x.id, title: x.year ? `${x.title} (${x.year})` : x.title, path: x.path, new_path: x.path, files: [], problems: [] };
  if (renamed.has(key)) return plan;
  if (media_type === "movie") {
    if (x.id % 3 === 0) plan.path = `${x.path} [1080p]`;
    if (x.file && x.id % 2) plan.files.push({ from: `${plan.path}/${x.title.toLowerCase().replace(/[^a-z0-9]+/g, ".")}.${x.year}.1080p.BluRay.x264-GRP.mkv`, to: x.file.path });
    if (x.file && x.id === 5) plan.files.push({ from: `${plan.path}/${x.title.toLowerCase().replace(/[^a-z0-9]+/g, ".")}.${x.year}.1080p.BluRay.x264-GRP.en.srt`, to: x.file.path.replace(/\.mkv$/, ".en.srt") });
    if (x.id === 8) plan.problems.push(`${x.path} (Director's Cut) already exists`);
  } else if (x.id === state.series[0].id) {
    plan.new_path = `${x.path} (${x.year})`;
    for (const ep of (x.seasons?.[0]?.episodes ?? []).filter((e) => e.file).slice(0, 4)) {
      const code = `S${String(ep.season).padStart(2, "0")}E${String(ep.episode).padStart(2, "0")}`;
      plan.files.push({ from: `${x.path}/Season ${ep.season}/${x.title.replace(/ /g, ".")}.${code}.720p.HDTV.mkv`, to: `${plan.new_path}/Season 01/${x.title} - ${code} - ${ep.title} HDTV-720p.mkv` });
    }
  }
  return plan;
}
function applyRename(media_type, ids) {
  for (const i of ids) renamed.add(`${media_type}:${i}`);
  return { renamed: ids.length, failed: [] };
}

let mockDuplicates = [
  { path: "/data/media/movies/Zombieland 2009 (1080p x265 Joy).mkv", name: "Zombieland 2009 (1080p x265 Joy).mkv", media_type: "movie", is_dir: false, size: 2.1e9, videos: 1, quality: "Bluray-1080p", better: false,
    kept: { id: 2, title: "Zombieland (2009)", path: "/data/media/movies/Zombieland (2009)", file_path: "/data/media/movies/Zombieland (2009)/Zombieland (2009) Remux-2160p.mkv", size: 58e9, quality: "Remux-2160p", file_name: "Zombieland (2009) Remux-2160p.mkv" } },
  { path: "/data/media/movies/2010 The Year We Make Contact (1984) BDrip x265 ENG-ITA Aac subs - L'anno Del Contatto -Shiv@.mkv", name: "2010 The Year We Make Contact (1984) BDrip x265 ENG-ITA Aac subs - L'anno Del Contatto -Shiv@.mkv", media_type: "movie", is_dir: false, size: 1.6e9, videos: 1, quality: "Bluray-1080p", better: false,
    kept: { id: 4, title: "2010 (1984)", path: "/data/media/movies/2010 (1984)", file_path: null, size: 4.6e9, quality: "WEBDL-2160p", file_name: "2010 (1984) WEBDL-2160p.mkv" } },
  { path: "/data/media/movies/Amélie (2001)", name: "Amélie (2001)", media_type: "movie", is_dir: true, size: 6e9, videos: 1, quality: "Bluray-1080p", better: false,
    kept: { id: 5, title: "Amélie (2001)", path: "/data/media/movies/Amelie (2001)", file_path: "/data/media/movies/Amelie (2001)/Amelie (2001) Bluray-2160p.mkv", size: 1.4e9, quality: "Bluray-2160p", file_name: "Amelie (2001) Bluray-2160p.mkv" } },
  { path: "/data/media/movies/X-Men.2000.4K.HDR.2160p.BDRip", name: "X-Men.2000.4K.HDR.2160p.BDRip", media_type: "movie", is_dir: true, size: 21e9, videos: 1, quality: "Bluray-2160p", better: true,
    kept: { id: 3, title: "X-Men (2000)", path: "/data/media/movies/X-Men (2000)", file_path: "/data/media/movies/X-Men (2000)/X-Men (2000) Bluray-1080p.mkv", size: 9e9, quality: "Bluray-1080p", file_name: "X-Men (2000) Bluray-1080p.mkv" } },
  { path: "/data/media/tv/The Office US", name: "The Office US", media_type: "tv", is_dir: true, size: 120e9, videos: 201, quality: "WEBDL-720p", better: false,
    kept: { id: 1, title: "The Office", path: "/data/media/tv/The Office (2005)", file_path: null, size: 240e9, quality: null, file_name: "The Office (2005)" } },
];

// Libraries (see libraries.rs): the built-ins, with root folders for Movies, TV and Anime Movies.
let mockLibraries = [
  { id: 1, name: "Movies", slug: "movies", kind: "movie", icon: "movies", position: 100, is_default: true, anime: false, quality_profile_id: null, rules: [], built_in: true },
  { id: 2, name: "Series", slug: "series", kind: "tv", icon: "tv", position: 100, is_default: true, anime: false, quality_profile_id: null, rules: [], built_in: true },
  { id: 3, name: "Anime Movies", slug: "anime-movies", kind: "movie", icon: "star", position: 10, is_default: false, anime: false, quality_profile_id: 2, rules: [{ genres: ["Animation"], languages: ["ja"], keywords: [], certifications: [] }], built_in: true },
  { id: 4, name: "Anime Series", slug: "anime-series", kind: "tv", icon: "star", position: 10, is_default: false, anime: true, quality_profile_id: null, rules: [{ genres: ["Animation"], languages: ["ja"], keywords: [], certifications: [] }], built_in: true },
  { id: 5, name: "Kids Movies", slug: "kids-movies", kind: "movie", icon: "kids", position: 20, is_default: false, anime: false, quality_profile_id: null, rules: [{ genres: ["Family"], languages: [], keywords: [], certifications: ["G", "PG"] }], built_in: true },
  { id: 6, name: "Concerts & Stand-up", slug: "concerts", kind: "movie", icon: "disc", position: 25, is_default: false, anime: false, quality_profile_id: null, rules: [{ genres: ["Music"], languages: [], keywords: ["concert"], certifications: [] }, { genres: [], languages: [], keywords: ["stand-up comedy"], certifications: [] }], built_in: true },
];
function librariesView() {
  return [...mockLibraries].sort((a, b) => a.position - b.position || a.name.localeCompare(b.name)).map((l) => ({ ...l, root_folders: state.rootfolders.filter((r) => r.library_id === l.id) }));
}
function mockMove(kind, item, libraryId, preview, res) {
  const lib = mockLibraries.find((l) => l.id === libraryId && l.kind === kind);
  const root = lib && state.rootfolders.find((r) => r.library_id === lib.id);
  if (!root) return fail(res, 400, `${lib?.name ?? "That library"} has no root folder yet (Settings → Libraries)`);
  const from = mockLibraries.find((l) => state.rootfolders.some((r) => r.id === item.root_folder_id && r.library_id === l.id));
  const newPath = `${root.path}/${item.path.split("/").pop()}`;
  if (preview) return send(res, 200, { media_type: kind, id: item.id, title: item.title, from_library: from?.name ?? null, library_id: lib.id, to_library: lib.name, path: item.path, new_path: newPath, file: null });
  item.root_folder_id = root.id;
  item.path = newPath;
  return send(res, 200, { moved: 1, failed: [] });
}
