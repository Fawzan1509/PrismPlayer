# PrismPlayer — Non-Negotiable Invariants

These invariants MUST be preserved by every future session.

1. **Keep `hls_ingest.rs` half-close-safe:** `ffmpeg 9.1` sends chunked `PUT init*.mp4` and closes its write half (`SHUT_WR`) before reading `200 OK`. Standard `axum::serve` (`hyper` `half_close(false)`) silently drops `init*.mp4`. Never replace `hls_ingest.rs` with plain `axum::serve`.

2. **RAM-Only HLS Ring Buffer (`hls_ring.rs`):** Keep `-method PUT` + `-http_persistent 0`, relative `-hls_fmp4_init_filename`, and full HTTP `-hls_segment_filename` URLs. NEVER add `temp_file` to `-hls_flags`, and NEVER write `.m4s` segments to disk.

3. **Keep `AVPlayerView` / `AVPlayerLayer` Isolated:** Periodic HUD timers, scrubbers, audio route observers, and Stats for Nerds (`I`) polling MUST stay in isolated leaf views/models so UI updates never trigger video-layer re-renders or stutters.

4. **No Hardcoded Secrets & Zero Disk P2P:** Keep Trakt, Simkl, AniList, TMDB, and Debrid credentials strictly in macOS Keychain or local untracked config, and enforce `UseDisk: false` on managed TorrServer.

5. **Verification Commands:**
   - `cargo check --offline --manifest-path proxy/Cargo.toml`
   - `cargo clippy --offline --all-targets -- -D warnings --manifest-path proxy/Cargo.toml`
   - `cargo test --offline --manifest-path proxy/Cargo.toml -- --test-threads=1`
   - `./scripts/build-dmg.sh`
