# discrip

Watches DVD drives and rips each movie's main feature to MKV with FFmpeg, surviving scratched discs.

An automatic DVD ripper for Linux home servers. Put a disc in; the film shows up as `<Title (Year)>/<Title (Year)>.mkv`, the layout Jellyfin, Plex and Kodi expect, and the disc comes out. It's for backing up DVDs you own.

## What it does

- **Picks the main feature:** the longest real title; widescreen if a disc carries both shapes; ignores copy protection's fake titles.
- **Reads the disc itself** (libdvdread + libdvdcss). An unreadable spot is retried, then skipped, and the log says where. It gives up only past 5% lost.
- **Encodes like HandBrake's "HQ 480p30 Surround":** x264 slow CRF 18, AAC stereo plus the original surround, subtitles, chapters, black bars cropped. Film goes out at 23.976 fps; interlaced video is deinterlaced where needed.
- **Names it** from a names file, else Wikidata (only the cleaned-up disc label is sent; checked against the running time), else the disc label.
- **Shows progress** on a status page and in the log.
- **Remembers every disc:** name, date, size, damage and failures. A disc it knows isn't ripped again while its film is still there.

## Run

    discrip                      watch the drives
    discrip status               what each drive is doing
    discrip history              everything ripped so far
    discrip info /dev/sr0        titles on a disc, and what would be ripped
    discrip rip /dev/sr0         rip one disc (or .iso) now
    discrip name LABEL MINUTES   test how a disc would be named

A failed disc stays in the drive; take it out and put it back to retry. If a name comes out wrong, add `DISC_LABEL = Title (Year)` to `/var/lib/discrip/names.txt`.

## Install

The package is for Debian 13 (x86-64). Get the `.deb` from [Releases](https://github.com/133-Solutions/discrip/releases), then:

    sudo apt install ./discrip_*_amd64.deb
    sudo nano /etc/discrip.conf          # at least LIB and WORK, on the same filesystem
    sudo systemctl enable --now discrip

Most shop-bought DVDs are encrypted, and reading those needs libdvdcss. It isn't included here: on Debian, the `libdvd-pkg` package builds it. Whether you may use it depends on your country's law.

If an ejected tray closes by itself, set `dev.cdrom.autoclose=0` with sysctl.

## Settings

All in `/etc/discrip.conf`, where each is explained. An environment variable of the same name wins over the file.

- **Folders and drives:** `LIB`, `WORK`, `DRIVES`
- **Quality:** `CRF` (18; lower is better and bigger), `PRESET` (slow), `SURROUND`
- **Languages:** `LANGS` (en); the first is for sound, all of them for subtitles
- **Names:** `LOOKUP`
- **Damage:** `RETRIES`, `MAX_LOST_PERCENT`
- **Status page:** `WEB`

## Status page

It's at http://127.0.0.1:8765/ on the machine itself. `WEB=0.0.0.0:8765` opens it to your network. It has no password, but nothing can be changed from it. Don't put it on the internet.

The history is kept in `/var/lib/discrip/history.jsonl`, one JSON object per line.

## Build it yourself

`./build.sh` (needs Docker) tests it and leaves the binary and the package in `dist/`. Without Docker: install Rust, a C compiler and `libdvdread-dev`, then `cargo build --release`. It needs FFmpeg 5.1 or newer and libdvdread 8.

## Limits

One film per disc: the longest title. TV discs aren't split into episodes. Damage handling is tested on simulated bad sectors, not yet on a badly scratched disc.

## Why not an existing one

HandBrake stops the whole rip at a spot it can't read, and can't look up film names. MakeMKV is closed source. Automatic Ripping Machine is a web app and database around those two. The part worth building here is the damage-tolerant reader and the naming; FFmpeg does the rest.

## Licence

[GPL-3.0-or-later](LICENSE). It links libdvdread (GPL-2.0-or-later). FFmpeg runs as a separate program. Film data comes from Wikidata (CC0).
