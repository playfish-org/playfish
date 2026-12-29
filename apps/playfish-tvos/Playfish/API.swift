// apps/playfish-tvos/Playfish/API.swift
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// The Apple TV app's client for Playfish's API, with the models it decodes.

import Foundation

/// Playfish's API (the same one its web app uses), signed in with a session cookie that
/// URLSession.shared keeps, so pictures and videos load with it too.
struct API {
    let base: URL

    struct Failure: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    /// So Now playing says "Playfish on Apple TV".
    static let userAgent: String = {
        let v = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
        let os = ProcessInfo.processInfo.operatingSystemVersion
        return "Playfish/\(v) (Apple TV; tvOS \(os.majorVersion).\(os.minorVersion))"
    }()

    func url(_ path: String) -> URL { URL(string: base.absoluteString + "/api" + path)! }

    private func send(_ method: String, _ path: String, body: Encodable? = nil) async throws -> Data {
        var req = URLRequest(url: url(path))
        req.httpMethod = method
        req.timeoutInterval = 30
        req.setValue(API.userAgent, forHTTPHeaderField: "User-Agent")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            let e = JSONEncoder()
            e.keyEncodingStrategy = .convertToSnakeCase
            req.httpBody = try e.encode(AnyEncodable(body))
        }
        let (data, resp) = try await URLSession.shared.data(for: req)
        let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let message = (try? JSONDecoder().decode([String: String].self, from: data))?["error"] ?? "Playfish answered \(status)"
            throw Failure(message: message)
        }
        return data
    }

    func get<T: Decodable>(_ path: String) async throws -> T {
        try API.decoder.decode(T.self, from: try await send("GET", path))
    }

    func post<T: Decodable>(_ path: String, _ body: Encodable) async throws -> T {
        try API.decoder.decode(T.self, from: try await send("POST", path, body: body))
    }

    func call(_ method: String, _ path: String, _ body: Encodable? = nil) async throws {
        _ = try await send(method, path, body: body)
    }

    /// A picture through Playfish's cache, about `width` pixels wide.
    func image(_ source: String?, width: Int) -> URL? {
        guard let source, !source.isEmpty else { return nil }
        if source.hasPrefix("/api/") { return URL(string: base.absoluteString + source + (source.contains("?") ? "&" : "?") + "w=\(width)") }
        var c = URLComponents(url: url("/img"), resolvingAgainstBaseURL: false)!
        c.queryItems = [URLQueryItem(name: "u", value: source), URLQueryItem(name: "w", value: String(width))]
        return c.url
    }

    /// The session cookie, for AVPlayer (which keeps its own).
    var cookies: [HTTPCookie] { HTTPCookieStorage.shared.cookies(for: base) ?? [] }
}

private struct AnyEncodable: Encodable {
    let value: Encodable
    init(_ value: Encodable) { self.value = value }
    func encode(to encoder: Encoder) throws { try value.encode(to: encoder) }
}

// MARK: - What Playfish answers (only the parts the app uses)

struct Status: Decodable {
    let configured: Bool
    let user: User?
    let needsProfile: Bool
}

struct User: Decodable {
    let userId: Int
    let username: String
    let role: String
    let main: Bool
    let color: String
}

struct Profile: Decodable, Identifiable {
    let id: Int
    let name: String
    let color: String
    let hasPin: Bool
    let main: Bool
}

struct RootFolder: Decodable { let id: Int }

struct Library: Decodable, Identifiable {
    let id: Int
    let name: String
    let slug: String
    let kind: String
    let rootFolders: [RootFolder]
    /// Its titles are on Home (Playfish's setting; older servers don't say: yes).
    let onHome: Bool?
}

struct MediaFile: Decodable { let path: String }

struct Movie: Decodable, Identifiable {
    let id: Int
    let title: String
    let year: Int?
    let overview: String
    let posterUrl: String?
    let backdropUrl: String?
    let rootFolderId: Int
    let file: MediaFile?
    let addedAt: String
    let genres: [String]
    let certification: String?
}

struct Series: Decodable, Identifiable {
    let id: Int
    let title: String
    let year: Int?
    let overview: String
    let posterUrl: String?
    let backdropUrl: String?
    let rootFolderId: Int
    let episodeFileCount: Int
    let addedAt: String
    let genres: [String]
}

struct Episode: Decodable, Identifiable {
    let id: Int
    let seriesId: Int
    let season: Int
    let episode: Int
    let title: String
    let overview: String
    let airDate: String?
    let file: MediaFile?

    var code: String { String(format: "S%02dE%02d", season, episode) }
}

struct SeasonGroup: Decodable {
    let season: Int
    let episodes: [Episode]
}

struct SeriesDetail: Decodable {
    let id: Int
    let title: String
    let year: Int?
    let overview: String
    let posterUrl: String?
    let backdropUrl: String?
    let genres: [String]
    let seasons: [SeasonGroup]

    /// Episodes on disk, in order (specials last).
    var playable: [Episode] {
        seasons.flatMap(\.episodes).filter { $0.file != nil }.sorted {
            let (a, b) = ($0.season == 0 ? 999 : $0.season, $1.season == 0 ? 999 : $1.season)
            return a != b ? a < b : $0.episode < $1.episode
        }
    }
}

struct Progress: Decodable {
    let kind: String
    let itemId: Int
    let position: Double
    let duration: Double
    let watched: Bool
    let title: String
    let subtitle: String
    let posterUrl: String?
    let seriesId: Int?
}

struct NextUp: Decodable {
    let seriesId: Int
    let seriesTitle: String
    let posterUrl: String?
    let episode: Episode
}

struct PlaybackInfo: Decodable {
    let mode: String
    let url: String
    let session: String?
    let start: Double
    let duration: Double
    let summary: String
}

struct Span: Decodable {
    let start: Double
    let end: Double
}

struct Markers: Decodable {
    let intro: Span?
    let credits: Span?
    let pending: Bool
}

/// Something to play: a movie or an episode, with what Continue watching shows for it.
struct Playable: Identifiable, Hashable {
    let kind: String
    let itemId: Int
    let title: String
    let subtitle: String
    let posterUrl: String?
    let seriesId: Int?
    var id: String { "\(kind):\(itemId)" }
}
