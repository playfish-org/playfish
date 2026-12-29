// apps/playfish-tvos/Playfish/Views/Browse.swift
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Apple TV screens for browsing: Home, libraries, film and series pages and Settings.

import SwiftUI

/// What there is to watch: Home, each movie and series library, and Settings, along the top.
struct MainView: View {
    @EnvironmentObject var model: AppModel
    @StateObject private var store = Store()

    var body: some View {
        TabView {
            NavigationStack { HomeView() }.tabItem { Text("Home") }
            ForEach(store.libraries.filter { $0.kind == "movie" || $0.kind == "tv" }) { lib in
                NavigationStack { LibraryView(library: lib) }.tabItem { Text(lib.name) }
            }
            NavigationStack { SettingsView() }.tabItem { Text("Settings") }
        }
        .environmentObject(store)
        .task { if let api = model.api { await store.load(api) } }
    }
}

/// The library lists, and the person's progress (for Continue watching and watched marks).
@MainActor
final class Store: ObservableObject {
    @Published var libraries: [Library] = []
    @Published var movies: [Movie] = []
    @Published var series: [Series] = []
    @Published var progress: [String: Progress] = [:]
    @Published var continueWatching: [Progress] = []
    @Published var nextUp: [NextUp] = []

    func load(_ api: API) async {
        async let l: [Library] = api.get("/libraries")
        async let m: [Movie] = api.get("/movies")
        async let s: [Series] = api.get("/series")
        libraries = (try? await l) ?? []
        movies = (try? await m) ?? []
        series = (try? await s) ?? []
        await loadProgress(api)
    }

    func loadProgress(_ api: API) async {
        async let all: [Progress] = api.get("/progress/all")
        async let cont: [Progress] = api.get("/progress")
        async let next: [NextUp] = api.get("/next-up")
        progress = Dictionary(((try? await all) ?? []).map { ("\($0.kind):\($0.itemId)", $0) }, uniquingKeysWith: { a, _ in a })
        continueWatching = (try? await cont) ?? []
        nextUp = (try? await next) ?? []
    }

    /// Movies and series for Home's rows: not those of libraries kept off Home.
    var homeMovies: [Movie] { onHome(movies, folder: \.rootFolderId) }
    var homeSeries: [Series] { onHome(series, folder: \.rootFolderId) }

    private func onHome<T>(_ items: [T], folder: (T) -> Int) -> [T] {
        let off = Set(libraries.filter { $0.onHome == false }.flatMap { $0.rootFolders.map(\.id) })
        return off.isEmpty ? items : items.filter { !off.contains(folder($0)) }
    }

    func inLibrary<T>(_ lib: Library, _ items: [T], folder: (T) -> Int) -> [T] {
        let folders = Set(lib.rootFolders.map(\.id))
        return items.filter { folders.contains(folder($0)) }
    }
}

/// A poster you can pick.
struct PosterCard: View {
    @EnvironmentObject var model: AppModel
    let title: String
    let subtitle: String
    let poster: String?
    var progress: Double? = nil
    var watched = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            AsyncImage(url: model.api?.image(poster, width: 300)) { img in
                img.resizable().aspectRatio(2 / 3, contentMode: .fill)
            } placeholder: {
                Rectangle().fill(.gray.opacity(0.25)).overlay(Text(title).font(.caption).padding())
            }
            .frame(width: 240, height: 360)
            .clipped()
            .overlay(alignment: .bottom) {
                if let progress, progress > 0 {
                    GeometryReader { g in
                        Rectangle().fill(AppModel.accent).frame(width: g.size.width * min(progress, 1), height: 6)
                    }
                    .frame(height: 6)
                }
            }
            .overlay(alignment: .topTrailing) {
                if watched {
                    Image(systemName: "checkmark.circle.fill").font(.title2).foregroundStyle(AppModel.accent).padding(8)
                }
            }
            Text(title).font(.callout).lineLimit(1).frame(width: 240, alignment: .leading)
            Text(subtitle).font(.caption).foregroundStyle(.secondary).lineLimit(1).frame(width: 240, alignment: .leading)
        }
    }
}

