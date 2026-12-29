//! Paula's four sound channels, and the filters behind them.

use crate::agnus::dma;
use crate::paula::{irq, set_clear};
use crate::saved::saved;
use crate::Hardware;

/// Colour clocks per sample of our output.
const SAMPLE_CLOCKS: u32 = 16;
/// Sound samples per second and side: far more than can be heard, so that
/// little is lost when the sound is converted to a usual rate.
pub const AUDIO_RATE: f64 = 3_546_895.0 / SAMPLE_CLOCKS as f64;

/// First of the four slots, two apart, that audio DMA has in a line.
const FIRST_SLOT: u16 = 13;

/// The states of a channel, as the Hardware Reference Manual describes them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    /// DMA was turned on. The first word that arrives is thrown away.
    First,
    /// The next word starts the sound.
    Second,
    /// Playing the upper or the lower byte of a word.
    Upper,
    Lower,
}

saved!(
    enum State {
        Idle,
        First,
        Second,
        Upper,
        Lower,
    }
);

#[derive(Clone, Default)]
struct Channel {
    /// Registers.
    location: u32,
    length: u16,
    period: u16,
    volume: u8,
    data: u16,

    state: State,
    dma_on: bool,
    pointer: u32,
    words_left: u16,
    /// Colour clocks until the next byte. Only counts while playing.
    clocks_left: u32,
    /// The word being played.
    word: u16,
    /// Interrupt when the next word starts.
    interrupt_next: bool,
    /// Asks for a word. Agnus sees this at the start of the next line.
    request: bool,
    granted: bool,
}

saved!(struct Channel {
    location, length, period, volume, data, state, dma_on, pointer, words_left, clocks_left, word,
    interrupt_next, request, granted,
});

impl Channel {
    fn load_period(&mut self) {
        self.clocks_left = if self.period == 0 { 0x1_0000 } else { self.period as u32 };
    }

    /// Counts a word. After the last one the next comes from the start again.
    fn count_word(&mut self) {
        if self.words_left == 1 {
            self.words_left = self.length;
            self.pointer = self.location;
            self.interrupt_next = true;
        } else {
            self.words_left = self.words_left.wrapping_sub(1);
        }
    }

    fn set_dma(&mut self, on: bool) {
        self.dma_on = on;
        match self.state {
            State::Idle if on => {
                self.state = State::First;
                self.words_left = self.length;
                self.pointer = self.location;
                self.request = true;
            }
            State::First | State::Second if !on => self.state = State::Idle,
            _ => {}
        }
        if !on {
            (self.request, self.granted) = (false, false);
        }
    }

    /// What the loudspeaker gets: the byte times the volume.
    fn level(&self) -> i32 {
        let byte = match self.state {
            State::Upper => (self.word >> 8) as i8,
            State::Lower => self.word as i8,
            _ => return 0,
        };
        byte as i32 * self.volume as i32
    }
}

/// Ends the fading of a filter once it is far too quiet for our output. It
/// would go on to the smallest numbers there are, which are slow to work with.
fn settle(value: f64) -> f64 {
    if value.abs() < 1e-60 {
        0.0
    } else {
        value
    }
}

/// The analogue part, from the values of the resistors and capacitors.
#[derive(Clone, Default)]
struct Filter {
    fixed: f64,
    /// The last two inputs and outputs of the switchable filter.
    inputs: [f64; 2],
    outputs: [f64; 2],
    /// The average, which the output capacitor removes.
    average: f64,
}

saved!(struct Filter { fixed, inputs, outputs, average });

impl Filter {
    fn next(&mut self, input: f64, switchable: bool) -> f64 {
        // 360 ohm and 0.1 uF: 6 dB per octave from 4.4 kHz.
        self.fixed = settle(self.fixed + 0.117_772_4 * (input - self.fixed));
        // 12 dB per octave from 3.1 kHz. It always runs, so that switching it
        // on does not click.
        let [x1, x2] = self.inputs;
        let [y1, y2] = self.outputs;
        let output = settle(B0 * (self.fixed + 2.0 * x1 + x2) - A1 * y1 - A2 * y2);
        self.inputs = [self.fixed, x1];
        self.outputs = [output, y1];
        let result = if switchable { output } else { self.fixed };
        self.average = settle(self.average + 0.000_141_7 * (result - self.average));
        result - self.average
    }
}

