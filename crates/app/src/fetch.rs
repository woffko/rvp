//! What RVP downloads (NVIDIA's TensorRT, `crate::tensorrt`; RVP's own
//! updates, `crate::update`): through the system's `curl` (Windows 10 and
//! later have it; Linux's packages recommend it), without the user's curl
//! configuration, over HTTPS only (a test's mirror may be a folder,
//! `file://`, or a local server), never past the size known before, going
//! on from a `.part` file a cancelled download left, and given up when the
//! connection stalls. What came is checked by its SHA-256.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// No console window over the video for a program RVP starts (Windows'
/// `CREATE_NO_WINDOW`).
pub(crate) fn hide_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

/// Whether `path` is a complete download of `size` bytes.
pub(crate) fn complete(path: &Path, size: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.len() == size)
}

/// How much of curl's error output a failure keeps (its last bytes).
const ERROR_TAIL: usize = 4096;

/// The protocol `curl` may use for `url`, also after a redirect: the
/// address's own, HTTPS for NVIDIA's servers (a mirror may be a folder,
/// `file://`, or a local server).
fn protocol(url: &str) -> &'static str {
    let starts = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    if starts("file://") {
        "=file"
    } else if starts("http://") {
        "=http"
    } else {
        "=https"
    }
}

/// The system's `curl` with what every request of RVP's has: `-q` first
/// (no `.curlrc` of the user's), the address's protocol alone, also after
/// a redirect, and 30 s at most to connect.
fn curl(url: &str) -> std::process::Command {
    let program = if cfg!(windows) {
        std::env::var_os("SystemRoot").map_or_else(
            || PathBuf::from("curl"),
            |root| PathBuf::from(root).join("System32").join("curl.exe"),
        )
    } else {
        PathBuf::from("curl")
    };
    let mut command = std::process::Command::new(program);
    command
        .args(["-q", "--fail", "--location", "--silent", "--show-error"])
        .args(["--proto", protocol(url), "--proto-redir", protocol(url)])
        .args(["--connect-timeout", "30"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    hide_console(&mut command);
    command
}

/// `curl` for `url` into `part`, going on from what is there, for at most
/// `left` more bytes; `--` before the address.
fn curl_file(url: &str, part: &Path, left: u64) -> std::process::Command {
    let mut command = curl(url);
    command
        .args(["--retry", "3"])
        // A connection that stalls ends: under 1 KiB a second for a minute.
        .args(["--speed-limit", "1024", "--speed-time", "60"])
        .args(["--max-filesize", &left.to_string()])
        .args(["--continue-at", "-", "--output"])
        .arg(part)
        .arg("--")
        .arg(url)
        .stdout(std::process::Stdio::null());
    command
}

/// Why `curl` did not start.
fn not_started(error: &std::io::Error) -> String {
    // Linux's packages only recommend curl (the Linux audit's L23).
    if error.kind() == std::io::ErrorKind::NotFound {
        "curl is not installed: the download needs it (the curl package)".to_owned()
    } else {
        format!("curl cannot start: {error}")
    }
}

/// The answer of `url`, of at most `limit` bytes, within `seconds`;
/// `headers` go with the request. It names no more of the asker than "RVP".
pub(crate) fn text(
    url: &str,
    headers: &[&str],
    limit: u64,
    seconds: u32,
) -> Result<String, String> {
    let mut command = curl(url);
    command
        .args(["--max-time", &seconds.to_string(), "--user-agent", "RVP"])
        .args(["--max-filesize", &limit.to_string()])
        .args(headers.iter().flat_map(|header| ["--header", header]))
        .arg("--")
        .arg(url)
        .stdout(std::process::Stdio::piped());
    let mut child = command.spawn().map_err(|error| not_started(&error))?;
    let mut answer = Vec::new();
    // One byte past the limit tells an answer that is too long: curl knows
    // the length only when the server names it.
    let read = child
        .stdout
        .take()
        .map_or(Ok(0), |out| out.take(limit + 1).read_to_end(&mut answer));
    if answer.len() as u64 > limit || read.is_err() {
        drop(child.kill());
        drop(child.wait());
        return Err(match read {
            Err(error) => format!("{url}: {error}"),
            Ok(_) => format!("{url}: more than {limit} bytes"),
        });
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{url}: {}", why.trim()));
    }
    String::from_utf8(answer).map_err(|_| format!("{url}: not text"))
}

/// Downloads `url` to `target` through `curl`, going on from a `.part`
/// left by an earlier try; `progress` gets the bytes there every quarter
/// of a second. curl reads no configuration of the user's, gives up on a
/// connection that stalls, and takes no more than `size` bytes in all.
pub(crate) fn download(
    url: &str,
    target: &Path,
    size: u64,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let part = target.with_extension("part");
    let had = std::fs::metadata(&part).map_or(0, |meta| meta.len());
    if had > size {
        drop(std::fs::remove_file(&part));
    } else if had == size {
        // The whole file came before: its SHA-256 is checked next.
        return std::fs::rename(&part, target).map_err(|error| error.to_string());
    }
    let left = size - std::fs::metadata(&part).map_or(0, |meta| meta.len());
    let mut child = curl_file(url, &part, left)
        .spawn()
        .map_err(|error| not_started(&error))?;
    // Read while curl runs, so that it never waits on a full pipe; its
    // last words say why it failed.
    let errors = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let mut tail = Vec::new();
            for byte in std::io::BufReader::new(stderr).bytes() {
                let Ok(byte) = byte else { break };
                tail.push(byte);
                if tail.len() > 2 * ERROR_TAIL {
                    tail.drain(..ERROR_TAIL);
                }
            }
            String::from_utf8_lossy(&tail).into_owned()
        })
    });
    let why = || {
        errors
            .map(|thread| thread.join().unwrap_or_default())
            .unwrap_or_default()
    };
    let status = loop {
        let got = std::fs::metadata(&part).map_or(0, |meta| meta.len());
        if cancel.load(Ordering::Relaxed) || got > size {
            drop(child.kill());
            drop(child.wait());
            drop(why());
            if got > size {
                drop(std::fs::remove_file(&part));
                return Err(format!("{url}: more than {size} bytes"));
            }
            return Err("cancelled".to_owned());
        }
        progress(got);
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(250)),
            Err(error) => {
                drop(child.kill());
                drop(child.wait());
                return Err(error.to_string());
            }
        }
    };
    let why = why();
    if !status.success() {
        return Err(format!("{url}: {}", why.trim()));
    }
    if !complete(&part, size) {
        let got = std::fs::metadata(&part).map_or(0, |meta| meta.len());
        drop(std::fs::remove_file(&part));
        return Err(format!("{url}: {got} bytes, not {size}"));
    }
    std::fs::rename(&part, target).map_err(|error| error.to_string())
}

