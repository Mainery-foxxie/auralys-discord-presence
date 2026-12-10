# Auralys Discord Presence

Show the song you're listening to in Auralys on your Discord profile, with the title, artist, cover art and an Auralys logo badge. The helper is written in Rust and works with regular Discord, Discord Canary/PTB, and Discord Phoenix on Windows.

It runs as a standalone executable. You don't need Python, a Discord password, a user token or a bot account.

## About Auralys

Auralys is a free music player for Android and Windows. It has shared listening sessions, so friends can play the same music together. Install Auralys separately to use this helper's automatic song sharing on Windows.

Official music app download:

[Download Auvalys for Android](https://auvalys.id/#unduh), the developer's current app, renamed from Auralys.

For Windows music-player releases, check the developer's [INFO DAPZ DEV channel](https://whatsapp.com/channel/0029Vb9V9eCFi8xiFABvop0h). The previous Auralys 1.9.7 installer link is unavailable; a working replacement has not been confirmed.

## Downloads

- [Windows x64 ZIP](https://github.com/Mainery-foxxie/auralys-discord-presence/releases/download/v1.0.0/auralys-discord-presence-windows-x64.zip)
- [Termux ARM64 archive](https://github.com/Mainery-foxxie/auralys-discord-presence/releases/download/v1.0.0/auralys-discord-presence-termux-arm64.tar.gz)
- [SHA-256 checksums](https://github.com/Mainery-foxxie/auralys-discord-presence/releases/download/v1.0.0/SHA256SUMS.txt)

## Windows

Download `auralys-discord-presence-windows-x64.zip` from the links above or this repository's Releases, extract it, and run `install.ps1` with PowerShell. The installer adds Start, Stop and Windows startup shortcuts for your account.

You can also run `auralys-discord-presence.exe` directly while Auralys and Discord are open. The helper reads the song from Auralys's window title, including when minimized. Keep Auralys's **Hide title** setting off.

- Song changes can take up to 15 seconds to appear. Pausing or closing Auralys clears the activity within that interval.
- The helper reconnects when Discord restarts.
- Opening the helper again keeps the existing worker running without starting another.
- Run `auralys-discord-presence.exe --stop` or the **Stop Auralys Discord Presence** shortcut to stop sharing.
- Open Phoenix through Sunbird as usual.

When the YouTube Music match includes a duration, the activity shows a progress bar that starts when the helper detects the track. Matched video and artist channel IDs add **Watch Video** and **View Channel** buttons. Missing fields are left out individually.

To uninstall, stop the helper, remove its three shortcuts, then delete `%LOCALAPPDATA%\AuralysDiscordPresence`. The helper leaves Auralys and Discord's program files untouched.

## Termux

The Termux CLI creates activity JSON that the Windows helper can publish. It does not read playback from Android apps or update Android Discord directly; Android Discord does not expose the desktop Rich Presence connection.

Download `auralys-discord-presence-termux-arm64.tar.gz` from the links above or Releases to Termux's private home directory, then run:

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

To include a cover, add its public URL as the last argument. The CLI accepts known YouTube/Google image hosts and uses the Auralys logo when no cover is supplied.

For JSON input:

```sh
printf '%s\n' '{"title":"Song title","artist":"Artist"}' | ./auralys-discord-presence activity --stdin
```

On Windows, run `auralys-discord-presence.exe rpc-stdin` to accept and publish those JSON lines through standard input. It keeps the latest activity until stopped; a `null` line clears it. Stop the automatic Windows helper before starting this mode.

If you already use Windows OpenSSH, you can pipe the Termux output into the Windows command through SSH. This project does not install a network server or add firewall rules.

## Images and privacy

The helper sends Discord the current title, artist, public image URLs and any matched progress times and YouTube links. It reads Auralys's saved metadata locally to recover long names and artwork. It also sends the current title and artist as a search query to the public YouTube Music catalog for matching artwork, duration and links, even when artwork is already saved. Saved artwork takes priority, and catalog metadata is used only when the title and artist match. The logo comes from Auralys's public app listing through an image proxy. It does not upload your full listening history or account credentials.

`status.json` stores the latest helper state, and `helper.log` keeps connection diagnostics with a size limit. Both stay in the installation folder.

## Build and verification

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
```

Release tags trigger GitHub builds for the Windows x64 executable and Android ARM64 CLI. Each release includes both archives and SHA-256 checksums. The Android build uses the Android NDK so it can run in Termux; a regular Linux ARM64 executable uses a different runtime.

Tests compare the portable logic against the original Python helper, including Unicode fields, title/artist matching, image restrictions and update timing. Windows tests also check pipe framing and worker lifecycle behavior. You can keep the original Python helper locally for recovery; the Rust executable runs independently.

Auralys truncates window titles, so the helper may split an unfamiliar song and artist incorrectly. A matching catalog result may use a different release by the same artists. Images and catalog searches depend on third-party services. Auralys does not expose exact playback progress or album-specific identity to this helper.

The project is not affiliated with Discord or Auralys.
