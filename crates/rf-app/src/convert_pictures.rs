//! The picture converter's options: the dialog that asks for them (Shift+click on a format of "Dönüştür", or the "…" row), and the
//! ones kept as a format's defaults, which a plain click on that format uses.
//!
//! WHY the boxes: the dialog offered six qualities, five longest sides and a white background, so a JPEG at 80, a picture 1600 px
//! wide or one on black could not be asked for. The offered ones stay a click away and only fill the box above them: what the box
//! says is what is used.
//!
//! WHY the kept ones are values (`Settings::convert_pictures`): they were the places of the chosen buttons in their rows
//! (`Settings::convert_defaults`), which cannot say 80, and would mean something else once a row gets another button. A record kept
//! that way is still read (see [`old_rows`]) and is written as values the next time defaults are kept for its format.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::*;
use rf_convert::{Metadata, PictureFormat, PictureOptions};
use rf_ui::input::{InputEvent, InputState};
use rf_ui::{h_flex, v_flex};

use crate::prompt::{Body, Button, Kind, SideButton, segmented, text_box};
use crate::settings::Settings;
use crate::t;
use crate::theme::{self, Palette};

/// The options kept for `format`, `None` when none are.
pub(crate) fn kept(cx: &App, format: PictureFormat) -> Option<PictureOptions> {
    kept_in(cx.global::<Settings>(), format)
}

fn kept_in(s: &Settings, format: PictureFormat) -> Option<PictureOptions> {
    match s.convert_pictures.get(format.label()) {
        Some(o) => Some(sound(*o, format)),
        None => s.convert_defaults.get(&old_key(format)).and_then(|v| old_rows(format, v)),
    }
}

/// The options with what no dialog could have kept put right: the settings file can be edited by hand.
fn sound(o: PictureOptions, format: PictureFormat) -> PictureOptions {
    PictureOptions { quality: o.quality.clamp(1, 100), max_side: o.max_side.filter(|s| *s > 0).map(|s| s.min(longest(format))), ..o }
}

fn keep_in(s: &mut Settings, format: PictureFormat, options: PictureOptions) {
    forget_in(s, format);
    s.convert_pictures.insert(format.label().to_string(), options);
}

/// Forgets the options kept for `format`, an old record of them too: it would come back in their place.
fn forget_in(s: &mut Settings, format: PictureFormat) {
    s.convert_pictures.remove(format.label());
    s.convert_defaults.remove(&old_key(format));
}

/// Where a format's old record is. The ICO key is its own: rows kept under "picture:ICO" name the longest sides of before issue
/// 2947 (4000 and down) and would read as icon sizes at the same places.
fn old_key(format: PictureFormat) -> String {
    if format == PictureFormat::Ico { "picture:ICO:icon".to_string() } else { format!("picture:{}", format.label()) }
}

/// An old record: the places of the quality, the longest side (0: the picture's own size), the notes and the frames in the rows the
/// dialog had. The lists are those rows as they were, not the ones offered now: they must not change.
fn old_rows(format: PictureFormat, rows: &[usize]) -> Option<PictureOptions> {
    let &[quality, side, metadata, frames] = rows else { return None };
    let sides: &[u32] = if format == PictureFormat::Ico { &[256, 128, 64, 48, 32, 24, 16] } else { &[4000, 2560, 1920, 1280, 800] };
    Some(PictureOptions {
        quality: [60, 75, 85, 90, 95, 100].get(quality).copied().unwrap_or(90),
        max_side: side.checked_sub(1).and_then(|i| sides.get(i)).copied(),
        metadata: METADATA.get(metadata).copied().unwrap_or_default(),
        first_frame_only: frames == 1,
        ..Default::default()
    })
}

/// The row of the camera's notes, in its order.
const METADATA: [Metadata; 3] = [Metadata::Remove, Metadata::KeepWithoutLocation, Metadata::Keep];

/// The largest longest side that can be typed: what an icon file can hold (issue 2947), else what a JPEG can.
fn longest(format: PictureFormat) -> u32 {
    if format == PictureFormat::Ico { 256 } else { 65_535 }
}

/// A row with a box to type in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Quality,
    Side,
    Background,
}

