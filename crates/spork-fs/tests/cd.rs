//! The discs of image paths on card images (CDR-1 to CDR-7): single
//! images, `.bin`/`.cue` pairs with the CDR-6 name check, cue sheets
//! chosen as the image and cue folders, read through the data files.

mod common;

use common::{Card, Shared, block_on, pattern};
use spork_cdrom::cue::CueErrorKind;
use spork_cdrom::{CdFiles, Layout};
use spork_disk::ImageStore;
use spork_fs::{CardCd, CdError, CdKind, CueRejected, File, OpenedCd, Volume, open_cd};

type Cd = CardCd<Shared, 8, 99>;

const FIXTURES: [&str; 3] = ["fat16-mbr", "fat32-mbr", "exfat-mbr"];

fn mount(card: &Shared) -> Volume {
    block_on(Volume::mount(&mut card.clone())).unwrap()
}

/// Writes `data` to the new file `dir/name`.
fn put(card: &Shared, dir: &str, name: &str, data: &[u8]) {
    let vol = mount(card);
    let mut dev = card.clone();
    let mut c =
        block_on(vol.create_file(&mut dev, dir.as_bytes(), name.as_bytes(), data.len() as u64))
            .unwrap();
    block_on(vol.set_valid_size(&mut dev, &mut c.entry, data.len() as u64)).unwrap();
    let file: File<8> = block_on(File::open(&vol, &mut dev, &c.entry)).unwrap();
    block_on(file.write(&mut dev, 0, data)).unwrap();
}

fn mkdir(card: &Shared, dir: &str, name: &str) {
    let vol = mount(card);
    block_on(vol.make_dir(&mut card.clone(), dir.as_bytes(), name.as_bytes())).unwrap();
}

fn open(card: &Shared, path: &str) -> Result<OpenedCd<Shared, 8, 99>, CdError<common::OutOfCard>> {
    let vol = mount(card);
    block_on(open_cd(&vol, card.clone(), path.as_bytes()))
}

/// The bytes of data file `index` of a disc.
fn read_file(files: &mut Cd, index: usize) -> Vec<u8> {
    let mut f = block_on(files.open(index)).unwrap();
    let mut buf = vec![0u8; f.size() as usize];
    block_on(f.read(0, &mut buf)).unwrap();
    block_on(files.close(index, f));
    buf
}

fn tracks(o: &OpenedCd<Shared, 8, 99>) -> usize {
    match &o.disc.layout {
        Layout::Plain => 0,
        Layout::Cue(s) => s.tracks().len(),
    }
}

#[test]
fn cdr_1_single_image() {
    for fixture in FIXTURES {
        let card = Shared::new(Card::fixture(fixture));
        let data = pattern(4 * 2048, 1);
        put(&card, "/", "CD3.iso", &data);
        let mut o = open(&card, "/CD3.iso").ok().unwrap();
        assert_eq!(o.kind, CdKind::Plain);
        assert_eq!(o.disc.layout, Layout::Plain);
        assert_eq!(o.disc.files.count(), 1);
        assert_eq!(o.disc.files.size(0), data.len() as u64);
        assert_eq!(read_file(&mut o.disc.files, 0), data, "{fixture}");
    }
}

#[test]
fn cdr_2_cdr_6_bin_with_its_cue_sheet() {
    let card = Shared::new(Card::fixture("fat32-mbr"));
    let data = pattern(10 * 2352, 2);
    put(&card, "/", "CD3_castles.bin", &data);
    // CDR-6: the reference names the image as a suffix after a separator.
    let cue = "FILE \"castles.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    INDEX 01 00:00:05\r\n";
    put(&card, "/", "CD3_castles.cue", cue.as_bytes());
    let mut o = open(&card, "/CD3_castles.bin").ok().unwrap();
    assert_eq!(o.kind, CdKind::Pair);
    assert_eq!(o.rejected, None);
    assert_eq!(tracks(&o), 2);
    assert_eq!(read_file(&mut o.disc.files, 0), data);
}

#[test]
fn cdr_6_misnamed_cue_sheet_leaves_a_plain_image() {
    let card = Shared::new(Card::fixture("fat32-mbr"));
    put(&card, "/", "CD3castles.bin", &pattern(4 * 2048, 3));
    let cue = "FILE \"castles.bin\" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n";
    put(&card, "/", "CD3castles.cue", cue.as_bytes());
    let o = open(&card, "/CD3castles.bin").ok().unwrap();
    assert_eq!(o.kind, CdKind::Plain);
    assert_eq!(o.rejected, Some(CueRejected::Name));
}

#[test]
fn cdr_2_cdr_5_invalid_cue_sheet_leaves_a_plain_image() {
    let card = Shared::new(Card::fixture("fat32-mbr"));
    put(&card, "/", "game.bin", &pattern(4 * 2048, 4));
    put(&card, "/", "GAME.CUE", b"FILE \"game.bin\" BINARY\n");
    let o = open(&card, "/game.bin").ok().unwrap();
    assert_eq!(o.kind, CdKind::Plain);
    assert!(matches!(
        o.rejected,
        Some(CueRejected::Sheet(e)) if e.kind == CueErrorKind::NoTrack
    ));
}

