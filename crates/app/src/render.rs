//! M12's rendering choices, mpv's in place of PotPlayer's DirectShow
//! renderers (its Video page and the Pixel Shaders menu's colour items):
//! the downscaler and the chroma scaler (the upscaler is M5's `scale`),
//! HDR tone mapping and peak detection, and the display's ICC profile.
//! All are mpv options it takes while playing.
//!
//! PotPlayer's Pixel Shaders menu turns these on and off: "Enable Display
//! ICC Color Gamut Correction" is the ICC profile, "SMPTE ST 2084 HDR
//! Correction" the tone mapping, and "SMPTE ST 2086 HDR Correction" the
//! file's mastering metadata in place of measured peaks.
//!
//! The renderer itself (PotPlayer's Video Renderer) is D4's choice, taken
//! when RVP starts: mpv's `gpu` renderer through the render API, drawn by
//! Qt Quick (both systems), or on Windows mpv's `gpu-next` in a native
//! window of its own over the video area, which can send HDR to an HDR
//! display (`docs/spikes/m12-studies.md`, "Direct3D 11 output"), with
//! Direct3D 11 or with Vulkan. Vulkan output is what M18's NVIDIA Optical
//! Flow smoothing needs (its frames stay on the GPU, D18); Direct3D 11's
//! video processor (GPU Super Resolution, RTX Video HDR) needs Direct3D 11.
//!
//! New settings name Direct3D 11 on Windows and OpenGL on Linux (D27). The
//! setting is the wish for the next start; what runs is
//! [`App::running_renderer`], which the shell tells before mpv starts:
//! OpenGL where Direct3D 11 does not work (`shell/src/direct3d.rs`) or the
//! window could not be made. What depends on mpv's output asks the latter.

use rvp_engine::Engine;
use serde::{Deserialize, Serialize};

use crate::app::{App, UiRequest};

/// mpv's tone mapping curves (`tone-mapping`), the first its default.
pub const TONE_MAPPINGS: &[&str] = &[
    "auto",
    "bt.2390",
    "spline",
    "bt.2446a",
    "st2094-40",
    "st2094-10",
    "hable",
    "mobius",
    "reinhard",
    "clip",
];

/// mpv's scalers for the downscaler and the chroma scaler (empty: mpv's
/// default).
pub const RENDER_SCALERS: &[&str] = &[
    "",
    "bilinear",
    "bicubic",
    "catmull_rom",
    "mitchell",
    "hermite",
    "spline36",
    "lanczos",
    "ewa_lanczos",
    "ewa_lanczossharp",
];

/// The YCbCr matrices one can force (mpv's `colormatrix`); `auto` follows
/// the file's tags.
pub const MATRICES: &[&str] = &[
    "auto",
    "bt.601",
    "bt.709",
    "bt.2020-ncl",
    "smpte-240m",
    "fcc",
];

/// Software deinterlacers RVP runs itself (empty: mpv's own choice).
pub const DEINTERLACERS: &[&str] = &["", "bwdif", "yadif", "w3fdif"];

/// The field order (mpv's `field-dominance`).
pub const FIELD_ORDERS: &[&str] = &["auto", "top", "bottom"];

/// The video renderer (`render.renderer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Renderer {
    /// mpv's `gpu` renderer through the render API, drawn by Qt Quick.
    #[serde(rename = "opengl")]
    OpenGl,
    /// mpv's `gpu-next` with Direct3D 11 in a native window (Windows).
    #[serde(rename = "direct3d11")]
    Direct3d11,
    /// mpv's `gpu-next` with Vulkan in the same window (M18; on Linux an
    /// X11 child window, goal S).
    #[serde(rename = "vulkan")]
    Vulkan,
}

impl Default for Renderer {
    /// What new settings name (D27): Direct3D 11 on Windows, where its
    /// picture lost no frame in the seconds in which other programs' load
    /// held the window's thread up and OpenGL's did, and OpenGL elsewhere.
    fn default() -> Self {
        if cfg!(windows) {
            Renderer::Direct3d11
        } else {
            Renderer::OpenGl
        }
    }
}

impl Renderer {
    /// mpv draws into RVP's native video window.
    #[must_use]
    pub fn native_window(self) -> bool {
        matches!(self, Renderer::Direct3d11 | Renderer::Vulkan)
    }
}

