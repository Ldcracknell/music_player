use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use tokio::process::{Child, Command};
use tracing::{debug, info, warn};

use crate::cache::ensure_private_dir;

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
    ensure_private_dir(profile_dir)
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
        for sub in ["chromium/WidevineCdm", "google-chrome/WidevineCdm"] {
            let user_wv = cfg_dir.join(sub);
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
    }

    for sys in [
        "/usr/lib/chromium/WidevineCdm",
        "/opt/google/chrome/WidevineCdm",
        "/usr/lib/chromium-browser/WidevineCdm",
        "/usr/lib64/chromium/WidevineCdm",
    ] {
        let system_wv = Path::new(sys);
        if system_wv.is_dir() {
            fs::create_dir_all(&profile_wv)?;
            let hint_file = profile_wv.join("latest-component-updated-widevine-cdm");
            fs::write(
                &hint_file,
                format!(r#"{{"Path":"{}"}}"#, system_wv.display()),
            )?;
            info!("configured system WidevineCdm hint in {}", hint_file.display());
            return Ok(());
        }
    }

    warn!("no WidevineCdm found in Chromium/Chrome user or system directories");
    Ok(())
}

/// Cleans up a stale Chromium `SingletonLock` if dead, or terminates an orphaned headless worker
/// pinned to this exact isolated profile directory.
pub async fn cleanup_stale_singleton_lock(profile_dir: &Path) {
    let lock_path = profile_dir.join("SingletonLock");
    let Ok(target) = fs::read_link(&lock_path) else {
        return;
    };
    let Some(target_str) = target.to_str() else {
        return;
    };
    let Some((_, pid_str)) = target_str.rsplit_once('-') else {
        return;
    };
    let Ok(pid) = pid_str.parse::<i32>() else {
        return;
    };
    if pid <= 0 {
        return;
    }

    let rc = unsafe { libc::kill(pid, 0) };
    let alive = rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    if !alive {
        debug!("removing stale Chromium SingletonLock for dead pid {pid}");
        remove_singleton_files(profile_dir);
        return;
    }

    if is_orphaned_headless_profile_worker(pid, profile_dir) {
        warn!("terminating orphaned headless Chromium worker (pid={pid}) holding profile lock");
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let rc2 = unsafe { libc::kill(pid, 0) };
            let still_alive = rc2 == 0
                || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
            if !still_alive {
                break;
            }
        }
        remove_singleton_files(profile_dir);
    }
}

fn remove_singleton_files(profile_dir: &Path) {
    for name in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        let _ = fs::remove_file(profile_dir.join(name));
    }
}

fn is_orphaned_headless_profile_worker(pid: i32, profile_dir: &Path) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some(rparen) = stat.rfind(')') else {
        return false;
    };
    let mut fields = stat[rparen + 1..].split_whitespace();
    let _state = fields.next();
    let Some(ppid_str) = fields.next() else {
        return false;
    };
    if ppid_str != "1" {
        return false;
    }

    let Ok(cmdline_bytes) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return false;
    };
    let args: Vec<&str> = cmdline_bytes
        .split(|&b| b == 0)
        .filter_map(|s| std::str::from_utf8(s).ok())
        .collect();
    let has_headless = args.contains(&"--headless=new");
    let expected_dir = format!("--user-data-dir={}", profile_dir.display());
    let matches_dir = args.iter().any(|a| *a == expected_dir);
    has_headless && matches_dir
}

pub struct ChromiumProcess {
    child: Child,
    pid: Option<u32>,
}

