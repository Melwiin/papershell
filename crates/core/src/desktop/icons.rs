//! Folders, files and drives as line drawings: an icon theme per palette, on top of
//! Adwaita's. Square corners, one line, a tint for the folders with a meaning.

use crate::theme::Palette;

/// Lines of a drawing: path data, drawn in ink on a grid of 64.
type Lines = &'static str;

const HOUSE: Lines = "M24.5 38.5L32.5 31.5L40.5 38.5M26.5 37V45.5H38.5V37";
const SCREEN: Lines = "M23.5 31.5H41.5V42.5H23.5ZM29 45.5H36";
const TEXT: Lines = "M25.5 32.5H39.5M25.5 36.5H39.5M25.5 40.5H39.5M25.5 44.5H34.5";
const DOWN: Lines = "M32.5 30V41M27.5 36.5L32.5 41.5L37.5 36.5M25.5 45.5H39.5";
const NOTE: Lines = "M29.5 43.5V31.5H38.5V41.5M29.5 43.5H25.5V46.5H29.5ZM38.5 41.5H34.5V44.5H38.5Z";
const PICTURE: Lines = "M23.5 30.5H41.5V45.5H23.5ZM24 44L30.5 37.5L35.5 42.5L38.5 39.5L41 42M35.5 33.5H37.5V35.5H35.5Z";
const FILM: Lines = "M29.5 31.5L39.5 38.5L29.5 45.5Z";
const PEOPLE: Lines = "M29.5 30.5H35.5V36.5H29.5ZM25.5 45.5V40.5H39.5V45.5";
const DASHED: Lines = "M24.5 30.5H28M31 30.5H34M37 30.5H40.5M40.5 33V36M40.5 39V42M40.5 45.5H37M34 45.5H31M28 45.5H24.5M24.5 43V40M24.5 37V34";
const CODE: Lines = "M29.5 32.5L23.5 38.5L29.5 44.5M35.5 32.5L41.5 38.5L35.5 44.5";
const GLOBE: Lines = "M24.5 30.5H40.5V46.5H24.5ZM24.5 38.5H40.5M32.5 30.5V46.5";
const STAR: Lines = "M27.5 30.5H37.5V46.5L32.5 42L27.5 46.5Z";
const LENS: Lines = "M25.5 30.5H35.5V40.5H25.5ZM35.5 40.5L41 46";

const CLOCK: Lines = "M24.5 30.5H40.5V46.5H24.5ZM32.5 34V39.5H37";

const FOLDER: &str = "M6.5 15.5H24.5L29.5 20.5H57.5V53.5H6.5Z";
/// The front, a little open.
const FRONT: &str = "M6.5 53.5L12.5 29.5H62.5L57.5 53.5Z";
const SHEET: &str = "M15.5 6.5H38.5L49.5 17.5V57.5H15.5Z";
const CORNER: &str = "M38.5 6.5V17.5H49.5Z";

/// Line width: on the grid of 64, and on the one of 16 for sidebars and lists.
const LINE: f32 = 1.5;
const THIN: f32 = 1.0;

fn svg(grid: u32, body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{grid}" height="{grid}" viewBox="0 0 {grid} {grid}">{body}</svg>"#)
}

