# Auralys Discord Presence

A small Rust helper that shows your current Auralys song on Discord, with cover artwork and the Auralys logo. The Windows executable works with regular Discord, Discord Canary/PTB, and Discord Phoenix.

No Python runtime, Discord password, user token, or bot account is needed.

## Windows

Download `auralys-discord-presence-windows-x64.zip` from this repository's **Releases**, extract it, and run `install.ps1` with PowerShell. The installer creates Start, Stop, and Windows startup shortcuts for your Windows account.

You can also run `auralys-discord-presence.exe` directly while Auralys and Discord are open. The helper reads the song from Auralys's window title, including when minimized. Keep Auralys's **Hide title** setting off.

- Song changes and pause/exit clearing take up to 15 seconds.
- The helper reconnects when Discord restarts.
- Starting it twice keeps only one worker.
- Run `auralys-discord-presence.exe --stop` or the **Stop Auralys Discord Presence** shortcut to stop sharing.
- Phoenix should be opened through Sunbird as usual.

To uninstall, stop the helper, remove its three shortcuts, then delete `%LOCALAPPDATA%\AuralysDiscordPresence`. Auralys and Discord program files are not changed.

## Termux

Termux runs the portable CLI that creates the same activity JSON. Android Discord does not provide the desktop RPC connection, so publishing still requires the Windows side. This CLI does not automatically read playback from another Android app.

For the prebuilt ARM64 CLI, download `auralys-discord-presence-termux-arm64.tar.gz` from **Releases** to Termux's private home directory, then run:

```sh
tar -xzf auralys-discord-presence-termux-arm64.tar.gz
chmod +x auralys-discord-presence
./auralys-discord-presence activity 'Song title' 'Artist'
```

Build from source inside Termux:

```sh
pkg install rust git
git clone https://github.com/Mainery-foxxie/auralys-discord-presence.git
cd auralys-discord-presence
cargo build --release --locked
./target/release/auralys-discord-presence activity 'Song title' 'Artist'
```

Add an optional public cover URL as the last argument. The CLI accepts known YouTube/Google image hosts. Without a cover it uses the Auralys logo.

For JSON input:

```sh
printf '%s\n' '{"title":"Song title","artist":"Artist"}' | ./auralys-discord-presence activity --stdin
```

On Windows, `auralys-discord-presence.exe rpc-stdin` accepts those JSON lines through standard input and publishes them. It holds the latest activity until stopped; a `null` line clears it. Stop the automatic Windows helper before starting this mode. If you already use Windows OpenSSH, the Termux output can be piped into the Windows command through SSH. No network server or new firewall rule is installed by this project.

## Images and privacy

Only the current title, artist, and public image URLs are passed to Discord. Auralys's saved metadata is read locally to recover long names and matching artwork. First plays use a public YouTube Music catalog lookup with the current title and artist; a cover is used only when both match. The Auralys logo is taken from its public app listing through an image proxy. Full listening history and account credentials are not uploaded.

`status.json` stores the latest helper state. `helper.log` stores bounded connection diagnostics. Both stay in the installation folder.

## Build and verification

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

Release tags build the Windows x64 executable and Android ARM64 CLI, then attach both archives and SHA-256 checksums to a GitHub Release. Android builds use an Android NDK toolchain; a Linux ARM64 executable is not a Termux binary.

The portable behavior was compared with the original Python helper, including Unicode fields, title/artist matching, image restrictions, and update timing. Native tests cover pipe framing and Windows lifecycle operations. The original Python helper can be kept locally for recovery; it is not used by the Rust executable.

Limitations: Auralys truncates window titles, and an unfamiliar track can be split ambiguously. Matching catalog results may use a different release by the same artists. Images and catalog availability depend on third-party services. Exact playback progress and album-specific identity are not exposed by Auralys. Not affiliated with Discord or Auralys.
