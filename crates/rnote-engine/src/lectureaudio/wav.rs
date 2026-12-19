//! Writes and reads mono IMA-ADPCM WAV files.
//!
//! IMA-ADPCM needs 4 bits per sample, so an hour of speech at 16 kHz takes about 29 MB
//! instead of 115 MB as plain 16 bit PCM. The header is rewritten every few seconds, so a file
//! stays playable up to the last full block if the app crashes during a recording.

// Imports
use std::io::{self, Read, Seek, SeekFrom, Write};

/// The sample rate of recordings.
pub const SAMPLE_RATE: u32 = 16_000;
/// Bytes per ADPCM block (mono).
const BLOCK_ALIGN: usize = 256;
/// Samples per ADPCM block: the header sample plus two samples per remaining byte.
pub const SAMPLES_PER_BLOCK: usize = (BLOCK_ALIGN - 4) * 2 + 1;
/// Size of the RIFF header written in front of the data.
const HEADER_LEN: u64 = 60;

const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX_TABLE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// State of the IMA-ADPCM encoder.
#[derive(Debug, Clone, Copy, Default)]
struct AdpcmState {
    predictor: i32,
    index: i32,
}

impl AdpcmState {
    fn encode(&mut self, sample: i16) -> u8 {
        let mut diff = sample as i32 - self.predictor;
        let mut nibble = 0u8;
        if diff < 0 {
            nibble = 8;
            diff = -diff;
        }
        let mut step = STEP_TABLE[self.index as usize];
        let mut vpdiff = step >> 3;
        if diff >= step {
            nibble |= 4;
            diff -= step;
            vpdiff += step;
        }
        step >>= 1;
        if diff >= step {
            nibble |= 2;
            diff -= step;
            vpdiff += step;
        }
        step >>= 1;
        if diff >= step {
            nibble |= 1;
            vpdiff += step;
        }
        if nibble & 8 != 0 {
            self.predictor -= vpdiff;
        } else {
            self.predictor += vpdiff;
        }
        self.predictor = self.predictor.clamp(i16::MIN as i32, i16::MAX as i32);
        self.index = (self.index + INDEX_TABLE[(nibble & 7) as usize]).clamp(0, 88);
        nibble
    }

    fn decode(&mut self, nibble: u8) -> i16 {
        let step = STEP_TABLE[self.index as usize];
        let mut diff = step >> 3;
        if nibble & 4 != 0 {
            diff += step;
        }
        if nibble & 2 != 0 {
            diff += step >> 1;
        }
        if nibble & 1 != 0 {
            diff += step >> 2;
        }
        if nibble & 8 != 0 {
            self.predictor -= diff;
        } else {
            self.predictor += diff;
        }
        self.predictor = self.predictor.clamp(i16::MIN as i32, i16::MAX as i32);
        self.index = (self.index + INDEX_TABLE[(nibble & 7) as usize]).clamp(0, 88);
        self.predictor as i16
    }

    fn encode_block(&mut self, samples: &[i16; SAMPLES_PER_BLOCK], out: &mut Vec<u8>) {
        self.predictor = samples[0] as i32;
        out.extend_from_slice(&samples[0].to_le_bytes());
        out.push(self.index as u8);
        out.push(0);
        for pair in samples[1..].as_chunks::<2>().0 {
            let low = self.encode(pair[0]);
            let high = self.encode(pair[1]);
            out.push(low | (high << 4));
        }
    }
}

/// Writes 16 kHz mono samples into an IMA-ADPCM WAV file.
#[derive(Debug)]
pub struct AdpcmWavWriter<W: Write + Seek> {
    out: W,
    state: AdpcmState,
    block: Box<[i16; SAMPLES_PER_BLOCK]>,
    block_len: usize,
    blocks_written: u64,
    samples: u64,
    buf: Vec<u8>,
}

impl<W: Write + Seek> AdpcmWavWriter<W> {
    pub fn new(mut out: W) -> io::Result<Self> {
        out.write_all(&header(0, 0))?;
        Ok(Self {
            out,
            state: AdpcmState::default(),
            block: Box::new([0; SAMPLES_PER_BLOCK]),
            block_len: 0,
            blocks_written: 0,
            samples: 0,
            buf: Vec::with_capacity(BLOCK_ALIGN),
        })
    }

    /// The number of samples written so far.
    pub fn samples(&self) -> u64 {
        self.samples
    }