impl Row {
    /// The rows that mean something for `format`.
    fn of(format: PictureFormat) -> Vec<Row> {
        let mut rows = Vec::new();
        if format.lossy() {
            rows.push(Row::Quality);
        }
        rows.push(Row::Side);
        if !format.keeps_transparency() {
            rows.push(Row::Background);
        }
        rows
    }

    fn label(self, format: PictureFormat) -> &'static str {
        match self {
            // (WebP: a quality of 100 is the lossless file)
            Row::Quality if format == PictureFormat::Webp => t!("Kalite (WebP'de 100: kayıpsız)"),
            Row::Quality => t!("Kalite"),
            Row::Side => t!("En uzun kenar"),
            Row::Background => t!("Arka plan (saydam yerler)"),
        }
    }

    /// The buttons under the box: a label and what it puts into the box.
    fn picks(self, format: PictureFormat) -> Vec<(SharedString, String)> {
        match self {
            Row::Quality => [60, 75, 85, 90, 95, 100].iter().map(|q| (q.to_string().into(), q.to_string())).collect(),
            Row::Side => {
                let sides: &[u32] = if format == PictureFormat::Ico { &[256, 128, 64, 48, 32, 24, 16] } else { &[4000, 2560, 1920, 1280, 800] };
                std::iter::once((t!("Asıl boyut").into(), String::new())).chain(sides.iter().map(|s| (format!("{s} px").into(), s.to_string()))).collect()
            }
            Row::Background => vec![(t!("Beyaz").into(), "#FFFFFF".to_string()), (t!("Siyah").into(), "#000000".to_string())],
        }
    }

    /// The box's text for `options`.
    fn text(self, options: &PictureOptions) -> String {
        match self {
            Row::Quality => options.quality.to_string(),
            Row::Side => options.max_side.map(|s| s.to_string()).unwrap_or_default(),
            Row::Background => {
                let [r, g, b] = options.background;
                rf_win::accent::to_hex(u32::from_be_bytes([0, r, g, b]))
            }
        }
    }

    /// Puts what the box says into `options`, or says what is wrong with it.
    fn read(self, text: &str, format: PictureFormat, options: &mut PictureOptions) -> Result<(), String> {
        let text = text.trim();
        match self {
            Row::Quality => {
                let quality = text.parse::<u8>().ok().filter(|q| (1..=100).contains(q));
                options.quality = quality.ok_or_else(|| t!("1 ile 100 arasında bir sayı girin").to_string())?;
            }
            Row::Side if text.is_empty() => options.max_side = None,
            Row::Side => {
                let max = longest(format);
                let side = text.strip_suffix("px").unwrap_or(text).trim_end().parse::<u32>().ok().filter(|s| (1..=max).contains(s));
                options.max_side = Some(side.ok_or_else(|| t!("1 ile {max} arasında bir sayı girin ya da boş bırakın").replace("{max}", &max.to_string()))?);
            }
            Row::Background => {
                let color = rf_win::accent::parse_hex(text).ok_or_else(|| t!("Rengi #RRGGBB biçiminde yazın, örneğin #F7630C.").to_string())?;
                let [_, r, g, b] = color.to_be_bytes();
                options.background = [r, g, b];
            }
        }
        Ok(())
    }

    /// Which button says the same as the box ("fff" is White too), if one does.
    fn picked(self, text: &str, format: PictureFormat) -> Option<usize> {
        let value = |text: &str| {
            let mut o = PictureOptions::default();
            self.read(text, format, &mut o).ok().map(|()| o)
        };
        let typed = value(text)?;
        self.picks(format).iter().position(|(_, pick)| value(pick) == Some(typed))
    }
}

