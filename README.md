# discrip

Watches DVD drives and rips each movie's main feature to MKV with FFmpeg, surviving scratched discs.

An automatic DVD ripper for Linux home servers. Put a disc in; the film shows up as `<Title (Year)>/<Title (Year)>.mkv`, the layout Jellyfin, Plex and Kodi expect, and the disc comes out. It's for backing up DVDs you own.

## What it does

- **Picks the main feature:** the longest real title; widescreen if a disc carries both shapes; ignores copy protection's fake titles.
- **Reads the disc itself** (libdvdread + libdvdcss). An unreadable spot is retried, then skipped, and the log says where. It gives up only past 5% lost.
- **Encodes like HandBrake's "HQ 480p30 Surround":** x264 slow CRF 18, AAC stereo plus the original surround, English subtitles, chapters, black bars cropped. Film goes out at 23.976 fps; interlaced video is deinterlaced where needed.
- **Names it** from a names file, else Wikidata (only the cleaned-up disc label is sent; checked against the running time), else the disc label.
- **Shows progress:** every 5% in the log, and `discrip status` at any time.

## Run

    discrip                      watch the drives
    discrip status               what each drive is doing
    discrip info /dev/sr0        titles on a disc, and what would be ripped
    discrip rip /dev/sr0         rip one disc (or .iso) now
    discrip name LABEL MINUTES   test how a disc would be named

A failed disc stays in the drive; take it out and put it back to retry. If a name comes out wrong, add `DISC_LABEL = Title (Year)` to `/var/lib/discrip/names.txt`.

Settings (environment): `DRIVES`, `LIB`, `WORK`, `STATE`, `LOG`, `NAMES`, `LOOKUP` (0 = off), `CRF`, `PRESET`, `RETRIES`, `MAX_LOST_PERCENT`. Defaults are in `src/config.rs`.

## Install

Built and tested for Debian 13 (x86-64); other Linux systems need FFmpeg 5.1 or newer and libdvdread 8.

1. `./build.sh` (needs Docker) tests it and builds `dist/discrip`. Without Docker: install Rust, a C compiler and `libdvdread-dev`, then `cargo build --release`.
2. On the machine with the drive: `apt install ffmpeg libdvdread8t64`.
3. Copy the binary to `/usr/local/bin/discrip` and `deploy/discrip.service` to `/etc/systemd/system/`. Set `LIB` and `WORK` for your system with `systemctl edit discrip`; both must be on the same filesystem.
4. `systemctl enable --now discrip`

Most shop-bought DVDs are encrypted, and reading those needs libdvdcss. It isn't included here: on Debian, the `libdvd-pkg` package builds it. Whether you may use it depends on your country's law.

If an ejected tray closes by itself, set `dev.cdrom.autoclose=0` with sysctl.

## Limits

One film per disc: the longest title. TV discs aren't split into episodes. English audio and subtitles are preferred, and that isn't a setting yet (`src/select.rs`). Damage handling is tested on simulated bad sectors, not yet on a badly scratched disc.

## Why not an existing one

HandBrake stops the whole rip at a spot it can't read, and can't look up film names. MakeMKV is closed source. Automatic Ripping Machine is a web app and database around those two. The part worth building here is the damage-tolerant reader and the naming; FFmpeg does the rest.

## Licence

[GPL-3.0-or-later](LICENSE). It links libdvdread (GPL-2.0-or-later). FFmpeg runs as a separate program. Film data comes from Wikidata (CC0).
