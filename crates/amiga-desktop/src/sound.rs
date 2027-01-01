//! Sends the sound to the sound card.
//!
//! The picture sets the pace of the emulator, and the clock of a sound card
//! never agrees with it exactly. The sound is therefore stretched or squeezed by
//! up to half a percent, which cannot be heard, to keep the queue between them
//! at the same length.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use amiga_core::AUDIO_RATE;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

/// How much sound waits in the queue, in seconds.
const TARGET: f64 = 0.06;
const MAX_CORRECTION: f64 = 0.005;

type Sample = [f32; 2];

/// Converts to another number of samples per second by averaging.
struct Resampler {
    sum: Sample,
    /// How much input the current output sample still needs.
    needed: f64,
}

impl Resampler {
    /// `step` is the number of input samples per output sample.
    fn convert(&mut self, input: &[Sample], step: f64, mut output: impl FnMut(Sample)) {
        for sample in input {
            let mut left = 1.0;
            while left >= self.needed {
                left -= self.needed;
                output([0, 1].map(|side| (self.sum[side] + sample[side] * self.needed as f32) / step as f32));
                self.sum = [0.0; 2];
                self.needed = step;
            }
            for (sum, sample) in self.sum.iter_mut().zip(sample) {
                *sum += sample * left as f32;
            }
            self.needed -= left;
        }
    }
}

/// Shared with the thread of the sound card.
struct Queue {
    samples: VecDeque<Sample>,
    target: usize,
    /// Playing starts only when there is enough sound to go on.
    playing: bool,
    last: Sample,
    /// How often the sound has run out.
    gaps: u32,
}

/// How much to multiply the samples with, for a volume from 0 to 1. Hearing is
/// not linear: with the square, the steps sound more alike.
fn gain(volume: f32) -> f32 {
    volume * volume
}

impl Queue {
    fn new(target: usize) -> Queue {
        Queue {
            samples: VecDeque::new(),
            target,
            playing: false,
            last: [0.0; 2],
            gaps: 0,
        }
    }

    fn next(&mut self) -> Sample {
        if !self.playing && self.samples.len() >= self.target {
            self.playing = true;
        }
        if self.playing {
            if let Some(sample) = self.samples.pop_front() {
                self.last = sample;
                return sample;
            }
            self.playing = false;
            self.gaps += 1;
        }
        // Fade out rather than click.
        self.last = self.last.map(|level| level * 0.995);
        self.last
    }

    /// How many input samples to use per output sample, compared to normal.
    fn correction(&self) -> f64 {
        let error = self.samples.len() as f64 / self.target as f64 - 1.0;
        1.0 + (error * MAX_CORRECTION).clamp(-MAX_CORRECTION, MAX_CORRECTION)
    }

    /// The emulator stops for a while: that is no gap.
    fn pause(&mut self) {
        self.samples.clear();
        self.playing = false;
    }

    fn push(&mut self, sample: Sample) {
        // After a hiccup, drop sound instead of staying behind the picture.
        if self.samples.len() < self.target * 3 {
            self.samples.push_back(sample);
        }
    }
}

pub struct Sound {
    queue: Arc<Mutex<Queue>>,
    resampler: Resampler,
    rate: f64,
    gain: f32,
    _stream: cpal::Stream,
}

impl Sound {
    /// The volume is from 0 to 1.
    pub fn new(volume: f32) -> Result<Sound, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("there is no sound device")?;
        let config = device.default_output_config().map_err(|error| error.to_string())?;
        let rate = config.sample_rate().0 as f64;
        let queue = Arc::new(Mutex::new(Queue::new((rate * TARGET) as usize)));
        let format = config.sample_format();
        let config = config.config();
        let stream = match format {
            SampleFormat::F32 => open::<f32>(&device, &config, queue.clone()),
            SampleFormat::I16 => open::<i16>(&device, &config, queue.clone()),
            SampleFormat::I32 => open::<i32>(&device, &config, queue.clone()),
            SampleFormat::U8 => open::<u8>(&device, &config, queue.clone()),
            _ => return Err(format!("the sound device uses {format} samples")),
        }?;
        stream.play().map_err(|error| error.to_string())?;
        let resampler = Resampler {
            sum: [0.0; 2],
            needed: AUDIO_RATE / rate,
        };
        Ok(Sound {
            queue,
            resampler,
            rate,
            gain: gain(volume),
            _stream: stream,
        })
    }

    pub fn play(&mut self, sound: &[Sample]) {
        let mut queue = self.queue.lock().unwrap();
        let step = AUDIO_RATE / self.rate * queue.correction();
        let gain = self.gain;
        self.resampler
            .convert(sound, step, |sample| queue.push(sample.map(|level| level * gain)));
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.gain = gain(volume);
    }

    pub fn pause(&mut self) {
        self.queue.lock().unwrap().pause();
    }

    /// How often the sound has run out since the start.
    pub fn gaps(&self) -> u32 {
        self.queue.lock().unwrap().gaps
    }
}

fn open<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    queue: Arc<Mutex<Queue>>,
) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let fill = move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
        let mut queue = queue.lock().unwrap();
        for frame in output.chunks_mut(channels) {
            let [left, right] = queue.next();
            match frame {
                [only] => *only = T::from_sample((left + right) / 2.0),
                [first, second, others @ ..] => {
                    *first = T::from_sample(left);
                    *second = T::from_sample(right);
                    others.fill(T::from_sample(0.0));
                }
                [] => {}
            }
        }
    };
    device
        .build_output_stream(config, fill, |error| eprintln!("sound: {error}"), None)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_level_and_length() {
        let step = AUDIO_RATE / 48_000.0;
        let mut resampler = Resampler {
            sum: [0.0; 2],
            needed: step,
        };
        let mut output = Vec::new();
        for _ in 0..50 {
            resampler.convert(&[[0.5, -0.25]; 4434], step, |sample| output.push(sample));
        }
        assert!(output.len().abs_diff((50.0 * 4434.0 / step) as usize) <= 1);
        assert!(output
            .iter()
            .all(|[left, right]| (left - 0.5).abs() < 1e-4 && (right + 0.25).abs() < 1e-4));
    }

    #[test]
    fn a_pause_is_no_gap() {
        let mut queue = Queue::new(2);
        for _ in 0..3 {
            queue.push([1.0; 2]);
        }
        assert_eq!(queue.next(), [1.0; 2]);
        queue.pause();
        let fading = [queue.next(), queue.next()];
        assert!(fading[0][0] < 1.0 && fading[1][0] < fading[0][0]);
        assert_eq!(queue.gaps, 0);
    }

    /// A sound card that is 0.2 percent too fast or slow, for ten minutes.
    #[test]
    fn queue_never_runs_empty() {
        for card in [47_904.0, 48_096.0] {
            let mut queue = Queue::new((48_000.0 * TARGET) as usize);
            let frame = vec![[0.1; 2]; (AUDIO_RATE / 49.920_409) as usize];
            let mut resampler = Resampler {
                sum: [0.0; 2],
                needed: 1.0,
            };
            let mut due = 0.0;
            for number in 0..30_000 {
                let step = AUDIO_RATE / 48_000.0 * queue.correction();
                resampler.convert(&frame, step, |sample| queue.push(sample));
                assert!(queue.samples.len() < queue.target * 2, "frame {number}");
                // The card takes blocks of 10 milliseconds.
                due += card / 49.920_409;
                while due >= 480.0 {
                    due -= 480.0;
                    for _ in 0..480 {
                        queue.next();
                    }
                }
            }
            assert_eq!(queue.gaps, 0);
        }
    }
}
