//! The size of the picture that reaches RVP's motion smoothing (M18, D28),
//! and the size it is made for them.
//!
//! * MVTools and RIFE make new frames at the size they get, and what they
//!   cost goes by its pixels: a 2160p film on a 1440p screen made them work
//!   on more than twice the pixels anybody sees. The
//!   performance profile (`smoothing.profile`, [`Shape::sizes`]) says how
//!   large a picture they get, the screen's size at most but for Full size;
//!   a larger one is made smaller before them ([`Fit`]), by FFmpeg's `scale` under a label of its
//!   own ([`FIT_LABEL`]). It stands in RVP's own filter chain rather than in
//!   the script, so mpv's queue of decoded frames before the script holds
//!   the small ones; its matrix, levels, primaries, transfer and Dolby
//!   Vision's metadata pass it unchanged, and it writes the pixels' shape
//!   that keeps the picture's.
//! * mpv tells the decoded size only (`video-params`), and before the first
//!   frame only the demuxer's: what RVP's own filters make of it is worked
//!   out here ([`Shape`]), each step as FFmpeg does it. The filter itself
//!   counts from the frame it gets, so a wrong guess here costs a wrong
//!   plan, never a wrong picture.
//! * Filters see the picture before mpv turns it (`video-params/rotate`):
//!   on a quarter turn the screen's sides change places.
//! * A file whose container crops it (Matroska's `PixelCrop`) keeps its
//!   size: mpv hands filters the whole frame with the crop beside it, and
//!   FFmpeg's `scale` leaves that crop's numbers as they were.
//! * A recording (Record Video) keeps the video's size: its smoothing is
//!   planned without this (`App::recorded_smoothing`).

use rvp_engine::PropertyId;

use crate::app::App;
use crate::picture::{ExtendMethod, Resize, ResizeTarget, ResizeWhen};
use crate::smoothing::Profile;
use crate::stereo::{Found, StereoInput, StereoOutput};
use crate::video::VideoEffect;

/// The label of the filter that makes the picture smaller for the screen,
/// right before `smoothing::LABEL`.
pub const FIT_LABEL: &str = "rvpsmoothfit";

/// A picture is made smaller only below this share of its size: closer to
/// the screen's it saves the engines nothing, and costs sharpness. (A
/// screen's size in pixels can be one short with a fractional scale.)
const WORTH: f64 = 0.98;

/// A picture's size and the shape of its pixels (width by height).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub pixel: f64,
}

/// The size a picture larger than the screen, or than the profile allows,
/// is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    /// What the filter makes of the picture.
    pub width: u32,
    pub height: u32,
    /// What it is to fit into, as the picture lies in the filters: the
    /// screen's pixels, whose sides change places when mpv turns the picture
    /// by a quarter, or the profile's limit where that is less.
    pub screen: (u32, u32),
}

/// The sizes the smoothing may work on ([`Shape::sizes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sizes {
    /// The one it starts from (`None`: the picture's own).
    pub first: Option<Fit>,
    /// Those below it for an engine that is too slow there, largest first.
    pub smaller: [Option<Fit>; Profile::SMALLER.len()],
}

/// A length in pixels: rounded, 1 or more.
fn length(value: f64) -> u32 {
    // Bounded on both sides; a picture's sides are far below it.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let length = value.round().clamp(1.0, 65_536.0) as u32;
    length
}

/// FFmpeg's `round(x/2)*2`.
fn even(value: f64) -> u32 {
    length((value / 2.0).round() * 2.0)
}

impl Shape {
    /// The display aspect ratio.
    fn aspect(self) -> f64 {
        f64::from(self.width) * self.pixel / f64::from(self.height.max(1))
    }

    /// Another size with the pixels' shape that keeps the picture's.
    fn scaled(self, width: u32, height: u32) -> Self {
        let aspect = self.aspect();
        Self {
            width,
            height,
            pixel: aspect * f64::from(height) / f64::from(width.max(1)),
        }
    }

