// apps/playfish-tvos/Playfish/App.swift
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Apple TV app entry point and the state of the app: server, sign-in and profile.

import SwiftUI

@main
struct PlayfishApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(model)
                .preferredColorScheme(.dark)
        }
    }
}

/// Where the app is: which server, whether someone is signed in, and as which profile.
@MainActor
final class AppModel: ObservableObject {
    enum Phase { case loading, setup, signIn, pickProfile, ready }

    @Published var phase: Phase = .loading
    @Published var user: User?
    @Published var problem: String?
    @Published private(set) var api: API?

    static let accent = Color(red: 0.235, green: 0.784, blue: 0.753)
    private let defaults = UserDefaults.standard

    init() {
        if let saved = defaults.string(forKey: "server"), let url = URL(string: saved) {
            api = API(base: url)
            #if DEBUG
            // For testing: a session token from the launch arguments ("-PlayfishSession <token>").
            if let token = defaults.string(forKey: "PlayfishSession"), let host = url.host,
               let cookie = HTTPCookie(properties: [.name: "playfish_session", .value: token, .domain: host, .path: "/"]) {
                HTTPCookieStorage.shared.setCookie(cookie)
            }
            #endif
            Task { await refresh() }
        } else {
            phase = .setup
        }
    }

    /// Asks Playfish who's signed in, and goes where that leads.
    func refresh() async {
        guard let api else { phase = .setup; return }
        do {
            let s: Status = try await api.get("/status")
            user = s.user
            problem = nil
            if !s.configured {
                problem = "Playfish isn't connected to Blofish yet: set it up in a browser first."
                phase = .setup
            } else if s.user == nil {
                phase = .signIn
            } else if s.needsProfile {
                phase = .pickProfile
            } else {
                phase = .ready
            }
        } catch {
            problem = "Can't reach Playfish at \(api.base.absoluteString): \(error.localizedDescription)"
            phase = .setup
        }
    }

    /// "192.168.1.10:7980" → "http://192.168.1.10:7980", checked and kept.
    func connect(_ address: String) async {
        var s = address.trimmingCharacters(in: .whitespacesAndNewlines)
        while s.hasSuffix("/") { s.removeLast() }
        if !s.hasPrefix("http://") && !s.hasPrefix("https://") { s = "http://" + s }
        guard let url = URL(string: s), url.host != nil else { problem = "That isn't an address."; return }
        api = API(base: url)
        defaults.set(s, forKey: "server")
        await refresh()
    }

    func signIn(username: String, password: String) async {
        guard let api else { return }
        do {
            struct Credentials: Encodable { let username: String; let password: String }
            let _: User = try await api.post("/auth/login", Credentials(username: username, password: password))
            await refresh()
        } catch {
            problem = error.localizedDescription
        }
    }

    func switchProfile(_ id: Int, pin: String) async throws {
        guard let api else { return }
        struct Pin: Encodable { let pin: String }
        try await api.call("POST", "/profiles/\(id)/switch", Pin(pin: pin))
        await refresh()
    }

    func signOut() async {
        try? await api?.call("POST", "/auth/logout")
        HTTPCookieStorage.shared.cookies?.forEach(HTTPCookieStorage.shared.deleteCookie)
        await refresh()
    }

    func changeServer() {
        defaults.removeObject(forKey: "server")
        api = nil
        user = nil
        phase = .setup
    }
}

struct RootView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        switch model.phase {
        case .loading: ProgressView()
        case .setup: SetupView()
        case .signIn: SignInView()
        case .pickProfile: ProfilePickerView()
        case .ready: MainView()
        }
    }
}