const B0: f64 = 0.001_797_925_6;
const A1: f64 = -1.868_535_285_2;
const A2: f64 = 0.875_726_987_4;

#[derive(Clone, Default)]
pub(crate) struct Audio {
    channels: [Channel; 4],
    /// Sum of the levels of each side over the current sample.
    sums: [i32; 2],
    levels: [i32; 2],
    /// Colour clocks of the current sample that are accounted for.
    clocks: u32,
    /// Colour clocks since then, and when to look again.
    elapsed: u32,
    next_event: u32,
    filters: [Filter; 2],
    samples: Vec<[f32; 2]>,
}

saved!(struct Audio { channels, sums, levels, clocks, elapsed, next_event, filters, samples });

impl Audio {
    /// Hands over the sound since the last call.
    pub fn take_samples(&mut self, samples: &mut Vec<[f32; 2]>) {
        samples.clear();
        std::mem::swap(&mut self.samples, samples);
    }

    /// Stops all channels. The filters go on.
    pub fn reset(&mut self) {
        self.channels = Default::default();
        self.levels = [0; 2];
        self.next_event = 0;
    }

    /// The next byte of a channel or the end of a sample, whichever is first.
    fn plan_event(&mut self) {
        let bytes = self.channels.iter().map(|channel| channel.clocks_left);
        let sample = SAMPLE_CLOCKS - self.clocks;
        self.next_event = bytes.filter(|&clocks| clocks > 0).fold(sample, u32::min);
    }

    pub fn start_line(&mut self) {
        for channel in &mut self.channels {
            channel.granted |= std::mem::take(&mut channel.request);
        }
    }

    fn update_levels(&mut self, adkcon: u16) {
        let level = |number: usize| {
            // A channel that changes the next one is not heard itself.
            let attached = adkcon >> number & 0x11 != 0;
            if attached {
                0
            } else {
                self.channels[number].level()
            }
        };
        self.levels = [level(0) + level(3), level(1) + level(2)];
    }
}

impl Hardware {
    /// Moves the sound on by one colour clock. Most of the time nothing changes,
    /// so the work is saved up.
    pub(crate) fn audio_clock(&mut self) {
        self.audio.elapsed += 1;
        if self.audio.elapsed >= self.audio.next_event {
            self.audio_catch_up();
            self.audio.plan_event();
        }
    }

    /// Accounts for the time since the last call. Needed before any change.
    #[inline(never)]
    fn audio_catch_up(&mut self) {
        let audio = &mut self.audio;
        let elapsed = std::mem::take(&mut audio.elapsed);
        audio.clocks += elapsed;
        for (sum, level) in audio.sums.iter_mut().zip(audio.levels) {
            *sum += level * elapsed as i32;
        }
        if audio.clocks == SAMPLE_CLOCKS {
            audio.clocks = 0;
            let filter_on = self.cia_a.pins(0) & 2 == 0;
            // Two channels at full level make 1.
            const FULL: f64 = (2 * 128 * 64 * SAMPLE_CLOCKS) as f64;
            let sample = [0, 1].map(|side| {
                let sum = std::mem::take(&mut audio.sums[side]);
                audio.filters[side].next(sum as f64 / FULL, filter_on) as f32
            });
            audio.samples.push(sample);
        }
        for number in 0..4 {
            let channel = &mut self.audio.channels[number];
            if channel.clocks_left > 0 {
                channel.clocks_left -= elapsed;
                if channel.clocks_left == 0 {
                    self.next_byte(number);
                }
            }
        }
    }

    fn audio_interrupt(&mut self, number: usize) {
        self.paula.intreq |= irq::AUD0 << number;
    }

    /// The period of a byte is over.
    fn next_byte(&mut self, number: usize) {
        let attached = self.paula.adkcon >> number;
        let (volume, period) = (attached & 1 != 0, attached & 0x10 != 0);
        let pending = self.paula.intreq & irq::AUD0 << number != 0;
        let channel = &mut self.audio.channels[number];
        if channel.state == State::Upper {
            channel.state = State::Lower;
            channel.load_period();
            if period {
                channel.request = channel.dma_on;
                let word = channel.data;
                self.modulate(number, |next| next.period = word);
            }
        } else if channel.dma_on || !pending {
            self.next_word(number);
            if volume || !period {
                let channel = &mut self.audio.channels[number];
                channel.request = channel.dma_on;
            }
        } else {
            channel.state = State::Idle;
            channel.clocks_left = 0;
        }
        self.audio.update_levels(self.paula.adkcon);
    }