    /// The size it is made for `screen` (as it lies in the filters); `None`
    /// when the screen shows all of it. Pixels of another shape than the
    /// screen's count as wide as they show. The numbers are
    /// [`Fit::graph`]'s.
    #[must_use]
    pub fn fit(self, screen: (u32, u32)) -> Option<Fit> {
        let screen = (screen.0 & !1, screen.1 & !1);
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        if screen.0 == 0 || screen.1 == 0 || width < 1.0 || height < 1.0 || self.pixel <= 0.0 {
            return None;
        }
        let factor = (f64::from(screen.0) / (width * self.pixel)).min(f64::from(screen.1) / height);
        if factor > WORTH {
            return None;
        }
        let side = |length: f64| even(length * factor).max(2);
        Some(Fit {
            width: side(width).min(self.width),
            height: side(height).min(self.height),
            screen,
        })
    }

    /// The sizes `profile` allows it on `screen` (as it lies in the filters;
    /// `None`: not known).
    #[must_use]
    pub fn sizes(self, profile: Profile, screen: Option<(u32, u32)>) -> Sizes {
        if profile == Profile::FullSize {
            return Sizes::default();
        }
        // An upright picture gets the limits upright.
        let limit = |(width, height): (u32, u32)| {
            if self.aspect() < 1.0 {
                (height, width)
            } else {
                (width, height)
            }
        };
        // As large as both allow.
        let within = |limit: Option<(u32, u32)>| match (screen, limit) {
            (Some(screen), Some(limit)) => self.fit((screen.0.min(limit.0), screen.1.min(limit.1))),
            (one, other) => self.fit(one.or(other)?),
        };
        let first = within(profile.limit().map(limit));
        let mut sizes = Sizes {
            first,
            ..Sizes::default()
        };
        if profile == Profile::Automatic {
            let mut last = first.map_or((self.width, self.height), |fit| (fit.width, fit.height));
            for (size, smaller) in Profile::SMALLER.into_iter().zip(&mut sizes.smaller) {
                // One that is no smaller than the last says nothing new.
                *smaller = within(Some(limit(size)))
                    .filter(|fit| f64::from(fit.height) < f64::from(last.1) * WORTH);
                if let Some(fit) = smaller {
                    last = (fit.width, fit.height);
                }
            }
        }
        sizes
    }

    /// After Video > Resize (`picture::resize_graph`).
    #[must_use]
    pub fn resized(self, resize: &Resize, screen: Option<(u32, u32)>) -> Self {
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let limit = if resize.condition_display {
            screen
        } else {
            Some(resize.condition_size.into())
        };
        let runs = match resize.when {
            ResizeWhen::Never => false,
            ResizeWhen::Always => true,
            ResizeWhen::Smaller => limit.is_some_and(|(w, h)| self.width < w && self.height < h),
            ResizeWhen::Larger => limit.is_some_and(|(w, h)| self.width > w || self.height > h),
        };
        let wanted = match resize.target {
            ResizeTarget::Display => screen.map(|(w, h)| (f64::from(w), f64::from(h))),
            ResizeTarget::Multiply => Some((width * resize.factor, height * resize.factor)),
            ResizeTarget::Size => Some((
                f64::from(resize.width),
                if resize.auto_height {
                    f64::from(resize.width) * height / width
                } else {
                    f64::from(resize.height)
                },
            )),
        };
        let limited = matches!(resize.when, ResizeWhen::Smaller | ResizeWhen::Larger);
        let Some((to_width, to_height)) = wanted.filter(|_| !limited || limit.is_some()) else {
            return self;
        };
        if resize.when == ResizeWhen::Never {
            return self;
        }
        // Frames that stay as they are still pass the graph's even sizes.
        let (to_width, to_height) = if runs {
            (to_width.floor(), to_height.floor())
        } else {
            (width, height)
        };
        if !resize.keep_aspect {
            return self.scaled(length(to_width), length(to_height));
        }
        // `force_original_aspect_ratio=decrease:force_divisible_by=2`.
        let by_height = even(to_height * width / height);
        let by_width = even(to_width * height / width);
        self.scaled(
            by_height.min(length(to_width)) & !1,
            by_width.min(length(to_height)) & !1,
        )
    }

