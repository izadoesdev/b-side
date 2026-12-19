# B-Side

A native Spotify player for Apple silicon Macs running macOS 13 or later. Built with Rust and GPUI. Browse saved albums and playlists, search a cached library, manage the queue, and follow synced lyrics in a floating window or full screen.

## Install

```sh
brew install --cask izadoesdev/tap/b-side
```

Homebrew installs [Spotify Soloist](https://github.com/spotify/soloist) separately for audio. The [Mac download](https://github.com/izadoesdev/b-side/releases/latest) also needs `brew install --cask spotify-soloist`. B-Side looks for Soloist in the standard Apple silicon Homebrew prefix.

### First launch

1. Generate your own Soloist API key using [Spotify’s setup guide](https://developer.spotify.com/documentation/soloist/tutorials/getting-started). Spotify requires Premium for this step. Store the key with the command below. Paste it at the hidden prompt, never in a shell command.
2. Open B-Side and select **B-Side** in Spotify Connect on the same network to pair playback. A desktop Spotify client works for this step.
3. Click **Sign in with Spotify** in B-Side and approve library access in your browser with the same account. You can close Spotify and the browser after setup.

```sh
mkdir -p "$HOME/Library/Application Support/B-Side"
soloist setup-api-key --data-dir "$HOME/Library/Application Support/B-Side"
open -a B-Side
```

Existing paired installations can keep their saved setup. The app is ad hoc signed and has no Apple notarization ticket. See [Apple’s guidance](https://support.apple.com/en-us/102445) if macOS blocks the first launch.

## Using the player

Click an album to see its tracks. Click its play button to stay in the library, or double-click the cover to play. Right-click a track for more actions. Press Command-F to search and Command-comma for settings, including cover styles and cache controls.

Right-click the speaker or open **Settings → Audio** to check the Mac output, sample rate and channels. Change the output in Sound settings, then return to B-Side to refresh the reading. The output rate alone cannot confirm a lossless stream.

B-Side stores session data and library metadata locally in Application Support and temporary media in Library/Caches. Clearing artwork does not sign you out. Keep your session files private. Lyrics lookups can send track metadata to [LRCLIB](https://lrclib.net/).

## Build from source

Install Xcode with its command line tools, stable Rust and Homebrew. Run the following from the repository root, then follow the first-launch steps.

```sh
brew install --cask spotify-soloist
cargo test --locked
make install
```

`make bundle` builds the app in `target/B-Side.app` without installing it. Tests requiring a signed-in library, playback or large downloads are opt-in.

## License

[MIT](LICENSE). DM Sans is distributed under the [SIL Open Font License](fonts/OFL.txt). Spotify Soloist is a separate Spotify product and is not redistributed here. B-Side is independent of Spotify.