    fn next_word(&mut self, number: usize) {
        let volume = self.paula.adkcon >> number & 1 != 0;
        let channel = &mut self.audio.channels[number];
        channel.state = State::Upper;
        channel.word = channel.data;
        channel.load_period();
        let interrupt = std::mem::take(&mut channel.interrupt_next) || !channel.dma_on;
        if volume {
            let word = channel.data;
            self.modulate(number, |next| next.volume = volume_of(word));
        }
        if interrupt {
            self.audio_interrupt(number);
        }
    }

    fn modulate(&mut self, number: usize, change: impl FnOnce(&mut Channel)) {
        if let Some(next) = self.audio.channels.get_mut(number + 1) {
            change(next);
        }
    }

    /// Data for a channel arrives, from DMA or the CPU.
    fn audio_data(&mut self, number: usize, word: u16) {
        self.audio_catch_up();
        let pending = self.paula.intreq & irq::AUD0 << number != 0;
        let channel = &mut self.audio.channels[number];
        channel.data = word;
        match channel.state {
            State::Idle if !channel.dma_on && !pending => self.next_word(number),
            State::Idle => {}
            State::First => {
                channel.state = State::Second;
                channel.request = true;
                if channel.words_left != 1 {
                    channel.words_left = channel.words_left.wrapping_sub(1);
                }
                self.audio_interrupt(number);
            }
            State::Second => {
                channel.count_word();
                channel.request = true;
                // The interrupt belongs to the word after this one.
                let interrupt = std::mem::take(&mut channel.interrupt_next);
                self.next_word(number);
                self.audio.channels[number].interrupt_next = interrupt;
            }
            State::Upper | State::Lower if channel.dma_on => channel.count_word(),
            State::Upper | State::Lower => {}
        }
        self.audio.update_levels(self.paula.adkcon);
        self.audio.plan_event();
    }

    /// Fetches a word in a slot of the audio channels. Returns whether it used
    /// the bus.
    pub(crate) fn audio_slot(&mut self) -> bool {
        let slot = self.agnus.h.wrapping_sub(FIRST_SLOT);
        if slot > 6 || slot & 1 != 0 {
            return false;
        }
        let number = slot as usize / 2;
        let channel = &mut self.audio.channels[number];
        if !std::mem::take(&mut channel.granted) {
            return false;
        }
        let word = self.memory.chip(channel.pointer);
        channel.pointer = channel.pointer.wrapping_add(2);
        self.audio_data(number, word);
        true
    }

    /// DMACON has changed.
    pub(crate) fn update_audio_dma(&mut self) {
        for number in 0..4 {
            let on = self.agnus.dma_enabled(dma::AUDIO0 << number);
            self.audio.channels[number].set_dma(on);
        }
    }

    /// Some bits of ADKCON connect sound channels to each other.
    pub(crate) fn write_adkcon(&mut self, value: u16) {
        self.audio_catch_up();
        set_clear(&mut self.paula.adkcon, value);
        self.audio.update_levels(self.paula.adkcon);
        self.audio.plan_event();
    }

    /// Writes AUDxLCH (0), LCL (2), LEN (4), PER (6), VOL (8) or DAT (10).
    pub(crate) fn write_audio(&mut self, number: usize, register: u16, value: u16) {
        self.audio_catch_up();
        let channel = &mut self.audio.channels[number];
        match register {
            0 | 2 => crate::custom::set_pointer(&mut channel.location, register, value),
            4 => channel.length = value,
            6 => channel.period = value,
            8 => channel.volume = volume_of(value),
            10 => self.audio_data(number, value),
            _ => {}
        }
        self.audio.update_levels(self.paula.adkcon);
        self.audio.plan_event();
    }
}

/// Bit 6 means full volume, whatever the bits below it.
fn volume_of(value: u16) -> u8 {
    if value & 0x40 != 0 {
        64
    } else {
        value as u8 & 0x3f
    }
}