/// The renderers' settings names. Linux has the first and the last; the
/// default is [`Renderer::default`].
pub const RENDERERS: &[&str] = &["opengl", "direct3d11", "vulkan"];

/// GPU Super Resolution: off, NVIDIA's RTX Video Super Resolution or
/// Intel's, as mpv's Direct3D 11 video processor runs them (`d3d11vpp`'s
/// `scaling-mode`).
pub const SUPER_RESOLUTIONS: &[&str] = &["off", "nvidia", "intel"];

/// The label of the Direct3D 11 video processor's filter.
pub const VPP_LABEL: &str = "rvpvpp";

/// The label of RVP's matrix filter.
pub const MATRIX_LABEL: &str = "rvpmatrix";
/// The label of RVP's own deinterlacer.
pub const DEINTERLACE_LABEL: &str = "rvpdeint";

/// The rendering settings (`render` in `settings.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
// Independent options of PotPlayer's Video and Pixel Shaders pages, a check
// box each.
#[allow(clippy::struct_excessive_bools)]
pub struct RenderSettings {
    /// mpv `dscale` and `cscale` (empty: mpv's default).
    pub dscale: String,
    pub cscale: String,
    /// HDR to SDR: on maps with `tone-mapping`, off clips.
    pub tone_mapping_on: bool,
    pub tone_mapping: String,
    /// Peaks from the file's mastering metadata (ST 2086) rather than
    /// measured from the picture.
    pub hdr_metadata: bool,
    /// The display's ICC profile (`icc-profile-auto`).
    pub icc: bool,
    /// "Use limited (16-235) color range" (`video-output-levels`).
    pub limited_range: bool,
    /// "YCbCr <-> RGB conv. matrix": forced, or `auto`.
    pub matrix: String,
    /// "SDR monitor luminance": the display's peak in nits (`target-peak`;
    /// 0: mpv's choice).
    pub target_peak: u32,
    /// The software deinterlacer and the field order (Deinterlacing).
    pub deinterlacer: String,
    pub field_order: String,
    /// Taken when RVP starts.
    pub renderer: Renderer,
    /// Direct3D 11 only: HDR video goes to an HDR display as HDR
    /// (`target-colorspace-hint`).
    pub hdr_output: bool,
    /// Direct3D 11 only, taken at start: a 10-bit swapchain
    /// (`d3d11-output-format`).
    pub ten_bit: bool,
    /// Direct3D 11 only: GPU Super Resolution (`SUPER_RESOLUTIONS`) and
    /// NVIDIA's RTX Video HDR, in mpv's `d3d11vpp` filter.
    pub super_resolution: String,
    pub rtx_hdr: bool,
    /// The GPU power budget in percent of the card's rated power, 50 to
    /// 100 (100: off; `crate::gpu_power`).
    pub power_budget: u32,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            dscale: String::new(),
            cscale: String::new(),
            tone_mapping_on: true,
            tone_mapping: "auto".to_owned(),
            hdr_metadata: false,
            icc: false,
            limited_range: false,
            matrix: "auto".to_owned(),
            target_peak: 0,
            deinterlacer: String::new(),
            field_order: "auto".to_owned(),
            renderer: Renderer::default(),
            hdr_output: true,
            ten_bit: false,
            super_resolution: "off".to_owned(),
            rtx_hdr: false,
            power_budget: crate::gpu_power::BUDGET_DEFAULT,
        }
    }
}

