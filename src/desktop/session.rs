//! A live measurement temporarily occupies the workspace. Keep the previous
//! document until a new take has also passed offline analysis.
use super::{Dialog, Error, Live, Navigation, Request, Route, Studio, View};
use audio_analyzer::device::{Capture, CaptureResult, Endpoint};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stop {
    Analyze,
    Discard,
}

pub(super) struct Session {
    pub endpoint: Endpoint,
    pub latest: Option<Arc<Live>>,
    capture: Capture,
    stop: Option<Stop>,
    previous: Previous,
}

impl Session {
    pub fn stopping(&self) -> bool {
        self.stop.is_some()
    }
    pub fn close(self) {
        let _ = self.capture.finish();
    }
}

struct Previous {
    nav: Navigation,
    show: [bool; 2],
    phase_align: bool,
    view: View,
}

impl Previous {
    fn park(app: &mut Studio) -> Self {
        let previous = Self {
            nav: std::mem::take(&mut app.nav),
            show: app.chart.show,
            phase_align: app.chart.phase_align,
            view: app.view,
        };
        app.chart.reset_source();
        previous
    }

    fn restore(self, app: &mut Studio) {
        app.nav = self.nav;
        app.chart.show = self.show;
        app.chart.phase_align = self.phase_align;
        app.chart.invalidate();
        app.view = self.view;
    }
}

impl Studio {
    pub(super) fn start_capture(&mut self, endpoint: Endpoint, route: Route) {
        if self.job.is_some() || self.session.is_some() {
            return;
        }
        self.pause();
        self.dialog = None;
        self.notice = None;
        match Capture::start(endpoint.clone(), route, self.fft) {
            Ok(capture) => {
                self.session = Some(Session {
                    capture,
                    endpoint,
                    latest: None,
                    stop: None,
                    previous: Previous::park(self),
                });
            }
            Err(e) => self.notify(e.to_string(), true),
        }
    }

    pub(super) fn stop_capture(&mut self, action: Stop) {
        // A second Space or a late click must never change the final action.
        if let Some(session) = &mut self.session
            && !session.stopping()
        {
            session.stop = Some(action);
            session.capture.request_stop();
        }
    }

    pub(super) fn poll_capture(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Some(new) = session.capture.take_latest() {
            session.latest = Some(new);
            self.chart.invalidate();
        }
        if !session.capture.is_finished() {
            return;
        }
        let session = self.session.take().expect("polled session");
        let result = session.capture.finish();
        let live_view = self.view;
        session.previous.restore(self);
        if session.stop == Some(Stop::Discard) {
            self.notify("入力を破棄し、前の表示に戻りました", false);
            return;
        }
        match result {
            Ok(take) => {
                self.view = live_view;
                self.analyze_take(take, session.endpoint.name);
            }
            Err(Error::Cancelled) => {}
            Err(e) => {
                self.devices.error = Some(e.to_string());
                self.dialog = Some(Dialog::Inputs);
            }
        }
    }

    fn analyze_take(&mut self, take: CaptureResult, name: String) {
        self.analyze(Request::Take(take.clip, take.route, name));
        if let Some(warning) = take.warning {
            self.notify(format!("入力が停止しました　{warning}"), true);
        } else if take.interruptions > 0 || take.lost_frames > 0 {
            self.notify(
                format!(
                    "中断 {} 回・欠落 {} フレーム。直近の連続区間を解析します",
                    take.interruptions, take.lost_frames
                ),
                true,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discarding_live_data_restores_file_coordinates_and_invalidates_trace() {
        let mut app = Studio::new(View::Transfer);
        app.nav.cursor = 89092;
        app.nav.fixed_hz = Some(660.);
        app.nav.time.zoom(0.5, 0.25, 0.01);
        app.chart.show = [false, true];
        app.chart.phase_align = true;
        let previous = Previous::park(&mut app);
        assert!(app.nav.fixed_hz.is_none());
        assert_eq!(app.nav.cursor, 0);
        assert_eq!(app.chart.show, [true, true]);
        assert!(!app.chart.phase_align);
        app.view = View::Stereo;
        app.chart.dirty = false;
        app.nav.cursor = 33;
        previous.restore(&mut app);
        assert_eq!(app.nav.cursor, 89092);
        assert_eq!(app.nav.fixed_hz, Some(660.));
        assert_eq!(app.nav.time.span, 0.25);
        assert_eq!(app.view, View::Transfer);
        assert_eq!(app.chart.show, [false, true]);
        assert!(app.chart.dirty && app.chart.phase_align);
    }
}
