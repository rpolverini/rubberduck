# RubberDuck

A small, modular desktop client for browsing and transferring files on S3-compatible
storage (AWS S3, Garage, MinIO, Cloudflare R2...). Built with Rust and [Tauri 2](https://tauri.app).

## Why

[Cyberduck](https://cyberduck.io) is a great S3 browser, but its graphical app exists only
for macOS and Windows; on Linux (Ubuntu) there is just a command-line tool. RubberDuck
started to fill that gap with a small graphical client that runs on Linux as well.

> **Not affiliated with Cyberduck.** RubberDuck is an independent project written from
> scratch; it contains no Cyberduck code.

## Status

Early MVP, written with Claude Code. **Not reviewed by a Rust security expert.**
Tested on macOS only; CI builds and tests Linux, macOS and Windows, but nobody has used the
app on Linux or Windows yet.

What works: saved connections (secret in the OS keychain), browse folders, upload (button or
drag and drop), download, new folder, delete (with confirmation).
Not yet: uploading folders, progress bars, resuming transfers, protocols other than S3.

## Layout

| Crate | Role |
|---|---|
| `crates/rubberduck-core` | `Backend` trait, `Entry`, error type, path normalization. No I/O. |
| `crates/rubberduck-s3` | S3 backend on [OpenDAL](https://opendal.apache.org), path-style, 8 MiB parts. |
| `src-tauri` | The app: commands, connection store, keychain. |
| `ui` | Plain HTML/CSS/JS, no bundler. |

A new protocol is a new crate that implements `Backend`, plus a connection form.

## Build

```sh
cargo run -p rubberduck                          # development
cargo test --workspace
npx @tauri-apps/cli@2 build --config src-tauri/tauri.conf.json   # installer
```

Linux needs the [Tauri system libraries](https://tauri.app/start/prerequisites/#linux)
(`libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libdbus-1-dev`...).

### Integration test against a real bucket

It is skipped unless these are set. Use a throwaway bucket: the test writes and deletes
a folder named `rubberduck-test-<pid>/`.

```sh
RUBBERDUCK_TEST_ENDPOINT=https://s3.example.com RUBBERDUCK_TEST_REGION=us-east-1 \
RUBBERDUCK_TEST_BUCKET=scratch RUBBERDUCK_TEST_ACCESS_KEY_ID=... \
RUBBERDUCK_TEST_SECRET_ACCESS_KEY=... cargo test -p rubberduck-s3 --test roundtrip
```

## Security

See [SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