impl RenderSettings {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        for (name, value) in [("dscale", &mut self.dscale), ("cscale", &mut self.cscale)] {
            if !RENDER_SCALERS.contains(&value.as_str()) {
                notes.push(format!(
                    "render.{name} {value:?} is not one of mpv's scalers: the default used"
                ));
                value.clear();
            }
        }
        for (name, value, choices, default) in [
            (
                "super-resolution",
                &mut self.super_resolution,
                SUPER_RESOLUTIONS,
                "off",
            ),
            ("matrix", &mut self.matrix, MATRICES, "auto"),
            ("deinterlacer", &mut self.deinterlacer, DEINTERLACERS, ""),
            ("field-order", &mut self.field_order, FIELD_ORDERS, "auto"),
        ] {
            if !choices.contains(&value.as_str()) {
                notes.push(format!(
                    "render.{name} {value:?} is not a choice: {default:?} used"
                ));
                default.clone_into(value);
            }
        }
        if self.target_peak != 0 && !(10..=10_000).contains(&self.target_peak) {
            notes.push("render.target-peak must be 0 or 10 to 10000 nits: 0 used".to_owned());
            self.target_peak = 0;
        }
        let budget = crate::gpu_power::BUDGET_MIN..=crate::gpu_power::BUDGET_OFF;
        if !budget.contains(&self.power_budget) {
            let repaired = self.power_budget.clamp(*budget.start(), *budget.end());
            notes.push(format!(
                "render.power-budget must be {} to {} %: {repaired} used",
                budget.start(),
                budget.end()
            ));
            self.power_budget = repaired;
        }
        // Linux has the Vulkan renderer (X11) but not Direct3D 11.
        if self.renderer == Renderer::Direct3d11 && !cfg!(windows) {
            notes.push(format!(
                "render.renderer {:?} is for Windows: \"opengl\" used",
                serde_json::to_value(self.renderer).unwrap_or_default()
            ));
            self.renderer = Renderer::OpenGl;
        }
        if !TONE_MAPPINGS.contains(&self.tone_mapping.as_str()) {
            notes.push(format!(
                "render.tone-mapping {:?} is not one of mpv's curves: auto used",
                self.tone_mapping
            ));
            "auto".clone_into(&mut self.tone_mapping);
        }
    }

    /// mpv's options for these settings, for the engine at start and at
    /// run time.
    #[must_use]
    pub fn mpv_options(&self) -> Vec<(&'static str, String)> {
        let mut options = Vec::new();
        if !self.dscale.is_empty() {
            options.push(("dscale", self.dscale.clone()));
        }
        if !self.cscale.is_empty() {
            options.push(("cscale", self.cscale.clone()));
        }
        let curve = if self.tone_mapping_on {
            self.tone_mapping.clone()
        } else {
            "clip".to_owned()
        };
        options.push(("tone-mapping", curve));
        options.push((
            "hdr-compute-peak",
            if self.hdr_metadata { "no" } else { "auto" }.to_owned(),
        ));
        options.push((
            "icc-profile-auto",
            if self.icc { "yes" } else { "no" }.to_owned(),
        ));
        options.push((
            "video-output-levels",
            if self.limited_range {
                "limited"
            } else {
                "auto"
            }
            .to_owned(),
        ));
        options.push((
            "target-peak",
            if self.target_peak == 0 {
                "auto".to_owned()
            } else {
                self.target_peak.to_string()
            },
        ));
        options.push(("field-dominance", self.field_order.clone()));
        options
    }

    /// mpv's options for the native window's renderer (with
    /// `rvp_engine::VideoOutput::Window`): Direct3D 11 or Vulkan. On Linux
    /// the window is X11's: mpv takes neither the pointer nor the keys
    /// there (RVP's window under it does).
    #[must_use]
    pub fn window_options(&self) -> Vec<(&'static str, String)> {
        if self.renderer == Renderer::Vulkan && !cfg!(windows) {
            return vec![
                ("gpu-api", "vulkan".to_owned()),
                ("gpu-context", "x11vk".to_owned()),
                ("target-colorspace-hint", self.colorspace_hint().to_owned()),
                ("input-cursor", "no".to_owned()),
                ("input-vo-keyboard", "no".to_owned()),
            ];
        }
        if self.renderer == Renderer::Vulkan {
            return vec![
                ("gpu-api", "vulkan".to_owned()),
                ("gpu-context", "winvk".to_owned()),
                ("target-colorspace-hint", self.colorspace_hint().to_owned()),
            ];
        }
        vec![
            ("gpu-context", "d3d11".to_owned()),
            ("target-colorspace-hint", self.colorspace_hint().to_owned()),
            (
                "d3d11-output-format",
                if self.ten_bit { "rgb10_a2" } else { "auto" }.to_owned(),
            ),
        ]
    }

    /// True when the Direct3D 11 video processor has work: GPU Super
    /// Resolution or RTX Video HDR. Whether its renderer runs is
    /// `App::processor_wanted`'s to ask.
    #[must_use]
    pub fn wants_processor(&self) -> bool {
        self.super_resolution != "off" || self.rtx_hdr
    }

    /// The Direct3D 11 video processor's filter for a video that the
    /// display shows `scale` times larger (super resolution only upscales);
    /// `None` when it has nothing to do.
    #[must_use]
    pub fn processor_filter(&self, scale: f64) -> Option<(String, String)> {
        let mut options = Vec::new();
        if self.super_resolution != "off" && scale > 1.01 {
            // Rounded up: mpv truncates the scaled size (1440 / 1080 as
            // 1.333 gave 2559 pixels for 2560).
            let scale = (scale.min(4.0) * 10_000.0).ceil() / 10_000.0;
            options.push(format!("scaling-mode={}", self.super_resolution));
            options.push(format!("scale={scale:.4}"));
        }
        if self.rtx_hdr {
            options.push("nvidia-true-hdr=yes".to_owned());
        }
        if options.is_empty() {
            return None;
        }
        Some((
            VPP_LABEL.to_owned(),
            format!("@{VPP_LABEL}:d3d11vpp={}", options.join(":")),
        ))
    }

    /// mpv `target-colorspace-hint`: HDR output on an HDR display.
    #[must_use]
    pub fn colorspace_hint(&self) -> &'static str {
        if self.hdr_output { "yes" } else { "no" }
    }

    /// RVP's filters for the forced matrix and its own deinterlacer
    /// (`deinterlace`: mpv's setting decides when it runs). It gives a
    /// frame for each field, and with `whole` one for both: what counts
    /// its frames after it (the smoothing's scripts) needs the file's rate.
    #[must_use]
    pub fn filters(
        &self,
        deinterlace: crate::video::Deinterlace,
        whole: bool,
    ) -> Vec<(String, String)> {
        let mut filters = Vec::new();
        if self.matrix != "auto" {
            filters.push((
                MATRIX_LABEL.to_owned(),
                format!("@{MATRIX_LABEL}:format=colormatrix={}", self.matrix),
            ));
        }
        let frames = match deinterlace {
            crate::video::Deinterlace::Off => None,
            crate::video::Deinterlace::Auto => Some("interlaced"),
            crate::video::Deinterlace::On => Some("all"),
        };
        if let Some(frames) = frames
            && !self.deinterlacer.is_empty()
        {
            filters.push((
                DEINTERLACE_LABEL.to_owned(),
                format!(
                    "@{DEINTERLACE_LABEL}:lavfi=[{}=deint={frames}{}]",
                    self.deinterlacer,
                    match self.deinterlacer.as_str() {
                        _ if !whole => "",
                        "w3fdif" => ":mode=frame",
                        _ => ":mode=send_frame",
                    }
                ),
            ));
        }
        filters
    }
}