struct Shelf<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            Text(title).font(.title3).bold().padding(.leading, 60)
            ScrollView(.horizontal) {
                LazyHStack(spacing: 40) { content }.padding(.horizontal, 60).padding(.vertical, 30)
            }
            .scrollClipDisabled()
        }
    }
}

struct HomeView: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var store: Store
    @State private var playing: Playable?
    @State private var openMovie: Int?
    @State private var openSeries: SeriesRef?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 40) {
                if !store.continueWatching.isEmpty {
                    Shelf(title: "Continue watching") {
                        ForEach(store.continueWatching, id: \.itemId) { p in
                            Button {
                                playing = Playable(kind: p.kind, itemId: p.itemId, title: p.title, subtitle: p.subtitle, posterUrl: p.posterUrl, seriesId: p.seriesId)
                            } label: {
                                PosterCard(title: p.title, subtitle: p.subtitle, poster: p.posterUrl, progress: p.duration > 0 ? p.position / p.duration : nil)
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
                if !store.nextUp.isEmpty {
                    Shelf(title: "Next up") {
                        ForEach(store.nextUp, id: \.seriesId) { n in
                            Button {
                                playing = Playable(kind: "episode", itemId: n.episode.id, title: n.seriesTitle, subtitle: "\(n.episode.code) · \(n.episode.title)", posterUrl: n.posterUrl, seriesId: n.seriesId)
                            } label: {
                                PosterCard(title: n.seriesTitle, subtitle: "\(n.episode.code) · \(n.episode.title)", poster: n.posterUrl)
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                }
                Shelf(title: "Recently added movies") {
                    ForEach(store.homeMovies.filter { $0.file != nil }.sorted { $0.addedAt > $1.addedAt }.prefix(20)) { m in
                        NavigationLink(value: m.id) {
                            PosterCard(title: m.title, subtitle: m.year.map(String.init) ?? "", poster: m.posterUrl, watched: store.progress["movie:\(m.id)"]?.watched ?? false)
                        }
                        .buttonStyle(.borderless)
                    }
                }
                Shelf(title: "Recently added series") {
                    ForEach(store.homeSeries.filter { $0.episodeFileCount > 0 }.sorted { $0.addedAt > $1.addedAt }.prefix(20)) { s in
                        NavigationLink(value: SeriesRef(id: s.id)) {
                            PosterCard(title: s.title, subtitle: "\(s.episodeFileCount) episodes", poster: s.posterUrl)
                        }
                        .buttonStyle(.borderless)
                    }
                }
            }
            .padding(.vertical, 40)
        }
        .navigationDestination(for: Int.self) { id in MovieView(id: id) }
        .navigationDestination(for: SeriesRef.self) { ref in SeriesView(id: ref.id) }
        .fullScreenCover(item: $playing, onDismiss: reload) { p in PlayerScreen(item: p, queue: []) }
        .onAppear(perform: reload)
        .navigationDestination(item: $openMovie) { id in MovieView(id: id) }
        .navigationDestination(item: $openSeries) { ref in SeriesView(id: ref.id) }
        #if DEBUG
        .task {
            // For testing: open a page at launch ("-PlayfishOpen movie:12" or "series:3").
            if let what = UserDefaults.standard.string(forKey: "PlayfishOpen") {
                let parts = what.split(separator: ":")
                if parts.count == 2, let id = Int(parts[1]) {
                    if parts[0] == "movie" { openMovie = id } else { openSeries = SeriesRef(id: id) }
                }
            }
            // For testing: play something at launch ("-PlayfishPlay episode:123").
            if let what = UserDefaults.standard.string(forKey: "PlayfishPlay"), playing == nil {
                let parts = what.split(separator: ":")
                if parts.count == 2, let id = Int(parts[1]) {
                    playing = Playable(kind: String(parts[0]), itemId: id, title: "Test", subtitle: what, posterUrl: nil, seriesId: nil)
                }
            }
        }
        #endif
    }

    private func reload() {
        Task { if let api = model.api { await store.loadProgress(api) } }
    }
}

struct SeriesRef: Hashable { let id: Int }

struct LibraryView: View {
    @EnvironmentObject var store: Store
    let library: Library
    private let columns = [GridItem(.adaptive(minimum: 240), spacing: 50)]

    var body: some View {
        ScrollView {
            LazyVGrid(columns: columns, spacing: 60) {
                if library.kind == "movie" {
                    ForEach(store.inLibrary(library, store.movies, folder: \.rootFolderId).filter { $0.file != nil }.sorted { $0.title < $1.title }) { m in
                        NavigationLink(value: m.id) {
                            PosterCard(title: m.title, subtitle: m.year.map(String.init) ?? "", poster: m.posterUrl, watched: store.progress["movie:\(m.id)"]?.watched ?? false)
                        }
                        .buttonStyle(.borderless)
                    }
                } else {
                    ForEach(store.inLibrary(library, store.series, folder: \.rootFolderId).filter { $0.episodeFileCount > 0 }.sorted { $0.title < $1.title }) { s in
                        NavigationLink(value: SeriesRef(id: s.id)) {
                            PosterCard(title: s.title, subtitle: "\(s.episodeFileCount) episodes", poster: s.posterUrl)
                        }
                        .buttonStyle(.borderless)
                    }
                }
            }
            .padding(60)
        }
        .navigationDestination(for: Int.self) { id in MovieView(id: id) }
        .navigationDestination(for: SeriesRef.self) { ref in SeriesView(id: ref.id) }
    }
}

/// A backdrop behind a page's content.
struct Backdrop: View {
    @EnvironmentObject var model: AppModel
    let url: String?

    var body: some View {
        AsyncImage(url: model.api?.image(url, width: 1280)) { img in
            img.resizable().aspectRatio(contentMode: .fill)
        } placeholder: { Color.black }
        .overlay(LinearGradient(colors: [.black.opacity(0.35), .black.opacity(0.95)], startPoint: .top, endPoint: .bottom))
        .ignoresSafeArea()
    }
}

func clock(_ seconds: Double) -> String {
    let s = Int(seconds)
    return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
}

struct MovieView: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var store: Store
    let id: Int
    @State private var movie: Movie?
    @State private var playing: Playable?
    @State private var fromStart = false

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            Backdrop(url: movie?.backdropUrl)
            if let m = movie {
                let p = store.progress["movie:\(m.id)"]
                let resume = p.map { !$0.watched && $0.position >= 30 } ?? false
                VStack(alignment: .leading, spacing: 24) {
                    Text(m.title).font(.system(size: 64, weight: .bold))
                    Text([m.year.map(String.init), m.certification, m.genres.prefix(3).joined(separator: ", ")].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                        .foregroundStyle(.secondary)
                    Text(m.overview).lineLimit(4).frame(maxWidth: 1100, alignment: .leading)
                    HStack(spacing: 30) {
                        Button {
                            fromStart = false
                            playing = Playable(kind: "movie", itemId: m.id, title: m.title, subtitle: m.year.map(String.init) ?? "", posterUrl: m.posterUrl, seriesId: nil)
                        } label: { Label(resume ? "Resume from \(clock(p!.position))" : "Play", systemImage: "play.fill") }
                        if resume {
                            Button {
                                fromStart = true
                                playing = Playable(kind: "movie", itemId: m.id, title: m.title, subtitle: m.year.map(String.init) ?? "", posterUrl: m.posterUrl, seriesId: nil)
                            } label: { Label("From the start", systemImage: "backward.end.fill") }
                        }
                    }
                }
                .padding(80)
            }
        }
        .task { movie = try? await model.api?.get("/movies/\(id)") }
        .fullScreenCover(item: $playing, onDismiss: { Task { if let api = model.api { await store.loadProgress(api) } } }) { p in
            PlayerScreen(item: p, queue: [], fromStart: fromStart)
        }
    }
}

struct SeriesView: View {
    @EnvironmentObject var model: AppModel
    @EnvironmentObject var store: Store
    let id: Int
    @State private var detail: SeriesDetail?
    @State private var season = 1
    @State private var playing: Playable?

    var body: some View {
        ZStack(alignment: .topLeading) {
            Backdrop(url: detail?.backdropUrl)
            if let d = detail {
                let eps = d.playable
                let seasons = Array(Set(eps.map(\.season))).sorted { ($0 == 0 ? 999 : $0) < ($1 == 0 ? 999 : $1) }
                ScrollView {
                    VStack(alignment: .leading, spacing: 30) {
                        Text(d.title).font(.system(size: 60, weight: .bold))
                        Text(d.overview).lineLimit(3).foregroundStyle(.secondary).frame(maxWidth: 1200, alignment: .leading)
                        // Carry on: the episode in progress, else the first not watched.
                        let main = eps.filter { $0.season > 0 }
                        let progressOf = { (e: Episode) in store.progress["episode:\(e.id)"] }
                        if let next = main.first(where: { progressOf($0).map { !$0.watched } ?? false }) ?? main.first(where: { progressOf($0)?.watched != true }) {
                            Button {
                                playing = Playable(kind: "episode", itemId: next.id, title: d.title, subtitle: "\(next.code) · \(next.title)", posterUrl: d.posterUrl, seriesId: d.id)
                            } label: {
                                Label("\(progressOf(next) == nil ? "Play" : "Resume") \(next.code)", systemImage: "play.fill")
                            }
                        }
                        if seasons.count > 1 {
                            ScrollView(.horizontal) {
                                HStack(spacing: 20) {
                                    ForEach(seasons, id: \.self) { s in
                                        Button(s == 0 ? "Specials" : "Season \(s)") { season = s }
                                            .tint(s == season ? AppModel.accent : nil)
                                    }
                                }
                                .padding(.vertical, 20)
                            }
                            .scrollClipDisabled()
                        }
                        ForEach(eps.filter { $0.season == season }) { e in
                            let p = store.progress["episode:\(e.id)"]
                            Button {
                                playing = Playable(kind: "episode", itemId: e.id, title: d.title, subtitle: "\(e.code) · \(e.title)", posterUrl: d.posterUrl, seriesId: d.id)
                            } label: {
                                HStack(alignment: .top, spacing: 30) {
                                    Text(e.code).foregroundStyle(.secondary).frame(width: 150, alignment: .leading)
                                    VStack(alignment: .leading, spacing: 6) {
                                        Text(e.title.isEmpty ? "Episode \(e.episode)" : e.title).bold()
                                        Text(e.overview).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                                    }
                                    Spacer()
                                    if p?.watched == true {
                                        Image(systemName: "checkmark.circle.fill").foregroundStyle(AppModel.accent)
                                    } else if let p, p.position >= 30 {
                                        Text("\(clock(p.position)) of \(clock(p.duration))").font(.caption).foregroundStyle(.secondary)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                    }
                    .padding(80)
                }
            }
        }
        .task {
            detail = try? await model.api?.get("/series/\(id)")
            if let d = detail {
                // Start on the season of the next episode to watch.
                let eps = d.playable
                let next = eps.first { store.progress["episode:\($0.id)"]?.watched != true }
                season = next?.season ?? eps.first?.season ?? 1
            }
        }
        .fullScreenCover(item: $playing, onDismiss: { Task { if let api = model.api { await store.loadProgress(api) } } }) { p in
            PlayerScreen(item: p, queue: queue(after: p))
        }
    }

    /// What plays after this episode (the rest of the series, in order).
    private func queue(after p: Playable) -> [Playable] {
        guard let d = detail else { return [] }
        let eps = d.playable.filter { $0.season > 0 }
        guard let i = eps.firstIndex(where: { $0.id == p.itemId }) else { return [] }
        return eps.dropFirst(i + 1).map { Playable(kind: "episode", itemId: $0.id, title: d.title, subtitle: "\($0.code) · \($0.title)", posterUrl: d.posterUrl, seriesId: d.id) }
    }
}

struct SettingsView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 30) {
            Text("Settings").font(.largeTitle).bold()
            if let u = model.user {
                HStack(spacing: 24) {
                    Avatar(name: u.username, color: u.color, size: 80)
                    Text("Watching as \(u.username)")
                }
            }
            Text("Playfish at \(model.api?.base.absoluteString ?? "")").foregroundStyle(.secondary)
            Button("Switch profile") { model.phase = .pickProfile }
            Button("Sign out") { Task { await model.signOut() } }
            Button("Change server") { model.changeServer() }
        }
        .padding(80)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