/// The SHA-256 of `path` as lowercase hex.
pub(crate) fn file_sha256(
    path: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    let mut done = 0_u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        done += read as u64;
        if done % (64 << 20) < (1 << 20) {
            progress(done);
        }
    }
    Ok(hex(&hasher.finalize()))
}

/// `bytes` as lowercase hex.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_reads_no_configuration_and_keeps_to_the_address_and_the_size() {
        let url = "https://developer.download.nvidia.com/compute/x.zip";
        let command = curl_file(url, Path::new("x.part"), 1234);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "-q");
        let value = |flag: &str| {
            args.iter()
                .position(|arg| arg == flag)
                .map(|at| args[at + 1].as_str())
        };
        assert_eq!(value("--proto"), Some("=https"));
        assert_eq!(value("--proto-redir"), Some("=https"));
        assert_eq!(value("--max-filesize"), Some("1234"));
        assert_eq!(value("--connect-timeout"), Some("30"));
        assert_eq!(value("--speed-limit"), Some("1024"));
        assert_eq!(value("--speed-time"), Some("60"));
        assert_eq!(&args[args.len() - 2..], ["--", url]);
        // A mirror keeps to its own protocol.
        assert_eq!(protocol("file:///C:/mirror/x.zip"), "=file");
        assert_eq!(protocol("FILE:///mirror/x.zip"), "=file");
        assert_eq!(protocol("http://mirror.example/x.zip"), "=http");
        assert_eq!(protocol("ftp://mirror.example/x.zip"), "=https");
    }
}