/// One of the Pixel Shaders menu's colour items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RenderToggle {
    /// Enable Display ICC Color Gamut Correction.
    Icc,
    /// Enable SMPTE ST 2084 HDR Correction: tone mapping.
    ToneMapping,
    /// Enable SMPTE ST 2086 HDR Correction: the mastering metadata.
    Metadata,
    /// RVP's own: GPU Super Resolution, NVIDIA's (Direct3D 11).
    SuperResolution,
}

impl App {
    /// The shell says which renderer runs, before the engine starts:
    /// [`Renderer::OpenGl`] too where the one the settings name does not
    /// work here.
    pub fn set_running_renderer(&mut self, renderer: Renderer) {
        self.running_renderer = renderer;
    }

    /// The renderer that runs. `render.renderer` is the wish, taken at
    /// start: it may name another after a change or a fallback.
    #[must_use]
    pub fn running_renderer(&self) -> Renderer {
        self.running_renderer
    }

    /// mpv draws into a native window of RVP's (Direct3D 11 or Vulkan).
    #[must_use]
    pub fn native_video(&self) -> bool {
        self.running_renderer.native_window()
    }

    /// Sets the rendering options on mpv (start and settings changes); a
    /// scaler set back to the default gets mpv's own, read at start.
    pub(crate) fn apply_render(&mut self, engine: &Engine) {
        if self.render_defaults.is_none() {
            self.render_defaults = Some([
                engine.get_text("dscale").unwrap_or_default(),
                engine.get_text("cscale").unwrap_or_default(),
            ]);
        }
        for (name, value) in self.settings.render.mpv_options() {
            // The budget's lighter scalers (`crate::gpu_power::Step::Scalers`).
            let value = if matches!(name, "dscale" | "cscale") {
                self.effective_scaler(&value).to_owned()
            } else {
                value
            };
            drop(engine.set_text(name, &value));
        }
        // The HDR output changes while playing; the context only at start.
        if self.native_video() {
            drop(engine.set_text(
                "target-colorspace-hint",
                self.settings.render.colorspace_hint(),
            ));
        }
        let render = &self.settings.render;
        if let Some([dscale, cscale]) = &self.render_defaults {
            for (name, value, default) in [
                ("dscale", &render.dscale, dscale),
                ("cscale", &render.cscale, cscale),
            ] {
                if value.is_empty() {
                    drop(engine.set_text(name, default));
                }
            }
        }
    }

