//! Audio-Rekorder: Mikrofon oder PC-Ton in eine WAV-Datei.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct Recording {
    stop: Arc<AtomicBool>,
    /// Lautester Wert seit der letzten Abfrage (0..=32767).
    peak: Arc<AtomicU32>,
    thread: JoinHandle<Result<(), String>>,
    started: Instant,
    path: PathBuf,
}

/// Global, damit auch „Beenden“ im Tray die Datei sauber abschließen kann.
static ACTIVE: Mutex<Option<Recording>> = Mutex::new(None);

pub fn folder() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    home.join("Music").join("Toolbox")
}

pub fn is_recording() -> bool {
    ACTIVE.lock().unwrap().is_some()
}

/// Dauer und Pegel (0 bis 100) der laufenden Aufnahme.
pub fn progress() -> Option<(Duration, f64)> {
    let active = ACTIVE.lock().unwrap();
    let recording = active.as_ref()?;
    let peak = recording.peak.swap(0, Ordering::Relaxed);
    Some((recording.started.elapsed(), f64::from(peak) / 327.67))
}

/// `true`, wenn die Aufnahme von selbst geendet hat (z. B. Mikrofon abgezogen).
pub fn has_failed() -> bool {
    ACTIVE.lock().unwrap().as_ref().is_some_and(|r| r.thread.is_finished())
}

/// Beendet die Aufnahme und schließt die Datei ab.
/// Gibt die WAV-Datei zurück, auch wenn die Aufnahme mit einem Fehler endete.
pub fn stop() -> Option<(PathBuf, Result<(), String>)> {
    let recording = ACTIVE.lock().unwrap().take()?;
    recording.stop.store(true, Ordering::Relaxed);
    let result = recording.thread.join().unwrap_or_else(|_| Err("Aufnahme abgestürzt.".into()));
    Some((recording.path, result))
}

pub fn start(pc_audio: bool, name: &str) -> Result<(), String> {
    if is_recording() {
        return Ok(());
    }
    std::fs::create_dir_all(folder()).map_err(|e| format!("Ordner nicht anlegbar: {e}"))?;
    let path = folder().join(format!("{name}.wav"));
    let stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU32::new(0));
    let (ready, started) = mpsc::channel();
    let (flag, level) = (stop.clone(), peak.clone());
    let target = path.clone();
    // Die Audio-Streams bleiben auf diesem Thread.
    let thread = std::thread::spawn(move || {
        let result = record(pc_audio, &path, &flag, &level, &ready);
        if let Err(error) = &result {
            let _ = ready.send(Err(error.clone()));
        }
        result
    });
    started.recv().map_err(|_| "Aufnahme abgestürzt.".to_string())??;
    *ACTIVE.lock().unwrap() = Some(Recording { stop, peak, thread, started: Instant::now(), path: target });
    Ok(())
}

