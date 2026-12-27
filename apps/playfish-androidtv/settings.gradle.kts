// apps/playfish-androidtv/settings.gradle.kts
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Gradle project settings for the Android TV app: its name and modules.

pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "playfish-androidtv"
include(":app")
// libfish's TV shell (the libfish submodule, two folders up).
include(":tvshell")
project(":tvshell").projectDir = file("../../libfish/android/tvshell")
