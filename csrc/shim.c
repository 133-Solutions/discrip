/* Flattens libdvdread's bitfield-heavy IFO structs into plain ones for Rust.
 * libdvdread finds and loads libdvdcss by itself, so blocks come back decrypted. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <dvdread/dvd_reader.h>
#include <dvdread/ifo_types.h>
#include <dvdread/ifo_read.h>

typedef struct {
    int32_t vts, chapters, wide, height;
    int64_t duration_ms;
    int32_t ncells, naudio, nsubs;
    uint32_t palette[16];
} dr_title;

typedef struct {
    uint32_t first, last;
    int32_t vob_id, cell_id, interleaved, stc_discontinuity, chapter_start;
    int64_t duration_ms;
} dr_cell;

/* id: the stream's PES/substream id. format: 0 AC3, 2/3 MPEG, 4 LPCM, 6 DTS. */
typedef struct { int32_t id, format, channels, ext; char lang[4]; } dr_stream;

static int bcd(uint8_t v) { return (v >> 4) * 10 + (v & 0x0f); }

static int64_t time_ms(const dvd_time_t *t) {
    int64_t ms = ((bcd(t->hour) * 60 + bcd(t->minute)) * 60 + bcd(t->second)) * 1000LL;
    int fps = (t->frame_u >> 6) == 1 ? 25 : 30;
    return ms + bcd(t->frame_u & 0x3f) * 1000 / fps;
}

static void set_lang(char *out, uint16_t code) {
    memset(out, 0, 4);
    if ((code >> 8) >= 'a' && (code >> 8) <= 'z') { out[0] = code >> 8; out[1] = code & 0xff; }
}

dvd_reader_t *dr_open(const char *path) { return DVDOpen(path); }
void dr_close(dvd_reader_t *d) { DVDClose(d); }

ifo_handle_t *dr_vmg(dvd_reader_t *d) {
    ifo_handle_t *v = ifoOpen(d, 0);
    if (v && !v->tt_srpt) { ifoClose(v); v = NULL; }
    return v;
}
void dr_ifo_close(ifo_handle_t *i) { ifoClose(i); }
int dr_title_count(ifo_handle_t *vmg) { return vmg->tt_srpt->nr_of_srpts; }

/* Fills everything about title n (1-based). 0 on success. */
int dr_read_title(dvd_reader_t *d, ifo_handle_t *vmg, int n, dr_title *t,
                  dr_cell *cells, int maxcells, dr_stream *audio /*8*/, dr_stream *subs /*32*/) {
    memset(t, 0, sizeof *t);
    if (n < 1 || n > vmg->tt_srpt->nr_of_srpts) return -1;
    title_info_t *ti = &vmg->tt_srpt->title[n - 1];
    ifo_handle_t *v = ifoOpen(d, ti->title_set_nr);
    if (!v) return -2;
    int rc = -3;
    if (!v->vtsi_mat || !v->vts_pgcit || !v->vts_ptt_srpt) goto out;
    if (ti->vts_ttn < 1 || ti->vts_ttn > v->vts_ptt_srpt->nr_of_srpts) goto out;
    ttu_t *ttu = &v->vts_ptt_srpt->title[ti->vts_ttn - 1];
    if (ttu->nr_of_ptts < 1) goto out;
    int pgcn = ttu->ptt[0].pgcn;
    if (pgcn < 1 || pgcn > v->vts_pgcit->nr_of_pgci_srp) goto out;
    pgc_t *pgc = v->vts_pgcit->pgci_srp[pgcn - 1].pgc;
    if (!pgc || !pgc->cell_playback || !pgc->cell_position || !pgc->program_map) goto out;

    video_attr_t *va = &v->vtsi_mat->vts_video_attr;
    t->vts = ti->title_set_nr;
    t->wide = va->display_aspect_ratio == 3;
    t->height = va->video_format == 1 ? 576 : 480;
    t->duration_ms = time_ms(&pgc->playback_time);
    memcpy(t->palette, pgc->palette, sizeof t->palette);

    for (int i = 0; i < pgc->nr_of_cells && t->ncells < maxcells; i++) {
        cell_playback_t *c = &pgc->cell_playback[i];
        /* Of an angle block, only the first angle. */
        if (c->block_type == 1 && c->block_mode != 1) continue;
        dr_cell *o = &cells[t->ncells++];
        o->first = c->first_sector;
        o->last = c->last_sector;
        o->vob_id = pgc->cell_position[i].vob_id_nr;
        o->cell_id = pgc->cell_position[i].cell_nr;
        o->interleaved = c->interleaved || c->block_type == 1;
        o->stc_discontinuity = c->stc_discontinuity;
        o->duration_ms = time_ms(&c->playback_time);
        o->chapter_start = 0;
        for (int p = 0; p < ttu->nr_of_ptts; p++)
            if (ttu->ptt[p].pgcn == pgcn && ttu->ptt[p].pgn >= 1 &&
                ttu->ptt[p].pgn <= pgc->nr_of_programs &&
                pgc->program_map[ttu->ptt[p].pgn - 1] == i + 1)
                o->chapter_start = 1;
        t->chapters += o->chapter_start;
    }

    for (int i = 0; i < 8 && i < v->vtsi_mat->nr_of_vts_audio_streams; i++) {
        if (!(pgc->audio_control[i] & 0x8000)) continue;
        audio_attr_t *a = &v->vtsi_mat->vts_audio_attr[i];
        int num = (pgc->audio_control[i] >> 8) & 7;
        int base = a->audio_format == 0 ? 0x80 : a->audio_format == 6 ? 0x88
                 : a->audio_format == 4 ? 0xa0 : 0xc0;
        dr_stream *o = &audio[t->naudio++];
        o->id = base + num;
        o->format = a->audio_format;
        o->channels = a->channels + 1;
        o->ext = a->code_extension;
        set_lang(o->lang, a->lang_code);
    }
    for (int i = 0; i < 32 && i < v->vtsi_mat->nr_of_vts_subp_streams; i++) {
        uint32_t ctl = pgc->subp_control[i];
        if (!(ctl & 0x80000000u)) continue;
        subp_attr_t *s = &v->vtsi_mat->vts_subp_attr[i];
        dr_stream *o = &subs[t->nsubs++];
        o->id = 0x20 + (t->wide ? (ctl >> 16) & 0x1f : (ctl >> 24) & 0x1f);
        o->format = 0;
        o->channels = 0;
        o->ext = s->code_extension;
        set_lang(o->lang, s->lang_code);
    }
    rc = 0;
out:
    ifoClose(v);
    return rc;
}

dvd_file_t *dr_open_vobs(dvd_reader_t *d, int vts) { return DVDOpenFile(d, vts, DVD_READ_TITLE_VOBS); }
void dr_close_vobs(dvd_file_t *f) { DVDCloseFile(f); }
int dr_read(dvd_file_t *f, uint32_t sector, int count, uint8_t *buf) {
    return (int)DVDReadBlocks(f, (int)sector, (size_t)count, buf);
}