    /// The Pixel Shaders menu's colour items, and GPU Super Resolution.
    pub(crate) fn render_toggle(&mut self, engine: &Engine, toggle: RenderToggle) -> UiRequest {
        let render = &mut self.settings.render;
        let (name, on) = match toggle {
            RenderToggle::Icc => {
                render.icc = !render.icc;
                ("Display ICC profile", render.icc)
            }
            RenderToggle::ToneMapping => {
                render.tone_mapping_on = !render.tone_mapping_on;
                ("HDR tone mapping (ST 2084)", render.tone_mapping_on)
            }
            RenderToggle::Metadata => {
                render.hdr_metadata = !render.hdr_metadata;
                ("HDR mastering metadata (ST 2086)", render.hdr_metadata)
            }
            RenderToggle::SuperResolution => return self.toggle_super_resolution(engine),
        };
        self.save_settings();
        self.apply_render(engine);
        UiRequest::Osd(format!("{name}: {}", if on { "on" } else { "off" }))
    }

    /// NVIDIA's super resolution on or off (Intel's, a choice of the Video
    /// page, gives way to it). It goes on only while the Direct3D 11
    /// renderer runs: the renderer is the user's choice, taken at start,
    /// and no key changes it. The notice says when it is on but waits.
    fn toggle_super_resolution(&mut self, engine: &Engine) -> UiRequest {
        const NAME: &str = "RTX Video Super Resolution";
        let on = !self.render_checked(RenderToggle::SuperResolution);
        if on && self.running_renderer != Renderer::Direct3d11 {
            return UiRequest::Osd(format!(
                "{NAME} needs the Direct3D 11 renderer (Preferences > Video, taken at start)"
            ));
        }
        let mut changed = self.settings.clone();
        if on { "nvidia" } else { "off" }.clone_into(&mut changed.render.super_resolution);
        let applied = self.apply_settings(engine, changed);
        if let Some(note) = applied.notes.into_iter().next() {
            return UiRequest::Message(note);
        }
        UiRequest::Osd(if !on {
            format!("{NAME}: off")
        } else if self.processor_wanted() {
            format!("{NAME}: on")
        } else {
            format!("{NAME}: on, but not while filters, SVP or software decoding are in use")
        })
    }

