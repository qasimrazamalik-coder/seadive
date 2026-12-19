//! Screen recording: `seadive record` films the screen to an MP4, and
//! `record_tasks` keeps a short video of every task SeaDive does. Videos are
//! encoded by ffmpeg; without it the frames are kept as JPEG pictures.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

use crate::engine::Engine;

pub fn dir() -> PathBuf {
    crate::config::Config::data_dir().join("recordings")
}

pub fn has_ffmpeg() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Films the screen for `seconds` at `fps` into `out` (an .mp4).
pub async fn record_screen(engine: &Engine, seconds: f64, fps: u32, out: &Path) -> Result<PathBuf> {
    let fps = fps.clamp(1, 60);
    let first = engine.desk.run(|d| d.capture()).await?;
    let (w, h) = (first.img.width() & !1, first.img.height() & !1);
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    if !has_ffmpeg() {
        // No encoder: keep the pictures instead.
        let folder = out.with_extension("frames");
        std::fs::create_dir_all(&folder)?;
        let t0 = Instant::now();
        let mut n = 0;
        while t0.elapsed().as_secs_f64() < seconds {
            let cap = engine.desk.run(|d| d.capture()).await?;
            image::DynamicImage::ImageRgba8(cap.img).to_rgb8().save(folder.join(format!("{n:05}.jpg")))?;
            n += 1;
            tokio::time::sleep(Duration::from_millis(1000 / fps as u64)).await;
        }
        bail!("ffmpeg is not installed, so {n} pictures were saved in {} instead of a video", folder.display());
    }
    let mut child = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}")])
        .args([
            "-r",
            &fps.to_string(),
            "-i",
            "-",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "26",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(out)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting ffmpeg")?;
    let mut stdin = child.stdin.take().unwrap();
    let frame_time = Duration::from_secs_f64(1.0 / fps as f64);
    let total = (seconds * fps as f64).round() as u64;
    let t0 = Instant::now();
    let mut last: Option<Vec<u8>> = None;
    for i in 0..total {
        if matches!(engine.guard.check(), Some(crate::guard::Interrupt::Stop)) {
            break;
        }
        // Keep real time: when capture falls behind, repeat the last frame.
        let due = t0 + frame_time * i as u32;
        if Instant::now() < due {
            tokio::time::sleep(due - Instant::now()).await;
        }
        let behind = Instant::now() > due + frame_time;
        let frame = match (&last, behind) {
            (Some(f), true) => f.clone(),
            _ => {
                let cap = engine.desk.run(|d| d.capture()).await?;
                let img = if cap.img.width() != w || cap.img.height() != h {
                    image::imageops::crop_imm(&cap.img, 0, 0, w.min(cap.img.width()), h.min(cap.img.height()))
                        .to_image()
                } else {
                    cap.img
                };
                let mut raw = img.into_raw();
                raw.resize((w * h * 4) as usize, 0);
                raw
            }
        };
        stdin.write_all(&frame).context("ffmpeg stopped")?;
        last = Some(frame);
    }
    drop(stdin);
    let res = child.wait_with_output()?;
    if !res.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&res.stderr).trim());
    }
    Ok(out.to_path_buf())
}

/// Turns the pictures SeaDive saw during a task into a short video, one
/// second per step.
pub fn task_video(frames: &[Vec<u8>], name: &str) -> Result<PathBuf> {
    if frames.is_empty() {
        return Err(anyhow!("no frames"));
    }
    let base = dir();
    let tmp = base.join(format!(".frames-{name}"));
    std::fs::create_dir_all(&tmp)?;
    for (i, f) in frames.iter().enumerate() {
        std::fs::write(tmp.join(format!("{i:05}.jpg")), f)?;
    }
    if !has_ffmpeg() {
        let keep = base.join(name);
        let _ = std::fs::remove_dir_all(&keep);
        std::fs::rename(&tmp, &keep)?;
        return Ok(keep);
    }
    let out = base.join(format!("{name}.mp4"));
    let status = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-framerate", "1", "-i"])
        .arg(tmp.join("%05d.jpg"))
        .args([
            "-vf",
            "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-r",
            "10",
        ])
        .arg(&out)
        .status()?;
    let _ = std::fs::remove_dir_all(&tmp);
    if !status.success() {
        bail!("ffmpeg could not make the task video");
    }
    Ok(out)
}