#[test]
fn cdr_3_cue_folder_with_several_files_and_the_first_valid_sheet() {
    for fixture in FIXTURES {
        let card = Shared::new(Card::fixture(fixture));
        mkdir(&card, "/", "CD3");
        mkdir(&card, "/CD3", "Album");
        let t1 = pattern(3 * 2352, 5);
        let t2 = pattern(2 * 2352, 6);
        put(&card, "/CD3/Album", "Track 01.bin", &t1);
        put(&card, "/CD3/Album", "Track 02.bin", &t2);
        // Sorts first, but references a missing file (CDR-5).
        put(
            &card,
            "/CD3/Album",
            "a.cue",
            b"FILE \"missing.bin\" BINARY\n TRACK 01 AUDIO\n INDEX 01 00:00:00\n",
        );
        let cue = "FILE \"./Track 01.bin\" BINARY\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\nFILE \"track 02.BIN\" BINARY\n TRACK 02 AUDIO\n  INDEX 01 00:00:00\n";
        put(&card, "/CD3/Album", "b.cue", cue.as_bytes());
        let mut o = open(&card, "/CD3/Album").ok().unwrap();
        assert_eq!(o.kind, CdKind::Folder, "{fixture}");
        assert!(matches!(
            o.rejected,
            Some(CueRejected::Sheet(e)) if e.kind == CueErrorKind::MissingFile
        ));
        assert_eq!(tracks(&o), 2);
        assert_eq!(o.disc.files.count(), 2);
        let Layout::Cue(sheet) = &o.disc.layout else {
            unreachable!()
        };
        assert_eq!(sheet.lead_out(), 5);
        assert_eq!(read_file(&mut o.disc.files, 0), t1);
        assert_eq!(read_file(&mut o.disc.files, 1), t2);

        // CFG-091: the cue sheet chosen as the image.
        let o = open(&card, "/CD3/Album/b.cue").ok().unwrap();
        assert_eq!((o.kind, tracks(&o)), (CdKind::Sheet, 2));
        assert!(matches!(
            open(&card, "/CD3/Album/a.cue").err(),
            Some(CdError::Cue(CueRejected::Sheet(_)))
        ));
    }
}

#[test]
fn cdr_3_folder_without_a_valid_cue_sheet_is_rejected() {
    let card = Shared::new(Card::fixture("fat32-mbr"));
    mkdir(&card, "/", "CD4");
    put(&card, "/CD4", "x.bin", &pattern(2048, 7));
    assert_eq!(open(&card, "/CD4").err(), Some(CdError::NoCue));
    put(&card, "/CD4", "x.cue", b"garbage line\n");
    assert!(matches!(
        open(&card, "/CD4").err(),
        Some(CdError::Cue(CueRejected::Sheet(_)))
    ));
}

#[test]
fn cdr_2_plt_154_one_work_area_opens_disc_after_disc() {
    use spork_fs::{CdWork, open_cd_in};
    let card = Shared::new(Card::fixture("fat32-mbr"));
    let data = pattern(10 * 2352, 5);
    put(&card, "/", "CD3_castles.bin", &data);
    let cue = "FILE \"castles.bin\" BINARY\r\n  TRACK 01 MODE1/2352\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    INDEX 01 00:00:05\r\n";
    put(&card, "/", "CD3_castles.cue", cue.as_bytes());
    put(&card, "/", "CD4.iso", &pattern(4 * 2048, 6));
    let vol = mount(&card);
    let mut work = Box::new(core::mem::MaybeUninit::<CdWork<Shared, 8, 99>>::uninit());
    // SAFETY: the box is valid for writes and aligned; `init_at` makes it
    // a valid `CdWork`.
    let work = unsafe {
        CdWork::init_at(work.as_mut_ptr());
        work.assume_init_mut()
    };
    for (path, kind, tracks) in [
        ("/CD3_castles.bin", CdKind::Pair, Some(2)),
        ("/CD4.iso", CdKind::Plain, None),
        ("/CD3_castles.bin", CdKind::Pair, Some(2)),
    ] {
        let opened = block_on(open_cd_in(work, &vol, card.clone(), path.as_bytes()));
        assert_eq!(opened.ok(), Some((kind, None)), "{path}");
        let disc = work.disc.as_ref().unwrap();
        assert_eq!(disc.files.count(), 1, "{path}");
        let t = match &disc.layout {
            Layout::Plain => None,
            Layout::Cue(s) => Some(s.tracks().len()),
        };
        assert_eq!(t, tracks, "{path}");
    }
    assert_eq!(read_file(&mut work.disc.as_mut().unwrap().files, 0), data);
}
