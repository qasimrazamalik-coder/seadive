//! Reading text off the screen: the Windows built-in OCR (no install, uses
//! the languages of your Windows), Apple Vision on macOS, Tesseract elsewhere
//! (and wherever it is installed).

use std::process::Stdio;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use image::RgbaImage;

#[cfg(windows)]
const WINDOWS_OCR: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($op, $type) { $t = $asTask.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait(-1) | Out-Null; $t.Result }
[Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime] | Out-Null
[Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics, ContentType = WindowsRuntime] | Out-Null
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($env:SEADIVE_OCR_FILE)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$result.Lines | ForEach-Object { $_.Text }
"#;

#[cfg(target_os = "macos")]
const MAC_OCR: &str = r#"
import Vision, AppKit, Foundation
let url = URL(fileURLWithPath: ProcessInfo.processInfo.environment["SEADIVE_OCR_FILE"]!)
guard let img = NSImage(contentsOf: url), let cg = img.cgImage(forProposedRect: nil, context: nil, hints: nil) else { exit(1) }
let req = VNRecognizeTextRequest()
req.recognitionLevel = .accurate
req.usesLanguageCorrection = true
try VNImageRequestHandler(cgImage: cg).perform([req])
for o in req.results ?? [] { if let t = o.topCandidates(1).first { print(t.string) } }
"#;

async fn run(program: &str, args: &[&str], file: &std::path::Path) -> Result<String> {
    let child = tokio::process::Command::new(program)
        .args(args)
        .env("SEADIVE_OCR_FILE", file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("could not start {program}"))?;
    let out = tokio::time::timeout(Duration::from_secs(60), child.wait_with_output())
        .await
        .map_err(|_| anyhow!("reading the screen took too long"))??;
    if !out.status.success() {
        bail!("{program}: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("failed"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn on_path(exe: &str) -> bool {
    let sep = if cfg!(windows) { ';' } else { ':' };
    std::env::var("PATH").unwrap_or_default().split(sep).any(|d| {
        let p = std::path::Path::new(d);
        p.join(exe).is_file() || p.join(format!("{exe}.exe")).is_file()
    })
}

/// The text in `img`, one line per line of text.
pub async fn read(img: &RgbaImage, langs: &str) -> Result<String> {
    // Small text reads better a little larger.
    let img = if img.width() < 1600 {
        image::imageops::resize(img, img.width() * 2, img.height() * 2, image::imageops::FilterType::CatmullRom)
    } else {
        img.clone()
    };
    let file = std::env::temp_dir().join(format!("seadive-ocr-{}.png", uuid::Uuid::new_v4().simple()));
    img.save(&file)?;
    let r = read_file(&file, langs).await;
    let _ = std::fs::remove_file(&file);
    let text = r?;
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    Ok(lines.join("\n"))
}

async fn read_file(file: &std::path::Path, langs: &str) -> Result<String> {
    if on_path("tesseract") {
        let f = file.to_string_lossy().to_string();
        let mut args = vec![f.as_str(), "-", "--psm", "3"];
        if !langs.is_empty() {
            args.extend(["-l", langs]);
        }
        return run("tesseract", &args, file).await;
    }
    #[cfg(windows)]
    {
        return run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", WINDOWS_OCR], file).await;
    }
    #[cfg(target_os = "macos")]
    {
        if on_path("swift") {
            return run("swift", &["-e", MAC_OCR], file).await;
        }
    }
    #[allow(unreachable_code)]
    {
        let _ = langs;
        bail!("no OCR here: install Tesseract (tesseract-ocr) to read text on the screen")
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn reads_rendered_text() {
        if !super::on_path("tesseract") {
            return;
        }
        // A white picture with black text drawn by hand is too much here: use
        // tesseract's ability on a picture made by ImageMagick when present.
        let p = std::env::temp_dir().join("seadive-ocr-test.png");
        let ok = std::process::Command::new("convert")
            .args([
                "-size",
                "600x120",
                "xc:white",
                "-pointsize",
                "48",
                "-fill",
                "black",
                "-annotate",
                "+20+80",
                "Hello SeaDive",
                p.to_str().unwrap(),
            ])
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let img = image::open(&p).unwrap().to_rgba8();
        let text = super::read(&img, "").await.unwrap();
        assert!(text.contains("Hello SeaDive"), "{text}");
    }
}
