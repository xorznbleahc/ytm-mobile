# ytm-mobile

An unofficial YouTube Music player for iPhone, in Rust. Android can come later: only
`src/output/ios.rs` and `ios/` are Apple's.

Home, Search (with Explore) and Library in the look of ytm-rs, radio, likes, lyrics that
light up word by word, themes, playing on when locked, lock screen controls, and signing in with
Google for when YouTube refuses songs signed out.

Lyrics come from YouTube Music, [Unison](https://unison.betterlyrics.org) and
[LRCLIB](https://lrclib.net), and from NetEase Cloud Music if turned on in Settings. When a
song's lyrics are opened, these are sent its title and artist, and Unison also its video ID and
length. With translation or Latin letters turned on, Unison and Google Translate are sent the
lyrics. Better Lyrics' own server, which Aeri also asks, is left out: it needs a private key.

Not affiliated with Google, YouTube or Aeri.

## Build

- **iPhone:** every push to `main` builds an unsigned `YTM-Mobile.ipa` on GitHub (Actions ›
  the newest run › Artifacts). Install it with Sideloadly or AltStore.
- **PC, to try the screens (no sound):** `cargo run`
- **Tests:** `cargo test`, and `cargo test -- --ignored` to ask YouTube itself.
- **Type-check the iPhone code on any computer:** `cargo check --target aarch64-apple-ios`

## License

GPL-3.0-only. The YouTube Music code, lyrics code, look, fonts and icons come from
[ytm-rs (Aeri)](https://github.com/grapedjuice/ytm-rs), changed for phones in December 2026.
Fonts: Inter, Figtree, DM Sans (OFL), Lucide (ISC). `assets/ejs` is yt-dlp's solver (Unlicense, with meriyah,
ISC, and astring, MIT).
