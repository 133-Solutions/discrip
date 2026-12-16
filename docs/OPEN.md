# OPEN

## Next

Test damage handling on a badly scratched disc; so far it has only met simulated bad sectors (`DISCRIP_TEST_BAD`). When that passes, publish the draft 1.0.0 release and drop the README's note about it.

## Open

- TV discs and discs with several films: only the longest title is ripped.

## Done / Decided

- **2026-12-15: 1.0.0 prepared, as a draft release:** Debian package, settings file, history and status page.
  - **The status page is read-only and local by default.** It has no login, so it mustn't be able to change anything.
  - **History is a JSON-lines file, not a database:** a few hundred short lines, and readable without discrip.
  - **No H.265 setting:** DVD films are already small, and H.264 plays on everything.
  - **The package doesn't start the service on install:** it would rip whatever is in the drive before the folders are set.

- **2026-12-15: published, under GPL-3.0-or-later,** because it links libdvdread (GPL-2.0-or-later).
- **2026-12-15: first real disc.** An encrypted retail DVD ripped without errors, about 100 fps on 12 cores.
- **2026-12-15: built version 0.1.0** in Rust: one binary that can read the disc itself.
  - **Own reader, not FFmpeg's `dvdvideo` input:** one path for good and bad discs, and no need for FFmpeg 7.
  - **libdvdread through a small C shim, not libdvdnav:** the shim avoids copying bitfield structs into Rust; navigation adds nothing when the title's cell list is followed directly.
  - **Unreadable sectors are dropped, not zero-filled:** timestamps keep the gap, so sound stays in sync.
  - **Wikidata for names:** no account or key, unlike TMDB. The running time tells remakes apart. Unsure means no year, not a guess.
  - **A rip cut short by a restart starts again,** up to 3 times.
