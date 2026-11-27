# Pages Watch

## Build the macOS app

Run `./scripts/build-macos-app.sh` to build `Pages Watch.app` in the repository root.

A compact standalone Rust desktop app that connects directly to GitHub and displays the latest GitHub Pages build for a repository you choose. It does not run a local web server.

## First-time setup

Create a GitHub OAuth App in GitHub Developer Settings and enable **Device Flow**. Copy its client ID; the app asks for this on first launch and remembers it locally. No client secret is needed. GitHub will show a one-time code in the app for you to enter at `github.com/login/device`.

The app requests the `repo` and `read:user` scopes so it can list your repositories (including private repos) and read Pages build information. It only reads GitHub data. The access token stays in memory until you sign out or close the app.

## Run

```sh
cargo run
```

The app opens as a fixed 200 × 300 desktop window. Choose a repository, then the status refreshes every minute. `built` means the latest Pages build completed; `queued` and `building` mean it is in progress; `errored` means the build failed.

## Build a release app

```sh
cargo build --release
```

The executable is written to `target/release/pages-watch` (macOS/Linux) or `target/release/pages-watch.exe` (Windows). A native installer bundle can be added for the target platform when needed.