fn path(d: &str, fill: &str, stroke: &str, width: f32) -> String {
    if d.is_empty() {
        return String::new();
    }
    format!(r#"<path d="{d}" fill="{fill}" stroke="{stroke}" stroke-width="{width}"/>"#)
}

/// An outline, filled, with lines on it.
fn large(p: &Palette, fill: &str, outline: &str, lines: &str) -> String {
    svg(64, &(path(outline, fill, p.text, LINE) + &path(lines, "none", p.text, LINE)))
}

fn small(p: &Palette, fill: &str, outline: &str, lines: &str) -> String {
    svg(16, &(path(outline, fill, p.text, THIN) + &path(lines, "none", p.text, THIN)))
}

fn folder(p: &Palette, fill: &str, lines: Lines) -> String {
    svg(
        64,
        &(path(FOLDER, fill, p.text, LINE)
            + &path("M7.5 24.5H56.5", "none", p.line, 1.0)
            + &path(lines, "none", p.text, LINE)),
    )
}

/// A sheet; the turned corner says what kind it is.
fn file(p: &Palette, tint: &str, lines: Lines) -> String {
    svg(
        64,
        &(path(SHEET, p.bg, p.text, LINE) + &path(CORNER, tint, p.text, LINE) + &path(lines, "none", p.text, LINE)),
    )
}

/// A sheet with a word across it, drawn, not typed: no font is asked for.
fn word(p: &Palette, tint: &str, lines: Lines) -> String {
    svg(
        64,
        &(path(SHEET, p.bg, p.text, LINE)
            + &path(CORNER, p.surface, p.text, LINE)
            + &path("M15.5 38.5H49.5V52.5H15.5Z", tint, p.text, LINE)
            + &path(lines, "none", p.text, LINE)),
    )
}

const PDF: Lines = "M23.5 50V42.5H27.5V46.5H23.5M31 42.5H33.5L35.5 44.5V47.5L33.5 49.5H31ZM39.5 50V42.5H43.5M39.5 46.5H42.5";
const TABLE: Lines = "M23.5 30.5H41.5V45.5H23.5ZM23.5 35.5H41.5M23.5 40.5H41.5M30.5 30.5V45.5";
const SLIDE: Lines = "M23.5 30.5H41.5V42.5H23.5ZM32.5 42.5V46.5M27 46.5H38";
const PROMPT: Lines = "M25.5 33.5L30.5 38.5L25.5 43.5M32.5 44.5H40.5";
const LETTER: Lines = "M25.5 45.5L32.5 30.5L39.5 45.5M28 40.5H37";
const ZIP: Lines = "M32.5 12V16M32.5 19V23M32.5 26V30M29.5 33.5H35.5V41.5H29.5Z";
const SEAL: Lines = "M27.5 29.5H37.5V39.5H27.5ZM29.5 39.5V47.5L32.5 45L35.5 47.5V39.5";

const BIN: &str = "M16.5 18.5H48.5L45.5 57.5H19.5Z";
const DISK: &str = "M8.5 20.5H56.5V44.5H8.5Z";
const STICK: &str = "M20.5 22.5H44.5V56.5H20.5Z";

// The small ones, on a grid of 16: the thing itself, not a folder with it on.
const S_FOLDER: &str = "M1.5 3.5H5.5L7.5 5.5H14.5V13.5H1.5Z";
const S_HOUSE: Lines = "M1.5 7.5L8 2L14.5 7.5M3.5 6.5V13.5H12.5V6.5M6.5 13.5V9.5H9.5V13.5";
const S_SCREEN: Lines = "M1.5 2.5H14.5V11.5H1.5ZM5 14.5H11";
const S_SHEET: &str = "M3.5 1.5H9.5L12.5 4.5V14.5H3.5Z";
const S_CORNER: Lines = "M9.5 1.5V4.5H12.5";
const S_TEXT: Lines = "M6 7.5H10M6 9.5H10M6 11.5H9";
const S_PAGE: Lines = "M3.5 1.5H12.5V14.5H3.5ZM6 5.5H10M6 8.5H10M6 11.5H9";
const S_PICTURE: Lines = "M1.5 2.5H14.5V13.5H1.5ZM2 12L6 8L9 11L11 9L14 12M11 5.5H12";
const S_FILM: Lines = "M1.5 2.5H14.5V13.5H1.5ZM6.5 5.5V10.5L10.5 8Z";
const S_SERVER: Lines = "M1.5 2.5H14.5V13.5H1.5ZM1.5 8H14.5M4 5.5H6M4 10.5H6";
const S_DOWN: Lines = "M8.5 1.5V10M4.5 6.5L8.5 10.5L12.5 6.5M2.5 13.5H14.5";
const S_NOTE: Lines = "M5.5 11.5V2.5H13.5V10.5M5.5 11.5H2.5V13.5H5.5ZM13.5 10.5H10.5V12.5H13.5Z";
const S_DASHED: Lines = "M1.5 2.5H4M6 2.5H10M12 2.5H14.5M14.5 4.5V7M14.5 9V11.5M14.5 13.5H12M10 13.5H6M4 13.5H1.5M1.5 11.5V9M1.5 7V4.5";
const S_PEOPLE: Lines = "M5.5 2.5H10.5V7.5H5.5ZM2.5 14V10.5H13.5V14";
const S_CODE: Lines = "M5.5 3.5L1.5 8L5.5 12.5M10.5 3.5L14.5 8L10.5 12.5";
const S_GLOBE: Lines = "M2.5 2.5H13.5V13.5H2.5ZM2.5 8H13.5M8 2.5V13.5";
const S_STAR: Lines = "M4.5 1.5H11.5V13.5L8 10.5L4.5 13.5Z";
const S_CLOCK: Lines = "M2.5 2.5H13.5V13.5H2.5ZM7.5 5V8.5H11";
const S_LENS: Lines = "M2.5 2.5H9.5V9.5H2.5ZM9.5 9.5L14 14";
const S_BIN: &str = "M3.5 4.5H12.5L11.5 14.5H4.5Z";
const S_LID: Lines = "M1.5 4.5H14.5M6.5 4.5V2.5H9.5V4.5";
const S_DISK: &str = "M1.5 4.5H14.5V11.5H1.5Z";
const S_STICK: &str = "M4.5 6.5H11.5V14.5H4.5Z";

/// One name, drawn for both grids.
pub struct Icon {
    pub context: &'static str,
    pub names: &'static [&'static str],
    pub large: String,
    pub small: String,
}

