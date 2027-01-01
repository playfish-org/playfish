// crates/blofish-server/build.rs
// Blofish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Build script: makes sure the embedded blofish-web/dist folder exists and sets rebuild triggers.

fn main() {
    // rust-embed needs the folder to exist; an empty one serves a placeholder page.
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blofish-web/dist");
    if !dist.exists() {
        std::fs::create_dir_all(&dist).ok();
    }
    println!("cargo:rerun-if-changed=../../blofish-web/dist");
    println!("cargo:rerun-if-changed=migrations");
}