fn record(
    pc_audio: bool,
    path: &Path,
    stop: &AtomicBool,
    peak: &Arc<AtomicU32>,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| {
        format!("Aufnahme nicht möglich: {e} (Windows-Einstellungen → Datenschutz → Mikrofon prüfen)")
    };
    let host = cpal::default_host();
    // Eine Aufnahme vom Ausgabegerät ist bei WASAPI „Loopback“, also der PC-Ton.
    let device = if pc_audio { host.default_output_device() } else { host.default_input_device() }
        .ok_or("Kein Audiogerät gefunden.")?;
    let config = if pc_audio { device.default_output_config() } else { device.default_input_config() }
        .map_err(|e| fail(&e))?;
    let spec = hound::WavSpec {
        channels: config.channels(),
        sample_rate: config.sample_rate(),
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let (samples, incoming) = mpsc::channel::<Vec<i16>>();
    let broken = Arc::new(Mutex::new(None::<String>));
    let format = config.sample_format();
    macro_rules! input {
        ($type:ty) => {{
            let (peak, broken) = (peak.clone(), broken.clone());
            device.build_input_stream(
                config.into(),
                move |data: &[$type], _: &_| {
                    let block: Vec<i16> = data.iter().map(|&s| i16::from_sample(s)).collect();
                    let loudest = block.iter().map(|s| u32::from(s.unsigned_abs())).max();
                    peak.fetch_max(loudest.unwrap_or(0).min(32767), Ordering::Relaxed);
                    let _ = samples.send(block);
                },
                move |error: cpal::Error| {
                    use cpal::ErrorKind::*;
                    if !matches!(error.kind(), DeviceChanged | Xrun | RealtimeDenied) {
                        *broken.lock().unwrap() = Some(error.to_string());
                    }
                },
                None,
            )
        }};
    }
    let stream = match format {
        SampleFormat::F32 => input!(f32),
        SampleFormat::I16 => input!(i16),
        SampleFormat::I32 => input!(i32),
        SampleFormat::U16 => input!(u16),
        other => return Err(format!("Audioformat {other} wird nicht unterstützt.")),
    }
    .map_err(|e| fail(&e))?;

    // Loopback liefert bei Stille nichts, die Pausen würden fehlen. Stille abspielen verhindert das.
    let silence = if pc_audio {
        device
            .build_output_stream(
                config.into(),
                |data: &mut [f32], _: &_| data.fill(0.0),
                |_: cpal::Error| {},
                None,
            )
            .ok()
    } else {
        None
    };

    let mut writer = hound::WavWriter::create(path, spec).map_err(|e| fail(&e))?;
    if let Some(silence) = &silence {
        let _ = silence.play();
    }
    stream.play().map_err(|e| fail(&e))?;
    let _ = ready.send(Ok(()));

    let write = |writer: &mut hound::WavWriter<_>, block: Vec<i16>| {
        block.into_iter().try_for_each(|s| writer.write_sample(s))
    };
    let mut flushed = Instant::now();
    let mut result = Ok(());
    while !stop.load(Ordering::Relaxed) && result.is_ok() {
        if let Some(error) = broken.lock().unwrap().take() {
            result = Err(format!("Aufnahme abgebrochen: {error}"));
        } else if let Ok(block) = incoming.recv_timeout(Duration::from_millis(100)) {
            result = write(&mut writer, block).map_err(|e| format!("Schreiben fehlgeschlagen: {e}"));
        }
        // Regelmäßig den Dateikopf schreiben, damit auch nach einem Absturz alles abspielbar ist.
        if flushed.elapsed() >= Duration::from_secs(1) {
            let _ = writer.flush();
            flushed = Instant::now();
        }
    }
    drop(stream);
    while let (Ok(()), Ok(block)) = (&result, incoming.try_recv()) {
        result = write(&mut writer, block).map_err(|e| format!("Schreiben fehlgeschlagen: {e}"));
    }
    let finished = writer.finalize().map_err(|e| format!("Speichern fehlgeschlagen: {e}"));
    result.and(finished)
}

pub fn clock(duration: Duration) -> String {
    let s = duration.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Alle Aufnahmen, neueste zuerst: (Dateiname, Anzeigetext).
pub fn list() -> Vec<(String, String)> {
    let mut files: Vec<_> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (stem, extension) = name.rsplit_once('.')?;
            if !matches!(extension, "wav" | "mp3" | "ogg") {
                return None;
            }
            // Die Dauer steht nur bei WAV einfach im Dateikopf.
            let length = hound::WavReader::open(entry.path())
                .map(|r| {
                    let seconds = u64::from(r.duration() / r.spec().sample_rate.max(1));
                    format!("    {}", clock(Duration::from_secs(seconds)))
                })
                .unwrap_or_default();
            let size = entry.metadata().ok()?.len() as f64 / 1_000_000.0;
            let label = format!("{stem}    {}{length}    {size:.1} MB", extension.to_uppercase());
            Some((name, label))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files
}
