// apps/playfish-tvos/Playfish/Views/Player.swift
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Apple TV player: a movie or episode full screen in Apple's player, then what is next.

import AVKit
import SwiftUI

/// Plays a movie or an episode full screen in Apple's player, then whatever comes next.
struct PlayerScreen: View {
    @Environment(\.dismiss) private var dismiss
    let item: Playable
    let queue: [Playable]
    var fromStart = false
    @State private var current: Playable?
    @State private var remaining: [Playable] = []

    var body: some View {
        PlayerController(
            item: current ?? item,
            fromStart: current == nil ? fromStart : true,
            next: (current == nil ? queue : remaining).first,
            onEnded: advance
        )
        .ignoresSafeArea()
        .onAppear { remaining = queue }
    }

    private func advance() {
        let rest = current == nil ? queue : remaining
        guard let next = rest.first else { dismiss(); return }
        remaining = Array(rest.dropFirst())
        current = next
    }
}

/// What Apple TV decodes itself (so Playfish repackages rather than converts).
private struct Caps: Encodable {
    let h264 = true, hevc = true, vp9 = false, av1 = false, ac3 = true, eac3 = true, flac = true, opus = false
}

private struct PlaybackRequest: Encodable {
    let start: Double
    let caps = Caps()
}

private struct SaveProgress: Encodable {
    let position: Double
    let duration: Double
    let paused: Bool
    let title: String
    let subtitle: String
    let posterUrl: String?
    let seriesId: Int?
}