/// The options dialog, then the conversion of `items` to `format`.
pub(crate) fn dialog(items: Vec<PathBuf>, format: PictureFormat, window: &mut Window, cx: &mut App) {
    let kept = kept(cx, format);
    let first = kept.unwrap_or_default();
    let form: Rc<RefCell<Option<WeakEntity<Form>>>> = Rc::default();
    let made = form.clone();
    let body: crate::prompt::MakeBody = Box::new(move |submit, window, cx| {
        let view = cx.new(|cx| Form::new(format, &first, submit, window, cx));
        *made.borrow_mut() = Some(view.downgrade());
        let (keys, enter) = (view.clone(), view.clone());
        Body {
            view: view.into(),
            has_keys: Rc::new(move |window: &Window, cx: &App| keys.read(cx).at(window, cx).is_some()),
            enter: Rc::new(move |first: bool, window: &mut Window, cx: &mut App| enter.update(cx, |f, cx| f.enter(first, window, cx))),
        }
    });

    let (check, keep) = crate::convert_defaults::check();
    let reset = kept.is_some().then(|| {
        let form = form.clone();
        SideButton {
            icon: rf_ui::IconName::RotateCcw,
            tip: t!("Varsayılanı sıfırla").into(),
            run: Rc::new(move |window: &mut Window, cx: &mut App| {
                if let Some(view) = form.borrow().as_ref().and_then(WeakEntity::upgrade) {
                    view.update(cx, |f, cx| f.set(&PictureOptions::default(), window, cx));
                }
                crate::settings::update(cx, move |s| forget_in(s, format));
                false
            }),
        }
    });

    let title = t!("{format} biçimine dönüştür").replace("{format}", format.label());
    let message = format!("{}: {}", t!("Seçili"), crate::i18n::items(items.len()));
    let go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, cx| {
        let Some(view) = form.borrow().as_ref().and_then(WeakEntity::upgrade) else { return Ok(()) };
        // an error shows at its box; an empty one here keeps the dialog open
        let Some(options) = view.update(cx, |f, cx| f.read(cx)) else { return Err(String::new()) };
        if keep.get() {
            crate::settings::update(cx, move |s| keep_in(s, format, options));
        }
        crate::status_center::convert_pictures(cx, items.clone(), format, options);
        Ok(())
    });
    crate::prompt::show_form_with(title, Some(message), body, vec![check], vec![go, Button::cancel()], reset, window, cx);
}

/// The rows under the dialog's message: those with a box, then the camera's notes and the frames.
struct Form {
    format: PictureFormat,
    boxes: Vec<(Row, Entity<InputState>)>,
    metadata: Metadata,
    first_frame_only: bool,
    error: Option<(Row, String)>,
    _subs: Vec<Subscription>,
}

