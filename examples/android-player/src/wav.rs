//! Builds small mono WAV files so the example ships without binary assets.

const SAMPLE_RATE: u32 = 22_050;
const AMPLITUDE: f32 = 0.28;

/// Renders a sequence of `(frequency in hertz, milliseconds)` notes to a WAV file.
pub fn render(notes: &[(f32, u32)], tempo_scale: f32) -> Vec<u8> {
    let mut samples = Vec::new();

    for &(frequency, milliseconds) in notes {
        let length = (milliseconds as f32 * tempo_scale / 1000.0
            * SAMPLE_RATE as f32) as u32;

        for index in 0..length {
            let progress = index as f32 / length.max(1) as f32;

            // A short fade keeps note boundaries from clicking.
            let envelope =
                (progress * 12.0).min(1.0) * ((1.0 - progress) * 8.0).min(1.0);

            let time = index as f32 / SAMPLE_RATE as f32;
            let value = (time * frequency * std::f32::consts::TAU).sin()
                * AMPLITUDE
                * envelope;

            samples.push((value * i16::MAX as f32) as i16);
        }
    }

    encode(&samples)
}

fn encode(samples: &[i16]) -> Vec<u8> {
    let data_length = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_length as usize);

    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_length).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_length.to_le_bytes());

    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }

    wav
}
