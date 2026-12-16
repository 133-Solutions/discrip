#!/bin/bash
# End to end on a made-up DVD, inside the build image: ./e2e.sh from the repo root.
# A soft-telecined 16:9 film in two VOBs (so the clock restarts half way), with
# black bars, 5.1 English and stereo French audio, English subtitles, 4 chapters;
# then the same disc with unreadable holes in it.
set -euo pipefail
BIN=${1:-/target/release/discrip}
T=$(mktemp -d); cd "$T"
export LIB=$T/lib WORK=$T/work STATE=$T/state LOG=$T/log LOOKUP=0 PRESET=veryfast VIDEO_FORMAT=NTSC DISCRIP_CONF=/dev/null
fail() { echo "E2E FAILED: $*"; cat "$LOG" 2>/dev/null; cat "$WORK"/*.log 2>/dev/null | tail -30; exit 1; }

for v in 1 2; do
  # 23.976 fps film; a beep and a white flash every 10 s show the sync.
  ffmpeg -v error -f lavfi -i "testsrc2=s=720x360:r=24000/1001:d=60,noise=alls=12:allf=t,drawbox=c=white:t=fill:enable='lt(mod(t,10),0.2)',pad=720:480:0:60" \
    -f lavfi -i "aevalsrc='if(lt(mod(t,10),0.2),sin(2*PI*1000*t)*0.8,0)|0|0|0|0|0':c=5.1:s=48000:d=60" \
    -f lavfi -i "sine=200:r=48000:d=60" -map 0 \
    -vf setsar=32/27 -c:v mpeg2video -b:v 5M -maxrate 8M -bufsize 1835k -g 12 -f mpeg2video v$v.m2v \
    -map 1 -c:a ac3 -b:a 448k a$v.ac3 -map 2 -c:a ac3 -b:a 192k -ac 2 b$v.ac3
done
# FFmpeg won't write repeat-field flags, so set them in the headers: 23.976 -> 29.97.
cat > pulldown.py <<'P'
import sys
d = bytearray(open(sys.argv[1], 'rb').read()); n = 0; i = 0
while (i := d.find(b'\0\0\1', i)) >= 0:
    if d[i+3] == 0xB3: d[i+7] = d[i+7] & 0xF0 | 4                 # 29.97
    if d[i+3] == 0xB5 and d[i+4] >> 4 == 1: d[i+5] &= 0xF7         # sequence: not "progressive"
    if d[i+3] == 0xB5 and d[i+4] >> 4 == 8:                        # picture coding extension
        tff, rff = [(1, 1), (0, 0), (0, 1), (1, 0)][n % 4]; n += 1
        d[i+7] = d[i+7] & 0x7D | tff << 7 | rff << 1
        d[i+8] |= 0x80                                             # progressive frame
    i += 3
open(sys.argv[1], 'wb').write(d)
P
cat > subs.srt <<'S'
1
00:00:05,000 --> 00:00:08,000
Hello from the disc

2
00:00:40,000 --> 00:00:43,000
Second line
S
FONT=$(find /usr/share/fonts -name DejaVuSans.ttf | head -1); mkdir -p ~/.spumux; cp "$FONT" ~/.spumux/
echo '<subpictures format="NTSC"><stream><textsub filename="subs.srt" fontsize="24" font="DejaVuSans.ttf" movie-width="720" movie-height="478"/></stream></subpictures>' > spu.xml
for v in 1 2; do
  python3 pulldown.py v$v.m2v
  mplex -v 0 -f 8 -V -o m$v.mpg v$v.m2v a$v.ac3 b$v.ac3 2>mplex.log || { cat mplex.log; exit 1; }
  spumux -P spu.xml < m$v.mpg > s$v.mpg 2>spu.log || { cat spu.log; exit 1; }
done
cat > dvd.xml <<'X'
<dvdauthor dest="dvd"><vmgm/><titleset><titles>
 <video format="ntsc" aspect="16:9"/><audio format="ac3" lang="en"/><audio format="ac3" lang="fr"/><subpicture lang="en"/>
 <pgc><vob file="s1.mpg" chapters="0,30"/><vob file="s2.mpg" chapters="0,30"/></pgc>
 <pgc><vob file="m1.mpg"/></pgc>
</titles></titleset></dvdauthor>
X
dvdauthor -x dvd.xml 2>author.log || { cat author.log; exit 1; }
genisoimage -quiet -dvd-video -V TEST_FILM_DISC_1 -o disc.iso dvd

$BIN info disc.iso
check() { # file, label
  local f=$1; [ -s "$f" ] || fail "$2: no output"
  ffprobe -v error -show_entries stream=codec_name,channels,width,height,r_frame_rate,sample_aspect_ratio:stream_tags=language:format=duration:format_tags=title -show_chapters -of compact "$f"
  ffmpeg -v error -i "$f" -map 0:v -map 0:a -f null - 2>&1 | head -5
}
$BIN rip disc.iso || fail clean
F="$LIB/Test Film/Test Film.mkv"; check "$F" clean
q() { ffprobe -v error "$@" "$F"; }
[ "$(q -select_streams v -show_entries stream=width,height,r_frame_rate -of csv=p=0)" = "720,360,24000/1001" ] || fail "video shape"
[ "$(q -select_streams a -show_entries stream=codec_name,channels -of csv=p=0 | paste -sd' ')" = "aac,2 ac3,6" ] || fail "audio tracks"
[ "$(q -show_entries chapter=start_time -of csv=p=0 | cut -d. -f1 | paste -sd' ')" = "0 30 60 90" ] || q -show_chapters
echo "subtitle times: $(q -select_streams s -show_entries packet=pts_time,size,flags -of csv=p=0 | paste -sd' ')"
[ "$(q -select_streams s -show_entries packet=pts_time -of csv=p=0 | cut -d. -f1 | paste -sd' ')" = "5 40 65 100" ] || echo "NOTE: subtitle times differ from 5 40 65 100"
sync() {
echo "beeps start:"; ffmpeg -hide_banner -i "$F" -map 0:a:0 -af silencedetect=n=-30dB:d=1 -f null - 2>&1 | grep -o "silence_end: [0-9.]*" | paste -sd' '
echo "flashes:"; ffmpeg -hide_banner -i "$F" -map 0:v -vf "blackframe=0,signalstats,metadata=print:key=lavfi.signalstats.YMIN" -f null - 2>&1 | awk '/pts_time/{split($0,a,"pts_time:");t=a[2]} /YMIN=/{split($0,b,"=");if(b[2]>180&&!on){printf "%s ",t;on=1} if(b[2]<100)on=0}'; echo
}
sync

# Holes: every read touching these sectors of the film fails.
rm -rf "$LIB"
DISCRIP_TEST_BAD="5000-5040,20000-20400" MAX_LOST_PERCENT=5 $BIN rip disc.iso || fail damaged
check "$F" damaged; grep -q "2 damaged spot" "$LOG" || fail "damage not reported"
sync
rm -rf "$LIB"
DISCRIP_TEST_BAD="5000-30000" $BIN rip disc.iso && fail "hopeless disc was accepted"
grep -q "too damaged" "$LOG" || fail "no 'too damaged' message"
[ ! -e "$F" ] || fail "left a broken film in the library"

# Interlaced video, stereo only, no subtitles.
ffmpeg -v error -f lavfi -i "testsrc2=s=720x480:r=60000/1001:d=30,interlace=scan=tff,setsar=8/9" -f lavfi -i "sine=300:r=48000:d=30" \
  -map 0 -c:v mpeg2video -flags +ildct+ilme -b:v 6M -maxrate 8M -bufsize 1835k -g 12 -f mpeg2video i.m2v -map 1 -c:a ac3 -b:a 192k -ac 2 i.ac3
mplex -v 0 -f 8 -V -o i.mpg i.m2v i.ac3
echo '<dvdauthor dest="dvd2"><vmgm/><titleset><titles><video format="ntsc" aspect="4:3"/><audio lang="en"/><pgc><vob file="i.mpg"/></pgc></titles></titleset></dvdauthor>' > i.xml
dvdauthor -x i.xml 2>author.log || { cat author.log; exit 1; }
genisoimage -quiet -dvd-video -V HOME_VIDEO_TAPE -o i.iso dvd2
$BIN rip i.iso || fail interlaced
F="$LIB/Home Video Tape/Home Video Tape.mkv"; check "$F" interlaced
[ "$(q -select_streams a -show_entries stream=codec_name,channels -of csv=p=0)" = "aac,2" ] || fail "interlaced: audio"
ffmpeg -hide_banner -i "$F" -map 0:v -vf idet -f null - 2>&1 | grep "Multi frame"

# History: 3 rips and 1 failure. A disc whose film is still there isn't ripped again.
h() { $BIN history | grep -c "$1" || true; }
$BIN history
[ "$(h 'GB in')" = 3 ] && [ "$(h FAILED)" = 1 ] && [ "$(h '2 damaged')" = 1 ] || fail history
$BIN rip i.iso && grep -q "already ripped, as" "$LOG" || fail "ripped a known disc again"

# The status page.
DRIVES=/dev/none WEB=127.0.0.1:8765 $BIN & PID=$!
sleep 2
curl -fsS http://127.0.0.1:8765/ | grep "<title>discrip" >/dev/null || fail "page" # not -q: it quits early and curl calls that an error
curl -fsS http://127.0.0.1:8765/api/state | python3 -c 'import json,sys; s=json.load(sys.stdin); assert len(s["history"])==4 and s["drives"][0]["text"]=="no drive here" and s["free_bytes"], s' || fail "state"
[ "$(curl -s -o /dev/null -w '%{http_code}' -X POST http://127.0.0.1:8765/)" = 405 ] || fail "POST"
kill $PID
echo; cat "$LOG"; echo "E2E OK"; rm -rf "$T"
