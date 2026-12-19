use std::time::Duration;

use audio_analyzer::device::{self, Endpoint, Specification};

use super::*;

#[derive(Default)]
pub(in crate::desktop) struct Devices {
    pub(in crate::desktop) error: Option<String>,
    listing: Option<Task<Vec<Endpoint>>>,
    checking: Option<Task<Specification>>,
    list: Vec<Endpoint>,
    current: Option<Endpoint>,
    spec: Option<Specification>,
    route: Option<Route>,
    pub(in crate::desktop) file_route: Option<Route>,
}

impl Devices {
    fn busy(&self) -> bool {
        self.listing.is_some() || self.checking.is_some()
    }

    fn refresh(&mut self) {
        if self.busy() {
            return;
        }
        self.list.clear();
        self.spec = None;
        self.route = None;
        self.current = None;
        self.error = None;
        match Task::spawn("sonde-endpoints", |_| device::list()) {
            Ok(job) => self.listing = Some(job),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn probe(&mut self, endpoint: Endpoint) {
        if self.busy() {
            return;
        }
        self.error = None;
        self.current = Some(endpoint.clone());
        self.spec = None;
        self.route = None;
        match Task::spawn("sonde-query", move |_| endpoint.probe()) {
            Ok(job) => self.checking = Some(job),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub(in crate::desktop) fn poll(&mut self, ctx: &Context) {
        if let Some(result) = self.listing.as_mut().and_then(Task::poll) {
            self.listing = None;
            match result {
                Ok(list) if list.is_empty() => {
                    self.error = Some("利用できる入力機器が見つかりませんでした。".into())
                }
                Ok(list) => self.list = list,
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if let Some(result) = self.checking.as_mut().and_then(Task::poll) {
            self.checking = None;
            match result {
                Ok(spec) => {
                    self.route = Route::first(spec.channels.len()).ok();
                    self.spec = Some(spec);
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(45));
        }
    }
}

fn label(d: &Endpoint) -> String {
    format!(
        "{}　{}{}",
        d.backend.label(),
        d.name,
        if d.default { "　(既定)" } else { "" }
    )
}

impl Studio {
    pub(in crate::desktop) fn open_inputs(&mut self) {
        if self.session.is_some() {
            return;
        }
        self.pause();
        self.dialog = Some(Dialog::Inputs);
        if self.devices.list.is_empty() {
            self.devices.refresh();
        }
    }

    pub(super) fn inputs(&mut self, ui: &mut Ui) {
        let devices = &mut self.devices;
        hint(
            ui,
            "選んだ機器の入力を測定します。音声はメモリ内に直近30秒だけ保持し、スピーカーには送りません。",
        );
        ui.add_space(3.);
        ui.label("入力機器");
        let current = devices
            .current
            .as_ref()
            .map_or("機器を選択…".to_owned(), label);
        let mut next = None;
        let busy = devices.busy();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("endpoints")
                    .width(ui.available_width() - 47.)
                    .height(240.)
                    .truncate()
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.set_min_width(400.);
                        for (i, device) in devices.list.iter().enumerate() {
                            let selected = devices.current.as_ref() == Some(device);
                            let text = label(device);
                            if ui
                                .push_id(i, |ui| {
                                    ui.add(egui::Button::selectable(selected, &text).truncate())
                                        .on_hover_text(text)
                                })
                                .inner
                                .clicked()
                            {
                                next = Some(device.clone());
                            }
                        }
                    });
                let (r, _) = ui.allocate_exact_size(vec2(36., 31.), Sense::hover());
                if Button::new("再検索")
                    .icon(Icon::RefreshCw)
                    .tone(Tone::Field)
                    .compact(true)
                    .show(ui, r, "refresh")
                    .clicked()
                {
                    devices.refresh();
                }
            });
        });
        if let Some(endpoint) = next {
            devices.probe(endpoint);
        }
        if busy || devices.busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                hint(ui, "機器を確認しています…");
            });
        }
        if let Some(endpoint) = &devices.current
            && endpoint.backend.is_loopback()
        {
            hint(
                ui,
                "ループバックでは、この再生機器に流れる音声を測定します。",
            );
        }
        if let Some(spec) = &devices.spec
            && let Some(route) = &mut devices.route
        {
            let buffer = spec
                .buffer
                .map_or(String::new(), |n| format!("　·　{n} frames"));
            ui.label(
                RichText::new(format!(
                    "{} Hz　·　{} ch{buffer}",
                    spec.rate,
                    spec.channels.len()
                ))
                .color(MINT)
                .font(mono(13.)),
            );
            ui.separator();
            channel_ui(ui, route, &spec.channels);
            hint(
                ui,
                "伝達関数を測る場合は、L に基準、R に測定信号を割り当てます。",
            );
        }
        if let Some(err) = &devices.error {
            ui.colored_label(RED, "入力を開始できませんでした");
            hint(ui, err);
            let asio = devices
                .current
                .as_ref()
                .is_some_and(|d| d.backend.label() == "ASIO");
            let advice = if asio {
                "機器の接続を確認してください。別のアプリがこのドライバーを使用している場合は、解放してから再検索してください。"
            } else if cfg!(windows)
                && (err.contains("80070057") || err.contains("パラメーターが間違っています"))
            {
                "Windows が入力の初期化を拒否しました。対応機器では、一覧の ASIO を選択してチャンネルを確認してください。"
            } else {
                "入力機器の接続とアクセス許可を確認し、再検索するか別の機器を選択してください。"
            };
            hint(ui, advice);
            if !asio && let Some(current) = &devices.current {
                let driver = devices
                    .list
                    .iter()
                    .find(|d| d.backend.label() == "ASIO" && current.name.contains(&d.name))
                    .cloned();
                if let Some(driver) = driver
                    && action(
                        ui,
                        &format!("ASIO　{} を選択", driver.name),
                        Icon::AudioLines,
                        Tone::Field,
                        true,
                    )
                {
                    devices.probe(driver);
                }
            }
        }
        ui.add_space(4.);
        if action(
            ui,
            "測定を開始",
            Icon::Radio,
            Tone::Primary,
            devices.route.is_some() && !busy,
        ) && let (Some(endpoint), Some(route)) = (devices.current.clone(), devices.route)
        {
            self.start_capture(endpoint, route);
        }
    }
}