    /// The check mark of a colour item.
    pub(crate) fn render_checked(&self, toggle: RenderToggle) -> bool {
        let render = &self.settings.render;
        match toggle {
            RenderToggle::Icc => render.icc,
            RenderToggle::ToneMapping => render.tone_mapping_on,
            RenderToggle::Metadata => render.hdr_metadata,
            RenderToggle::SuperResolution => render.super_resolution == "nvidia",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_become_mpvs_options() {
        let mut settings = RenderSettings::default();
        assert_eq!(
            settings.mpv_options(),
            vec![
                ("tone-mapping", "auto".to_owned()),
                ("hdr-compute-peak", "auto".to_owned()),
                ("icc-profile-auto", "no".to_owned()),
                ("video-output-levels", "auto".to_owned()),
                ("target-peak", "auto".to_owned()),
                ("field-dominance", "auto".to_owned()),
            ]
        );
        assert!(
            settings
                .filters(crate::video::Deinterlace::On, false)
                .is_empty()
        );
        settings.matrix = "bt.601".to_owned();
        settings.deinterlacer = "bwdif".to_owned();
        assert_eq!(
            settings.filters(crate::video::Deinterlace::Auto, false),
            vec![
                (
                    "rvpmatrix".to_owned(),
                    "@rvpmatrix:format=colormatrix=bt.601".to_owned()
                ),
                (
                    "rvpdeint".to_owned(),
                    "@rvpdeint:lavfi=[bwdif=deint=interlaced]".to_owned()
                ),
            ]
        );
        settings.matrix = "auto".to_owned();
        // One frame for both fields, in each filter's own words.
        for (deinterlacer, mode) in [
            ("bwdif", "send_frame"),
            ("yadif", "send_frame"),
            ("w3fdif", "frame"),
        ] {
            deinterlacer.clone_into(&mut settings.deinterlacer);
            assert_eq!(
                settings.filters(crate::video::Deinterlace::On, true),
                [(
                    "rvpdeint".to_owned(),
                    format!("@rvpdeint:lavfi=[{deinterlacer}=deint=all:mode={mode}]")
                )]
            );
        }
        settings.deinterlacer.clear();
        settings.dscale = "mitchell".to_owned();
        settings.tone_mapping_on = false;
        settings.hdr_metadata = true;
        settings.icc = true;
        let options = settings.mpv_options();
        assert!(options.contains(&("dscale", "mitchell".to_owned())));
        assert!(options.contains(&("tone-mapping", "clip".to_owned())));
        assert!(options.contains(&("hdr-compute-peak", "no".to_owned())));
        assert!(options.contains(&("icc-profile-auto", "yes".to_owned())));
        let mut notes = Vec::new();
        settings.cscale = "nonsense".to_owned();
        settings.validate(&mut notes);
        assert_eq!(settings.cscale, "");
        assert_eq!(notes.len(), 1);
        // The GPU power budget: 50 to 100 %, 90 by default.
        assert_eq!(RenderSettings::default().power_budget, 90);
        for (given, kept) in [(20, 50), (75, 75), (100, 100), (150, 100)] {
            settings.power_budget = given;
            settings.validate(&mut notes);
            assert_eq!(settings.power_budget, kept);
        }
        assert_eq!(notes.len(), 3, "{notes:?}");
    }

    #[test]
    fn the_direct3d_renderer_is_for_windows() {
        let mut settings: RenderSettings =
            serde_json::from_str(r#"{ "renderer": "direct3d11", "hdr-output": false }"#)
                .expect("settings");
        let mut notes = Vec::new();
        settings.validate(&mut notes);
        if cfg!(windows) {
            assert_eq!(settings.renderer, Renderer::Direct3d11);
            assert!(notes.is_empty());
        } else {
            assert_eq!(settings.renderer, Renderer::OpenGl);
            assert_eq!(notes.len(), 1);
        }
        assert_eq!(
            settings.window_options(),
            vec![
                ("gpu-context", "d3d11".to_owned()),
                ("target-colorspace-hint", "no".to_owned()),
                ("d3d11-output-format", "auto".to_owned()),
            ]
        );
        let mut vulkan: RenderSettings =
            serde_json::from_str(r#"{ "renderer": "vulkan" }"#).expect("settings");
        let mut notes = Vec::new();
        vulkan.validate(&mut notes);
        assert_eq!(vulkan.renderer, Renderer::Vulkan);
        assert!(vulkan.renderer.native_window());
        assert!(notes.is_empty(), "{notes:?}");
        let context = if cfg!(windows) { "winvk" } else { "x11vk" };
        assert_eq!(
            vulkan.window_options()[..3],
            [
                ("gpu-api", "vulkan".to_owned()),
                ("gpu-context", context.to_owned()),
                ("target-colorspace-hint", "yes".to_owned()),
            ]
        );
    }

    #[test]
    fn new_settings_name_direct3d_11_on_windows_and_opengl_elsewhere() {
        let name = if cfg!(windows) {
            "direct3d11"
        } else {
            "opengl"
        };
        assert_eq!(
            serde_json::to_value(RenderSettings::default()).expect("json")["renderer"],
            name
        );
        assert_eq!(RenderSettings::default().renderer, Renderer::default());
        // A file without the setting takes the default; one that names a
        // renderer, as every file RVP wrote does, keeps it.
        let missing: RenderSettings = serde_json::from_str("{}").expect("settings");
        assert_eq!(missing.renderer, Renderer::default());
        let mut kept: RenderSettings =
            serde_json::from_str(r#"{ "renderer": "opengl" }"#).expect("settings");
        let mut notes = Vec::new();
        kept.validate(&mut notes);
        assert_eq!(kept.renderer, Renderer::OpenGl);
        // The default is one the settings window offers and repairs leave.
        assert!(RENDERERS.contains(&name));
        let mut default = RenderSettings::default();
        default.validate(&mut notes);
        assert_eq!(default.renderer, Renderer::default());
        assert!(notes.is_empty(), "{notes:?}");
    }

    /// An app whose settings name `chosen` while `running` runs.
    fn app(name: &str, chosen: Renderer, running: Renderer) -> App {
        let dir = std::env::temp_dir().join(format!("rvp-render-{name}-{}", std::process::id()));
        let mut settings = crate::Settings {
            hwdec: "auto".to_owned(),
            ..crate::Settings::default()
        };
        settings.render.super_resolution = "nvidia".to_owned();
        settings.render.rtx_hdr = true;
        let mut app = App::new(settings, &dir).expect("app");
        let _ = std::fs::remove_dir_all(&dir);
        // Past the repairs, which give Linux OpenGL.
        app.settings.render.renderer = chosen;
        app.set_running_renderer(running);
        app
    }

    /// Direct3D 11 is chosen and does not work here: everything that needs
    /// mpv's own window goes by the OpenGL that runs, and the setting
    /// stays.
    #[test]
    fn after_a_fallback_the_renderer_that_runs_decides() {
        let fallen = app("fallback", Renderer::Direct3d11, Renderer::OpenGl);
        assert!(!fallen.native_video());
        assert!(!fallen.processor_wanted());
        // Not the video processor's d3d11va.
        assert_eq!(fallen.effective_hwdec(), "auto");
        assert_eq!(fallen.settings.render.renderer, Renderer::Direct3d11);

        let running = app("runs", Renderer::Direct3d11, Renderer::Direct3d11);
        assert!(running.native_video());
        assert!(running.processor_wanted());
        assert_eq!(running.effective_hwdec(), "d3d11va");

        // Changed in the settings window: the choice waits for the next
        // start, and until then Direct3D 11 runs on.
        let changed = app("changed", Renderer::OpenGl, Renderer::Direct3d11);
        assert!(changed.processor_wanted());
        // Vulkan's window has no Direct3D 11 frames.
        let vulkan = app("vulkan", Renderer::Direct3d11, Renderer::Vulkan);
        assert!(vulkan.native_video());
        assert!(!vulkan.processor_wanted());
    }

    #[test]
    fn the_video_processor_upscales_and_maps_to_hdr() {
        let mut settings = RenderSettings::default();
        assert!(!settings.wants_processor());
        assert_eq!(settings.processor_filter(2.0), None);
        settings.super_resolution = "nvidia".to_owned();
        assert_eq!(
            settings.processor_filter(2.0),
            Some((
                "rvpvpp".to_owned(),
                "@rvpvpp:d3d11vpp=scaling-mode=nvidia:scale=2.0000".to_owned()
            ))
        );
        assert!(
            settings
                .processor_filter(1440.0 / 1080.0)
                .is_some_and(|(_, entry)| entry.contains("scale=1.3334"))
        );
        // Nothing to upscale: only RTX Video HDR is left.
        assert_eq!(settings.processor_filter(1.0), None);
        settings.rtx_hdr = true;
        assert_eq!(
            settings.processor_filter(0.5).map(|(_, entry)| entry),
            Some("@rvpvpp:d3d11vpp=nvidia-true-hdr=yes".to_owned())
        );
        let mut notes = Vec::new();
        settings.super_resolution = "amd".to_owned();
        settings.validate(&mut notes);
        assert_eq!(settings.super_resolution, "off");
    }
}