    /// After Video > Extend/Crop (`picture::crop_graph`).
    #[must_use]
    pub fn extended(
        self,
        method: ExtendMethod,
        ratio: f64,
        size: [u32; 2],
        scale_height: bool,
    ) -> Self {
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let to_height = even(width * self.pixel / ratio);
        let to_width = even(height * ratio / self.pixel);
        let sized = |width, height| Self {
            width,
            height,
            ..self
        };
        match method {
            ExtendMethod::None => self,
            // `scale` keeps the picture's shape by its pixels'.
            ExtendMethod::Crop | ExtendMethod::Extend if scale_height => {
                self.scaled(self.width, to_height)
            }
            ExtendMethod::Crop if self.aspect() > ratio => {
                sized(to_width.min(self.width), self.height)
            }
            ExtendMethod::Crop => sized(self.width, to_height.min(self.height)),
            ExtendMethod::Extend if self.aspect() < ratio => {
                sized(to_width.max(self.width), self.height)
            }
            ExtendMethod::Extend => sized(self.width, to_height.max(self.height)),
            ExtendMethod::Pixels => sized(size[0], size[1]),
        }
    }

    /// After Video > Bottom Margin (`picture::margin_graph`).
    #[must_use]
    pub fn with_margin(self, percent: u32) -> Self {
        Self {
            height: if percent == 0 {
                self.height
            } else {
                self.height * (100 + percent.min(100)) / 200 * 2
            },
            ..self
        }
    }

    /// After the 3D conversion (`stereo::stereo_graph`).
    #[must_use]
    pub fn converted(self, (input, full, _): Found, output: StereoOutput) -> Self {
        // One eye's image.
        let half = if full { 1.0 } else { 2.0 };
        let eye = match input {
            StereoInput::Original => return self,
            StereoInput::SideBySide => Self {
                width: self.width / 2,
                pixel: self.pixel * half,
                ..self
            },
            StereoInput::TopBottom => Self {
                height: self.height / 2,
                pixel: self.pixel / half,
                ..self
            },
        };
        match output {
            StereoOutput::SideBySide => Self {
                width: eye.width * 2,
                pixel: eye.pixel / 2.0,
                ..eye
            },
            StereoOutput::TopBottom => Self {
                height: eye.height * 2,
                pixel: eye.pixel * 2.0,
                ..eye
            },
            StereoOutput::Rows => Self {
                height: eye.height * 2,
                ..eye
            },
            StereoOutput::Columns => Self {
                width: eye.width * 2,
                ..eye
            },
            // One eye, or both in one picture's colours.
            _ => eye,
        }
    }

    /// After the Rotate effect (`video::rotate_graph`).
    #[must_use]
    pub fn turned(self, degrees: f64) -> Self {
        let turn = degrees.rem_euclid(360.0);
        let near = |angle: f64| (turn - angle).abs() < 0.01;
        if near(0.0) || near(180.0) || near(360.0) {
            return self;
        }
        if near(90.0) || near(270.0) {
            return Self {
                width: self.height,
                height: self.width,
                pixel: 1.0 / self.pixel,
            };
        }
        let (sin, cos) = turn.to_radians().sin_cos();
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        Self {
            width: length((width * cos).abs() + (height * sin).abs()),
            height: length((width * sin).abs() + (height * cos).abs()),
            ..self
        }
    }
}

impl Fit {
    /// The `vf` entry. It counts from the frame it gets, whatever was
    /// expected of it: a frame that fits passes as it is.
    #[must_use]
    pub fn entry(&self) -> String {
        let (width, height) = self.screen;
        let factor = format!("min(1,min({width}/(iw*sar),{height}/ih))");
        // Even, as the 4:2:0 formats need them, and to the nearest: 2560
        // comes out of the division as 2559.99... now and then.
        let side = |side: &str| format!("min({side},trunc({side}*{factor}/2+0.5)*2)");
        format!(
            "@{FIT_LABEL}:lavfi=[scale=w='{}':h='{}':flags=bicubic]",
            side("iw"),
            side("ih")
        )
    }
}

