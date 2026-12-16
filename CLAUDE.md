# discrip

DVD ripper in Rust. Start with [docs/OPEN.md](docs/OPEN.md). Deployment notes for the author's own server live elsewhere; keep host names, addresses and ripped titles out of this public repo.

## Commands

- `bash build.sh`: unit tests, clippy and the release binary, in Docker.
- End to end on made-up DVDs (clean, damaged, interlaced), after a build:
  `docker run --rm -v "$PWD:/src" -v discrip-target:/target discrip-build bash tests/e2e.sh` (Git Bash on Windows: set `MSYS_NO_PATHCONV=1` and use `$(pwd -W)`)
- `DISCRIP_TEST_BAD="5000-5040"` makes those sectors of the film unreadable, to test damage handling on a good disc.

## Map

`watch.rs` drives and markers → `rip.rs` one disc → `dvd.rs` + `csrc/shim.c` libdvdread → `reader.rs` damage → `ps.rs` tracks and timeline → `ffmpeg.rs` encode and progress. `select.rs` picks title and tracks; `naming.rs` names.

## Traps already hit

- **Each VOB restarts its clock.** `ps.rs` rewrites every timestamp onto one timeline using the navigation packs. Don't hand FFmpeg the raw sectors.
- **Subtitles go round FFmpeg's main input:** their palette isn't in the stream, so they're written as VobSub `.idx`/`.sub` and added in the second, copy-only pass, with the chapters.
- **`-copyts` in both passes** keeps those in step. Time starts at 1 s and the second pass takes it off.
- **Crop samples must end on a whole VOBU,** or the cut-off last picture decodes as junk over the black bars.
- **Wikidata answers 429** after a handful of quick lookups; `naming.rs` waits as told. Space out manual tests.
- **util-linux `eject` fails in the container;** `drive.rs` uses the ioctls.
