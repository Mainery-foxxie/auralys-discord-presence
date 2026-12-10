Standalone Rust Auralys Discord Presence 1.1.0 for Windows, with a portable Termux ARM64 activity CLI.

- Windows: song and artist sharing, cover artwork, Auralys logo badge, pause/exit clearing, reconnecting, and Start/Stop/startup shortcuts.
- Matched YouTube Music metadata adds a progress bar when a duration is available, plus Watch Video and View Channel buttons when their IDs are available. The bar starts when the helper detects the track.
- Supports the standard per-user installs of Discord, Discord Canary/PTB, and Discord Phoenix.
- Termux: generates activity JSON; publishing uses the Windows `rpc-stdin` command. Android Discord does not expose desktop Rich Presence RPC.
- No Python runtime or Discord token is required.

Downloads:

- `auralys-discord-presence-windows-x64.zip`: extract, then run `install.ps1` in PowerShell, or run the executable directly.
- `auralys-discord-presence-termux-arm64.tar.gz`: extract inside Termux's private home directory, run `chmod +x auralys-discord-presence`, then `./auralys-discord-presence --help`.
- `SHA256SUMS.txt`: SHA-256 checksums for both archives.

Validation includes Rust tests, strict Clippy, immutable Python behavior observations, Windows named-pipe tests, and the release builds. Termux runtime on a physical Android device and Windows sign-in after a reboot were not tested.
