//! One KVM session: HID controller, video pipeline, optional audio, and (in
//! demo mode) the simulators that stand in for real hardware.

use std::sync::Arc;

use kvm_core::settings::Settings;
use kvm_hid::mock::{MockConfig, MockHandle, SIM_SCREEN};
use kvm_hid::{HidController, HidOptions};
use kvm_video::mock::{SceneFn, SimScene};
use kvm_video::pipeline::VideoRequest;
use kvm_video::select::ModeRequest;
use kvm_video::VideoService;

pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct Session {
    pub hid: HidController,
    pub video: VideoService,
    #[cfg(feature = "audio")]
    pub audio: Option<kvm_audio::AudioPassthrough>,
    pub demo: Option<MockHandle>,
    notify: Notify,
}

pub fn hid_options(s: &Settings) -> HidOptions {
    HidOptions {
        preferred: s.hid.device.clone(),
        baud: s.hid.baud,
        auto_baud: s.hid.auto_baud,
        address: s.hid.address,
        auto_connect: s.hid.auto_connect,
        mouse_mode: s.mouse.mode,
        sensitivity: s.mouse.sensitivity,
        scroll_sensitivity: s.mouse.scroll_sensitivity,
        scroll_pixels_per_detent: s.mouse.scroll_pixels_per_detent,
        invert_scroll: s.mouse.invert_scroll,
        horizontal_as_shift_wheel: s.mouse.horizontal_as_shift_wheel,
        side_buttons_as_navigation: s.mouse.side_buttons_as_navigation,
    }
}

pub fn video_request(s: &Settings, explicit: bool) -> VideoRequest {
    VideoRequest {
        device: s.video.device.clone(),
        explicit,
        mode: ModeRequest {
            width: s.video.width,
            height: s.video.height,
            fps: s.video.fps,
            format: s.video.format,
        },
        detect_no_signal: s.video.detect_no_signal,
    }
}

impl Session {
    pub fn start(settings: &Settings, demo: bool, notify: Notify) -> Self {
        let mock = demo.then(|| {
            MockHandle::new(MockConfig {
                chip_baud: settings.hid.baud,
                ..Default::default()
            })
        });
        let scene: Option<SceneFn> = mock.clone().map(|m| {
            let f: SceneFn = Arc::new(move || {
                let t = m.target();
                let cfg = m.config();
                SimScene {
                    cursor: (
                        t.cursor.0 / SIM_SCREEN.0 as f64,
                        t.cursor.1 / SIM_SCREEN.1 as f64,
                    ),
                    buttons: t.buttons,
                    text: t.typed.clone(),
                    caps_lock: t.caps_lock,
                    no_signal: !cfg.target_usb_connected,
                }
            });
            f
        });
        let mut req = video_request(settings, false);
        if demo && req.device.is_none() {
            req.device = Some(kvm_video::backend::mock_device());
        }
        let hid = HidController::spawn(hid_options(settings), mock.clone(), notify.clone());
        let video = VideoService::spawn(req, scene, notify.clone());
        let mut s = Self {
            hid,
            video,
            #[cfg(feature = "audio")]
            audio: None,
            demo: mock,
            notify,
        };
        s.apply_audio(settings);
        s
    }

    /// Start/stop/update audio passthrough according to settings.
    #[allow(unused_variables)]
    pub fn apply_audio(&mut self, s: &Settings) {
        #[cfg(feature = "audio")]
        {
            if !s.audio.enabled {
                self.audio = None;
                return;
            }
            match &self.audio {
                Some(a) => {
                    a.set_volume(s.audio.volume);
                    a.set_muted(s.audio.muted);
                    let st = a.status();
                    let want_in = s.audio.input.clone();
                    if (want_in.is_some() && st.input != want_in)
                        || (s.audio.output.is_some() && st.output != s.audio.output)
                    {
                        self.restart_audio(s);
                    }
                }
                None => self.restart_audio(s),
            }
        }
    }

    #[cfg(feature = "audio")]
    pub fn restart_audio(&mut self, s: &Settings) {
        self.audio = None;
        let video_name = self.video.status().device.map(|d| d.name);
        self.audio = Some(kvm_audio::AudioPassthrough::start(
            s.audio.input.clone(),
            s.audio.output.clone(),
            video_name,
            s.audio.volume,
            s.audio.muted,
        ));
        (self.notify)();
    }

    pub fn shutdown(&mut self) {
        self.hid.shutdown(std::time::Duration::from_millis(700));
        self.video.shutdown();
        #[cfg(feature = "audio")]
        {
            self.audio = None;
        }
    }
}