impl App {
    /// The decoded picture: mpv's, or before the first frame `held`, the
    /// demuxer's track (`App::smoothing_preloaded`). `None` without one.
    fn decoded_shape(&self, held: Option<rvp_engine::DemuxVideo>) -> Option<Shape> {
        let size = |id| {
            self.model
                .int(id)
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
        };
        let decoded = size(PropertyId::VideoWidth).zip(size(PropertyId::VideoHeight));
        let Some((width, height)) = decoded else {
            return held.map(|video| Shape {
                width: video.width,
                height: video.height,
                pixel: video.pixel,
            });
        };
        Some(Shape {
            width,
            height,
            // mpv's values come one after the other: until this one does,
            // the demuxer's stands.
            pixel: self
                .model
                .double(PropertyId::VideoPixel)
                .filter(|pixel| *pixel > 0.0)
                .or(held.map(|video| video.pixel))
                .unwrap_or(1.0),
        })
    }

    /// The decoded picture's size, and the picture as RVP's own filters
    /// leave it for the smoothing, in the order `App::video_filters` runs
    /// them.
    pub(crate) fn smoothing_shape(
        &self,
        held: Option<rvp_engine::DemuxVideo>,
    ) -> Option<((u32, u32), Shape)> {
        let decoded = self.decoded_shape(held)?;
        let mut shape = decoded;
        if let Some(found) = self.stereo_input() {
            shape = shape.converted(found, self.settings.stereo.output);
        }
        if self.vr_active() {
            let (width, height) = self.vr_size();
            shape = Shape {
                width,
                height,
                ..shape
            };
        }
        let picture = &self.settings.picture;
        let screen = self.picture.screen.pixels();
        let extend = |shape: Shape| {
            shape.extended(
                picture.extend,
                crate::picture::parse_ratio(&picture.extend_ratio).unwrap_or(4.0 / 3.0),
                picture.extend_size,
                picture.extend_scale_height,
            )
        };
        shape = if picture.extend_first {
            extend(shape).resized(&picture.resize, screen)
        } else {
            extend(shape.resized(&picture.resize, screen))
        };
        if self.bottom_margin_runs() {
            shape = shape.with_margin(picture.bottom_margin);
        }
        if self.settings.effects.contains(&VideoEffect::Rotate) {
            shape = shape.turned(self.settings.video_effects.rotate_angle);
        }
        Some(((decoded.width, decoded.height), shape))
    }

    /// What the smoothing's profile makes of `shape` (`smoothing.profile`)
    /// on the screen the window is on.
    pub(crate) fn smoothing_sizes(
        &self,
        shape: Shape,
        held: Option<rvp_engine::DemuxVideo>,
    ) -> Sizes {
        let profile = self.settings.smoothing.profile;
        if profile == Profile::FullSize || self.container_crops(held) {
            return Sizes::default();
        }
        // mpv's own rotation counts RVP's in; before the first frame the
        // demuxer's and RVP's are added up.
        let rotation = self
            .model
            .int(PropertyId::VideoRotation)
            .or_else(|| held.map(|video| self.shown_rotation(i64::from(video.rotation))))
            .unwrap_or(0);
        let screen = self.picture.screen.pixels().map(|(width, height)| {
            if rotation.rem_euclid(180) == 90 {
                (height, width)
            } else {
                (width, height)
            }
        });
        shape.sizes(profile, screen)
    }