    pub fn write_sample(&mut self, sample: i16) -> io::Result<()> {
        self.block[self.block_len] = sample;
        self.block_len += 1;
        self.samples += 1;
        if self.block_len == SAMPLES_PER_BLOCK {
            self.write_block()?;
        }
        Ok(())
    }

    fn write_block(&mut self) -> io::Result<()> {
        self.buf.clear();
        self.state.encode_block(&self.block, &mut self.buf);
        self.out.write_all(&self.buf)?;
        self.block_len = 0;
        self.blocks_written += 1;
        Ok(())
    }

    /// Rewrites the header so the file is valid up to the last full block.
    pub fn update_header(&mut self) -> io::Result<()> {
        let complete_samples = self.blocks_written * SAMPLES_PER_BLOCK as u64;
        self.write_header(complete_samples)?;
        self.out.flush()
    }

    fn write_header(&mut self, samples: u64) -> io::Result<()> {
        let data_len = self.blocks_written * BLOCK_ALIGN as u64;
        let pos = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(0))?;
        self.out.write_all(&header(samples, data_len))?;
        self.out.seek(SeekFrom::Start(pos))?;
        Ok(())
    }

    /// Writes the last partial block and the final header.
    pub fn finish(mut self) -> io::Result<W> {
        if self.block_len > 0 {
            let last = self.block[self.block_len - 1];
            self.block[self.block_len..].fill(last);
            self.write_block()?;
        }
        let samples = self.samples;
        self.write_header(samples)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

fn header(samples: u64, data_len: u64) -> [u8; HEADER_LEN as usize] {
    let mut h = Vec::with_capacity(HEADER_LEN as usize);
    let riff_len = (HEADER_LEN - 8 + data_len).min(u32::MAX as u64) as u32;
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&riff_len.to_le_bytes());
    h.extend_from_slice(b"WAVE");
    h.extend_from_slice(b"fmt ");
    h.extend_from_slice(&20u32.to_le_bytes());
    h.extend_from_slice(&0x0011u16.to_le_bytes()); // WAVE_FORMAT_IMA_ADPCM
    h.extend_from_slice(&1u16.to_le_bytes()); // channels
    h.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    let byte_rate = SAMPLE_RATE as u64 * BLOCK_ALIGN as u64 / SAMPLES_PER_BLOCK as u64;
    h.extend_from_slice(&(byte_rate as u32).to_le_bytes());
    h.extend_from_slice(&(BLOCK_ALIGN as u16).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes()); // bits per sample
    h.extend_from_slice(&2u16.to_le_bytes()); // extra size
    h.extend_from_slice(&(SAMPLES_PER_BLOCK as u16).to_le_bytes());
    h.extend_from_slice(b"fact");
    h.extend_from_slice(&4u32.to_le_bytes());
    h.extend_from_slice(&(samples.min(u32::MAX as u64) as u32).to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&(data_len.min(u32::MAX as u64) as u32).to_le_bytes());
    h.try_into().expect("header has 60 bytes")
}

/// Reads the mono IMA-ADPCM WAV files written by [AdpcmWavWriter], with exact seeking.
#[derive(Debug)]
pub struct AdpcmWavReader<R: Read + Seek> {
    input: R,
    sample_rate: u32,
    block_align: usize,
    samples_per_block: usize,
    data_start: u64,
    total_samples: u64,
    /// The decoded current block.
    block: Vec<i16>,
    block_pos: usize,
    /// Index of the next sample to return.
    pos: u64,
    raw: Vec<u8>,
}