impl ChromiumProcess {
    pub async fn spawn_headless(profile_dir: &Path, port: u16) -> Result<Self> {
        ensure_widevine_in_profile(profile_dir)?;
        cleanup_stale_singleton_lock(profile_dir).await;
        let bin = find_chromium_binary()?;

        let log_stderr = tracing::enabled!(target: "chromium_stderr", tracing::Level::DEBUG);

        let mut cmd = Command::new(&bin);
        cmd.arg("--headless=new")
            .arg("--app=data:text/html,")
            .arg("--disable-component-extensions-with-background-pages")
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-agent={CHROMIUM_USER_AGENT}"))
            .arg("--autoplay-policy=no-user-gesture-required")
            .arg("--disable-gpu")
            .arg("--window-size=1,1")
            .arg("--force-device-scale-factor=1")
            .arg("--renderer-process-limit=1")
            .arg("--blink-settings=imagesEnabled=false")
            .arg("--disable-remote-fonts")
            .arg("--disable-spell-checking")
            .arg("--disable-notifications")
            .arg("--disable-speech-api")
            .arg("--disable-speech-synthesis-api")
            // Note: keep site isolation enabled (--app=data:text/html, + --disable-site-isolation-trials
            // and --host-resolver-rules for xp.apple.com stall MSE segment fetches after license acquisition).
            .arg("--disable-background-networking")
            .arg("--disable-component-update")
            .arg("--disable-default-apps")
            .arg("--disable-domain-reliability")
            .arg("--disable-breakpad")
            .arg("--disable-client-side-phishing-detection")
            .arg("--disable-hang-monitor")
            .arg("--disable-translate")
            .arg("--metrics-recording-only")
            .arg("--no-pings")
            .arg("--log-level=3")
            .arg("--password-store=basic")
            .arg("--use-mock-keychain")
            .arg("--disk-cache-size=8388608")
            .arg("--media-cache-size=16777216")
            .arg("--js-flags=--max-old-space-size=128 --memory-reducer")
            .arg("--disable-background-timer-throttling")
            .arg("--disable-renderer-backgrounding")
            .arg("--disable-backgrounding-occluded-windows")
            .arg("--disable-features=HardwareMediaKeyHandling,MediaSessionService,MediaRouter,Translate,BackForwardCache,OptimizationHints,PaintHolding,SpareRendererForSitePerProcess,Prerender2,InterestFeedContentSuggestions,AutofillServerCommunication,CertificateTransparencyComponentUpdater,WebUIOmniboxPopup")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-sync")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(if log_stderr {
                Stdio::piped()
            } else {
                Stdio::null()
            });

        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawn headless Chromium ({})", bin.display()))?;
        let pid = child.id();
        if log_stderr && let Some(stderr) = child.stderr.take() {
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

    pub async fn spawn_signin_window(profile_dir: &Path, port: u16) -> Result<Self> {
        ensure_widevine_in_profile(profile_dir)?;
        cleanup_stale_singleton_lock(profile_dir).await;
        let bin = find_chromium_binary()?;

        let log_stderr =
            tracing::enabled!(target: "chromium_signin_stderr", tracing::Level::DEBUG);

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
            .stderr(if log_stderr {
                Stdio::piped()
            } else {
                Stdio::null()
            });

        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("spawn sign-in Chromium window ({})", bin.display()))?;
        let pid = child.id();
        if log_stderr && let Some(stderr) = child.stderr.take() {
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
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            self.pid = None;
            true
        } else {
            false
        }
    }

    /// Waits briefly for a clean exit (e.g. after CDP `Browser.close`) before falling back to `shutdown`.
    pub async fn wait_exit_or_shutdown(&mut self) {
        if let Ok(Some(_)) = self.child.try_wait() {
            self.pid = None;
            return;
        }
        match tokio::time::timeout(Duration::from_millis(2500), self.child.wait()).await {
            Ok(Ok(status)) => {
                debug!("Chromium exited cleanly: {status}");
                self.pid = None;
            }
            Ok(Err(err)) => {
                warn!("Chromium wait error: {err}");
                self.shutdown().await;
            }
            Err(_) => {
                debug!("Chromium did not exit within 2.5s after Browser.close; sending SIGTERM to pgrp");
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
            let pgrp = -(pid as i32);
            unsafe {
                libc::kill(pgrp, libc::SIGTERM);
            }
            match tokio::time::timeout(Duration::from_millis(2500), self.child.wait()).await {
                Ok(Ok(status)) => {
                    debug!("Chromium process group (pgid={pid}) exited cleanly: {status}");
                    return;
                }
                Ok(Err(err)) => {
                    warn!("Chromium wait error: {err}");
                }
                Err(_) => {
                    warn!("Chromium process group (pgid={pid}) did not exit on SIGTERM; sending SIGKILL");
                    unsafe {
                        libc::kill(pgrp, libc::SIGKILL);
                    }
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
                libc::kill(-(pid as i32), libc::SIGTERM);
            }
        }
    }
}
