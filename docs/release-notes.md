First packaged release, for Debian 13 (x86-64).

- **Debian package** with the program, its service and a settings file, `/etc/discrip.conf`.
- **Status page** with each drive's progress and every disc ripped so far. Off the network until you set `WEB`.
- **History:** a disc is recognised by its identity, so it isn't ripped twice while its film is still there.
- **Settings** for quality, speed, languages and surround sound.

Install:

    sudo apt install ./discrip_*_amd64.deb
    sudo nano /etc/discrip.conf
    sudo systemctl enable --now discrip

Encrypted discs also need libdvdcss, which isn't included; see the README.
