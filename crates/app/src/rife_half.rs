//! RIFE v4.6 with its motion search on a half-size picture (M18, D29).
//!
//! RIFE looks for the motion in four rounds, on the picture made 8, 4, 2
//! and 1 times smaller, and moves the full picture by what it found. With
//! every round on a picture half as large again (the `scale=0.5` of
//! Practical-RIFE, "recommended for 4K video") it sees twice as far, and
//! the rounds, which take most of its time, work on a quarter of the
//! pixels; the frames are still moved, and come out, at their full size.
//! It comes closer to the real frames only where things move very far from
//! one frame to the next (from about 50 to 100 pixels of a 1080p picture
//! on); elsewhere the whole search does, the more so the smaller the
//! picture (`docs/spikes/m18-smoothing.md`, "The automatic choice").
//!
//! The weights are the same: only the numbers the model's rounds resize the
//! picture and the motion by change. RVP makes the two models here out of
//! the ones its package carries instead of shipping both twice, and refuses
//! a model whose numbers are not the ones it knows:
//!
//! * ncnn's (`flownet.param`, a text; [`param`]) into
//!   `<state>/vapoursynth/rife-half`, with a copy of its weights;
//! * vs-mlrt's ONNX ([`onnx`]) into the TensorRT installation's
//!   [`TRT_MODELS`]. `vsmlrt.py` could do the same with Python's `onnx`,
//!   which RVP's runtime does not have.
//!
//! The pictures' sides are multiples of [`MULTIPLE`] for it, as its first
//! round works on a sixteenth of them and halves that twice.

use std::path::{Path, PathBuf};

/// What a picture's sides must divide by for the half-size search (the
/// whole one: 32).
pub const MULTIPLE: u32 = 64;

/// The folder of the ONNX model in the TensorRT installation, laid out as
/// `vsmlrt.py`'s `models_path`.
pub const TRT_MODELS: &str = "models-half";

/// The ONNX model in that folder, and in the installation's own `models`.
const ONNX_MODEL: &str = "rife/rife_v4.6.onnx";

/// The end of each layer's line in `flownet.param` that sizes the picture
/// or the motion, and what it becomes.
const PARAM: [(&str, &str, &str); 18] = [
    // The first round: 1/8 down, 8 up, the motion's lengths with it.
    (
        "Resize_24",
        "1=1.250000e-01 2=1.250000e-01",
        "1=6.250000e-02 2=6.250000e-02",
    ),
    (
        "Resize_64",
        "1=8.000000e+00 2=8.000000e+00",
        "1=1.600000e+01 2=1.600000e+01",
    ),
    ("Mul_71", "2=8.000000e+00", "2=1.600000e+01"),
    // The second: 1/4.
    (
        "Resize_101",
        "1=2.500000e-01 2=2.500000e-01",
        "1=1.250000e-01 2=1.250000e-01",
    ),
    (
        "Resize_103",
        "1=2.500000e-01 2=2.500000e-01",
        "1=1.250000e-01 2=1.250000e-01",
    ),
    ("Div_106", "2=4.000000e+00", "2=8.000000e+00"),
    (
        "Resize_147",
        "1=4.000000e+00 2=4.000000e+00",
        "1=8.000000e+00 2=8.000000e+00",
    ),
    ("Add_160", ",4.000000e+00", ",8.000000e+00"),
    // The third: 1/2.
    (
        "Resize_186",
        "1=5.000000e-01 2=5.000000e-01",
        "1=2.500000e-01 2=2.500000e-01",
    ),
    (
        "Resize_188",
        "1=5.000000e-01 2=5.000000e-01",
        "1=2.500000e-01 2=2.500000e-01",
    ),
    ("Div_191", "2=2.000000e+00", "2=4.000000e+00"),
    (
        "Resize_232",
        "1=2.000000e+00 2=2.000000e+00",
        "1=4.000000e+00 2=4.000000e+00",
    ),
    ("Add_245", ",2.000000e+00", ",4.000000e+00"),
    // The last, at the picture's size: ncnn leaves a factor of 1 out.
    ("Resize_271", " 0=2", " 0=2 1=5.000000e-01 2=5.000000e-01"),
    ("Resize_273", " 0=2", " 0=2 1=5.000000e-01 2=5.000000e-01"),
    ("Div_276", "2=1.000000e+00", "2=2.000000e+00"),
    ("Resize_317", " 0=2", " 0=2 1=2.000000e+00 2=2.000000e+00"),
    (
        "Add_330",
        ",1.000000e+00,1.000000e+00",
        ",1.000000e+00,2.000000e+00",
    ),
];