/// A drawing of lines alone, for GTK to color like the text around it.
pub struct Symbol {
    pub context: &'static str,
    pub name: &'static str,
    pub svg: String,
}

/// GTK fills symbolic icons and knows no strokes: every line becomes a bar of its own.
fn bars(d: &str) -> String {
    let mut out = String::new();
    let (mut at, mut from) = ((0.0, 0.0), (0.0, 0.0));
    let mut line = |a: (f32, f32), b: (f32, f32)| {
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let n = x.hypot(y);
        let (x, y) = if n == 0.0 { return } else { (x / n * THIN / 2.0, y / n * THIN / 2.0) };
        // Half a width past both ends, so that corners close. Always the same way round.
        let corners = [(a.0 - x - y, a.1 - y + x), (a.0 - x + y, a.1 - y - x), (b.0 + x + y, b.1 + y - x), (b.0 + x - y, b.1 + y + x)];
        for (i, c) in corners.iter().enumerate() {
            out += &format!("{}{:.2} {:.2}", if i == 0 { "M" } else { "L" }, c.0, c.1);
        }
        out.push('Z');
    };
    let starts: Vec<usize> = d.char_indices().filter(|(_, c)| c.is_ascii_alphabetic()).map(|(i, _)| i).collect();
    for (k, &i) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(d.len());
        let n: Vec<f32> = d[i + 1..end].split_whitespace().filter_map(|w| w.parse().ok()).collect();
        let to = match (&d[i..=i], n.as_slice()) {
            ("M", &[x, y]) => {
                (at, from) = ((x, y), (x, y));
                continue;
            }
            ("L", &[x, y]) => (x, y),
            ("H", &[x]) => (x, at.1),
            ("V", &[y]) => (at.0, y),
            ("Z", []) => from,
            other => panic!("not a straight line: {other:?}"),
        };
        line(at, to);
        at = to;
    }
    out
}

