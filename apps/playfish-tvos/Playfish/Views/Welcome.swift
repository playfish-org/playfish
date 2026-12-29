// apps/playfish-tvos/Playfish/Views/Welcome.swift
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Apple TV first-run screens: server setup, sign-in and picking a profile.

import SwiftUI

/// The Playfish mark: a play triangle with a fish's tail.
struct PlayfishMark: View {
    var size: CGFloat = 90
    var body: some View {
        Canvas { ctx, s in
            let k = s.width / 32
            var body = Path()
            body.move(to: CGPoint(x: 8 * k, y: 6.5 * k))
            body.addLine(to: CGPoint(x: 26.6 * k, y: 16 * k))
            body.addLine(to: CGPoint(x: 8 * k, y: 25.5 * k))
            body.closeSubpath()
            var tail = Path()
            tail.move(to: CGPoint(x: 8 * k, y: 11 * k))
            tail.addLine(to: CGPoint(x: 1.8 * k, y: 7.6 * k))
            tail.addLine(to: CGPoint(x: 3 * k, y: 16 * k))
            tail.addLine(to: CGPoint(x: 1.8 * k, y: 24.4 * k))
            tail.addLine(to: CGPoint(x: 8 * k, y: 21 * k))
            tail.closeSubpath()
            ctx.fill(tail, with: .color(AppModel.accent.opacity(0.55)))
            ctx.fill(body, with: .color(AppModel.accent))
            ctx.fill(Path(ellipseIn: CGRect(x: 15.4 * k, y: 12.6 * k, width: 3.2 * k, height: 3.2 * k)), with: .color(.black))
        }
        .frame(width: size, height: size)
    }
}

struct SetupView: View {
    @EnvironmentObject var model: AppModel
    @State private var address = UserDefaults.standard.string(forKey: "server") ?? "http://"
    @State private var busy = false

    var body: some View {
        VStack(spacing: 30) {
            PlayfishMark()
            Text("Connect to Playfish").font(.title).bold()
            Text("Playfish's address on your network, as you open it in a browser.").foregroundStyle(.secondary)
            TextField("http://192.168.1.10:7980", text: $address)
                .keyboardType(.URL)
                .textContentType(.URL)
                .frame(width: 900)
            Button(busy ? "Checking…" : "Connect") {
                busy = true
                Task {
                    await model.connect(address)
                    busy = false
                }
            }
            .disabled(busy)
            if let p = model.problem { Text(p).foregroundStyle(.orange).frame(width: 1100) }
        }
        .padding(80)
    }
}

struct SignInView: View {
    @EnvironmentObject var model: AppModel
    @State private var username = ""
    @State private var password = ""
    @State private var busy = false

    var body: some View {
        VStack(spacing: 30) {
            PlayfishMark()
            Text("Sign in").font(.title).bold()
            Text("Use your Playfish account.").foregroundStyle(.secondary)
            TextField("Username", text: $username)
                .textContentType(.username)
                .frame(width: 700)
            SecureField("Password", text: $password)
                .textContentType(.password)
                .frame(width: 700)
            Button(busy ? "Signing in…" : "Sign in") {
                busy = true
                Task {
                    await model.signIn(username: username, password: password)
                    busy = false
                }
            }
            .disabled(busy || username.isEmpty || password.isEmpty)
            if let p = model.problem { Text(p).foregroundStyle(.orange) }
            Button("Change server") { model.changeServer() }.buttonStyle(.plain).foregroundStyle(.secondary)
        }
        .padding(80)
    }
}

extension Color {
    /// "#3cc8c0" → a colour.
    init(hex: String) {
        let v = UInt64(hex.trimmingCharacters(in: CharacterSet(charactersIn: "#")), radix: 16) ?? 0x3cc8c0
        self.init(red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255)
    }
}

struct Avatar: View {
    let name: String
    let color: String
    var size: CGFloat = 200

    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.18)
            .fill(Color(hex: color))
            .frame(width: size, height: size)
            .overlay(Text(String(name.prefix(1)).uppercased()).font(.system(size: size * 0.45, weight: .bold)).foregroundStyle(.white))
    }
}

/// "Who's watching?", with a PIN for locked profiles.
struct ProfilePickerView: View {
    @EnvironmentObject var model: AppModel
    @State private var profiles: [Profile] = []
    @State private var locked: Profile?
    @State private var pin = ""
    @State private var problem: String?

    var body: some View {
        VStack(spacing: 50) {
            Text("Who's watching?").font(.largeTitle).bold()
            HStack(spacing: 60) {
                ForEach(profiles) { p in
                    Button {
                        if p.hasPin { locked = p; pin = "" } else { pick(p, "") }
                    } label: {
                        VStack(spacing: 16) {
                            Avatar(name: p.name, color: p.color)
                            Text(p.name + (p.hasPin ? " 🔒" : ""))
                        }
                    }
                    .buttonStyle(.card)
                }
            }
            if let problem { Text(problem).foregroundStyle(.orange) }
            Button("Sign out") { Task { await model.signOut() } }
        }
        .task { profiles = (try? await model.api?.get("/profiles")) ?? [] }
        .alert("\(locked?.name ?? "")'s PIN", isPresented: Binding(get: { locked != nil }, set: { if !$0 { locked = nil } })) {
            SecureField("4 digits", text: $pin).keyboardType(.numberPad)
            Button("OK") { if let p = locked { pick(p, pin) } }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func pick(_ p: Profile, _ pin: String) {
        Task {
            do {
                try await model.switchProfile(p.id, pin: pin)
            } catch {
                problem = error.localizedDescription
            }
        }
    }
}
