//! Modals contain secondary actions; the analysis canvas remains visible
//! behind them. The device list and native drivers never run on the UI thread.

mod checks;
mod inputs;
mod output;
mod region;

use eframe::egui::{
    self, Align2, Color32 as Color, Context, CursorIcon, Id, Modal, RichText, Role, ScrollArea,
    Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use lucide_icons::Icon;

use super::{
    Demo, FftSize, Request, Route, Studio, Task, View, inspector::event_label, model::Source,
    style::*,
};
use audio_analyzer::media::EXTENSIONS;
pub(super) use inputs::Devices;
pub(super) use region::RegionEditor;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Dialog {
    Help,
    Inputs,
    Source,
    Settings,
    Baseline,
    Export,
    Findings,
    Region,
}

impl Dialog {
    fn title(self) -> &'static str {
        match self {
            Self::Help => "操作ガイド",
            Self::Inputs => "ライブ入力",
            Self::Source => "解析ソース",
            Self::Settings => "解析と表示",
            Self::Baseline => "比較基準",
            Self::Export => "書き出し",
            Self::Findings => "信号チェック",
            Self::Region => "区間を指定",
        }
    }
}

fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(13.).color(TEXT));
}

fn action(ui: &mut Ui, name: &str, glyph: Icon, tone: Tone, enabled: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.), Sense::hover());
    Button::new(name)
        .icon(glyph)
        .disabled(!enabled)
        .tone(tone)
        .show(ui, r, name)
        .clicked()
}

fn choice(ui: &mut Ui, title: &str, desc: &str, glyph: Icon, active: bool) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 61.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}　{desc}")));
    let p = ui.painter();
    p.rect_filled(r, 7., if response.hovered() { HOT } else { FIELD });
    if active || response.has_focus() {
        border(p, r, 7., MINT);
    }
    icon(
        p,
        pos2(r.left() + 23., r.center().y),
        glyph,
        21.,
        if active { MINT } else { TEXT },
    );
    let w = r.width() - 86.;
    elide(
        p,
        rect(r.left() + 46., r.top() + 8., w, 21.),
        title,
        bold(15.),
        if active { MINT } else { MAIN },
    );
    elide(
        p,
        rect(r.left() + 46., r.top() + 32., w, 20.),
        desc,
        font(13.),
        TEXT,
    );
    icon(
        p,
        pos2(r.right() - 21., r.center().y),
        if active {
            Icon::Check
        } else {
            Icon::ChevronRight
        },
        16.,
        if active { MINT } else { MUTED },
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .inner_margin(22.)
        .corner_radius(12.)
        .stroke(Stroke::new(1., LINE))
}

impl Studio {
    pub(super) fn open_file(&mut self) {
        if self.session.is_some() || self.job.is_some() {
            return;
        }
        self.pause();
        if let Some(path) = rfd::FileDialog::new()
            .set_title("音声ファイルを開く")
            .add_filter("Audio", EXTENSIONS)
            .pick_file()
        {
            self.analyze(Request::File(path, None));
        }
    }