pub fn symbols() -> Vec<Symbol> {
    let disk = format!("{S_DISK}M4 9.5H8M11 9.5H12");
    let stick = format!("{S_STICK}M6.5 6.5V2.5H9.5V6.5");
    let bin = format!("{S_BIN}{S_LID}");
    let places: &[(&str, &str)] = &[
        ("folder", S_FOLDER),
        ("folder-open", "M1.5 3.5H5.5L7.5 5.5H12.5V8.5M1.5 3.5V13.5H12.5L14.5 8.5H4.5L1.5 13.5"),
        ("inode-directory", S_FOLDER),
        ("user-home", S_HOUSE),
        ("user-desktop", S_SCREEN),
        ("folder-documents", S_PAGE),
        ("folder-download", S_DOWN),
        ("folder-music", S_NOTE),
        ("folder-pictures", S_PICTURE),
        ("folder-videos", S_FILM),
        ("folder-templates", S_DASHED),
        ("folder-publicshare", S_PEOPLE),
        ("folder-remote", S_GLOBE),
        ("folder-bookmarks", S_STAR),
        ("folder-saved-search", S_LENS),
        ("network-workgroup", S_GLOBE),
        ("network-server", S_SERVER),
        ("user-trash", &bin),
        ("user-trash-full", &format!("{bin}M6.5 7V12M9.5 7V12")),
        ("user-bookmarks", S_STAR),
    ];
    let devices: &[(&str, &str)] = &[
        ("drive-harddisk", &disk),
        ("drive-harddisk-system", &disk),
        ("drive-harddisk-solidstate", &disk),
        ("drive-harddisk-usb", &disk),
        ("drive-removable-media", &stick),
        ("media-removable", &stick),
        ("media-flash", "M3.5 1.5H9.5L12.5 4.5V14.5H3.5ZM6.5 4V6.5M8.5 4V6.5"),
        ("computer", "M1.5 2.5H14.5V10.5H1.5ZM8 10.5V13.5M4.5 13.5H11.5"),
    ];
    let actions: &[(&str, &str)] = &[
        ("go-previous", "M10.5 2.5L5 8L10.5 13.5"),
        ("go-next", "M5.5 2.5L11 8L5.5 13.5"),
        ("go-up", "M2.5 10.5L8 5L13.5 10.5"),
        ("go-down", "M2.5 5.5L8 11L13.5 5.5"),
        ("go-home", S_HOUSE),
        ("system-search", S_LENS),
        ("edit-find", S_LENS),
        ("document-open-recent", S_CLOCK),
        ("media-eject", "M3.5 9.5L8 4L12.5 9.5ZM3.5 12.5H12.5"),
        ("window-close", "M4 4L12 12M12 4L4 12"),
        ("view-refresh", "M13.5 2.5V6.5H9.5M13.5 6.5L11.5 3.5H4.5L2.5 5.5V10.5L4.5 12.5H11.5L13.5 10.5"),
        ("view-grid", "M2.5 2.5H6.5V6.5H2.5ZM9.5 2.5H13.5V6.5H9.5ZM2.5 9.5H6.5V13.5H2.5ZM9.5 9.5H13.5V13.5H9.5Z"),
        ("view-list", "M2.5 3.5H4.5M7 3.5H13.5M2.5 8.5H4.5M7 8.5H13.5M2.5 13.5H4.5M7 13.5H13.5"),
        ("view-list-bullet", "M2.5 3.5H4.5M7 3.5H13.5M2.5 8.5H4.5M7 8.5H13.5M2.5 13.5H4.5M7 13.5H13.5"),
        ("folder-new", "M8.5 13.5H1.5V3.5H5.5L7.5 5.5H14.5V8M12.5 9.5V14.5M10 12.5H15"),
        ("document-new", "M8.5 14.5H3.5V1.5H9.5L12.5 4.5V8M12.5 9.5V14.5M10 12.5H15"),
    ];
    [("places", places), ("devices", devices), ("actions", actions)]
        .iter()
        .flat_map(|(context, l)| l.iter().map(|(name, d)| Symbol { context, name, svg: svg(16, &format!(r##"<path d="{}" fill="#000"/>"##, bars(d))) }))
        .collect()
}

pub fn all(p: &Palette) -> Vec<Icon> {
    let mut v = Vec::new();
    let mut add = |context, names, large, small| v.push(Icon { context, names, large, small });

    let bare = |l: Lines| small(p, "none", "", l);
    let open = path(FOLDER, p.surface, p.text, LINE) + &path(FRONT, p.bg, p.text, LINE);
    add("places", &["folder", "inode-directory"], folder(p, p.surface, ""), small(p, p.surface, S_FOLDER, ""));
    add(
        "places",
        &["folder-open", "folder-drag-accept", "folder-visiting"],
        svg(64, &open),
        small(p, p.surface, S_FOLDER, "M1.5 13.5L4.5 8.5H14.5"),
    );
    for (names, tint, lines, little) in [
        (&["user-home", "folder-home", "go-home"][..], p.surface, HOUSE, S_HOUSE),
        (&["user-desktop"], p.surface, SCREEN, S_SCREEN),
        (&["folder-documents"], p.blue_tint, TEXT, S_PAGE),
        (&["folder-download", "folder-downloads"], p.green_tint, DOWN, S_DOWN),
        (&["folder-music"], p.purple_tint, NOTE, S_NOTE),
        (&["folder-pictures"], p.pink_tint, PICTURE, S_PICTURE),
        (&["folder-videos"], p.ochre_tint, FILM, S_FILM),
        (&["folder-templates"], p.surface, DASHED, S_DASHED),
        (&["folder-publicshare"], p.surface, PEOPLE, S_PEOPLE),
        (&["folder-projects"], p.rust_tint, CODE, S_CODE),
        (&["folder-remote", "network-workgroup"], p.surface, GLOBE, S_GLOBE),
        (&["folder-bookmarks"], p.surface, STAR, S_STAR),
        (&["folder-saved-search"], p.surface, LENS, S_LENS),
        (&["folder-recent", "document-open-recent"], p.surface, CLOCK, S_CLOCK),
    ] {
        add("places", names, folder(p, tint, lines), bare(little));
    }
    add("apps", &["org.xfce.thunar", "system-file-manager"], folder(p, p.surface, LENS), small(p, p.surface, S_FOLDER, ""));

    let lid = "M11.5 18.5H53.5M26.5 18.5V12.5H38.5V18.5";
    add("places", &["user-trash"], large(p, p.bg, BIN, lid), small(p, "none", S_BIN, S_LID));
    add(
        "places",
        &["user-trash-full"],
        large(p, p.surface, BIN, &format!("{lid}M26.5 26V50M32.5 26V50M38.5 26V50")),
        small(p, "none", S_BIN, &format!("{S_LID}M6.5 7V12M9.5 7V12")),
    );
    add(
        "places",
        &["network-server"],
        large(p, p.surface, "M12.5 12.5H52.5V52.5H12.5Z", "M12.5 32.5H52.5M18.5 22.5H24.5M18.5 42.5H24.5"),
        bare(S_SERVER),
    );

    let light = "M47.5 35.5H50.5V38.5H47.5Z";
    let s_disk = small(p, "none", S_DISK, "M4 9.5H8M11 9.5H12");
    add("devices", &["drive-harddisk", "drive-harddisk-system"], large(p, p.surface, DISK, &format!("M14.5 37.5H30.5{light}")), s_disk.clone());
    add("devices", &["drive-harddisk-solidstate"], large(p, p.surface, DISK, &format!("M14.5 27.5H26.5V37.5H14.5Z{light}")), s_disk.clone());
    add("devices", &["drive-harddisk-usb"], large(p, p.surface, DISK, &format!("M14.5 37.5H30.5{light}M42.5 20.5V13.5H50.5V20.5")), s_disk);
    add(
        "devices",
        &["drive-removable-media", "media-removable", "drive-harddisk-removable"],
        large(p, p.surface, STICK, "M25.5 22.5V9.5H39.5V22.5M29.5 14.5V17.5M35.5 14.5V17.5"),
        small(p, "none", S_STICK, "M6.5 6.5V2.5H9.5V6.5"),
    );
    add(
        "devices",
        &["media-flash"],
        large(p, p.surface, "M18.5 8.5H38.5L46.5 16.5V56.5H18.5Z", "M24.5 14V21M30.5 14V21M36.5 14V21"),
        small(p, "none", "M3.5 1.5H9.5L12.5 4.5V14.5H3.5Z", "M6.5 4V6.5M8.5 4V6.5"),
    );
    add(
        "devices",
        &["media-optical", "drive-optical"],
        large(p, p.surface, "M32.5 8.5A24 24 0 1 1 32.4 8.5Z", "M32.5 26.5A6 6 0 1 1 32.4 26.5Z"),
        small(p, "none", "M8 1.5A6.5 6.5 0 1 1 7.9 1.5Z", "M8 6A2 2 0 1 1 7.9 6Z"),
    );
    add(
        "devices",
        &["computer"],
        large(p, p.surface, "M8.5 12.5H56.5V44.5H8.5Z", "M8.5 38.5H56.5M26.5 44.5V52.5H38.5V44.5M20.5 52.5H44.5"),
        bare("M1.5 2.5H14.5V10.5H1.5ZM8 10.5V13.5M4.5 13.5H11.5"),
    );

    for (names, tint, lines, little) in [
        (&["unknown", "application-x-generic", "application-octet-stream"][..], p.surface, "", ""),
        (&["text-x-generic", "text-x-preview", "text-plain", "text-markdown", "x-office-document"], p.blue_tint, TEXT, S_TEXT),
        (&["text-x-script", "text-html", "text-css", "text-x-source", "application-json", "text-rust", "text-x-python", "text-x-csrc", "text-x-c++src", "text-x-chdr", "text-x-lua", "text-javascript", "application-javascript", "application-xml", "application-toml", "application-yaml", "application-x-shellscript"], p.rust_tint, CODE, "M7 7.5L5.5 9.5L7 11.5M9 7.5L10.5 9.5L9 11.5"),
        (&["application-x-executable", "application-x-sharedlib", "application-x-desktop"], p.solid_bg, PROMPT, "M5.5 7.5L7.5 9.5L5.5 11.5M8 11.5H10.5"),
        (&["image-x-generic"], p.pink_tint, PICTURE, "M4 13L7 9L9 11.5L10 10L12 13"),
        (&["audio-x-generic"], p.purple_tint, NOTE, "M7.5 11.5V6.5H10.5M5.5 10.5H7.5V12.5H5.5Z"),
        (&["video-x-generic"], p.ochre_tint, FILM, "M6.5 7V12L10 9.5Z"),
        (&["font-x-generic"], p.surface, LETTER, "M5.5 12L8 6.5L10.5 12M6.5 10.5H9.5"),
        (&["x-office-spreadsheet"], p.green_tint, TABLE, "M5.5 7.5H10.5V12.5H5.5ZM5.5 10H10.5M8 7.5V12.5"),
        (&["x-office-presentation"], p.ochre_tint, SLIDE, "M5.5 7.5H10.5V11.5H5.5Z"),
        (&["application-certificate"], p.surface, SEAL, "M6.5 6.5H9.5V9.5H6.5ZM6.5 9.5V12.5M9.5 9.5V12.5"),
        (&["package-x-generic"], p.ochre_tint, ZIP, "M8 3V5M8 6V8M6.5 9.5H9.5V12.5H6.5Z"),
    ] {
        add("mimetypes", names, file(p, tint, lines), small(p, p.bg, S_SHEET, &format!("{S_CORNER}{little}")));
    }
    add(
        "mimetypes",
        &["application-pdf"],
        word(p, p.rust_tint, PDF),
        small(p, p.rust_tint, S_SHEET, &format!("{S_CORNER}{S_TEXT}")),
    );
    v
}

/// The folders of the theme: size, then context.
pub const SIZES: [(&str, &str); 3] = [
    ("scalable", "Size=64\nMinSize=29\nMaxSize=512"),
    ("small", "Size=16\nMinSize=8\nMaxSize=28"),
    ("symbolic", "Size=16\nMinSize=8\nMaxSize=512"),
];
const CONTEXTS: [(&str, &str); 5] =
    [("actions", "Actions"), ("apps", "Applications"), ("devices", "Devices"), ("mimetypes", "MimeTypes"), ("places", "Places")];

pub fn index(name: &str) -> String {
    let dirs: Vec<_> = SIZES.iter().flat_map(|s| CONTEXTS.iter().map(move |c| (s, c))).collect();
    let list: Vec<_> = dirs.iter().map(|(s, c)| format!("{}/{}", s.0, c.0)).collect();
    let mut s = format!(
        "[Icon Theme]\nName={name}\nComment=Line drawings in papershell's colors\nInherits=Adwaita,hicolor\nExample=folder\nDirectories={}\n",
        list.join(",")
    );
    for (size, context) in dirs {
        s += &format!("\n[{}/{}]\n{}\nType=Scalable\nContext={}\n", size.0, context.0, size.1, context.1);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn complete() {
        for t in [Theme::Paper, Theme::Ink] {
            let p = t.palette();
            let v = all(p);
            let mut names: Vec<_> = v.iter().flat_map(|i| i.names).collect();
            let n = names.len();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), n, "a name twice");
            for i in &v {
                assert!(index("x").contains(&format!("[small/{}]", i.context)), "{}", i.context);
                for s in [&i.large, &i.small] {
                    assert!(s.starts_with("<svg") && s.ends_with("</svg>") && s.contains(p.text), "{:?}", i.names);
                }
            }
            for wanted in ["folder", "user-home", "text-x-generic", "drive-harddisk"] {
                assert!(names.contains(&&wanted), "{wanted}");
            }
        }
    }
}
