//! Numerical detail and a virtualized event list. A long damaged file may
//! contain tens of thousands of findings. Only visible rows need painting.

use super::*;
use audio_analyzer::{
    Format,
    analysis::{Channel, Finding, Kind},
};

impl Studio {
    pub(super) fn findings(&mut self, ui: &mut Ui) {
        let Some(doc) = self.document.clone() else {
            return;
        };
        let f = doc.asset.clip.format();
        if let Some(selection) = &doc.selected {
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut self.check_all,
                    false,
                    format!("選択区間　{} 件", selection.findings.len()),
                );
                ui.selectable_value(
                    &mut self.check_all,
                    true,
                    format!("音源全体　{} 件", doc.full.findings.len()),
                );
            });
        }
        let reading = if self.check_all {
            &doc.full
        } else {
            doc.reading()
        };
        let levels = &reading.levels;
        let range = &reading.region;
        let total = doc.asset.clip.frames().len();
        let asset = &doc.asset;
        let channels = if let Some(r) = asset.route.right() {
            format!("L {}  /  R {}", asset.route.left() + 1, r + 1)
        } else {
            format!("Mono {}", asset.route.left() + 1)
        };
        let description = format!(
            "{}  –  {}　 ·　 {} Hz　 ·　 {}",
            time(f.seconds(range.start)),
            time(f.seconds(range.end)),
            f.rate(),
            channels
        );
        hint(ui, description);

        ui.add_space(2.);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            let pair = &levels.channels;
            let channel = |i: usize| {
                if pair.len() == 1 {
                    "Mono"
                } else {
                    ["L", "R"][i]
                }
            };
            table_row(ui, "入力", pair, |i, _| channel(i).into());
            table_row(ui, "サンプルピーク", pair, |_, c| {
                format!("{} dBFS", db(c.peak_dbfs))
            });
            table_row(ui, "トゥルーピーク", pair, |_, c| {
                format!("{} dBTP", db(c.true_peak_dbtp))
            });
            table_row(ui, "RMS", pair, |_, c| format!("{} dBFS", db(c.rms_dbfs)));
            table_row(ui, "DC オフセット", pair, |_, c| {
                format!("{:+.3} %", c.dc * 100.)
            });
            table_row(ui, "フルスケール", pair, |_, c| {
                format!("{} samples", c.full_scale_samples)
            });
        });
        if f.stereo() {
            let change = levels.mono_change_db.map_or("—".into(), db);
            let corr = levels
                .correlation
                .map_or("—".into(), |v| format!("{v:+.3}"));
            hint(
                ui,
                format!("位相相関　{corr}　　　モノ合成時の変化　{change} dB"),
            );
        }

        let peak = levels.peak();
        if peak.peak_dbfs > -160.
            && action(
                ui,
                &format!("最大ピークへ移動　{}", time(f.seconds(peak.peak_frame))),
                Icon::LocateFixed,
                Tone::Field,
                true,
            )
        {
            self.nav.fit(
                peak.peak_frame.saturating_sub(f.rate() as usize / 4)
                    ..(peak.peak_frame + f.rate() as usize / 4).min(total),
                total,
            );
            self.seek(peak.peak_frame);
            self.dialog = None;
        }
        ui.separator();

        if reading.findings.is_empty() {
            ui.colored_label(MINT, "この範囲に該当する区間はありません。");
        } else {
            let height = (ui.ctx().content_rect().height() - 495.).clamp(88., 230.);
            ScrollArea::vertical()
                .id_salt(("events", self.check_all, range.start, range.end))
                .max_height(height)
                .show_rows(ui, 38., reading.findings.len(), |ui, rows| {
                    for i in rows {
                        let item = reading.findings[i];
                        if finding_row(ui, i, item, f) {
                            self.visit_finding(item, f, total);
                        }
                    }
                });
        }
        hint(
            ui,
            "フルスケール、モノ合成での減衰、静かな区間を検出します。意図した演出も含まれるため、前後の音を確認してください。",
        );
    }
    fn visit_finding(&mut self, item: Finding, format: Format, total: usize) {
        let pad = format.rate() as usize / 5;
        let region = item.start.saturating_sub(pad)..(item.end + pad).min(total);
        self.pause();
        self.nav.fit(region.clone(), total);
        self.dialog = None;
        self.select(region);
        if self.job.is_some() {
            self.pending_cursor = Some(item.start);
        } else {
            self.nav.cursor = item.start;
        }
        self.view = if item.kind == Kind::Quiet {
            View::Loudness
        } else {
            View::Stereo
        };
    }
}

fn finding_row(ui: &mut Ui, i: usize, item: Finding, f: Format) -> bool {
    let (label, color, glyph) = event_label(item.kind);
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::click());
    let p = ui.painter();
    let text = format!(
        "{}  –  {}",
        time(f.seconds(item.start)),
        time(f.seconds(item.end))
    );
    response.widget_info(|| {
        WidgetInfo::labeled(Role::Button, true, format!("{} {label} {text}", i + 1))
    });
    p.rect_filled(r, 6., if response.hovered() { HOT } else { FIELD });
    if response.has_focus() {
        border(p, r, 6., MINT);
    }
    icon(p, r.left_center() + vec2(19., 0.), glyph, 16., color);
    p.text(
        r.left_center() + vec2(37., 0.),
        Align2::LEFT_CENTER,
        label,
        font(13.),
        color,
    );
    p.text(
        r.right_center() - vec2(36., 0.),
        Align2::RIGHT_CENTER,
        text,
        mono(12.),
        MAIN,
    );
    icon(
        p,
        r.right_center() - vec2(16., 0.),
        Icon::ChevronRight,
        15.,
        MUTED,
    );
    let reason = match item.kind {
        Kind::FullScale => "サンプルの絶対値が 1 以上です。過大入力の有無を確認してください。",
        Kind::Cancellation => {
            "200 ms 以上、相関が −0.5 未満かつモノ合成で 6 dB を超える減衰があります。"
        }
        Kind::Quiet => "300 ms 以上、ピークが −80 dBFS 未満です。",
    };
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!("{reason}\n前後 200 ms を含めて選択"))
        .clicked()
}

fn table_row(
    ui: &mut Ui,
    label: &str,
    channels: &[Channel],
    value: impl Fn(usize, &Channel) -> String,
) {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::hover());
    let p = ui.painter();
    p.text(r.left_center(), Align2::LEFT_CENTER, label, font(13.), TEXT);
    let mut description = label.to_owned();
    for (i, c) in channels.iter().enumerate() {
        let x = r.right() - 6. - (channels.len() - 1 - i) as f32 * 148.;
        let text = value(i, c);
        description.push(' ');
        description.push_str(&text);
        p.text(
            pos2(x, r.center().y),
            Align2::RIGHT_CENTER,
            text,
            mono(12.5),
            PAIR[i],
        );
    }
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &description));
}