/// The same numbers in `rife_v4.6.onnx`, 32-bit floats: where each is, what
/// it is, and what it becomes.
const ONNX: [(usize, f32, f32); 29] = [
    (494, 0.125, 0.0625),
    (498, 0.125, 0.0625),
    (4792, 8.0, 16.0),
    (4796, 8.0, 16.0),
    (5221, 8.0, 16.0),
    (6137, 0.25, 0.125),
    (6141, 0.25, 0.125),
    (6408, 0.25, 0.125),
    (6412, 0.25, 0.125),
    (6664, 0.25, 0.125),
    (10937, 4.0, 8.0),
    (10941, 4.0, 8.0),
    (11373, 4.0, 8.0),
    (12449, 0.5, 0.25),
    (12453, 0.5, 0.25),
    (12722, 0.5, 0.25),
    (12726, 0.5, 0.25),
    (12993, 0.5, 0.25),
    (17316, 2.0, 4.0),
    (17320, 2.0, 4.0),
    (17752, 2.0, 4.0),
    (18820, 1.0, 0.5),
    (18824, 1.0, 0.5),
    (19094, 1.0, 0.5),
    (19098, 1.0, 0.5),
    (19354, 1.0, 0.5),
    (23686, 1.0, 2.0),
    (23690, 1.0, 2.0),
    (24125, 1.0, 2.0),
];

/// The length of the ONNX model whose places [`ONNX`] names.
const ONNX_LENGTH: usize = 21_255_682;

/// `flownet.param` of RIFE v4.6 with the half-size search.
///
/// # Errors
/// Fails on a model whose layers are not the ones RVP knows.
pub fn param(model: &str) -> Result<String, String> {
    let mut text = String::with_capacity(model.len() + 256);
    let mut changed = 0;
    for line in model.lines() {
        // `<type> <name> <inputs> <outputs> ...`
        let known = line
            .split_whitespace()
            .nth(1)
            .and_then(|name| PARAM.iter().find(|(layer, ..)| *layer == name));
        if let Some((layer, old, new)) = known {
            let start = line
                .strip_suffix(old)
                .ok_or_else(|| format!("RIFE's model has another {layer}"))?;
            text.push_str(start);
            text.push_str(new);
            changed += 1;
        } else {
            text.push_str(line);
        }
        text.push('\n');
    }
    if changed == PARAM.len() {
        Ok(text)
    } else {
        Err(format!(
            "RIFE's model has {changed} of the {} layers that size the picture",
            PARAM.len()
        ))
    }
}