pub(super) fn channel_ui(ui: &mut Ui, route: &mut Route, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let ch = |i: usize| {
        if names[i] == format!("CH {}", i + 1) || names[i].starts_with(&format!("{} · ", i + 1)) {
            names[i].clone()
        } else {
            format!("{}　{}", i + 1, names[i])
        }
    };
    let count = names.len();
    let (mut left, mut right) = (route.left(), route.right());
    if left >= count || right.is_some_and(|i| i >= count) {
        left = 0;
        right = (count > 1).then_some(1);
    }
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 12.) * 0.5;
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.colored_label(MINT, if right.is_some() { "L　左" } else { "Mono" });
            egui::ComboBox::from_id_salt("chan-a")
                .width(width)
                .truncate()
                .selected_text(ch(left))
                .show_ui(ui, |ui| {
                    let old = left;
                    for i in 0..count {
                        if ui.selectable_value(&mut left, i, ch(i)).clicked() && right == Some(i) {
                            right = Some(old);
                        }
                    }
                });
        });
        if count > 1 {
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.colored_label(LILAC, "R　右");
                egui::ComboBox::from_id_salt("chan-b")
                    .width(width)
                    .truncate()
                    .selected_text(right.map_or_else(|| "なし（モノラル）".into(), ch))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut right, None, "なし（モノラル）");
                        for i in 0..count {
                            if i != left {
                                ui.selectable_value(&mut right, Some(i), ch(i));
                            }
                        }
                    });
            });
        }
    });
    if let Ok(new) = Route::new(left, right, count) {
        *route = new;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::style;

    #[test]
    fn device_dialog_grows_when_the_driver_query_returns() {
        let mut studio = Studio::new(View::Spectrum);
        let ctx = Context::default();
        style::setup(&ctx);
        let bounds = rect(0., 0., 780., 560.);
        let render = |studio: &mut Studio| {
            for _ in 0..6 {
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(bounds),
                        ..Default::default()
                    },
                    |ui| {
                        studio.dialogs(ui.ctx());
                    },
                )
                .textures_delta
                .clear();
            }
            ctx.memory(|m| m.area_rect(Id::unique(("options", Dialog::Inputs))))
                .unwrap()
        };
        studio.dialog = Some(Dialog::Inputs);
        let initial = render(&mut studio);
        studio.devices.spec = Some(Specification {
            rate: 96000,
            channels: vec!["Left".into(), "Right".into()],
            buffer: Some(1024),
        });
        studio.devices.route = Route::first(2).ok();
        let measured = render(&mut studio);
        assert!(
            measured.height() > initial.height() + 70.,
            "initial={initial:?} measured={measured:?}"
        );
        assert!(bounds.contains_rect(measured));
        studio.devices.error = Some("Driver failed".into());
        let failed = render(&mut studio);
        assert!(failed.height() > measured.height() + 24.);
        assert!(bounds.contains_rect(failed));
    }
}
