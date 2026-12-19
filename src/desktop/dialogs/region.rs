//! Exact editing of the same half-open ranges used by drag selection and CLI.
use super::*;
use audio_analyzer::Format;
use std::ops::Range;

#[derive(Default)]
pub(in crate::desktop) struct RegionEditor {
    start: String,
    end: String,
    frames: bool,
    focus: bool,
}

fn timecode(index: usize, format: Format) -> String {
    let seconds = format.seconds(index);
    let minutes = (seconds / 60.).floor();
    format!("{:02}:{:09.6}", minutes as usize, seconds - 60. * minutes)
}

fn parse(text: &str, format: Format, frames: bool) -> Option<usize> {
    let text = text.trim();
    if frames {
        return text.parse().ok();
    }
    let (min, sec) = if let Some((min, seconds)) = text.split_once(':') {
        let min = min.parse::<u32>().ok()?;
        let sec = seconds.parse::<f64>().ok()?;
        if !(0.0..60.0).contains(&sec) {
            return None;
        }
        (min, sec)
    } else {
        (0, text.parse::<f64>().ok()?)
    };
    let seconds = 60. * f64::from(min) + sec;
    if !seconds.is_finite() || seconds < 0. {
        return None;
    }
    Some((seconds * f64::from(format.rate())).round() as usize)
}

impl RegionEditor {
    fn populate(&mut self, range: Range<usize>, format: Format) {
        if self.frames {
            self.start = range.start.to_string();
            self.end = range.end.to_string();
        } else {
            self.start = timecode(range.start, format);
            self.end = timecode(range.end, format);
        }
    }

    fn range(&self, format: Format, total: usize) -> Option<Range<usize>> {
        let a = parse(&self.start, format, self.frames)?;
        let b = parse(&self.end, format, self.frames)?;
        (a < b && b <= total).then_some(a..b)
    }
}

impl Studio {
    pub(in crate::desktop) fn edit_region(&mut self) {
        if self.session.is_some() || self.job.is_some() {
            return;
        }
        let Some(doc) = &self.document else {
            return;
        };
        self.editor
            .populate(doc.reading().region.clone(), doc.asset.clip.format());
        self.pause();
        self.editor.focus = true;
        self.dialog = Some(Dialog::Region);
    }

    pub(super) fn range_dialog(&mut self, ui: &mut Ui) {
        let Some(doc) = &self.document else {
            return;
        };
        let format = doc.asset.clip.format();
        let total = doc.asset.clip.frames().len();
        let current = doc.reading().region.clone();
        let draft = &mut self.editor;
        let old = draft.frames;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut draft.frames, false, "時間");
            ui.selectable_value(&mut draft.frames, true, "フレーム");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("全体").clicked() {
                    draft.populate(0..total, format);
                }
            });
        });
        if old != draft.frames {
            draft.frames = old;
            let selection = draft.range(format, total).unwrap_or(current);
            draft.frames = !old;
            draft.populate(selection, format);
            draft.focus = true;
        }
        ui.add_space(4.);
        ui.columns(2, |cols| {
            cols[0].label("開始");
            cols[1].label("終了（この位置を含まない）");
            let first = cols[0].add(
                egui::TextEdit::singleline(&mut draft.start)
                    .font(mono(15.))
                    .char_limit(32)
                    .desired_width(f32::INFINITY),
            );
            if draft.focus {
                first.request_focus();
                draft.focus = false;
            }
            cols[1].add(
                egui::TextEdit::singleline(&mut draft.end)
                    .font(mono(15.))
                    .char_limit(32)
                    .desired_width(f32::INFINITY),
            );
        });
        if draft.frames {
            hint(
                ui,
                format!("先頭を 0 として、終了は {total} まで指定できます。"),
            );
        } else {
            hint(
                ui,
                format!(
                    "秒または 分:秒 で指定します。末尾は {} です。",
                    timecode(total, format)
                ),
            );
        }
        let range = draft.range(format, total);
        if let Some(r) = &range {
            ui.label(
                RichText::new(format!(
                    "{} frames　·　{:.6} s　·　{} Hz",
                    r.len(),
                    format.seconds(r.len()),
                    format.rate()
                ))
                .font(mono(13.))
                .color(MINT),
            );
        } else {
            ui.colored_label(RED, "音源の範囲内で、終了を開始より後に指定してください。");
        }
        ui.add_space(4.);
        let apply = action(
            ui,
            "この区間を解析",
            Icon::Scan,
            Tone::Primary,
            range.is_some(),
        );
        if let Some(range) = range
            && (apply || ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            self.dialog = None;
            self.nav.fit(range.clone(), total);
            self.pause();
            self.nav.cursor = range.start;
            self.select(range);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_time_and_frames_round_trip_at_all_supported_rates() {
        for r in [8000, 11025, 44100, 48000, 96000, 384000] {
            let f = Format::new(r, true).unwrap();
            for frame in [
                0,
                1,
                113,
                r as usize * 60 - 1,
                12345677,
                audio_analyzer::MAX_FRAMES,
            ] {
                assert_eq!(parse(&timecode(frame, f), f, false), Some(frame));
            }
            let mut draft = RegionEditor::default();
            draft.populate(17..231, f);
            assert_eq!(draft.range(f, 300), Some(17..231));
            assert_eq!(draft.range(f, 220), None);
        }
    }
    #[test]
    fn invalid_timecodes_and_reverse_ranges_are_not_accepted() {
        let f = Format::new(48000, true).unwrap();
        for text in ["-1", "01:60.00", "1:2:3", "1:-1", "NaN", "inf", ""] {
            assert_eq!(parse(text, f, false), None);
        }
        assert_eq!(parse("0:01.5", f, false), Some(72000));
        assert_eq!(parse("1.5", f, false), Some(72000));
        assert_eq!(parse("123", f, true), Some(123));
        let d = RegionEditor {
            frames: true,
            start: "6".into(),
            end: "2".into(),
            focus: false,
        };
        assert!(d.range(f, 77).is_none());
    }
}
