use super::super::Baseline;
use super::*;
use audio_analyzer::report::{Export, Reference};
use std::path::{Path, PathBuf};

fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn destination(extension: &str) -> Option<PathBuf> {
    let mut path = rfd::FileDialog::new()
        .set_title("測定結果を新しいファイルに保存")
        .set_file_name(format!("sonde.{extension}"))
        .add_filter(extension.to_ascii_uppercase(), &[extension])
        .save_file()?;
    if path
        .extension()
        .is_none_or(|s| !s.eq_ignore_ascii_case(extension))
    {
        let mut name = path.into_os_string();
        name.push(".");
        name.push(extension);
        path = PathBuf::from(name);
    }
    Some(path)
}

impl Studio {
    pub(in crate::desktop) fn show_export(&mut self) {
        if self.session.is_none()
            && self.document.is_some()
            && self.export.is_none()
            && self.request_png.is_none()
        {
            self.dialog = Some(Dialog::Export);
        }
    }

    pub(super) fn outputs(&mut self, ui: &mut Ui) {
        let Some(doc) = self.document.clone() else {
            return;
        };
        let reading = doc.reading().clone();
        let f = doc.asset.clip.format();
        let scope = if doc.selected.is_some() {
            "選択区間"
        } else {
            "ファイル全体"
        };
        hint(
            ui,
            format!(
                "{scope}　 {}  –  {}　·　FFT {}",
                time(f.seconds(reading.region.start)),
                time(f.seconds(reading.region.end)),
                reading.spectrum.size.get()
            ),
        );
        ui.add_space(4.);
        for (format, ext, title, desc, glyph) in [
            (
                Some(Export::Json),
                "json",
                "測定レポート　JSON",
                "測定値・検出区間・比較基準として読み込めるスペクトラム",
                Icon::FileJson,
            ),
            (
                Some(Export::Csv),
                "csv",
                "周波数データ　CSV",
                "全 FFT ビンのレベルと、利用可能な伝達関数・コヒーレンス",
                Icon::Table2,
            ),
            (
                None,
                "png",
                "画面を保存　PNG",
                "現在の画面を画像で保存。音源名も画像に含まれます。",
                Icon::Image,
            ),
        ] {
            if choice(ui, title, desc, glyph, false)
                && let Some(path) = destination(ext)
            {
                self.dialog = None;
                self.notice = None;
                if path.exists() {
                    self.notify(
                        "同名のファイルがあります。新しい名前で保存してください。",
                        true,
                    );
                    return;
                }
                if let Some(format) = format {
                    let origin = doc.asset.origin();
                    match Task::spawn("sonde-report", move |_| {
                        format.save(&path, &reading, origin)?;
                        Ok(filename(&path))
                    }) {
                        Ok(task) => self.export = Some(task),
                        Err(e) => self.notify(e.to_string(), true),
                    }
                } else {
                    self.request_png = Some(path);
                    self.settled = 0;
                }
                return;
            }
        }
        ui.add_space(3.);
        hint(
            ui,
            "音声データは書き出しません。既存ファイルを保護するため、新しい名前を指定してください。",
        );
    }

    pub(super) fn compare(&mut self, ui: &mut Ui) {
        if let Some(base) = &self.baseline {
            ui.label(RichText::new(&base.name).font(bold(16.)).color(AMBER));
            hint(
                ui,
                format!(
                    "{} Hz　·　FFT {}　·　{} LUFS",
                    base.trace.format.rate(),
                    base.trace.size.get(),
                    optional(base.trace.integrated)
                ),
            );
            let name = if base.visible {
                "基準線を隠す"
            } else {
                "基準線を表示する"
            };
            if action(
                ui,
                name,
                if base.visible {
                    Icon::EyeOff
                } else {
                    Icon::Eye
                },
                Tone::Field,
                true,
            ) {
                self.toggle_baseline();
                self.dialog = None;
            }
        } else {
            hint(
                ui,
                "現在の音を記録し、別の音源や区間と周波数ごとの強さを比較できます。固定した基準はアプリを閉じるまで保持します。",
            );
        }
        ui.add_space(4.);
        let pin = if self.baseline.is_some() {
            "現在の測定で基準を置き換える"
        } else {
            "現在の測定を基準にする"
        };
        let enabled = self
            .data()
            .is_some_and(|d| !d.stale() && d.reading().spectrum.windows > 0);
        if action(ui, pin, Icon::Bookmark, Tone::Primary, enabled) {
            self.pin_baseline();
            self.dialog = None;
        }
        if action(
            ui,
            "JSON レポートを読み込む",
            Icon::FileJson,
            Tone::Field,
            true,
        ) && let Some(path) = rfd::FileDialog::new()
            .set_title("Sonde の測定レポートを開く")
            .add_filter("JSON", &["json"])
            .pick_file()
        {
            match Reference::load(&path) {
                Ok(trace) => {
                    self.chart.forget_reference();
                    self.baseline = Some(Baseline {
                        name: filename(&path),
                        trace,
                        visible: true,
                    });
                    self.view = View::Spectrum;
                }
                Err(e) => self.notify(format!("基準を読み込めませんでした　{e}"), true),
            }
            self.dialog = None;
        }
        if self.baseline.is_some() && action(ui, "基準を消去", Icon::Trash2, Tone::Bare, true)
        {
            self.baseline = None;
            self.chart.forget_reference();
            self.dialog = None;
        }
        hint(
            ui,
            "正確に比較するには、同じサンプルレート・FFT サイズ・測定時間を使用してください。",
        );
    }
}