    /// The container shows a part of the decoded frame only.
    fn container_crops(&self, held: Option<rvp_engine::DemuxVideo>) -> bool {
        let values = [
            PropertyId::VideoWidth,
            PropertyId::VideoHeight,
            PropertyId::VideoCropWidth,
            PropertyId::VideoCropHeight,
        ]
        .map(|id| self.model.int(id));
        match values {
            [
                Some(width),
                Some(height),
                Some(crop_width),
                Some(crop_height),
            ] => (crop_width, crop_height) != (width, height),
            _ => held.is_some_and(|video| video.cropped),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use rvp_engine::{DemuxVideo, Engine, EngineOptions};

    use super::*;
    use crate::picture::Screen;
    use crate::stereo::{ModeSwitch, Stereo};

    const SQUARE: f64 = 1.0;

    fn shape(width: u32, height: u32, pixel: f64) -> Shape {
        Shape {
            width,
            height,
            pixel,
        }
    }

    fn fitted(picture: Shape, screen: (u32, u32)) -> Option<(u32, u32)> {
        picture.fit(screen).map(|fit| (fit.width, fit.height))
    }

    #[test]
    fn a_picture_larger_than_the_screen_fits_it() {
        let screen = (2560, 1440);
        assert_eq!(
            fitted(shape(3840, 2160, SQUARE), screen),
            Some((2560, 1440))
        );
        // A scope film by its width, a tall one by its height; even sizes.
        assert_eq!(
            fitted(shape(3840, 1600, SQUARE), screen),
            Some((2560, 1066))
        );
        assert_eq!(
            fitted(shape(2880, 2160, SQUARE), screen),
            Some((1920, 1440))
        );
        // Never larger, and nothing where it saves nothing: the screen's own
        // size, a smaller picture, one a few pixels over.
        assert_eq!(fitted(shape(2560, 1440, SQUARE), screen), None);
        assert_eq!(fitted(shape(1920, 1080, SQUARE), screen), None);
        assert_eq!(fitted(shape(2570, 1446, SQUARE), screen), None);
        assert_eq!(fitted(shape(3840, 2160, SQUARE), (3839, 2160)), None);
        // Wide pixels count as they show: 2880x2160 of 4:3 pixels is 3840
        // pixels wide.
        assert_eq!(
            fitted(shape(2880, 2160, 4.0 / 3.0), screen),
            Some((1920, 1440))
        );
        // On a screen of an odd size, and one not known yet.
        let odd = shape(3840, 2160, SQUARE).fit((1367, 769)).expect("smaller");
        assert!(odd.width <= 1366 && odd.height <= 768, "{odd:?}");
        assert_eq!((odd.width % 2, odd.height % 2), (0, 0), "{odd:?}");
        assert_eq!(fitted(shape(3840, 2160, SQUARE), (0, 0)), None);
    }

    fn app(name: &str, screen: (u32, u32)) -> App {
        let dir = std::env::temp_dir().join(format!("rvp-shape-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = App::new(crate::Settings::default(), &dir).expect("app");
        app.picture.screen = Screen {
            width: screen.0,
            height: screen.1,
            ..Screen::default()
        };
        app
    }

    #[test]
    fn before_the_first_frame_the_demuxers_track_decides() {
        let mut app = app("held", (2560, 1440));
        let held = DemuxVideo {
            width: 3840,
            height: 2160,
            fps: 23.976,
            pixel: 1.0,
            rotation: 0,
            cropped: false,
        };
        let fit = |app: &App, held| {
            let (_, shape) = app.smoothing_shape(Some(held)).expect("a picture");
            app.smoothing_sizes(shape, Some(held)).first
        };
        let size = |fit: Option<Fit>| fit.map(|fit| (fit.width, fit.height, fit.screen));
        assert_eq!(size(fit(&app, held)), Some((2560, 1440, (2560, 1440))));
        // A phone's video, turned by its container: the frame lies on its
        // side, 1440 lines of the screen for its 3840 columns.
        let turned = DemuxVideo {
            rotation: 90,
            ..held
        };
        assert_eq!(size(fit(&app, turned)), Some((1440, 810, (1440, 2560))));
        // Turned back by RVP's own rotation.
        app.session.rotation = 270;
        assert_eq!(size(fit(&app, turned)), Some((2560, 1440, (2560, 1440))));
        app.session.rotation = 0;
        // The General page leaves the container's rotation out: mpv gets
        // "no", and the frame lies as it is.
        app.settings.playback.auto_rotate = false;
        assert_eq!(size(fit(&app, turned)), Some((2560, 1440, (2560, 1440))));
        app.settings.playback.auto_rotate = true;
        // A container's crop, and the page's profile.
        let cropped = DemuxVideo {
            cropped: true,
            ..held
        };
        assert_eq!(fit(&app, cropped), None);
        app.settings.smoothing.profile = Profile::FullSize;
        assert_eq!(fit(&app, held), None);
    }

    #[test]
    fn a_profile_takes_the_smaller_of_the_screen_and_its_limit() {
        let film = shape(3840, 2160, SQUARE);
        let sizes = |shape: Shape, profile, screen| {
            let sizes = shape.sizes(profile, screen);
            let size = |fit: Option<Fit>| fit.map(|fit| (fit.width, fit.height));
            (size(sizes.first), sizes.smaller.map(size))
        };
        let first = |shape, profile, screen| sizes(shape, profile, screen).0;
        let small = Some((1600, 900));
        let large = Some((3840, 2160));
        for (profile, on_small, on_large) in [
            (Profile::FullSize, None, None),
            (Profile::Screen, small, None),
            (Profile::Balanced, small, Some((2560, 1440))),
            (Profile::Performance, small, Some((1920, 1080))),
            (Profile::LowPower, Some((1280, 720)), Some((1280, 720))),
        ] {
            assert_eq!(sizes(film, profile, small), (on_small, [None; 2]));
            assert_eq!(sizes(film, profile, large), (on_large, [None; 2]));
        }
        // Automatic: the screen's, then those below it.
        let (qhd, hd) = (Some((2560, 1440)), Some((1920, 1080)));
        assert_eq!(sizes(film, Profile::Automatic, large), (None, [qhd, hd]));
        assert_eq!(sizes(film, Profile::Automatic, qhd), (qhd, [None, hd]));
        assert_eq!(sizes(film, Profile::Automatic, small), (small, [None; 2]));
        // The screen not known yet: the limits alone.
        assert_eq!(first(film, Profile::Performance, None), hd);
        assert_eq!(sizes(film, Profile::Automatic, None), (None, [qhd, hd]));
        // A film no larger than the limit stays as it is, one of another
        // shape goes by its longer side, an upright one stands in the limit.
        let hd_film = shape(1920, 1080, SQUARE);
        assert_eq!(first(hd_film, Profile::Performance, large), None);
        assert_eq!(sizes(hd_film, Profile::Automatic, large), (None, [None; 2]));
        let wide = shape(3840, 1600, SQUARE);
        assert_eq!(first(wide, Profile::Performance, large), Some((1920, 800)));
        let upright = shape(2160, 3840, SQUARE);
        let turned = Some((2160, 3840));
        assert_eq!(first(upright, Profile::LowPower, turned), Some((720, 1280)));
        assert_eq!(first(upright, Profile::Balanced, large), Some((1216, 2160)));
    }

    /// libmpv playing a fixture without a window, and the app beside it.
    struct Player {
        engine: Engine,
        app: App,
    }

    impl Player {
        fn new(name: &str, fixture: &str) -> Self {
            let engine = Engine::new(&EngineOptions::headless()).expect("engine");
            let mut app = app(name, (1600, 900));
            let dir = std::env::var_os("RVP_TESTDATA").map_or_else(
                || {
                    std::path::PathBuf::from(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../testdata/media"
                    ))
                },
                std::path::PathBuf::from,
            );
            engine.set_pause(true).expect("pause");
            app.start(&engine, &[dir.join(fixture).to_string_lossy().into_owned()])
                .expect("start");
            let mut player = Self { engine, app };
            player.wait("the first frame", |player| {
                player.app.model.int(PropertyId::VideoWidth).is_some()
                    && player.app.model.double(PropertyId::VideoPixel).is_some()
                    && player.app.model.int(PropertyId::VideoRotation).is_some()
            });
            player
        }

        fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done(self) {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {what}: {:?} by {:?}",
                    self.put_out(),
                    self.engine.get_text("vf")
                );
                std::thread::sleep(Duration::from_millis(5));
                self.app.drain(&self.engine, Instant::now());
            }
        }

        /// What mpv's filters put out: the size and the pixels' shape.
        fn put_out(&self) -> Option<Shape> {
            let size = |name| {
                self.engine
                    .get_int(name)
                    .and_then(|value| u32::try_from(value).ok())
            };
            Some(shape(
                size("video-out-params/w")?,
                size("video-out-params/h")?,
                self.engine.get_double("video-out-params/par")?,
            ))
        }

        /// [`Player::agrees`] on the settings with one change each.
        fn checker(&mut self) -> impl FnMut(&str, &dyn Fn(&mut crate::Settings)) -> Shape {
            let defaults = self.app.settings.clone();
            move |what, change| {
                self.app.settings = defaults.clone();
                change(&mut self.app.settings);
                self.agrees(what)
            }
        }

        /// Gives mpv the filters of the settings and waits until its
        /// picture is what the app expects of them.
        fn agrees(&mut self, what: &str) -> Shape {
            self.app.apply_video_filters(&self.engine).expect("filters");
            self.engine
                .command("seek", &["0", "absolute+exact"])
                .expect("seek");
            let (_, expected) = self.app.smoothing_shape(None).expect("a picture");
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let out = self.put_out();
                if out.is_some_and(|out| {
                    // A turn by any angle comes out within a pixel, and
                    // mpv's `par` is of whole numbers.
                    out.width.abs_diff(expected.width) <= 1
                        && out.height.abs_diff(expected.height) <= 1
                        && (out.pixel - expected.pixel).abs() < 0.02
                }) {
                    return expected;
                }
                assert!(
                    Instant::now() < deadline,
                    "{what}: mpv puts out {out:?}, expected {expected:?}, by {:?}",
                    self.engine.get_text("vf")
                );
                std::thread::sleep(Duration::from_millis(10));
                self.app.drain(&self.engine, Instant::now());
            }
        }
    }