/// `rife_v4.6.onnx` with the half-size search, in place.
///
/// # Errors
/// Fails on another model, which stays as it was.
pub fn onnx(model: &mut [u8]) -> Result<(), String> {
    if model.len() != ONNX_LENGTH {
        return Err(format!(
            "RIFE's ONNX model has {} bytes, not {ONNX_LENGTH}",
            model.len()
        ));
    }
    if let Some((at, ..)) = ONNX
        .iter()
        .find(|(at, old, _)| model[*at..at + 4] != old.to_le_bytes())
    {
        return Err(format!("RIFE's ONNX model has another number at {at}"));
    }
    for (at, _, new) in ONNX {
        model[at..at + 4].copy_from_slice(&new.to_le_bytes());
    }
    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Writes `bytes` to `path` unless it holds them: a machine that went down
/// soon after the write may have kept the file's length alone, and neither
/// plugin minds a model of zeros.
fn keep(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if std::fs::read(path).is_ok_and(|there| there == bytes) {
        return Ok(());
    }
    crate::storage::write_unflushed(path, bytes)
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The half-size search's model folder for ncnn, made out of the package's
/// `model` in `folder` unless it is there. It keeps the model's own name,
/// by which the plugin knows RIFE's version.
///
/// # Errors
/// Fails on another model and when the files cannot be read or written.
pub fn make_ncnn(model: &Path, folder: &Path) -> Result<PathBuf, String> {
    let name = model.file_name().ok_or("RIFE's model has no name")?;
    let half = folder.join(name);
    let text = String::from_utf8(read(&model.join("flownet.param"))?)
        .map_err(|_| "RIFE's flownet.param is no text".to_owned())?;
    let text = param(&text)?;
    keep(
        &half.join("flownet.bin"),
        &read(&model.join("flownet.bin"))?,
    )?;
    keep(&half.join("flownet.param"), text.as_bytes())?;
    Ok(half)
}

/// The half-size search's models folder for TensorRT, made out of the
/// installation's own model in it unless it is there.
///
/// # Errors
/// As [`make_ncnn`].
pub fn make_trt(installation: &Path) -> Result<PathBuf, String> {
    let models = installation.join(TRT_MODELS);
    let mut model = read(&installation.join("models").join(ONNX_MODEL))?;
    onnx(&mut model)?;
    keep(&models.join(ONNX_MODEL), &model)?;
    Ok(models)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write as _;
    use std::sync::atomic::AtomicBool;

    use super::*;

    fn sha256(path: &Path) -> String {
        crate::fetch::file_sha256(path, &AtomicBool::new(false), &mut |_| {}).expect("sha256")
    }

    /// A `flownet.param` with the layers that change, and one that stays.
    pub(crate) fn synthetic_param() -> String {
        let mut text = "7767517\n19 19\nInput in0 0 1 in0\n".to_owned();
        for (layer, old, _) in PARAM {
            let start = match old.as_bytes()[0] {
                b' ' => "",
                b',' if layer == "Add_330" => " 0=1 -23301=2",
                b',' => " 0=1 -23301=2,1.000000e+00",
                _ => " 0=2 ",
            };
            writeln!(text, "Layer {layer} 1 1 a b{start}{old}").expect("a string");
        }
        text
    }

    #[test]
    fn the_param_changes_its_eighteen_layers_only() {
        let whole = synthetic_param();
        let half = param(&whole).expect("the known model");
        assert_eq!(whole.lines().count(), half.lines().count());
        let changed = whole
            .lines()
            .zip(half.lines())
            .filter(|(before, after)| before != after)
            .count();
        assert_eq!(changed, PARAM.len());
        // Twice as small down, twice as large up, and never a second time.
        assert!(half.contains("Resize_24 1 1 a b 0=2 1=6.250000e-02 2=6.250000e-02\n"));
        assert!(half.contains("Resize_64 1 1 a b 0=2 1=1.600000e+01 2=1.600000e+01\n"));
        assert!(half.contains("Resize_271 1 1 a b 0=2 1=5.000000e-01 2=5.000000e-01\n"));
        assert!(param(&half).is_err());
        assert!(param("7767517\n").is_err());
    }

    #[test]
    fn another_onnx_model_is_refused_untouched() {
        assert!(onnx(&mut [0; 100]).is_err());
        let mut model = vec![0_u8; ONNX_LENGTH];
        for (at, old, _) in ONNX {
            model[at..at + 4].copy_from_slice(&old.to_le_bytes());
        }
        let mut other = model.clone();
        other[24125] ^= 1;
        let before = other.clone();
        assert!(onnx(&mut other).is_err());
        // Not `assert_eq`: it would print 21 MB.
        let untouched = other == before;
        assert!(untouched);
        onnx(&mut model).expect("the known model");
        for (at, _, new) in ONNX {
            assert_eq!(model[at..at + 4], new.to_le_bytes());
        }
        assert!(onnx(&mut model).is_err(), "never twice");
    }

    /// A file that kept its length alone when the machine went down.
    #[test]
    fn a_model_of_zeros_is_made_again() {
        let folder = std::env::temp_dir().join(format!("rvp-rife-zeros-{}", std::process::id()));
        let model = folder.join("rife-v4.6");
        std::fs::create_dir_all(&model).expect("folder");
        std::fs::write(model.join("flownet.param"), synthetic_param()).expect("param");
        std::fs::write(model.join("flownet.bin"), b"weights").expect("weights");
        let half = make_ncnn(&model, &folder.join("half")).expect("made");
        std::fs::write(half.join("flownet.bin"), [0; 7]).expect("zeros");
        assert_eq!(
            make_ncnn(&model, &folder.join("half")).expect("again"),
            half
        );
        assert_eq!(
            std::fs::read(half.join("flownet.bin")).expect("half"),
            b"weights"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The package's own models (`VSSCRIPT_PATH`: RVP's VapourSynth
    /// runtime) give the files that were measured.
    #[test]
    fn the_packages_models_give_the_measured_ones() {
        let Some(vsscript) = std::env::var_os("VSSCRIPT_PATH").map(PathBuf::from) else {
            eprintln!("skipped: VSSCRIPT_PATH is not set");
            return;
        };
        let scratch = std::env::temp_dir().join(format!("rvp-rife-half-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        if let Some((_, model)) = crate::smoothing::rife_files(&vsscript) {
            let half = make_ncnn(&model, &scratch.join("ncnn")).expect("ncnn's model");
            assert_eq!(half.file_name(), model.file_name());
            assert_eq!(
                sha256(&half.join("flownet.param")),
                "d90b778c75ef60200e45ef2d047fa64cf1913d1c809eb89a542c37a3e45e552e"
            );
            assert_eq!(
                std::fs::read(half.join("flownet.bin")).expect("half"),
                std::fs::read(model.join("flownet.bin")).expect("whole")
            );
            // The second time finds them.
            assert_eq!(make_ncnn(&model, &scratch.join("ncnn")), Ok(half));
        } else {
            eprintln!("skipped: no RIFE beside VSSCRIPT_PATH");
        }
        if let Some(package) = crate::smoothing::tensorrt_package(&vsscript) {
            let installation = scratch.join("tensorrt");
            std::fs::create_dir_all(installation.join("models/rife")).expect("folder");
            std::fs::copy(
                package.join("models").join(ONNX_MODEL),
                installation.join("models").join(ONNX_MODEL),
            )
            .expect("copy");
            let models = make_trt(&installation).expect("the ONNX model");
            assert_eq!(
                sha256(&models.join(ONNX_MODEL)),
                "5b3d50730d915cea719d17b37722876b0d2f3d68ff6504b60b3274884b8b5f8a"
            );
        } else {
            eprintln!("skipped: no vs-mlrt beside VSSCRIPT_PATH");
        }
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
