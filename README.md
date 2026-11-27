# Pages Watch

A tiny local Rust app that signs in to GitHub, lets you select a repository, and shows its latest GitHub Pages build state.

## GitHub OAuth setup

The app uses GitHub's OAuth device flow. Create an OAuth App in GitHub Developer Settings, enable **Device Flow**, and copy its client ID. It does not need a client secret.

The requested `repo` scope lets GitHub return private repositories and Pages build information. The app only reads repository and Pages status data.

## Run it

```sh
export GITHUB_CLIENT_ID="your-client-id"
cargo run
```

Open <http://127.0.0.1:8787>. Sign in, enter the one-time code at GitHub, and choose a repository. The status refreshes every minute; use the circular arrow to refresh immediately.

The server binds only to `127.0.0.1`. The OAuth access token stays in server memory and is cleared when you sign out or stop the app. To make a separate desktop window, open the local URL in your browser and use the browser's install/create-shortcut option.

The status comes from GitHub's latest Pages build endpoint. `built` means the latest Pages build completed successfully; `queued` and `building` mean work is in progress; `errored` means the build failed.
