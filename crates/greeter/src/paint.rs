//! The splash's last picture on the bare screen, right after X has started: LightDM
//! takes a moment until the login screen itself is there.
//!
//! LightDM gives up on the screen if this fails, so it never does.

use gtk::gdk_pixbuf::{Pixbuf, PixbufLoader};
use gtk::prelude::*;
use papershell_core::theme::Theme;

use crate::scene::{self, BODY, CELL_STEP, CELLS, FOOT, HEAD, HEIGHT, PAD, WIDTH};
use crate::x;

macro_rules! picture {
    ($theme:expr, $file:literal) => {
        decode(if $theme == Theme::Ink {
            include_bytes!(concat!("../../../plymouth/themes/papershell-ink/", $file, ".png"))
        } else {
            include_bytes!(concat!("../../../plymouth/themes/papershell-paper/", $file, ".png"))
        })
    };
}

fn decode(png: &[u8]) -> Option<Pixbuf> {
    let l = PixbufLoader::new();
    l.write(png).ok()?;
    l.close().ok()?;
    l.pixbuf()
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    /// Blue, green, red, nothing.
    pub bytes: Vec<u8>,
}

impl Canvas {
    fn put(&mut self, p: &Pixbuf, x: i32, y: i32) {
        let (n, stride) = (p.n_channels() as usize, p.rowstride() as usize);
        let bytes = p.read_pixel_bytes();
        for row in 0..p.height() {
            for col in 0..p.width() {
                let (cx, cy) = (x + col, y + row);
                if cx < 0 || cy < 0 || cx >= self.w || cy >= self.h {
                    continue;
                }
                let s = &bytes[row as usize * stride + col as usize * n..][..n];
                let a = if n == 4 { s[3] as u32 } else { 255 };
                let d = &mut self.bytes[((cy * self.w + cx) * 4) as usize..][..3];
                for (i, channel) in [s[2], s[1], s[0]].into_iter().enumerate() {
                    d[i] = ((channel as u32 * a + d[i] as u32 * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
}

/// The card as the splash leaves it.
pub fn card(theme: Theme) -> Option<Canvas> {
    let bg = x::pixel(theme.palette().bg).to_le_bytes();
    let mut c = Canvas { w: WIDTH, h: HEIGHT, bytes: bg.repeat((WIDTH * HEIGHT) as usize) };
    let (frame, kanji, label) = (picture!(theme, "card")?, picture!(theme, "kanji-boot")?, picture!(theme, "label-boot")?);
    let on = picture!(theme, "cell-on")?;
    c.put(&frame, 0, 0);
    c.put(&kanji, (WIDTH - kanji.width()) / 2, (2 * HEAD + BODY - kanji.height()) / 2);
    c.put(&label, WIDTH - PAD - label.width(), (HEAD - label.height()) / 2);
    for i in 0..CELLS as i32 {
        c.put(&on, PAD + i * CELL_STEP, HEAD + BODY + (FOOT - on.height()) / 2);
    }
    Some(c)
}

/// `splash`: the boot splash was just there. Otherwise only the background.
pub fn run(theme: Theme, splash: bool) {
    // Whatever happens, LightDM goes on.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(3));
        std::process::exit(0);
    });
    let r = std::panic::catch_unwind(|| {
        let card = if splash { card(theme) } else { None };
        x::paint(theme.palette().bg, card.as_ref().map(|c| (c.w, c.h, c.bytes.as_slice())), scene::corner)
    });
    match r {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("papershell-greeter: painting: {e}"),
        Err(_) => eprintln!("papershell-greeter: painting failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_card() {
        for theme in [Theme::Ink, Theme::Paper] {
            let c = card(theme).unwrap();
            let at = |x: i32, y: i32| c.bytes[((y * c.w + x) * 4) as usize..][..3].to_vec();
            let color = |s: &str| x::pixel(s).to_le_bytes()[..3].to_vec();
            let p = theme.palette();
            assert_eq!(at(5, 5), color(p.bg));
            assert_eq!(at(0, 100), color(p.line), "the frame");
            assert_eq!(at(PAD + 5, HEAD + BODY + FOOT / 2), color(p.text), "the first cell");
            assert_eq!(at(PAD + 27 * CELL_STEP + 5, HEAD + BODY + FOOT / 2), color(p.text), "the last one");
        }
    }

    #[test]
    fn half_transparent() {
        let mut c = Canvas { w: 1, h: 1, bytes: vec![0, 100, 200, 0] };
        let p = Pixbuf::from_mut_slice(vec![255u8, 100, 0, 128], gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 1, 1, 4);
        c.put(&p, 0, 0);
        c.put(&p, 5, 5); // outside: nothing
        assert_eq!(c.bytes, [0, 100, 228, 0]);
    }
}