impl Form {
    fn new(format: PictureFormat, options: &PictureOptions, submit: Rc<dyn Fn(&mut Window, &mut App)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let boxes: Vec<(Row, Entity<InputState>)> =
            Row::of(format).into_iter().map(|row| (row, cx.new(|cx| InputState::new(window, cx).default_value(row.text(options))))).collect();
        let subs = boxes
            .iter()
            .map(|(_, input)| {
                let submit = submit.clone();
                cx.subscribe_in(input, window, move |this: &mut Form, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => submit(window, cx),
                    InputEvent::Change => {
                        this.error = None;
                        // (the button that says the same is lit)
                        cx.notify();
                    }
                    _ => {}
                })
            })
            .collect();
        Self { format, boxes, metadata: options.metadata, first_frame_only: options.first_frame_only, error: None, _subs: subs }
    }

    fn set(&mut self, options: &PictureOptions, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        for (row, input) in &self.boxes {
            input.update(cx, |s, cx| s.set_value(row.text(options), window, cx));
        }
        (self.metadata, self.first_frame_only) = (options.metadata, options.first_frame_only);
        cx.notify();
    }

    /// The options as the dialog says them, or `None` with the first wrong box marked.
    fn read(&mut self, cx: &mut Context<Self>) -> Option<PictureOptions> {
        let mut options = PictureOptions { metadata: self.metadata, first_frame_only: self.first_frame_only, ..Default::default() };
        for (row, input) in &self.boxes {
            if let Err(e) = row.read(&input.read(cx).value(), self.format, &mut options) {
                self.error = Some((*row, e));
                cx.notify();
                return None;
            }
        }
        Some(options)
    }

    /// The box that has the keyboard.
    fn at(&self, window: &Window, cx: &App) -> Option<usize> {
        self.boxes.iter().position(|(_, i)| i.read(cx).focus_handle(cx).is_focused(window))
    }

    fn go(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = self.boxes.get(ix) {
            input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
            cx.notify();
        }
    }

    /// The keyboard onto the first box (`true`) or the last, coming round from the dialog's buttons.
    fn enter(&self, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.go(if first { 0 } else { self.boxes.len() - 1 }, window, cx);
    }

    /// Tab (`step` 1) and Shift+Tab (-1): the next box, or on to the dialog's buttons past the first or the last.
    fn tab(&self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        match self.at(window, cx).and_then(|i| i.checked_add_signed(step)).filter(|n| *n < self.boxes.len()) {
            Some(n) => self.go(n, window, cx),
            None => cx.propagate(),
        }
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::for_window(window);
        let mut rows = Vec::new();
        for (ix, (row, input)) in self.boxes.iter().enumerate() {
            let row = *row;
            let text = input.read(cx).value();
            let wrong = self.error.as_ref().filter(|(r, _)| *r == row).map(|(_, e)| e.clone());
            let border = if wrong.is_some() {
                p.danger
            } else if input.read(cx).focus_handle(cx).is_focused(window) {
                p.accent
            } else {
                p.border
            };
            let suffix = match row {
                Row::Quality => None,
                Row::Side => Some(div().flex_shrink_0().pl_1().text_sm().text_color(p.text_tertiary).child("px").into_any_element()),
                Row::Background => rf_win::accent::parse_hex(&text)
                    .map(|c| div().flex_shrink_0().size(px(16.)).rounded(theme::RADIUS_SM).border_1().border_color(p.border).bg(rgb(c)).into_any_element()),
            };
            let picks = row.picks(self.format);
            let lit = row.picked(&text, self.format).unwrap_or(picks.len());
            let (labels, texts): (Vec<SharedString>, Vec<String>) = picks.into_iter().unzip();
            let pick = cx.listener(move |this, i: &usize, window, cx| {
                if let (Some((_, input)), Some(text)) = (this.boxes.get(ix), texts.get(*i)) {
                    input.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
                    this.error = None;
                    cx.notify();
                }
            });
            rows.push(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .child(div().min_w_0().text_xs().text_color(p.text_secondary).child(row.label(self.format)))
                            .child(div().w(px(120.)).flex_shrink_0().child(text_box(input, false, suffix, border, &p))),
                    )
                    .child(segmented(format!("pic-{ix}"), &labels, lit, &p, move |i, window, cx| pick(&i, window, cx)))
                    .children(wrong.map(|e| div().text_xs().text_color(p.danger).child(e))),
            );
        }
        let choice = |label: &'static str, row: Div| v_flex().gap_1().child(div().text_xs().text_color(p.text_secondary).child(label)).child(row);
        // the camera's notes, for the formats that can hold them
        if matches!(self.format, PictureFormat::Jpeg | PictureFormat::Png | PictureFormat::Webp) {
            let options = [t!("Kaldır"), t!("Konum hariç sakla"), t!("Hepsini sakla")].map(SharedString::from);
            let on = METADATA.iter().position(|m| *m == self.metadata).unwrap_or(0);
            let pick = cx.listener(|this, i: &usize, _, cx| {
                this.metadata = METADATA.get(*i).copied().unwrap_or_default();
                cx.notify();
            });
            rows.push(choice(t!("Üst veri (EXIF)"), segmented("pic-metadata", &options, on, &p, move |i, window, cx| pick(&i, window, cx))));
        }
        // the frames of an animated picture, for the formats that can hold them
        if rf_convert::holds_animation(self.format) {
            let options = [t!("Tüm kareler"), t!("Yalnızca ilk kare")].map(SharedString::from);
            let pick = cx.listener(|this, i: &usize, _, cx| {
                this.first_frame_only = *i == 1;
                cx.notify();
            });
            rows.push(choice(t!("Kareler"), segmented("pic-frames", &options, usize::from(self.first_frame_only), &p, move |i, window, cx| pick(&i, window, cx))));
        }
        v_flex()
            .id("picture-form")
            .gap_3()
            .on_action(cx.listener(|this, _: &crate::actions::DialogNext, window, cx| this.tab(1, window, cx)))
            .on_action(cx.listener(|this, _: &crate::actions::DialogPrev, window, cx| this.tab(-1, window, cx)))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    // named one by one: `super::*` would bring in GPUI's `test` attribute
    use super::{Row, forget_in, keep_in, kept_in, old_rows};
    use crate::settings::Settings;
    use rf_convert::{Metadata, PictureFormat as F, PictureOptions};

    fn old(key: &str, rows: &[usize]) -> Settings {
        let mut s = Settings::default();
        s.convert_defaults.insert(key.to_string(), rows.to_vec());
        s
    }

    #[test]
    fn defaults_kept_by_their_place_are_read_as_what_they_meant() {
        let of = |f: F, rows: &[usize]| old_rows(f, rows).unwrap();
        assert_eq!(of(F::Png, &[3, 0, 0, 0]), PictureOptions::default(), "the rows as the old dialog opened");
        let small = of(F::Jpeg, &[0, 3, 1, 1]);
        assert_eq!((small.quality, small.max_side), (60, Some(1920)));
        assert_eq!((small.metadata, small.first_frame_only, small.background), (Metadata::KeepWithoutLocation, true, [255; 3]));
        assert_eq!([0, 1, 2, 3, 4, 5].map(|q| of(F::Jpeg, &[q, 0, 0, 0]).quality), [60, 75, 85, 90, 95, 100]);
        assert_eq!([1, 2, 3, 4, 5].map(|s| of(F::Jpeg, &[3, s, 0, 0]).max_side.unwrap()), [4000, 2560, 1920, 1280, 800]);
        assert_eq!([1, 2, 3, 4, 5, 6, 7].map(|s| of(F::Ico, &[3, s, 0, 0]).max_side.unwrap()), [256, 128, 64, 48, 32, 24, 16]);
        assert_eq!(of(F::Png, &[3, 0, 2, 0]).metadata, Metadata::Keep);
        // (a place out of range: the usual quality, the picture's own size, no notes)
        assert_eq!(of(F::Png, &[99, 99, 99, 99]), PictureOptions::default());
        assert_eq!(old_rows(F::Png, &[1, 2]), None, "a record of other rows says nothing");
    }

    #[test]
    fn an_old_record_counts_until_new_defaults_are_kept_or_it_is_reset() {
        let mut s = old("picture:JPEG", &[1, 4, 0, 0]);
        assert_eq!(kept_in(&s, F::Jpeg).map(|o| (o.quality, o.max_side)), Some((75, Some(1280))));
        assert_eq!(kept_in(&s, F::Png), None, "another format's");
        let own = PictureOptions { quality: 82, max_side: Some(1600), background: [0; 3], ..Default::default() };
        keep_in(&mut s, F::Jpeg, own);
        assert_eq!(kept_in(&s, F::Jpeg), Some(own));
        assert!(s.convert_defaults.is_empty(), "the old record is gone, or a reset would bring it back");
        forget_in(&mut s, F::Jpeg);
        assert_eq!(kept_in(&s, F::Jpeg), None);
        let mut s = old("picture:JPEG", &[1, 4, 0, 0]);
        forget_in(&mut s, F::Jpeg);
        assert_eq!(kept_in(&s, F::Jpeg), None);
        // the record of before issue 2947 has 4000 px where the icon's has 256
        assert_eq!(kept_in(&old("picture:ICO", &[3, 1, 0, 0]), F::Ico), None);
        assert_eq!(kept_in(&old("picture:ICO:icon", &[3, 1, 0, 0]), F::Ico).unwrap().max_side, Some(256));
        // the other dialogs' records are not touched
        let mut s = old("audio:MP3", &[1, 0, 0, 0, 0]);
        keep_in(&mut s, F::Jpeg, own);
        assert!(s.convert_defaults.contains_key("audio:MP3"));
    }

    #[test]
    fn kept_defaults_survive_the_settings_file() {
        let mut s = Settings::default();
        let own = PictureOptions { quality: 82, max_side: None, background: [0x20, 0, 0xFF], metadata: Metadata::Keep, first_frame_only: true };
        keep_in(&mut s, F::Jpeg, own);
        keep_in(&mut s, F::Jxl, PictureOptions { max_side: Some(1600), ..own });
        let back = Settings::parse_lenient_pub(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(kept_in(&back, F::Jpeg), Some(own));
        assert_eq!(kept_in(&back, F::Jxl).unwrap().max_side, Some(1600));
    }

    #[test]
    fn a_kept_default_edited_by_hand_is_put_right() {
        let read = |text: &str, f: F| kept_in(&Settings::parse_lenient_pub(text).unwrap(), f).unwrap();
        assert_eq!(read("[convert_pictures.JPEG]\nquality = 70\n", F::Jpeg), PictureOptions { quality: 70, ..Default::default() }, "what is not said is the usual");
        let odd = read("[convert_pictures.JPEG]\nquality = 0\nmax_side = 0\n", F::Jpeg);
        assert_eq!((odd.quality, odd.max_side), (1, None));
        let odd = read("[convert_pictures.ICO]\nquality = 200\nmax_side = 4000\n", F::Ico);
        assert_eq!((odd.quality, odd.max_side), (100, Some(256)));
        let odd = read("[convert_pictures.JPEG]\nquality = 1000\nmax_side = 1600\n", F::Jpeg);
        assert_eq!((odd.quality, odd.max_side), (90, Some(1600)), "a value that cannot be read does not take the others with it");
    }

    #[test]
    fn each_format_is_asked_only_what_it_can_use() {
        assert_eq!(Row::of(F::Jpeg), [Row::Quality, Row::Side, Row::Background]);
        assert_eq!(Row::of(F::Webp), [Row::Quality, Row::Side]);
        assert_eq!(Row::of(F::Bmp), [Row::Side, Row::Background]);
        assert_eq!(Row::of(F::Ico), [Row::Side]);
    }

    #[test]
    fn a_box_is_read_or_refused() {
        let read = |row: Row, f: F, text: &str| {
            let mut o = PictureOptions::default();
            row.read(text, f, &mut o).ok().map(|()| o)
        };
        let quality = |t: &str| read(Row::Quality, F::Jpeg, t).map(|o| o.quality);
        assert_eq!([quality("1"), quality(" 82 "), quality("100")], [Some(1), Some(82), Some(100)]);
        assert_eq!([quality(""), quality("0"), quality("101"), quality("300"), quality("8,5"), quality("-5")], [None; 6]);
        let side = |f: F, t: &str| read(Row::Side, f, t).map(|o| o.max_side);
        assert_eq!([side(F::Jpeg, ""), side(F::Jpeg, "1600"), side(F::Jpeg, "1600 px")], [Some(None), Some(Some(1600)), Some(Some(1600))]);
        assert_eq!([side(F::Jpeg, "65535"), side(F::Ico, "100")], [Some(Some(65_535)), Some(Some(100))]);
        assert_eq!([side(F::Jpeg, "0"), side(F::Jpeg, "65536"), side(F::Jpeg, "wide"), side(F::Ico, "257")], [None; 4]);
        let background = |t: &str| read(Row::Background, F::Jpeg, t).map(|o| o.background);
        assert_eq!([background("#102030"), background("fff")], [Some([0x10, 0x20, 0x30]), Some([255; 3])]);
        assert_eq!([background(""), background("black")], [None; 2]);
    }

    #[test]
    fn a_button_is_lit_when_the_box_says_the_same() {
        for f in F::ALL {
            for row in Row::of(f) {
                for (i, (_, text)) in row.picks(f).iter().enumerate() {
                    assert_eq!(row.picked(text, f), Some(i), "{f:?} {row:?} {text}");
                }
                // the dialog opens with the usual options, and each has its button
                assert!(row.picked(&row.text(&PictureOptions::default()), f).is_some(), "{f:?} {row:?}");
            }
        }
        assert_eq!(Row::Quality.picked("82", F::Jpeg), None);
        assert_eq!(Row::Background.picked("000", F::Jpeg), Some(1));
        let own = PictureOptions { quality: 82, max_side: Some(1600), background: [0x10, 0x20, 0x30], ..Default::default() };
        assert_eq!([Row::Quality, Row::Side, Row::Background].map(|r| r.text(&own)), ["82", "1600", "#102030"]);
    }
}