    #[test]
    fn video_resize_leaves_the_size_worked_out_here() {
        // 320x240, square pixels.
        let mut player = Player::new("resize", "fixture-square.mkv");
        let plain = player.agrees("no filter");
        assert_eq!(plain, shape(320, 240, SQUARE));
        let mut check = player.checker();
        for keep_aspect in [true, false] {
            for (width, height, auto_height) in
                [(1000, 500, false), (501, 333, false), (700, 0, true)]
            {
                check("resize to a size", &|settings| {
                    settings.picture.resize = Resize {
                        when: ResizeWhen::Always,
                        target: ResizeTarget::Size,
                        width,
                        height,
                        auto_height,
                        keep_aspect,
                        ..Resize::default()
                    };
                });
            }
            check("resize by a factor", &|settings| {
                settings.picture.resize = Resize {
                    when: ResizeWhen::Always,
                    target: ResizeTarget::Multiply,
                    factor: 2.37,
                    keep_aspect,
                    ..Resize::default()
                };
            });
            check("resize to the screen", &|settings| {
                settings.picture.resize = Resize {
                    when: ResizeWhen::Smaller,
                    keep_aspect,
                    ..Resize::default()
                };
            });
        }
        let stays = check("resize only a larger picture", &|settings| {
            settings.picture.resize.when = ResizeWhen::Larger;
        });
        assert_eq!(stays, plain);
    }

