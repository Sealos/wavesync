# Wavesync

A private meeting recorder for one person on one Mac. It records your microphone and your Mac's sound, so no bot
joins the call. It writes a transcript and a summary, and keeps everything in a local database.

There is no account, sync, sharing, usage reporting or self-updating.

## What leaves this Mac

- Nothing, with the on-device setup (Apple Speech and Apple Intelligence, Soniqo or Whisper).
- Audio or text goes to a provider only after you add its API key or connect it in Settings.
- Speech models download only when you pick one. They come from Hugging Face, Apple or `models.anarlog.so`.

## Build

Needs Apple Silicon, macOS 15 or later, Xcode with its Metal Toolchain, `rustup` and `cmake`.

```bash
xcodebuild -downloadComponent MetalToolchain
brew install cmake
apps/desktop/packaging/build-app.sh
```

The result is `apps/desktop/target/Wavesync.app`. Quit Wavesync before rebuilding, because the script replaces that
folder. Use `--out DIRECTORY` to write it somewhere else.

Without a signing certificate the app is ad-hoc signed, and macOS may ask for microphone, system audio and calendar
access again after each build. Set `APPLE_SIGNING_IDENTITY` to avoid that.

## Your data

- Notes, recordings and transcripts: `~/Library/Application Support/app.wavesync.stable`
- API keys: macOS Keychain, service `app.wavesync.stable.secure-store`

An Anarlog install on the same Mac is never read or changed.

## Development

```bash
cd apps/desktop
cargo run -- --profile /tmp/wavesync-dev   # a throwaway profile
cargo test --workspace
```

`cargo run` without `--profile` uses `~/.wavesync-dev`. The shared crates are a second Cargo workspace at the root.

## Origin

Copied, not forked, from [fastrepl/anarlog](https://github.com/fastrepl/anarlog) at
`cff3724a82723568f7f844eae2932db172a17ad1` (22 December 2026), under the MIT license in [LICENSE](LICENSE). Upstream's
commercially licensed `enterprise/` folder was not copied. Many internal crate and module names still say `anlg` or
`anarlog`, which makes it easier to port later upstream fixes by hand.

## Checks

[GitHub Actions](.github/workflows/ci.yml) runs on every pull request and every push to `master`: formatting, Clippy, the
app tests, the shared crate tests and a build of `Wavesync.app`. Tests that need audio hardware, a downloaded model or a
cloud database are left out.

[Dependabot](.github/dependabot.yml) opens pull requests for security fixes in the Rust and Swift dependencies, and one a
week for new versions of the GitHub Actions.
