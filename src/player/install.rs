//! Fetches Fairy-Stockfish, the engine for fairy pieces, from its project's release page. It is a program
//! of its own (GPL-3.0) that this app only talks to.

use crate::save::state_dir;
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

const RELEASE: &str = "https://github.com/fairy-stockfish/Fairy-Stockfish/releases/download/fairy_sf_14/";
const NAME: &str = "fairy-stockfish";
/// More than any build has.
const LARGEST: u64 = 10_000_000;

/// The builds for Linux, the fastest first. The project publishes no checksums, so these were taken from the
/// files that this app was tested with.
const BMI2: Build = Build { file: "fairy-stockfish_x86-64-bmi2", sha256: "9c8ff22d7474100cf067a8f2a83b278619369997aa9d0e69284c465f160e3419" };
const MODERN: Build =
    Build { file: "fairy-stockfish_x86-64-modern", sha256: "b99d8c94215afab3726995fcd7e0b71386e54eadcc803dce246bc462a0d4e3d8" };
const PLAIN: Build = Build { file: "fairy-stockfish_x86-64", sha256: "ab6b85823152e78654092dc2fbb154956a559c6ef0455d728268544390ee150f" };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    file: &'static str,
    sha256: &'static str,
}

/// The one for this computer, if there is one.
pub fn build() -> Option<Build> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let modern = std::is_x86_feature_detected!("popcnt") && std::is_x86_feature_detected!("sse4.1");
        Some(if std::is_x86_feature_detected!("bmi2") && std::is_x86_feature_detected!("avx2") {
            BMI2
        } else if modern {
            MODERN
        } else {
            PLAIN
        })
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    None
}

fn folder() -> Option<PathBuf> {
    Some(state_dir()?.join("engines"))
}

/// Where `install` has put it.
pub fn installed() -> Option<PathBuf> {
    folder().map(|f| f.join(NAME)).filter(|p| p.is_file())
}

/// Takes as long as the download does.
pub fn install() -> Result<PathBuf> {
    let build = build().context("There is no build for this computer")?;
    let folder = folder().context("No home folder")?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).build().into();
    let mut answer = agent.get(format!("{RELEASE}{}", build.file)).call().context("The download failed")?;
    let program = answer.body_mut().with_config().limit(LARGEST).read_to_vec().context("The download broke off")?;
    put(&program, build, &folder)
}

/// Only what is exactly the expected program is ever written, or made to run.
fn put(program: &[u8], build: Build, folder: &Path) -> Result<PathBuf> {
    let sum: String = Sha256::digest(program).iter().map(|b| format!("{b:02x}")).collect();
    if sum != build.sha256 {
        bail!("The download isn't the expected program, so it was thrown away");
    }
    std::fs::create_dir_all(folder).with_context(|| format!("Can't use {}", folder.display()))?;
    let path = folder.join(NAME);
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    std::io::Write::write_all(&mut new, program)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        new.as_file().set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    // Closed first: a program can't be started while it is open for writing.
    new.into_temp_path().persist(&path)?;
    std::fs::write(
        folder.join("fairy-stockfish.txt"),
        format!("Fairy-Stockfish 14, licensed under the GPL-3.0.\nFrom {RELEASE}{}\nSource: https://github.com/fairy-stockfish/Fairy-Stockfish/tree/fairy_sf_14\n", build.file),
    )?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_expected_program_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("engines");
        assert!(put(b"something else", BMI2, &folder).unwrap_err().to_string().contains("expected"));
        assert!(!folder.exists());
        // The sum of "abc", from the standard.
        let abc = Build { file: "abc", sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" };
        let path = put(b"abc", abc, &folder).unwrap();
        assert_eq!((std::fs::read(&path).unwrap().as_slice(), path.file_name().unwrap().to_str()), (&b"abc"[..], Some(NAME)));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o755);
        }
    }

    /// Needs the internet: `XDG_STATE_HOME=<folder> cargo test -- --ignored downloads`.
    #[test]
    #[ignore = "downloads the engine"]
    fn downloads_a_working_engine() {
        let path = install().unwrap();
        assert_eq!(installed(), Some(path.clone()));
        let engines = crate::player::engine::discover();
        assert!(engines.iter().any(|e| e.path == path && e.name == "Fairy-Stockfish"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let mut engine = crate::player::engine::Engine::start(&path, None).await.unwrap();
            assert!(engine.think(&crate::game::Game::default(), 50, &mut |_| {}).await.unwrap().0.is_some());
        });
    }
}