struct PlayerController: UIViewControllerRepresentable {
    @EnvironmentObject var model: AppModel
    let item: Playable
    let fromStart: Bool
    let next: Playable?
    let onEnded: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let vc = AVPlayerViewController()
        vc.player = context.coordinator.player
        context.coordinator.vc = vc
        context.coordinator.onEnded = onEnded
        context.coordinator.next = next
        if let api = model.api { context.coordinator.load(item, fromStart: fromStart, api: api) }
        return vc
    }

    func updateUIViewController(_ vc: AVPlayerViewController, context: Context) {
        let c = context.coordinator
        c.onEnded = onEnded
        c.next = next
        if c.item?.id != item.id, let api = model.api { c.load(item, fromStart: fromStart, api: api) }
    }

    static func dismantleUIViewController(_ vc: AVPlayerViewController, coordinator: Coordinator) {
        coordinator.stop()
    }

    @MainActor
    final class Coordinator: NSObject {
        let player = AVPlayer()
        weak var vc: AVPlayerViewController?
        var item: Playable?
        var next: Playable?
        var onEnded: () -> Void = {}
        private var api: API?
        private var info: PlaybackInfo?
        private var markers: Markers?
        private var observer: Any?
        private var lastSave = Date.distantPast
        private var ended: NSObjectProtocol?

        /// Where in the film the player is (a converted stream starts at `info.start`).
        private var filmTime: Double {
            let t = player.currentTime().seconds
            return (t.isFinite ? t : 0) + (info?.mode == "hls" ? info?.start ?? 0 : 0)
        }

        func load(_ item: Playable, fromStart: Bool, api: API) {
            stop()
            self.item = item
            self.api = api
            Task {
                do {
                    // Resume where this person was (unless asked not to).
                    var start = 0.0
                    if !fromStart, let p: Progress? = try? await api.get("/progress/\(item.kind)/\(item.itemId)"), let p, !p.watched, p.position >= 30, p.position < p.duration - 30 {
                        start = p.position
                    }
                    let info: PlaybackInfo = try await api.post("/playback/\(item.kind)/\(item.itemId)", PlaybackRequest(start: start))
                    self.info = info
                    let asset = AVURLAsset(url: URL(string: api.base.absoluteString + info.url)!, options: [AVURLAssetHTTPCookiesKey: api.cookies, AVURLAssetHTTPUserAgentKey: API.userAgent])
                    let playerItem = AVPlayerItem(asset: asset)
                    playerItem.externalMetadata = metadata(item, info)
                    player.replaceCurrentItem(with: playerItem)
                    if info.mode == "direct" && start > 0 {
                        await player.seek(to: CMTime(seconds: start, preferredTimescale: 600))
                    }
                    player.play()
                    watch(playerItem)
                    markers = try? await api.get("/markers/\(item.kind)/\(item.itemId)")
                } catch {
                    show(error.localizedDescription)
                }
            }
        }

        /// Title and episode for the player's info panel.
        private func metadata(_ item: Playable, _ info: PlaybackInfo) -> [AVMetadataItem] {
            func entry(_ id: AVMetadataIdentifier, _ value: String) -> AVMetadataItem {
                let m = AVMutableMetadataItem()
                m.identifier = id
                m.value = value as NSString
                m.extendedLanguageTag = "und"
                return m
            }
            var items = [entry(.commonIdentifierTitle, item.title)]
            if !item.subtitle.isEmpty { items.append(entry(.iTunesMetadataTrackSubTitle, item.subtitle)) }
            if info.mode == "hls" { items.append(entry(.commonIdentifierDescription, info.summary)) }
            return items
        }

        private func watch(_ playerItem: AVPlayerItem) {
            observer = player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 1, preferredTimescale: 2), queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.tick() }
            }
            ended = NotificationCenter.default.addObserver(forName: AVPlayerItem.didPlayToEndTimeNotification, object: playerItem, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.save()
                    self?.onEnded()
                }
            }
        }

        /// Every second: the Skip buttons, and the position every ten.
        private func tick() {
            let t = filmTime
            var actions: [UIAction] = []
            if let intro = markers?.intro, t >= intro.start, t < intro.end - 2 {
                actions.append(UIAction(title: "Skip Intro", image: UIImage(systemName: "forward.end.fill")) { [weak self] _ in self?.seek(toFilm: intro.end) })
            } else if let credits = markers?.credits, t >= credits.start, t < credits.end - 2 {
                if next != nil {
                    actions.append(UIAction(title: "Next Episode", image: UIImage(systemName: "forward.end.fill")) { [weak self] _ in self?.onEnded() })
                } else {
                    actions.append(UIAction(title: "Skip Credits", image: UIImage(systemName: "forward.end.fill")) { [weak self] _ in self?.seek(toFilm: credits.end - 1) })
                }
            }
            if vc?.contextualActions.map(\.title) != actions.map(\.title) { vc?.contextualActions = actions }
            if Date().timeIntervalSince(lastSave) > 10 { save() }
        }

        private func seek(toFilm t: Double) {
            let rel = t - (info?.mode == "hls" ? info?.start ?? 0 : 0)
            player.seek(to: CMTime(seconds: max(0, rel), preferredTimescale: 600))
        }

        private func save() {
            guard let api, let item, let info, info.duration > 0 else { return }
            let position = filmTime
            guard position >= 1 else { return }
            lastSave = Date()
            let body = SaveProgress(position: position, duration: info.duration, paused: player.timeControlStatus != .playing, title: item.title, subtitle: item.subtitle, posterUrl: item.posterUrl, seriesId: item.seriesId)
            Task { try? await api.call("PUT", "/progress/\(item.kind)/\(item.itemId)", body) }
        }

        func stop() {
            save()
            if let observer { player.removeTimeObserver(observer) }
            observer = nil
            if let ended { NotificationCenter.default.removeObserver(ended) }
            ended = nil
            player.pause()
            if let api, let session = info?.session {
                Task { try? await api.call("DELETE", "/hls/\(session)") }
            }
            info = nil
            markers = nil
        }

        private func show(_ message: String) {
            let alert = UIAlertController(title: "This won't play", message: message, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "OK", style: .default))
            vc?.present(alert, animated: true)
        }
    }
}