    #[test]
    fn rvps_other_filters_leave_the_size_worked_out_here() {
        let mut player = Player::new("filters", "fixture-square.mkv");
        let mut check = player.checker();
        for method in [ExtendMethod::Extend, ExtendMethod::Crop] {
            for ratio in ["16:9", "1:1", "2.35"] {
                for scale_height in [false, true] {
                    check("extend or crop to a ratio", &|settings| {
                        settings.picture.extend = method;
                        ratio.clone_into(&mut settings.picture.extend_ratio);
                        settings.picture.extend_scale_height = scale_height;
                    });
                }
            }
        }
        check("extend by pixels", &|settings| {
            settings.picture.extend = ExtendMethod::Pixels;
            settings.picture.extend_size = [400, 200];
        });
        for extend_first in [false, true] {
            check("extend, then resize, or the other way", &|settings| {
                settings.picture.extend = ExtendMethod::Extend;
                "16:9".clone_into(&mut settings.picture.extend_ratio);
                settings.picture.extend_first = extend_first;
                settings.picture.resize = Resize {
                    when: ResizeWhen::Always,
                    target: ResizeTarget::Size,
                    width: 600,
                    height: 300,
                    auto_height: false,
                    ..Resize::default()
                };
                settings.picture.bottom_margin = 13;
                settings.picture.bottom_margin_subtitles_only = false;
            });
        }
        for angle in [90.0, 180.0, 270.0, 30.0] {
            check("turned", &|settings| {
                settings.effects.insert(VideoEffect::Rotate);
                settings.video_effects.rotate_angle = angle;
            });
        }
        for input in [StereoInput::SideBySide, StereoInput::TopBottom] {
            for full_resolution in [false, true] {
                for output in [
                    StereoOutput::SideBySide,
                    StereoOutput::TopBottom,
                    StereoOutput::Left,
                    StereoOutput::Rows,
                    StereoOutput::Columns,
                    StereoOutput::RedCyanColor,
                ] {
                    check("3D", &|settings| {
                        settings.stereo = Stereo {
                            mode: ModeSwitch::On,
                            input,
                            full_resolution,
                            output,
                            ..Stereo::default()
                        };
                    });
                }
            }
        }
        for four_views in [false, true] {
            check("360 degrees", &|settings| {
                settings.vr.mode = ModeSwitch::On;
                settings.vr.four_views = four_views;
            });
        }
    }

