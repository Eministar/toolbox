//! Macht aus der WAV-Aufnahme eine MP3- oder OGG-Datei.
use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, MonoPcm, Quality};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::path::{Path, PathBuf};
use vorbis_rs::VorbisEncoderBuilder;

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Format {
    #[default]
    Wav,
    Mp3,
    Ogg,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Wav, Format::Mp3, Format::Ogg];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Mp3 => "mp3",
            Format::Ogg => "ogg",
        }
    }
}

/// Wandelt `wav` um und löscht die WAV-Datei erst, wenn die neue vollständig ist.
pub fn convert(wav: &Path, format: Format) -> Result<PathBuf, String> {
    if format == Format::Wav {
        return Ok(wav.into());
    }
    let target = wav.with_extension(format.extension());
    let part = wav.with_extension("part");
    let fail = |e: String| format!("Umwandeln fehlgeschlagen, die WAV-Datei bleibt erhalten: {e}");
    let result = encode(wav, &part, format)
        .and_then(|()| std::fs::rename(&part, &target).map_err(|e| e.to_string()));
    if let Err(error) = result {
        let _ = std::fs::remove_file(&part);
        return Err(fail(error));
    }
    let _ = std::fs::remove_file(wav);
    Ok(target)
}

fn encode(wav: &Path, target: &Path, format: Format) -> Result<(), String> {
    fn text(e: impl std::fmt::Debug) -> String {
        format!("{e:?}")
    }
    let mut reader = hound::WavReader::open(wav).map_err(text)?;
    let spec = reader.spec();
    let inputs = usize::from(spec.channels.max(1));
    // Mehr als zwei Kanäle (Surround): nur links und rechts behalten.
    let channels = inputs.min(2);
    let mut samples = reader.samples::<i16>();
    // Liest häppchenweise, damit auch lange Aufnahmen wenig Arbeitsspeicher brauchen.
    let mut next_block = || -> Result<Option<Vec<Vec<i16>>>, String> {
        let mut block = vec![Vec::with_capacity(4096); channels];
        'frames: for _ in 0..4096 {
            for input in 0..inputs {
                let Some(sample) = samples.next() else { break 'frames };
                let sample = sample.map_err(text)?;
                if input < channels {
                    block[input].push(sample);
                }
            }
        }
        // Ein abgeschnittener letzter Frame fällt weg.
        let frames = block.iter().map(Vec::len).min().unwrap_or(0);
        block.iter_mut().for_each(|c| c.truncate(frames));
        Ok((frames > 0).then_some(block))
    };
    let mut file = BufWriter::new(File::create(target).map_err(text)?);

    match format {
        Format::Mp3 => {
            let mut builder = Builder::new().ok_or("MP3-Encoder startet nicht.")?;
            builder.set_num_channels(channels as u8).map_err(text)?;
            builder.set_sample_rate(spec.sample_rate).map_err(text)?;
            builder.set_brate(Bitrate::Kbps192).map_err(text)?;
            builder.set_quality(Quality::Good).map_err(text)?;
            let mut encoder = builder.build().map_err(text)?;
            let mut out = Vec::new();
            while let Some(block) = next_block()? {
                out.clear();
                out.reserve(mp3lame_encoder::max_required_buffer_size(block[0].len()));
                match block.as_slice() {
                    [mono] => encoder.encode_to_vec(MonoPcm(mono), &mut out),
                    [left, right, ..] => encoder.encode_to_vec(DualPcm { left, right }, &mut out),
                    [] => break,
                }
                .map_err(text)?;
                file.write_all(&out).map_err(text)?;
            }
            out.clear();
            out.reserve(7200);
            encoder.flush_to_vec::<FlushNoGap>(&mut out).map_err(text)?;
            file.write_all(&out).map_err(text)?;
        }
        Format::Ogg => {
            let rate = NonZeroU32::new(spec.sample_rate).ok_or("Abtastrate fehlt.")?;
            let count = NonZeroU8::new(channels as u8).ok_or("Kanäle fehlen.")?;
            let mut encoder = VorbisEncoderBuilder::new(rate, count, &mut file)
                .map_err(text)?
                .build()
                .map_err(text)?;
            while let Some(block) = next_block()? {
                let floats: Vec<Vec<f32>> = block
                    .iter()
                    .map(|c| c.iter().map(|&s| f32::from(s) / 32768.0).collect())
                    .collect();
                encoder.encode_audio_block(&floats).map_err(text)?;
            }
            encoder.finish().map_err(text)?;
        }
        Format::Wav => return Err("WAV muss nicht umgewandelt werden.".into()),
    }
    file.flush().map_err(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_wav(name: &str, channels: u16, rate: u32) -> PathBuf {
        let path = std::env::temp_dir().join(format!("toolbox-{name}-{}.wav", std::process::id()));
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..rate {
            let value = ((i as f32 * 0.06).sin() * 8000.0) as i16;
            for _ in 0..channels {
                writer.write_sample(value).unwrap();
            }
        }
        writer.finalize().unwrap();
        path
    }

    #[test]
    fn mp3_und_ogg() {
        for (channels, rate) in [(1, 44_100), (2, 48_000), (6, 48_000), (2, 96_000)] {
            for format in [Format::Mp3, Format::Ogg] {
                let wav = sample_wav(&format!("{channels}-{rate}-{}", format.extension()), channels, rate);
                let out = convert(&wav, format).unwrap();
                let bytes = std::fs::read(&out).unwrap();
                assert!(bytes.len() > 2000, "{channels} Kanäle, {rate} Hz");
                assert!(!wav.exists());
                match format {
                    Format::Ogg => assert_eq!(&bytes[..4], b"OggS"),
                    _ => assert_eq!(bytes[0], 0xFF),
                }
                std::fs::remove_file(out).unwrap();
            }
        }
    }
}