impl<R: Read + Seek> AdpcmWavReader<R> {
    pub fn new(mut input: R) -> io::Result<Self> {
        let invalid = |msg: &str| io::Error::new(io::ErrorKind::InvalidData, msg.to_string());
        let file_len = input.seek(SeekFrom::End(0))?;
        input.seek(SeekFrom::Start(0))?;
        let mut riff = [0u8; 12];
        input.read_exact(&mut riff)?;
        if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
            return Err(invalid("not a WAV file"));
        }
        let mut fmt = None;
        let mut fact_samples = None;
        let mut data = None;
        let mut pos = 12u64;
        while pos + 8 <= file_len {
            let mut chunk = [0u8; 8];
            input.seek(SeekFrom::Start(pos))?;
            input.read_exact(&mut chunk)?;
            let len = u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as u64;
            match &chunk[0..4] {
                b"fmt " => {
                    let mut body = vec![0u8; len.min(64) as usize];
                    input.read_exact(&mut body)?;
                    fmt = Some(body);
                }
                b"fact" if len >= 4 => {
                    let mut body = [0u8; 4];
                    input.read_exact(&mut body)?;
                    fact_samples = Some(u32::from_le_bytes(body) as u64);
                }
                b"data" => {
                    data = Some((pos + 8, len));
                    break;
                }
                _ => {}
            }
            pos += 8 + len + (len & 1);
        }
        let fmt = fmt.ok_or_else(|| invalid("missing fmt chunk"))?;
        let (data_start, data_len) = data.ok_or_else(|| invalid("missing data chunk"))?;
        if fmt.len() < 20 {
            return Err(invalid("short fmt chunk"));
        }
        let u16_at = |i: usize| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
        let format = u16_at(0);
        let channels = u16_at(2);
        let sample_rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
        let block_align = u16_at(12) as usize;
        let samples_per_block = u16_at(18) as usize;
        if format != 0x0011 || channels != 1 || block_align <= 4 || sample_rate == 0 {
            return Err(invalid("not a mono IMA-ADPCM file"));
        }
        if samples_per_block != (block_align - 4) * 2 + 1 {
            return Err(invalid("unexpected samples per block"));
        }
        // A file that was not finished has fewer bytes than the header claims, or more.
        let available = file_len.saturating_sub(data_start);
        let data_len = if data_len == 0 || data_len > available {
            available
        } else {
            data_len
        };
        let blocks = data_len / block_align as u64;
        let block_samples = blocks * samples_per_block as u64;
        let total_samples = match fact_samples {
            Some(n) if n > 0 && n <= block_samples => n,
            _ => block_samples,
        };
        Ok(Self {
            input,
            sample_rate,
            block_align,
            samples_per_block,
            data_start,
            total_samples,
            block: Vec::with_capacity(samples_per_block),
            block_pos: 0,
            pos: 0,
            raw: vec![0; block_align],
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn total_samples(&self) -> u64 {
        self.total_samples
    }

    pub fn position(&self) -> u64 {
        self.pos
    }

    /// Continues reading at the given sample.
    pub fn seek_sample(&mut self, sample: u64) -> io::Result<()> {
        let sample = sample.min(self.total_samples);
        let block = sample / self.samples_per_block as u64;
        self.input.seek(SeekFrom::Start(
            self.data_start + block * self.block_align as u64,
        ))?;
        self.block.clear();
        self.block_pos = 0;
        self.pos = block * self.samples_per_block as u64;
        if self.pos < sample {
            self.read_block()?;
            self.block_pos = (sample - self.pos) as usize;
            self.pos = sample;
        }
        Ok(())
    }

    fn read_block(&mut self) -> io::Result<()> {
        self.input.read_exact(&mut self.raw)?;
        self.block.clear();
        let mut state = AdpcmState {
            predictor: i16::from_le_bytes([self.raw[0], self.raw[1]]) as i32,
            index: (self.raw[2] as i32).clamp(0, 88),
        };
        self.block.push(state.predictor as i16);
        for &byte in &self.raw[4..] {
            self.block.push(state.decode(byte & 0x0f));
            self.block.push(state.decode(byte >> 4));
        }
        self.block_pos = 0;
        Ok(())
    }

    pub fn next_sample(&mut self) -> Option<i16> {
        if self.pos >= self.total_samples {
            return None;
        }
        if self.block_pos >= self.block.len()
            && let Err(e) = self.read_block()
        {
            tracing::error!("Reading recording failed: {e}");
            self.total_samples = self.pos;
            return None;
        }
        let sample = self.block[self.block_pos];
        self.block_pos += 1;
        self.pos += 1;
        Some(sample)
    }
}

/// Mixes interleaved frames down to mono and resamples them to [SAMPLE_RATE].
///
/// Each output sample is the average over its time span (box filter), which is a simple
/// low pass and good enough for speech.
#[derive(Debug, Clone)]
pub struct Downmixer {
    channels: usize,
    /// Output samples per input frame.
    ratio: f64,
    frame_sum: f32,
    frame_len: usize,
    acc: f64,
    phase: f64,
}

impl Downmixer {
    pub fn new(channels: usize, input_rate: u32) -> Self {
        Self {
            channels: channels.max(1),
            ratio: SAMPLE_RATE as f64 / input_rate.max(1) as f64,
            frame_sum: 0.0,
            frame_len: 0,
            acc: 0.0,
            phase: 0.0,
        }
    }

    /// Feeds one interleaved input sample in, calls `emit` for each finished output sample.
    pub fn push(&mut self, sample: f32, mut emit: impl FnMut(i16)) {
        self.frame_sum += sample;
        self.frame_len += 1;
        if self.frame_len < self.channels {
            return;
        }
        let x = (self.frame_sum / self.channels as f32) as f64;
        self.frame_sum = 0.0;
        self.frame_len = 0;

        let mut remaining = self.ratio;
        while self.phase + remaining >= 1.0 {
            let take = 1.0 - self.phase;
            self.acc += x * take;
            emit(to_i16(self.acc));
            self.acc = 0.0;
            self.phase = 0.0;
            remaining -= take;
        }
        self.acc += x * remaining;
        self.phase += remaining;
    }
}

fn to_i16(x: f64) -> i16 {
    (x * i16::MAX as f64)
        .round()
        .clamp(i16::MIN as f64, i16::MAX as f64) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn downmix_resamples_48k_stereo() {
        let mut mixer = Downmixer::new(2, 48_000);
        let mut out = Vec::new();
        for _ in 0..48_000 {
            mixer.push(0.5, |s| out.push(s));
            mixer.push(0.5, |s| out.push(s));
        }
        assert!((out.len() as i64 - 16_000).abs() <= 1);
        assert!(out.iter().all(|&s| (s as i32 - 16_384).abs() < 4));
    }

    fn tone(i: usize) -> i16 {
        ((i as f64 * 440.0 * std::f64::consts::TAU / SAMPLE_RATE as f64).sin() * 10_000.0) as i16
    }

    fn write_tone(n: usize, finish: bool) -> Vec<u8> {
        let mut writer = AdpcmWavWriter::new(Cursor::new(Vec::new())).unwrap();
        for i in 0..n {
            writer.write_sample(tone(i)).unwrap();
        }
        if finish {
            writer.finish().unwrap().into_inner()
        } else {
            writer.update_header().unwrap();
            writer.out.into_inner()
        }
    }

    #[test]
    fn roundtrip_and_seek() {
        let n = SAMPLE_RATE as usize * 3 + 123;
        let bytes = write_tone(n, true);
        let mut reader = AdpcmWavReader::new(Cursor::new(bytes)).unwrap();
        assert_eq!(reader.total_samples(), n as u64);
        let decoded: Vec<i16> = std::iter::from_fn(|| reader.next_sample()).collect();
        assert_eq!(decoded.len(), n);
        let err = (0..n)
            .map(|i| (decoded[i] as f64 - tone(i) as f64).abs())
            .sum::<f64>()
            / n as f64;
        assert!(err < 400.0, "mean error {err}");

        for target in [0u64, 1, 504, 505, 1000, 32_000, n as u64 - 1] {
            reader.seek_sample(target).unwrap();
            assert_eq!(reader.position(), target);
            assert_eq!(
                reader.next_sample(),
                Some(decoded[target as usize]),
                "{target}"
            );
        }
        reader.seek_sample(n as u64).unwrap();
        assert_eq!(reader.next_sample(), None);
    }

    #[test]
    fn unfinished_file_is_readable() {
        let n = SAMPLE_RATE as usize * 2;
        let mut bytes = write_tone(n, false);
        // Some more bytes written after the last header update.
        bytes.extend_from_slice(&[0x11; BLOCK_ALIGN + 100]);
        let reader = AdpcmWavReader::new(Cursor::new(bytes)).unwrap();
        let full_blocks = (n / SAMPLES_PER_BLOCK) as u64;
        assert_eq!(
            reader.total_samples(),
            full_blocks * SAMPLES_PER_BLOCK as u64
        );
    }

    #[test]
    fn writes_valid_header_and_blocks() {
        let mut writer = AdpcmWavWriter::new(Cursor::new(Vec::new())).unwrap();
        for i in 0..2000 {
            let s = ((i as f64 * 0.05).sin() * 8000.0) as i16;
            writer.write_sample(s).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        // 2000 samples -> 4 blocks (3 full + 1 padded)
        assert_eq!(bytes.len(), HEADER_LEN as usize + 4 * BLOCK_ALIGN);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[48..52].try_into().unwrap()), 2000);
        assert_eq!(
            u32::from_le_bytes(bytes[56..60].try_into().unwrap()),
            4 * BLOCK_ALIGN as u32
        );
    }
}
