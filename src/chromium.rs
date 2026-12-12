use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::process::{Child, Command};
use tracing::{debug, info, warn};

pub const CHROMIUM_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/144.0.0.0 Safari/537.36";

pub fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").context("bind ephemeral port")?;
    let port = listener.local_addr()?.port();
    Ok(port)
}

pub fn find_chromium_binary() -> Result<PathBuf> {
    let preferred = [
        "/usr/bin/chromium",
        "/usr/bin/google-chrome-stable",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium-browser",
    ];
    for path in preferred {
        let p = Path::new(path);
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
    }

    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            for bin in ["chromium", "google-chrome-stable", "google-chrome", "chromium-browser"] {
                let candidate = dir.join(bin);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }

    Err(anyhow!(
        "could not locate Chromium or Google Chrome binary (expected /usr/bin/chromium)"
    ))
}

/// Ensures the isolated Chromium profile can locate Widevine CDM (`com.widevine.alpha`).
pub fn ensure_widevine_in_profile(profile_dir: &Path) -> Result<()> {
    fs::create_dir_all(profile_dir)
        .with_context(|| format!("create profile dir {}", profile_dir.display()))?;

    let profile_wv = profile_dir.join("WidevineCdm");

    if let Ok(meta) = fs::symlink_metadata(&profile_wv) {
        if meta.file_type().is_symlink() {
            if fs::metadata(&profile_wv).is_ok() {
                return Ok(());
            }
            let _ = fs::remove_file(&profile_wv);
        } else if meta.is_dir() {
            return Ok(());
        }
    }

    if let Some(cfg_dir) = dirs::config_dir() {
        let user_wv = cfg_dir.join("chromium/WidevineCdm");
        if user_wv.is_dir() {
            symlink(&user_wv, &profile_wv).with_context(|| {
                format!(
                    "symlink WidevineCdm {} -> {}",
                    profile_wv.display(),
                    user_wv.display()
                )
            })?;
            info!(
                "linked WidevineCdm from {} into profile",
                user_wv.display()
            );
            return Ok(());
        }
    }

    let system_wv = Path::new("/usr/lib/chromium/WidevineCdm");
    if system_wv.is_dir() {
        fs::create_dir_all(&profile_wv)?;
        let hint_file = profile_wv.join("latest-component-updated-widevine-cdm");
        fs::write(
            &hint_file,
            r#"{"Path":"/usr/lib/chromium/WidevineCdm"}"#,
        )?;
        info!("configured system WidevineCdm hint in {}", hint_file.display());
        return Ok(());
    }

    warn!("no WidevineCdm found in ~/.config/chromium/WidevineCdm or /usr/lib/chromium/WidevineCdm");
    Ok(())
}

/// Cleans up a stale Chromium `SingletonLock` if the owning PID is no longer alive.
pub fn cleanup_stale_singleton_lock(profile_dir: &Path) {
    let lock_path = profile_dir.join("SingletonLock");
    if let Ok(target) = fs::read_link(&lock_path)
        && let Some(target_str) = target.to_str()
        && let Some((_, pid_str)) = target_str.rsplit_once('-')
        && let Ok(pid) = pid_str.parse::<i32>()
    {
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        if !alive {
            debug!("removing stale Chromium SingletonLock for dead pid {pid}");
            for name in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
                let _ = fs::remove_file(profile_dir.join(name));
            }
        }
    }
}

pub struct ChromiumProcess {
    child: Child,
    pid: Option<u32>,
}

impl ChromiumProcess {
    pub fn spawn_headless(profile_dir: &Path, port: u16) -> Result<Self> {
        ensure_widevine_in_profile(profile_dir)?;
        cleanup_stale_singleton_lock(profile_dir);
        let bin = find_chromium_binary()?;

        let mut cmd = Command::new(&bin);
        cmd.arg("--headless=new")
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-agent={CHROMIUM_USER_AGENT}"))
            .arg("--autoplay-policy=no-user-gesture-required")
            .arg("--disable-features=HardwareMediaKeyHandling,MediaSessionService")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-sync")
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawn headless Chromium ({})", bin.display()))?;
        let pid = child.id();
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!(target: "chromium_stderr", "{line}");
                }
            });
        }
        info!("spawned headless Chromium (pid={pid:?}, port={port})");
        Ok(Self { child, pid })
    }

    pub fn spawn_signin_window(profile_dir: &Path, port: u16) -> Result<Self> {
        ensure_widevine_in_profile(profile_dir)?;
        cleanup_stale_singleton_lock(profile_dir);
        let bin = find_chromium_binary()?;

        let mut cmd = Command::new(&bin);
        cmd.arg("--app=https://music.apple.com")
            .arg("--ozone-platform-hint=auto")
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-agent={CHROMIUM_USER_AGENT}"))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawn sign-in Chromium window ({})", bin.display()))?;
        let pid = child.id();
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!(target: "chromium_signin_stderr", "{line}");
                }
            });
        }
        info!("spawned visible Apple sign-in Chromium window (pid={pid:?}, port={port})");
        Ok(Self { child, pid })
    }

    pub fn try_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    /// Waits briefly for a clean exit (e.g. after CDP `Browser.close`) before falling back to `shutdown`.
    pub async fn wait_exit_or_shutdown(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            self.pid = None;
            return;
        }
        match tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await {
            Ok(Ok(status)) => {
                debug!("Chromium exited cleanly: {status}");
                self.pid = None;
            }
            Ok(Err(err)) => {
                warn!("Chromium wait error: {err}");
                self.shutdown().await;
            }
            Err(_) => {
                debug!("Chromium did not exit within 3s after Browser.close; sending SIGTERM");
                self.shutdown().await;
            }
        }
    }

    pub async fn shutdown(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            self.pid = None;
            return;
        }
        if let Some(pid) = self.pid.take() {
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
            match tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await {
                Ok(Ok(status)) => {
                    debug!("Chromium (pid={pid}) exited cleanly: {status}");
                    return;
                }
                Ok(Err(err)) => {
                    warn!("Chromium wait error: {err}");
                }
                Err(_) => {
                    warn!("Chromium (pid={pid}) did not exit on SIGTERM; sending SIGKILL");
                }
            }
        }
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

impl Drop for ChromiumProcess {
    fn drop(&mut self) {
        if let Some(pid) = self.pid.take() {
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
        }
    }
}