    pub(super) fn drop_files(&mut self, ctx: &Context) {
        if self.session.is_some() || self.job.is_some() || self.dialog.is_some() {
            return;
        }
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        if !files.is_empty() {
            if files.len() == 1 {
                self.analyze(Request::File(files[0].path().to_owned(), None));
            } else {
                self.notify("音声ファイルを1つだけドロップしてください", true);
            }
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("drop")));
            let bounds = ctx.content_rect();
            p.rect_filled(bounds, 0., Color::from_black_alpha(190));
            border(&p, bounds.shrink(12.), 8., MINT);
            icon(
                &p,
                bounds.center() - vec2(0., 30.),
                Icon::FileAudio,
                36.,
                MINT,
            );
            p.text(
                bounds.center() + vec2(0., 23.),
                Align2::CENTER_CENTER,
                "音声ファイルをドロップして解析",
                bold(19.),
                MAIN,
            );
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &Context) {
        if let Some(job) = &self.job {
            let response = Modal::new(Id::unique("loading"))
                .frame(frame())
                .show(ctx, |ui| {
                    ui.set_width(326.);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("音声を解析しています").font(bold(16.)));
                    });
                    ui.add_space(4.);
                    ui.add(
                        egui::ProgressBar::new(job.fraction())
                            .fill(MINT)
                            .desired_height(6.),
                    );
                    ui.add_space(5.);
                    if action(ui, "キャンセル", Icon::X, Tone::Field, true) {
                        job.cancel();
                    }
                });
            if response.should_close() {
                job.cancel();
            }
            return;
        }
        if let Some(dialog) = self.dialog {
            let response = Modal::new(Id::unique(("options", dialog)))
                .frame(frame())
                .show(ctx, |ui| {
                    ui.set_width(492.);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
                    ui.painter().text(
                        r.left_center(),
                        Align2::LEFT_CENTER,
                        dialog.title(),
                        bold(20.),
                        MAIN,
                    );
                    if Button::new("閉じる")
                        .icon(Icon::X)
                        .compact(true)
                        .show(ui, rect(r.right() - 30., r.top(), 30., 30.), "close")
                        .clicked()
                    {
                        self.dialog = None;
                    }
                    ui.add_space(2.);
                    let height = (ctx.content_rect().height() - 122.).max(180.);
                    // An Area reuses its previous size. Give the scroll area
                    // the full budget again when asynchronous content grows.
                    ui.set_max_height(height + 42.);
                    ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| match dialog {
                            Dialog::Help => help(ui),
                            Dialog::Inputs => self.inputs(ui),
                            Dialog::Source => self.sources(ui),
                            Dialog::Settings => self.settings(ui),
                            Dialog::Baseline => self.compare(ui),
                            Dialog::Export => self.outputs(ui),
                            Dialog::Findings => self.findings(ui),
                            Dialog::Region => self.range_dialog(ui),
                        });
                });
            if response.should_close() {
                self.dialog = None;
            }
        } else {
            self.status(ctx);
        }
    }

    fn status(&mut self, ctx: &Context) {
        if let Some(n) = &self.notice {
            let now = std::time::Instant::now();
            if n.expires <= now {
                self.notice = None;
                return;
            }
            ctx.request_repaint_after(n.expires - now);
            let accent = if n.error { RED } else { MINT };
            let toast = egui::Area::new(Id::unique("toast"))
                .anchor(Align2::CENTER_TOP, vec2(0., 76.))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(FIELD)
                        .stroke(Stroke::new(1., accent.gamma_multiply(0.62)))
                        .inner_margin(12.)
                        .corner_radius(7.)
                        .show(ui, |ui| {
                            ui.set_max_width(560.);
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(vec2(24., 24.), Sense::hover());
                                icon(
                                    ui.painter(),
                                    r.center(),
                                    if n.error {
                                        Icon::CircleAlert
                                    } else {
                                        Icon::Check
                                    },
                                    18.,
                                    accent,
                                );
                                ui.add(
                                    egui::Label::new(RichText::new(n.text.as_str()).size(13.))
                                        .wrap(),
                                );
                            });
                        });
                });
            if toast.response.interact(Sense::click()).clicked() {
                self.notice = None;
            }
        }
    }

    fn sources(&mut self, ui: &mut Ui) {
        let asset = self.document.as_ref().map(|d| d.asset.clone());
        if let Some(asset) = &asset
            && let Source::File(path) = &asset.source
        {
            ui.label(
                RichText::new(asset.source.name())
                    .font(bold(14.))
                    .color(MINT),
            );
            hint(
                ui,
                format!(
                    "{} チャンネル　·　{} Hz　·　{}",
                    asset.channels,
                    asset.clip.format().rate(),
                    time(asset.clip.duration())
                ),
            );
            if asset.channels > 1 {
                let list: Vec<_> = (1..=asset.channels).map(|i| format!("CH {i}")).collect();
                let route = self.devices.file_route.get_or_insert_with(|| asset.route);
                inputs::channel_ui(ui, route, &list);
                if *route != asset.route
                    && action(
                        ui,
                        "このチャンネルで再解析",
                        Icon::RefreshCw,
                        Tone::Field,
                        true,
                    )
                {
                    let route = *route;
                    self.analyze(Request::File(path.clone(), Some(route)));
                }
            }
            ui.separator();
        }
        hint(
            ui,
            "デモ音源を選んですぐに解析できます。自動再生はしません。",
        );
        for demo in Demo::ALL {
            let active = asset
                .as_ref()
                .is_some_and(|a| matches!(a.source,Source::Demo(d) if d==demo));
            let (desc, glyph) = match demo {
                Demo::Nightfall => ("シンセとリズムの広がりを聴くオリジナル楽曲", Icon::Music2),
                Demo::Faults => ("過大入力・逆相・音の途切れを含むテスト信号", Icon::Activity),
                Demo::Response => (
                    "左の基準信号と、遅延・フィルターを加えた右の信号",
                    Icon::ChartSpline,
                ),
            };
            if choice(ui, demo.title(), desc, glyph, active) {
                self.view = if demo == Demo::Response {
                    View::Transfer
                } else {
                    View::Spectrum
                };
                self.analyze(Request::Demo(demo));
            }
        }
        ui.add_space(3.);
        if action(ui, "ファイルを開く", Icon::FolderOpen, Tone::Field, true) {
            self.open_file();
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let mut size = self.fft;
        let live = self.session.is_some();
        ui.label("FFT サイズ");
        ui.add_enabled_ui(!live, |ui| {
            ui.horizontal_wrapped(|ui| {
                for n in FftSize::OPTIONS {
                    ui.selectable_value(&mut size, n, n.get().to_string());
                }
            });
        });
        if live {
            hint(ui, "FFT サイズはライブ入力を停止してから変更できます。");
        } else if let Some(doc) = &self.document {
            let rate = doc.asset.clip.format().rate() as f32;
            hint(
                ui,
                format!(
                    "1 ビン {:.2} Hz　·　窓長 {:.1} ms　·　Hann",
                    rate / size.get() as f32,
                    1000. * size.get() as f32 / rate
                ),
            );
        }
        ui.separator();
        ui.label("スペクトラムの平滑化");
        ui.horizontal_wrapped(|ui| {
            for (n, label) in [
                (0, "なし"),
                (24, "1/24 oct"),
                (12, "1/12 oct"),
                (6, "1/6 oct"),
                (3, "1/3 oct"),
            ] {
                ui.selectable_value(&mut self.chart.smooth, n, label);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("表示下限");
            for f in [-60., -90., -120., -150.] {
                ui.selectable_value(&mut self.chart.floor, f, format!("{f:.0} dB"));
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("伝達関数のコヒーレンス下限");
            ui.add(egui::Slider::new(&mut self.chart.threshold, 0.0..=1.).fixed_decimals(2));
        });
        hint(ui, "平滑化・表示下限はグラフにのみ反映されます。");
        ui.add_space(3.);
        let apply = size != self.fft;
        if apply {
            self.fft = size;
            self.dialog = None;
            if let Some(doc) = &self.document {
                self.select(doc.reading().region.clone());
            }
        }
        if action(ui, "閉じる", Icon::Check, Tone::Field, true) {
            self.dialog = None;
        }
    }
}

fn help(ui: &mut Ui) {
    hint(
        ui,
        "音声ファイルをドロップするか、左上の音源名からデモを選んでください。ライブ入力は「停止して解析」で直近30秒を取り込めます。",
    );
    ui.add_space(3.);
    egui::Grid::new("guide")
        .num_columns(2)
        .spacing(vec2(18., 9.))
        .show(ui, |ui| {
            for (key, text) in [
                ("波形をドラッグ", "区間を選択してスペクトラム・音量を再計算"),
                (
                    "クリック  /  ダブルクリック",
                    "波形で再生位置を移動  /  選択と拡大を解除",
                ),
                (
                    "ホイール  /  Shift + ドラッグ",
                    "波形を拡大・縮小  /  左右へ移動",
                ),
                ("周波数グラフ", "クリックで固定・解除、ドラッグで移動"),
                ("1  –  5", "分析ビューを切り替え"),
                ("Space  /  L", "再生・一時停止・入力停止  /  ループ"),
                ("←  →  /  Shift + ←  →", "100 ms  /  10 ms 移動"),
                ("Home  /  R", "測定範囲の先頭へ  /  ズームを解除"),
                ("T", "時間またはフレーム番号で区間を指定"),
                ("B  /  Esc", "比較基準を固定・表示切替  /  固定・選択解除"),
                (
                    "Ctrl + O  /  Ctrl + E",
                    "ファイルを開く  /  測定結果を書き出し",
                ),
                ("Ctrl + A  /  F1", "全体を選択  /  このガイドを表示"),
            ] {
                ui.label(RichText::new(key).font(mono(12.5)).color(MINT));
                ui.label(RichText::new(text).size(13.).color(TEXT));
                ui.end_row();
            }
        });
    ui.separator();
    hint(
        ui,
        "測定はこの端末内で完結します。試聴音量は測定値に影響しません。伝達関数では L が基準信号、R が測定信号です。",
    );
}
