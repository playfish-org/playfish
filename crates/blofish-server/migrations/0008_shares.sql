-- NFS/SMB shares that argus-mount keeps mounted at /shares/<name> (Settings → Storage).
CREATE TABLE shares (
    name TEXT PRIMARY KEY,
    kind TEXT NOT NULL,            -- nfs | smb
    server TEXT NOT NULL,
    path TEXT NOT NULL,            -- NFS export, or SMB share[/folder]
    options TEXT NOT NULL DEFAULT '',
    username TEXT NOT NULL DEFAULT '',
    password TEXT NOT NULL DEFAULT '',
    domain TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