    #[test]
    fn the_filter_makes_the_size_the_plan_goes_by() {
        // Pixels of 4:3, and a quarter turn: 320x240 shows as 240x427.
        let mut player = Player::new("fit", "fixture-turned.mp4");
        let (_, turned) = player.app.smoothing_shape(None).expect("a picture");
        assert_eq!((turned.width, turned.height), (320, 240));
        assert!((turned.pixel - 4.0 / 3.0).abs() < 0.01, "{turned:?}");
        assert_eq!(player.app.model.int(PropertyId::VideoRotation), Some(90));
        for screen in [(1600, 900), (300, 200), (200, 300), (131, 97)] {
            player.app.picture.screen.width = screen.0;
            player.app.picture.screen.height = screen.1;
            let fit = player.app.smoothing_sizes(turned, None).first;
            let Some(fit) = fit else {
                assert_eq!(screen, (1600, 900));
                continue;
            };
            assert_eq!(fit.screen, (screen.1 & !1, screen.0 & !1));
            player
                .engine
                .command("vf", &["set", &fit.entry()])
                .expect("vf");
            player
                .engine
                .command("seek", &["0", "absolute+exact"])
                .expect("seek");
            // The headless output cannot turn a picture: mpv has turned it
            // behind the filters. (Halfway between two even sizes the last
            // digit of the pixels' shape decides.)
            player.wait("the smaller picture", |player| {
                player.put_out().is_some_and(|out| {
                    out.height.abs_diff(fit.width) <= 2 && out.width.abs_diff(fit.height) <= 2
                })
            });
            let out = turned.scaled(fit.width, fit.height);
            let pixel = player.put_out().map_or(0.0, |out| out.pixel);
            assert!((out.pixel - pixel).abs() < 0.03, "{out:?}, mpv's {pixel}");
            // As it shows, turned: no larger than the screen, and as large
            // as goes.
            let of = (
                f64::from(out.height) / f64::from(screen.0),
                f64::from(out.width) * out.pixel / f64::from(screen.1),
            );
            let most = of.0.max(of.1);
            assert!((0.97..=1.01).contains(&most), "{screen:?}: {out:?}");
        }
        // A frame that fits passes as it is, whatever was expected.
        let fit = shape(3840, 2160, SQUARE).fit((1600, 900)).expect("smaller");
        player
            .engine
            .command("vf", &["set", &fit.entry()])
            .expect("vf");
        player.wait("the picture's own size", |player| {
            player
                .put_out()
                .is_some_and(|out| (out.height, out.width) == (320, 240))
        });
    }

    #[test]
    fn a_containers_crop_keeps_the_size() {
        let mut player = Player::new("crop", "fixture-cropped.mkv");
        player.wait("the crop", |player| {
            player.app.model.int(PropertyId::VideoCropHeight).is_some()
        });
        player.app.picture.screen.width = 160;
        player.app.picture.screen.height = 90;
        let (_, whole) = player.app.smoothing_shape(None).expect("a picture");
        assert_eq!(whole, shape(320, 240, SQUARE));
        assert_eq!(player.app.smoothing_sizes(whole, None), Sizes::default());
    }
}
